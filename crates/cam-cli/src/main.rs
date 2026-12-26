//! `cam-cli` — index, search and inspect CAM projects from the command line.
//!
//! Uses the application's index database unless `--db` is given.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;

use anyhow::{Context, Result, bail};
use cam_adapters::ADAPTERS;
use cam_core::extract::ExtractOptions;
use cam_core::fmt::{fmt_box, fmt_diameter, fmt_number, human_size};
use cam_db::Database;
use cam_db::index::{self, IndexEvent, IndexOptions};
use cam_db::search::{Filters, SearchQuery, SortColumn};
use cam_db::settings::keys;
use cam_sheet::SheetOptions;
use clap::{Args, Parser, Subcommand};
use mimalloc::MiMalloc;

/// Made for many small allocations on several threads, as when projects are
/// read.
#[global_allocator]
static GLOBAL: MiMalloc = MiMalloc;

#[derive(Parser)]
#[command(
    name = "cam-cli",
    version,
    about = "Index, search and inspect CAM projects"
)]
struct Cli {
    /// Index database [default: the application's database]
    #[arg(long, global = true, value_name = "FILE")]
    db: Option<PathBuf>,
    /// More log output on stderr (-v, -vv)
    #[arg(short, long, global = true, action = clap::ArgAction::Count)]
    verbose: u8,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Find and index projects under folders [default: the saved root folders]
    Scan {
        roots: Vec<PathBuf>,
        /// Re-extract unchanged projects too
        #[arg(long)]
        force: bool,
        /// Add the folders to the saved root folders
        #[arg(long)]
        remember: bool,
    },
    /// Search the index
    Search(SearchArgs),
    /// Show one project with its tools and operations
    Show {
        /// Project id or path
        project: String,
    },
    /// Make a project's tool sheet (an A4 PDF) with the saved sheet settings
    Sheet {
        /// Project id or path
        project: String,
        /// Folder to save in [default: the one in the settings]
        #[arg(long)]
        out: Option<PathBuf>,
        /// Save the HTML page instead of printing it to PDF
        #[arg(long)]
        html: bool,
    },
    /// Extract one project (archive or folder) without using the index
    Extract {
        path: PathBuf,
        /// Print the full result as JSON
        #[arg(long)]
        json: bool,
    },
    /// Database information and maintenance
    Db {
        #[command(subcommand)]
        action: DbAction,
    },
}

#[derive(Args)]
#[expect(clippy::struct_excessive_bools, reason = "a switch for every flag")]
struct SearchArgs {
    /// Words that must all occur (prefix match)
    words: Vec<String>,
    #[arg(long)]
    machine: Option<String>,
    /// Only projects of this CAM system, by its id (solidcam)
    #[arg(long)]
    system: Option<String>,
    /// Substring of the CAM system's version
    #[arg(long = "cam-version", alias = "solidcam")]
    version: Option<String>,
    #[arg(long)]
    material: Option<String>,
    #[arg(long)]
    customer: Option<String>,
    /// Only 5-axis jobs
    #[arg(long)]
    five_axis: bool,
    /// Only jobs using at least this many axes (3, 4 or 5)
    #[arg(long, value_parser = clap::value_parser!(u8).range(3..=5))]
    min_axes: Option<u8>,
    /// Only project files (.prz archives), no folders
    #[arg(long, conflicts_with = "folders")]
    archives: bool,
    /// Only project folders
    #[arg(long)]
    folders: bool,
    /// Sort by: name, customer, version, machine, post, material, ops, axes, size, modified, path
    #[arg(long, default_value = "name", value_parser = parse_sort)]
    sort: SortColumn,
    /// Descending order
    #[arg(long)]
    desc: bool,
    #[arg(long)]
    limit: Option<u32>,
    /// Print rows as JSON
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
enum DbAction {
    /// Print the database location
    Path,
    /// Counts and schema version
    Stats,
    /// Recent scans
    Scans {
        #[arg(default_value_t = 10)]
        limit: u32,
    },
    /// Remove all projects and the scan history (settings stay)
    Clear {
        /// Confirm
        #[arg(long)]
        yes: bool,
    },
}

fn parse_sort(name: &str) -> Result<SortColumn, String> {
    let column = match name {
        "name" => SortColumn::ProjectName,
        "version" => SortColumn::CamVersion,
        "post" => SortColumn::PostProcessor,
        "ops" => SortColumn::TotalOperations,
        "size" => SortColumn::FileSize,
        "modified" | "date" => SortColumn::ModifiedDate,
        "path" => SortColumn::FilePath,
        other => {
            return SortColumn::from_column(other)
                .ok_or_else(|| format!("unknown sort column `{other}`"));
        }
    };
    Ok(column)
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let level = match cli.verbose {
        0 => "warn",
        1 => "info",
        _ => "debug",
    };
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| level.into()),
        )
        .with_writer(std::io::stderr)
        .init();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn open_db(path: Option<&Path>) -> Result<Database> {
    let path = path.map_or_else(Database::default_path, Path::to_path_buf);
    Database::open(&path).with_context(|| format!("cannot open {}", path.display()))
}

fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Command::Scan {
            roots,
            force,
            remember,
        } => scan(cli.db.as_deref(), roots, force, remember),
        Command::Search(args) => search(&open_db(cli.db.as_deref())?, args),
        Command::Show { project } => show(&open_db(cli.db.as_deref())?, &project),
        Command::Sheet { project, out, html } => {
            sheet(&open_db(cli.db.as_deref())?, &project, out, html)
        }
        Command::Extract { path, json } => extract_one(&path, json),
        Command::Db { action } => db_action(cli.db.as_deref(), &action),
    }
}

fn scan(db_path: Option<&Path>, roots: Vec<PathBuf>, force: bool, remember: bool) -> Result<()> {
    let mut db = open_db(db_path)?;
    let roots = if roots.is_empty() {
        let saved: Vec<PathBuf> = db.root_folders()?.into_iter().map(PathBuf::from).collect();
        if saved.is_empty() {
            bail!("no folders given and no saved root folders");
        }
        saved
    } else {
        roots
    };
    if remember {
        let mut saved = db.root_folders()?;
        for root in &roots {
            let root = dunce::canonicalize(root)
                .unwrap_or_else(|_| root.clone())
                .display()
                .to_string();
            if !saved.contains(&root) {
                saved.push(root);
            }
        }
        db.set_root_folders(&saved)?;
    }
    if let Some(path) = db.path() {
        eprintln!("index: {}", path.display());
    }
    let cancel = AtomicBool::new(false);
    let summary = index::run(
        &mut db,
        ADAPTERS,
        &roots,
        &IndexOptions { force },
        &cancel,
        |event| match event {
            IndexEvent::Discovered { total, unchanged } => {
                eprintln!("{total} projects to extract, {unchanged} unchanged");
            }
            IndexEvent::Progress(p) if !p.finished => {
                eprint!("\r[{}/{}] {:<70.70}", p.processed, p.total, p.current);
                let _ = std::io::stderr().flush();
            }
            IndexEvent::Progress(_) => eprintln!(),
        },
    )?;
    println!(
        "{} ({:.0} ms)",
        summary.message,
        summary.elapsed.as_secs_f64() * 1e3
    );
    Ok(())
}

fn search(db: &Database, args: SearchArgs) -> Result<()> {
    let query = SearchQuery {
        text: args.words.join(" "),
        filters: Filters {
            system: args.system,
            version: args.version,
            machine: args.machine,
            material: args.material,
            customer: args.customer,
            has_5axis: args.five_axis.then_some(true),
            min_axes: args.min_axes,
            is_compressed: if args.archives {
                Some(true)
            } else if args.folders {
                Some(false)
            } else {
                None
            },
            ..Filters::default()
        },
        sort: args.sort,
        descending: args.desc,
        limit: args.limit,
    };
    let rows = db.search(&query)?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    print_table(
        &[
            "id", "project", "customer", "CAM", "machine", "ops", "axes", "size", "modified",
        ],
        &rows
            .iter()
            .map(|r| {
                vec![
                    r.id.to_string(),
                    r.project_name.clone(),
                    r.customer.clone(),
                    r.cam_version.clone(),
                    r.machine.clone(),
                    r.total_operations.map_or("?".into(), |n| n.to_string()),
                    r.axes.map_or("?".into(), |a| a.to_string()),
                    human_size(r.file_size.max(0).cast_unsigned()),
                    r.modified_date
                        .get(..16)
                        .unwrap_or(&r.modified_date)
                        .replace('T', " "),
                ]
            })
            .collect::<Vec<_>>(),
    );
    eprintln!("{} project(s)", rows.len());
    Ok(())
}

/// The id of a project given by id or path.
fn project_id(db: &Database, project: &str) -> Result<i64> {
    if let Ok(id) = project.parse::<i64>() {
        Ok(id)
    } else {
        let path = dunce::canonicalize(project).unwrap_or_else(|_| PathBuf::from(project));
        db.project_id(&path.display().to_string())?
            .with_context(|| format!("{} is not in the index", path.display()))
    }
}

fn sheet(db: &Database, project: &str, out: Option<PathBuf>, html: bool) -> Result<()> {
    let id = project_id(db, project)?;
    let details = db
        .project(id)?
        .with_context(|| format!("no project with id {id}"))?;
    let options: SheetOptions = db.setting_json(keys::TOOL_SHEET)?.unwrap_or_default();
    let r = &details.row;
    if r.is_plain_file() {
        bail!(
            "tools are read from CAM projects only, not from {}",
            r.file_path
        );
    }
    let picture = (!r.target_stl.is_empty() && options.sections.picture)
        .then(|| {
            ADAPTERS
                .read_file(Path::new(&r.file_path), &r.target_stl)
                .ok()
        })
        .flatten()
        .and_then(|stl| cam_sheet::picture(&stl));
    let generated = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
    let data = cam_sheet::build(
        &details,
        &db.tools(id)?,
        &db.operations(id)?,
        &options,
        picture.as_deref(),
        &generated,
    );
    let page = cam_sheet::render(&cam_sheet::template(&options)?, &data)?;
    let folder = out.unwrap_or_else(|| match options.folder.trim() {
        "" => cam_sheet::default_folder(),
        folder => PathBuf::from(folder),
    });
    let browser = if html { None } else { cam_sheet::browser() };
    if !html && browser.is_none() {
        eprintln!("no Microsoft Edge or Chrome to print with: saving the HTML page");
    }
    let output = cam_sheet::save(
        &page,
        &folder,
        &cam_sheet::file_name(&r.project_name),
        browser.as_deref(),
    )?;
    println!("{}", output.path().display());
    Ok(())
}

fn show(db: &Database, project: &str) -> Result<()> {
    let id = project_id(db, project)?;
    let p = db
        .project(id)?
        .with_context(|| format!("no project with id {id}"))?;
    let r = &p.row;
    let fields = [
        ("Project", r.project_name.clone()),
        ("Path", r.file_path.clone()),
        (
            "Type",
            if r.is_plain_file() {
                "file"
            } else if r.is_compressed {
                "archive"
            } else {
                "folder"
            }
            .into(),
        ),
        ("Customer", r.customer.clone()),
        ("CAM", r.cam_version.clone()),
        ("Machine", r.machine.clone()),
        ("Post", r.post_processor.clone()),
        ("Material", r.material.clone()),
        ("Stock", r.raw_stock_type.clone()),
        (
            "Stock size",
            p.stock_size.map_or_default(|s| fmt_box(s, &p.units)),
        ),
        (
            "Part size",
            p.part_size.map_or_default(|s| fmt_box(s, &p.units)),
        ),
        ("Model", p.model_path.clone()),
        (
            "Axes",
            r.axes
                .map_or("?".into(), |a| format!("{a} ({})", p.rotary_axes)),
        ),
        (
            "Operations",
            r.total_operations.map_or("?".into(), |n| n.to_string()),
        ),
        ("Size", human_size(r.file_size.max(0).cast_unsigned())),
        ("Modified", r.modified_date.clone()),
        ("CAD files", p.cad_files.len().to_string()),
        ("Target STL", r.target_stl.clone()),
        ("Error", r.error.clone()),
    ];
    for (label, value) in fields.iter().filter(|(_, v)| !v.is_empty()) {
        println!("{label:<11} {value}");
    }
    if r.is_plain_file() {
        println!("\nComments\n{}", p.version_info);
        return Ok(());
    }
    let tools = db.tools(id)?;
    println!("\nTools ({})", tools.len());
    let number = |v: Option<f64>| v.map_or_default(|v| fmt_number(v, 2));
    print_table(
        &[
            "T", "diameter", "type", "name", "CL", "OHL", "ops", "min Z", "holder", "from",
        ],
        &tools
            .iter()
            .map(|t| {
                vec![
                    format!("T{}", t.tool_number),
                    fmt_diameter(t.diameter),
                    t.tool_type.clone(),
                    t.name.clone(),
                    number(t.cutting_length),
                    number(t.stick_out),
                    t.uses.map_or_default(|n| n.to_string()),
                    number(t.min_z),
                    t.holder.clone(),
                    t.source.clone(),
                ]
            })
            .collect::<Vec<_>>(),
    );
    let ops = db.operations(id)?;
    println!("\nOperations ({})", ops.len());
    print_table(
        &["setup", "operation", "type", "T", "time", "min Z", "S"],
        &ops.iter()
            .map(|o| {
                vec![
                    o.setup.clone(),
                    o.job_name.clone(),
                    o.kind.to_lowercase(),
                    o.tool_number.map_or_default(|t| format!("T{t}")),
                    o.time_total.clone(),
                    number(o.min_z),
                    o.spindle.map_or_default(|s| s.to_string()),
                ]
            })
            .collect::<Vec<_>>(),
    );
    Ok(())
}

fn extract_one(path: &Path, json: bool) -> Result<()> {
    let p = ADAPTERS.extract(path, &ExtractOptions::default());
    if json {
        println!("{}", serde_json::to_string_pretty(&p)?);
        return Ok(());
    }
    println!("{} ({})", p.project_name, p.source_path);
    println!("  CAM        {}", p.cam_version);
    if let Some(e) = &p.error {
        println!("  error      {e}");
    }
    if p.plain_file {
        for comment in p.version_info.lines() {
            println!("  comment    {comment}");
        }
        return Ok(());
    }
    println!("  machine    {} / {}", p.machine, p.post_processor);
    if let Some(axes) = p.axes() {
        println!("  axes       {axes} ({})", p.rotary_axes);
    }
    if !p.material.is_empty() {
        println!("  material   {}", p.material);
    }
    if let Some(size) = p.stock_size {
        println!("  stock      {}", fmt_box(size, &p.units));
    }
    if let Some(size) = p.part_size {
        println!("  part       {}", fmt_box(size, &p.units));
    }
    if !p.model_path.is_empty() {
        println!("  model      {}", p.model_path);
    }
    println!(
        "  contents   {} operations ({} with a tool) in {} setups, {} tools, {} programs, {} GEM, {} CAD files",
        p.operations.len(),
        p.operations
            .values()
            .filter(|o| o.tool_number.is_some())
            .count(),
        p.setups.len(),
        p.tools.len(),
        p.toolpaths.len(),
        p.gem_files.len(),
        p.cad_files.len()
    );
    Ok(())
}

fn db_action(db_path: Option<&Path>, action: &DbAction) -> Result<()> {
    match action {
        DbAction::Path => {
            let path = db_path.map_or_else(Database::default_path, Path::to_path_buf);
            let state = if path.is_file() {
                "exists"
            } else {
                "not created yet"
            };
            println!("{} ({state})", path.display());
        }
        DbAction::Stats => {
            let db = open_db(db_path)?;
            let s = db.statistics()?;
            let options = db.filter_options()?;
            println!("schema version    {}", db.schema_version()?);
            println!(
                "projects          {} ({} archives)",
                s.total_projects, s.compressed_projects
            );
            println!("5-axis projects   {}", s.five_axis_projects);
            println!("operations        {}", s.total_operations);
            println!("machines          {}", options.machines.join(", "));
            println!("CAM systems       {}", options.systems.join(", "));
            println!("CAM versions      {}", options.versions.len());
        }
        DbAction::Scans { limit } => {
            let db = open_db(db_path)?;
            print_table(
                &["started", "found", "added", "updated", "errors", "message"],
                &db.recent_scans(*limit)?
                    .into_iter()
                    .map(|s| {
                        vec![
                            s.started_at
                                .get(..19)
                                .unwrap_or(&s.started_at)
                                .replace('T', " "),
                            s.found.to_string(),
                            s.added.to_string(),
                            s.updated.to_string(),
                            s.errors.to_string(),
                            s.message,
                        ]
                    })
                    .collect::<Vec<_>>(),
            );
        }
        DbAction::Clear { yes } => {
            if !yes {
                bail!("this removes every indexed project; add --yes to confirm");
            }
            open_db(db_path)?.clear_index()?;
            println!("index cleared (settings kept)");
        }
    }
    Ok(())
}

/// Print rows as left-aligned columns sized to their content.
fn print_table(headers: &[&str], rows: &[Vec<String>]) {
    let mut widths: Vec<usize> = headers.iter().map(|h| h.chars().count()).collect();
    for row in rows {
        for (w, cell) in widths.iter_mut().zip(row) {
            *w = (*w).max(cell.chars().count());
        }
    }
    let line = |cells: &mut dyn Iterator<Item = &str>| {
        let text: Vec<String> = cells
            .zip(&widths)
            .map(|(c, w)| format!("{c:<w$}"))
            .collect();
        println!("{}", text.join("  ").trim_end());
    };
    line(&mut headers.iter().copied());
    line(
        &mut widths
            .iter()
            .map(|w| "─".repeat(*w))
            .collect::<Vec<_>>()
            .iter()
            .map(String::as_str),
    );
    for row in rows {
        line(&mut row.iter().map(String::as_str));
    }
}
