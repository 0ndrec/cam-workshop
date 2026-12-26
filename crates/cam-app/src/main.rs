//! CAM-workshop desktop application.
//!
//! `cam-workshop [--db <file>]` — uses the application's index database
//! unless `--db` is given. A log is written next to the database
//! (`cam-workshop.log`); `RUST_LOG` sets its level (default `info`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets;
mod compare;
mod details;
mod live;
mod machines;
mod preview;
mod results;
mod scan;
mod settings;
mod ui;
mod watch;
mod workspace;

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use gpui_kit::component::{GlobalState, TitleBar};
use gpui_kit::{
    Anchor, App, AppContext, Bounds, KeyBinding, Menu, MenuItem, OwnedMenu, WindowBounds,
    WindowOptions, actions, px, size,
};
use mimalloc::MiMalloc;

/// Made for many small allocations on several threads, as when projects are
/// read.
#[global_allocator]
static GLOBAL: MiMalloc = MiMalloc;

actions!(
    cam_workshop,
    [
        /// Put the cursor into the search.
        FocusSearch,
        /// Clear the search and the filters.
        ClearSearch,
        /// Look for new and changed projects.
        Refresh,
        /// Choose a folder to search.
        AddFolder,
        /// Stop the running scan.
        CancelScan,
        /// Switch between light and dark.
        ToggleTheme,
        /// End the application.
        Quit,
        /// Open the selected project.
        OpenProject,
        /// Show the selected project in Explorer.
        RevealProject,
        /// Copy the path of the selected project.
        CopyPath,
        /// Add the selected project to the comparison.
        AddToCompare,
        /// Show the comparison of tools.
        ShowCompare,
        /// Save the listed projects as CSV.
        ExportCsv,
        /// Show the settings.
        OpenSettings,
        /// Remove every project from the index.
        ClearIndex,
        /// Show the folder of the index in Explorer.
        OpenDataFolder,
        /// Show what this is, and its version.
        About,
        /// Show whether the CAM systems run.
        CamStatus,
        /// Show the projects.
        ShowProjects,
        /// Show the machines.
        ShowMachines,
        /// Show or hide the folders.
        ToggleSidebar,
        /// Show or hide the 3D view.
        TogglePreview,
        /// Put the columns back in their order.
        ResetColumnOrder,
        /// Make a tool sheet of the selected project.
        ToolSheet,
        /// Make a tool sheet that leaves the operations out.
        ToolSheetWithoutOperations
    ]
);

fn db_path_from_args() -> Option<PathBuf> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--db" {
            return args.next().map(PathBuf::from);
        }
    }
    None
}

/// Log to `cam-workshop.log` next to the database (the release build has no
/// console) and record panics there before the process aborts.
fn init_logging(data_dir: &Path) {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "info,gpui=warn,gpui_component=warn,gpui_base=warn".into());
    let file = std::fs::create_dir_all(data_dir)
        .and_then(|()| std::fs::File::create(data_dir.join("cam-workshop.log")));
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    match file {
        Ok(file) => builder
            .with_ansi(false)
            .with_writer(Mutex::new(file))
            .init(),
        Err(_) => builder.init(),
    }
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!(name: "app.panicked", { panic = %info }, "the application stops");
        default_hook(info);
    }));
}

fn menus() -> Vec<OwnedMenu> {
    let menu = |name: &str, items: Vec<MenuItem>| {
        Menu {
            name: name.to_string().into(),
            items,
            disabled: false,
        }
        .owned()
    };
    vec![
        menu(
            "File",
            vec![
                MenuItem::action("Add folder…", AddFolder),
                MenuItem::action("Refresh", Refresh),
                MenuItem::separator(),
                MenuItem::action("Export results to CSV…", ExportCsv),
                MenuItem::separator(),
                MenuItem::action("Exit", Quit),
            ],
        ),
        menu(
            "View",
            vec![
                MenuItem::action("Projects", ShowProjects),
                MenuItem::action("Machines", ShowMachines),
                MenuItem::separator(),
                MenuItem::action("Search", FocusSearch),
                MenuItem::action("Show all projects", ClearSearch),
                MenuItem::separator(),
                MenuItem::action("Folders panel", ToggleSidebar),
                MenuItem::action("3D view", TogglePreview),
                MenuItem::action("Reset column order", ResetColumnOrder),
                MenuItem::action("Light / dark theme", ToggleTheme),
            ],
        ),
        menu(
            "Project",
            vec![
                MenuItem::action("Open", OpenProject),
                MenuItem::action("Show in Explorer", RevealProject),
                MenuItem::action("Copy path", CopyPath),
                MenuItem::separator(),
                MenuItem::action("Add to tool comparison", AddToCompare),
                MenuItem::action("Tool sheet (PDF)", ToolSheet),
                MenuItem::action("Tool sheet without operations", ToolSheetWithoutOperations),
            ],
        ),
        menu(
            "Tools",
            vec![
                MenuItem::action("Compare tools", ShowCompare),
                MenuItem::action("CAM system status", CamStatus),
                MenuItem::separator(),
                MenuItem::action("Settings…", OpenSettings),
                MenuItem::action("Clear index…", ClearIndex),
            ],
        ),
        menu(
            "Help",
            vec![
                MenuItem::action("Open data folder", OpenDataFolder),
                MenuItem::action("About CAM-workshop", About),
            ],
        ),
    ]
}

fn main() {
    let db_path = db_path_from_args().unwrap_or_else(cam_db::Database::default_path);
    init_logging(db_path.parent().unwrap_or(Path::new(".")));
    tracing::info!(
        name: "app.started",
        { app.version = env!("CARGO_PKG_VERSION"), db.path = %db_path.display() },
        "CAM-workshop starts"
    );

    gpui_kit::application()
        .with_assets(assets::AppAssets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            cx.bind_keys([
                KeyBinding::new("ctrl-f", FocusSearch, None),
                KeyBinding::new("escape", ClearSearch, Some("Workspace")),
                KeyBinding::new("f5", Refresh, None),
                KeyBinding::new("ctrl-r", Refresh, None),
                KeyBinding::new("ctrl-o", AddFolder, None),
                KeyBinding::new("ctrl-e", ExportCsv, None),
                KeyBinding::new("ctrl-,", OpenSettings, None),
                KeyBinding::new("ctrl-q", Quit, None),
                KeyBinding::new("enter", OpenProject, Some("DataTable")),
                KeyBinding::new("ctrl-shift-c", CopyPath, Some("Workspace")),
                KeyBinding::new("ctrl-1", ShowProjects, None),
                KeyBinding::new("ctrl-2", ShowMachines, None),
                KeyBinding::new("ctrl-b", ToggleSidebar, None),
                KeyBinding::new("ctrl-p", ToolSheet, None),
                KeyBinding::new("ctrl-shift-p", ToolSheetWithoutOperations, None),
            ]);
            // Notifications rise from the bottom right, above the status bar,
            // instead of covering the toolbar buttons.
            {
                let theme = gpui_kit::component::theme::Theme::global_mut(cx);
                theme.notification.placement = Anchor::BottomRight;
                theme.notification.margins.bottom = px(40.);
            };
            cx.on_action(|_: &Quit, cx: &mut App| cx.quit());
            GlobalState::global_mut(cx).set_app_menus(menus());

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1440.), px(900.)),
                    cx,
                ))),
                window_min_size: Some(size(px(960.), px(600.))),
                ..TitleBar::window_options()
            };
            let db_path = db_path.clone();
            let opening = gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| workspace::Workspace::new(db_path, window, cx))
            });
            cx.spawn(async move |cx| {
                let opened = opening.await;
                cx.update(|cx| match opened {
                    Ok((main, _)) => {
                        // Closing the main window ends the application, also
                        // when the comparison window is still open.
                        let main = main.window_id();
                        cx.on_window_closed(move |cx, closed| {
                            if closed == main || cx.windows().is_empty() {
                                cx.quit();
                            }
                        })
                        .detach();
                        cx.activate(true);
                    }
                    Err(e) => {
                        tracing::error!(name: "app.window_failed", { error = %e }, "the main window did not open");
                        cx.quit();
                    }
                });
            })
            .detach();
        });
}
