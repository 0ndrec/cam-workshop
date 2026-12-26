//! The settings: their values, and the dialog that edits them.
//!
//! The dialog has one page per question a user comes with ([`Page`]): where
//! the projects are, what they are called, how the table looks, how a project
//! opens, what a tool sheet holds, what the forms of the machines offer. What
//! few shops need is folded away on the
//! page it belongs to. Every rule shows its effect while it is edited, and
//! the footer says what saving will do ([`Effect`]). Save hands the values to
//! the workspace ([`SettingsSaved`]), which stores and applies them.

mod appearance;
mod details;
mod folders;
mod machines;
mod opening;
mod rules;
mod sheet;
mod view;

use std::collections::{BTreeMap, BTreeSet};

use cam_core::extract::ReadOptions;
use cam_db::Database;
use cam_db::plan::PlanOptions;
use cam_db::settings::{ScanSettings, keys};
use cam_sheet::SheetOptions;

use crate::live;
pub use view::{MakeToolSheet, SettingsSaved, SettingsView};

/// The pages of the dialog, in their order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Folders,
    Details,
    Appearance,
    Opening,
    ToolSheet,
    Machines,
}

impl Page {
    pub const ALL: [Page; 6] = [
        Page::Folders,
        Page::Details,
        Page::Appearance,
        Page::Opening,
        Page::ToolSheet,
        Page::Machines,
    ];

    /// Whether `new` differs from `before` in a setting of this page.
    pub fn changed(self, before: &AppSettings, new: &AppSettings) -> bool {
        match self {
            Page::Folders => new.root_folders != before.root_folders || new.scan != before.scan,
            Page::Details => {
                new.customer_patterns != before.customer_patterns
                    || new.field_patterns != before.field_patterns
                    || new.customer_aliases != before.customer_aliases
                    || new.machine_aliases != before.machine_aliases
                    || new.read != before.read
            }
            Page::Appearance => {
                let hidden = |s: &AppSettings| s.hidden_columns.iter().cloned().collect();
                let (a, b): (BTreeSet<String>, BTreeSet<String>) = (hidden(before), hidden(new));
                new.theme != before.theme || new.date_format != before.date_format || a != b
            }
            Page::Opening => {
                new.open_with != before.open_with
                    || new.connections != before.connections
                    || new.open_program != before.open_program
                    || new.open_arguments != before.open_arguments
                    || new.show_open_project != before.show_open_project
            }
            Page::ToolSheet => new.tool_sheet != before.tool_sheet,
            Page::Machines => new.plan != before.plan,
        }
    }
}

/// What saving changed settings does to the index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[expect(clippy::struct_excessive_bools, reason = "each is a step of its own")]
pub struct Effect {
    /// Customer names are worked out again, from the paths alone.
    pub customers: bool,
    /// Machines get their new names.
    pub machines: bool,
    /// The folders are scanned; projects that did not change are skipped.
    pub scan: bool,
    /// Every project is read again: a rule looks into its files, or a machine
    /// needs back the name its files give.
    pub reread: bool,
}

impl Effect {
    pub fn of(before: &AppSettings, new: &AppSettings) -> Effect {
        // An alias removed or given another name.
        let kept = |old: &(String, String)| {
            new.machine_aliases
                .iter()
                .any(|p| p.0.eq_ignore_ascii_case(&old.0) && p.1 == old.1)
        };
        let machines = new.machine_aliases != before.machine_aliases;
        let reread = new.field_patterns != before.field_patterns
            || new.read != before.read
            || (machines && !before.machine_aliases.iter().all(kept));
        let folders = new.scan.discover != before.scan.discover
            || new.root_folders != before.root_folders
            || (new.scan.prune_missing && !before.scan.prune_missing);
        let somewhere = !new.root_folders.is_empty();
        Effect {
            customers: new.customer_patterns != before.customer_patterns
                || new.customer_aliases != before.customer_aliases,
            machines,
            scan: folders && !reread && somewhere,
            reread: reread && somewhere,
        }
    }

    /// What Save will do, for the dialog.
    pub fn describe(self) -> &'static str {
        match self {
            Effect { reread: true, .. } => {
                "Saving reads every project again. On a network drive that can take a while."
            }
            Effect { scan: true, .. } => "Saving scans the folders again.",
            Effect {
                customers: true, ..
            }
            | Effect { machines: true, .. } => "Saving renames the projects in the table at once.",
            _ => "Not saved yet.",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeChoice {
    System,
    Light,
    Dark,
}

impl ThemeChoice {
    pub const ALL: [ThemeChoice; 3] = [ThemeChoice::System, ThemeChoice::Light, ThemeChoice::Dark];

    pub fn from_setting(value: Option<&str>) -> Self {
        match value {
            Some("light") => ThemeChoice::Light,
            Some("dark") => ThemeChoice::Dark,
            _ => ThemeChoice::System,
        }
    }

    pub fn as_setting(self) -> &'static str {
        match self {
            ThemeChoice::System => "system",
            ThemeChoice::Light => "light",
            ThemeChoice::Dark => "dark",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ThemeChoice::System => "System",
            ThemeChoice::Light => "Light",
            ThemeChoice::Dark => "Dark",
        }
    }
}

/// How dates are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DateFormat {
    /// 2024-05-01 14:30
    #[default]
    Iso,
    /// 01.05.2024 14:30
    Dmy,
    /// 05/01/2024 14:30
    Mdy,
}

impl DateFormat {
    pub const ALL: [DateFormat; 3] = [DateFormat::Iso, DateFormat::Dmy, DateFormat::Mdy];

    pub fn from_setting(value: Option<&str>) -> Self {
        match value {
            Some("dmy") => DateFormat::Dmy,
            Some("mdy") => DateFormat::Mdy,
            _ => DateFormat::Iso,
        }
    }

    pub fn as_setting(self) -> &'static str {
        match self {
            DateFormat::Iso => "iso",
            DateFormat::Dmy => "dmy",
            DateFormat::Mdy => "mdy",
        }
    }

    /// A stored `2024-05-01T14:30:00…` date in this format, to the minute.
    pub fn format(self, iso: &str) -> String {
        let (Some(y), Some(m), Some(d)) = (iso.get(0..4), iso.get(5..7), iso.get(8..10)) else {
            return iso.replace('T', " ");
        };
        let time = iso.get(11..16).map_or_default(|t| format!(" {t}"));
        match self {
            DateFormat::Iso => format!("{y}-{m}-{d}{time}"),
            DateFormat::Dmy => format!("{d}.{m}.{y}{time}"),
            DateFormat::Mdy => format!("{m}/{d}/{y}{time}"),
        }
    }
}

/// What opens a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenWith {
    /// The program Windows associates with the file (Explorer for folders).
    System,
    /// The project's own CAM system, through its adapter.
    CamSystem,
    /// A program of the user's choice.
    Program,
}

impl OpenWith {
    pub fn as_setting(self) -> &'static str {
        match self {
            OpenWith::System => "system",
            OpenWith::CamSystem => "solidcam",
            OpenWith::Program => "program",
        }
    }
}

/// Everything the settings dialog edits.
#[derive(Debug, Clone, PartialEq)]
pub struct AppSettings {
    pub theme: ThemeChoice,
    pub date_format: DateFormat,
    /// Keys of the result columns that are hidden.
    pub hidden_columns: Vec<String>,
    pub root_folders: Vec<String>,
    pub scan: ScanSettings,
    pub customer_patterns: Vec<String>,
    /// [`Detail::key`](cam_db::Detail::key) of a detail other than the
    /// customer → its rules.
    pub field_patterns: BTreeMap<String, Vec<String>>,
    /// How project files are read.
    pub read: ReadOptions,
    pub machine_aliases: Vec<(String, String)>,
    pub customer_aliases: Vec<(String, String)>,
    pub open_with: OpenWith,
    /// How to reach each running CAM system, by adapter id.
    pub connections: BTreeMap<String, String>,
    pub open_program: String,
    pub open_arguments: String,
    pub tool_sheet: SheetOptions,
    /// What the Machines screen offers to choose from.
    pub plan: PlanOptions,
    /// Show which indexed project is open in its CAM system.
    pub show_open_project: bool,
}

impl AppSettings {
    /// Read the stored settings; defaults where unset or unreadable.
    pub fn load(db: &Database) -> Self {
        let text = |key: &str| db.setting(key).ok().flatten();
        let flag = |key: &str| db.setting_bool(key).ok().flatten();
        let open_with = match text(keys::OPEN_WITH).as_deref() {
            Some("system") => OpenWith::System,
            Some("solidcam") => OpenWith::CamSystem,
            Some("program") => OpenWith::Program,
            // Settings written by the Python version.
            _ if flag(keys::SOLIDCAM_ENABLED).unwrap_or(false)
                && flag(keys::SOLIDCAM_USE_API_FOR_OPEN).unwrap_or(true) =>
            {
                OpenWith::CamSystem
            }
            _ => OpenWith::System,
        };
        AppSettings {
            theme: ThemeChoice::from_setting(text(keys::THEME_MODE).as_deref()),
            date_format: DateFormat::from_setting(text(keys::DATE_FORMAT).as_deref()),
            hidden_columns: db
                .setting_json(keys::HIDDEN_COLUMNS)
                .ok()
                .flatten()
                .unwrap_or_default(),
            root_folders: db.root_folders().unwrap_or_default(),
            scan: db.scan_settings().unwrap_or_default(),
            customer_patterns: db
                .setting_json(keys::CUSTOMER_PATTERNS)
                .ok()
                .flatten()
                .unwrap_or_default(),
            field_patterns: db
                .setting_json(keys::FIELD_PATTERNS)
                .ok()
                .flatten()
                .unwrap_or_default(),
            read: db
                .setting_json(keys::READING)
                .ok()
                .flatten()
                .unwrap_or_default(),
            machine_aliases: db.aliases(keys::MACHINE_ALIASES).unwrap_or_default(),
            customer_aliases: db.aliases(keys::CUSTOMER_ALIASES).unwrap_or_default(),
            open_with,
            connections: live::adapters()
                .map(|(adapter, live)| {
                    let stored = text(&keys::connection(adapter.id()));
                    let to = stored
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| live.default_connection().to_string());
                    (adapter.id().to_string(), to)
                })
                .collect(),
            open_program: text(keys::OPEN_PROGRAM).unwrap_or_default(),
            open_arguments: text(keys::OPEN_ARGUMENTS)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "\"{path}\"".to_string()),
            tool_sheet: db
                .setting_json(keys::TOOL_SHEET)
                .ok()
                .flatten()
                .unwrap_or_default(),
            plan: db
                .setting_json(keys::PLAN)
                .ok()
                .flatten()
                .unwrap_or_default(),
            show_open_project: flag(keys::SHOW_OPEN_PROJECT).unwrap_or(true),
        }
    }

    /// Store every value (the Python version's keys stay in step).
    pub fn store(&self, db: &Database) -> cam_db::Result<()> {
        db.set_setting(keys::THEME_MODE, self.theme.as_setting())?;
        db.set_setting(keys::DATE_FORMAT, self.date_format.as_setting())?;
        db.set_setting_json(keys::HIDDEN_COLUMNS, &self.hidden_columns)?;
        db.set_root_folders(&self.root_folders)?;
        db.set_scan_settings(&self.scan)?;
        db.set_setting_json(keys::CUSTOMER_PATTERNS, &self.customer_patterns)?;
        db.set_setting_json(keys::FIELD_PATTERNS, &self.field_patterns)?;
        db.set_setting_json(keys::READING, &self.read)?;
        db.set_aliases(keys::MACHINE_ALIASES, &self.machine_aliases)?;
        db.set_aliases(keys::CUSTOMER_ALIASES, &self.customer_aliases)?;
        db.set_setting(keys::OPEN_WITH, self.open_with.as_setting())?;
        db.set_setting_bool(
            keys::SOLIDCAM_ENABLED,
            self.open_with == OpenWith::CamSystem,
        )?;
        db.set_setting_bool(keys::SOLIDCAM_USE_API_FOR_OPEN, true)?;
        for (id, to) in &self.connections {
            db.set_setting(&keys::connection(id), to.trim())?;
        }
        db.set_setting(keys::OPEN_PROGRAM, self.open_program.trim())?;
        db.set_setting(keys::OPEN_ARGUMENTS, self.open_arguments.trim())?;
        db.set_setting_json(keys::TOOL_SHEET, &self.tool_sheet)?;
        db.set_setting_json(keys::PLAN, &self.plan)?;
        db.set_setting_bool(keys::SHOW_OPEN_PROJECT, self.show_open_project)?;
        Ok(())
    }
}

/// The command that opens `path` with `program`: `{path}` in the arguments
/// is replaced by the path (added at the end when absent); double quotes
/// group words.
pub fn program_command(program: &str, arguments: &str, path: &str) -> (String, Vec<String>) {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut started = false;
    for c in arguments.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            c if c.is_whitespace() && !quoted => {
                if started {
                    args.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            c => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        args.push(current);
    }
    let mut used = false;
    for arg in &mut args {
        if arg.contains("{path}") {
            *arg = arg.replace("{path}", path);
            used = true;
        }
    }
    if !used {
        args.push(path.to_string());
    }
    (program.trim().trim_matches('"').to_string(), args)
}

#[cfg(test)]
mod tests {
    use cam_db::Database;

    use super::{AppSettings, DateFormat, Effect, OpenWith, Page, ThemeChoice, program_command};

    #[test]
    fn settings_round_trip_through_the_database() {
        let db = Database::open_in_memory().unwrap();
        let defaults = AppSettings::load(&db);
        assert_eq!(defaults.theme, ThemeChoice::System);
        assert_eq!(defaults.open_with, OpenWith::System);
        for (adapter, live) in super::live::adapters() {
            assert_eq!(
                defaults.connections[adapter.id()],
                live.default_connection()
            );
        }
        assert_eq!(defaults.open_arguments, "\"{path}\"");

        let mut changed = defaults.clone();
        changed.theme = ThemeChoice::Dark;
        changed.date_format = DateFormat::Dmy;
        changed.hidden_columns = vec!["post".into()];
        changed.root_folders = vec![r"D:\jobs".into()];
        changed.scan.discover.exclude = vec!["*backup*".into()];
        changed.scan.discover.files = vec!["nc".into(), "pdf".into()];
        changed.scan.threads = 3;
        changed.customer_patterns = vec!["seg:-2".into()];
        changed
            .field_patterns
            .insert("material".into(), vec!["after:MATERIAL:".into()]);
        changed.machine_aliases = vec![("HAAS 5X".into(), "Haas UMC".into())];
        changed.read.programs.push("mpf".into());
        changed.read.code_page = Some(1251);
        changed.open_with = OpenWith::Program;
        for to in changed.connections.values_mut() {
            *to = "Another.Server".into();
        }
        changed.open_program = r"C:\SolidCAM\SolidCAM.exe".into();
        changed.store(&db).unwrap();
        assert_eq!(AppSettings::load(&db), changed);

        // The scanner reads the same keys.
        let (options, errors) = db.extract_options().unwrap();
        assert_eq!(errors, []);
        assert_eq!(options.fields.material.len(), 1);
        assert_eq!(options.read, changed.read);
        assert_eq!(options.machine_aliases.apply("haas 5x"), "Haas UMC");
        assert_eq!(
            options
                .customer
                .customer_name(r"D:\jobs\acme\x.prz")
                .as_deref(),
            Some("Acme")
        );
    }

    #[test]
    fn python_solidcam_settings_still_open_with_solidcam() {
        let db = Database::open_in_memory().unwrap();
        db.set_setting_bool(cam_db::settings::keys::SOLIDCAM_ENABLED, true)
            .unwrap();
        assert_eq!(AppSettings::load(&db).open_with, OpenWith::CamSystem);
    }

    #[test]
    fn what_saving_does() {
        let db = Database::open_in_memory().unwrap();
        let mut before = AppSettings::load(&db);
        before.root_folders = vec![r"D:\Jobs".into()];
        before.machine_aliases = vec![("HAAS 5X".into(), "Mill 2".into())];
        let effect = |change: fn(&mut AppSettings)| {
            let mut new = before.clone();
            change(&mut new);
            let pages: Vec<Page> = Page::ALL
                .into_iter()
                .filter(|p| p.changed(&before, &new))
                .collect();
            (Effect::of(&before, &new), pages)
        };
        let none = Effect::default();
        assert_eq!(effect(|_| {}), (none, vec![]));
        assert_eq!(
            effect(|s| s.theme = ThemeChoice::Dark),
            (none, vec![Page::Appearance])
        );
        assert_eq!(
            effect(|s| s.customer_patterns = vec!["seg:-2".into()]),
            (
                Effect {
                    customers: true,
                    ..none
                },
                vec![Page::Details]
            )
        );
        assert!(effect(|s| s.read.code_page = Some(1251)).0.reread);
        // One more name is a rename; a name taken back needs the files.
        assert_eq!(
            effect(|s| s.machine_aliases.push(("DOOSAN".into(), "Mill 3".into()))).0,
            Effect {
                machines: true,
                ..none
            }
        );
        assert_eq!(
            effect(|s| s.machine_aliases.clear()).0,
            Effect {
                machines: true,
                reread: true,
                ..none
            }
        );
        assert_eq!(
            effect(|s| s.scan.discover.exclude = vec!["old".into()]),
            (Effect { scan: true, ..none }, vec![Page::Folders])
        );
        assert_eq!(
            effect(|s| s.scan.discover.files = vec!["nc".into()]),
            (Effect { scan: true, ..none }, vec![Page::Folders])
        );
        // Without folders there is nothing to read.
        assert_eq!(effect(|s| s.root_folders.clear()).0, none);
        // The order in which columns were hidden is no change.
        before.hidden_columns = vec!["post".into(), "folder".into()];
        let mut new = before.clone();
        new.hidden_columns.reverse();
        assert!(!Page::Appearance.changed(&before, &new));
    }

    #[test]
    fn program_commands() {
        let path = r"D:\Jobs\part 1.prz";
        assert_eq!(
            program_command(r#""C:\SC\SolidCAM.exe""#, "\"{path}\"", path),
            (r"C:\SC\SolidCAM.exe".to_string(), vec![path.to_string()])
        );
        assert_eq!(
            program_command("viewer.exe", "/open \"{path}\" /readonly", path).1,
            ["/open", path, "/readonly"]
        );
        assert_eq!(
            program_command("viewer.exe", "", path).1,
            [path],
            "the path is added when {{path}} is absent"
        );
    }

    #[test]
    fn date_formats() {
        let stored = "2024-05-31T14:30:12.123456";
        assert_eq!(DateFormat::Iso.format(stored), "2024-05-31 14:30");
        assert_eq!(DateFormat::Dmy.format(stored), "31.05.2024 14:30");
        assert_eq!(DateFormat::Mdy.format(stored), "05/31/2024 14:30");
        assert_eq!(DateFormat::Dmy.format("2024-05-31"), "31.05.2024");
        assert_eq!(DateFormat::Dmy.format("bad"), "bad");
    }
}
