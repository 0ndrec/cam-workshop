//! The main window: toolbar, search and filters, folders and scan history,
//! results, project details with the 3D preview, and the status bar.

#[cfg(debug_assertions)]
mod smoke;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use cam_adapters::ADAPTERS;
use cam_core::adapter::{CamAdapter, SeenOpen};
use cam_core::extract::{Aliases, extract_as};
use cam_core::fmt::{fmt_box, human_size};
use cam_core::model::ScanProgress;
use cam_core::patterns::PatternSet;
use cam_db::index::IndexEvent;
use cam_db::search::{Filters, SearchQuery};
use cam_db::settings::{ScanRecord, keys};
use cam_db::{Database, Detail, FilterOptions, ProjectDetails, ProjectRow, Statistics};
use futures::StreamExt;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariant, ButtonVariants};
use gpui_kit::component::description_list::{DescriptionList, DescriptionText};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::AppMenuBar;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::popover::Popover;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::table::{DataTable, TableEvent, TableState};
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, IndexPath, Selectable, Sizable, TitleBar, WindowExt, h_flex,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    Anchor, AnyElement, AnyWindowHandle, App, AppContext, Bounds, ClipboardItem, Context, Div,
    Entity, FocusHandle, FontWeight, InteractiveElement, IntoElement, ParentElement,
    PathPromptOptions, Render, SharedString, Stateful, StatefulInteractiveElement, Styled,
    Subscription, Task, WeakEntity, Window, WindowBounds, WindowOptions, div, img, px, size,
};

use crate::compare::{CompareProject, CompareSource, CompareView};
use crate::details::{Cycle, OperationsTable, ToolsTable};
use crate::live::{self, Connection, OpenInCam, Seen};
use crate::machines::{MachinesEvent, MachinesView};
use crate::preview::{HidePreview, Preview};
use crate::results::{NoRows, ResultsTable, RowAction};
use crate::scan::{self, RunningScan, ScanMessage};
use crate::settings::{
    AppSettings, Effect, MakeToolSheet, OpenWith, Page, SettingsSaved, SettingsView, ThemeChoice,
    program_command,
};
use crate::ui::{Segment, chip, percent};
use crate::watch::{self, RootWatcher};
use crate::{
    About, AddFolder, AddToCompare, CamStatus, CancelScan, ClearIndex, ClearSearch, CopyPath,
    ExportCsv, FocusSearch, OpenDataFolder, OpenProject, OpenSettings, Refresh, ResetColumnOrder,
    RevealProject, ShowCompare, ShowMachines, ShowProjects, TogglePreview, ToggleSidebar,
    ToggleTheme, ToolSheet, ToolSheetWithoutOperations,
};

/// Interface settings kept in the index database.
const SHOW_SIDEBAR: &str = "ui_show_folders_panel";
const SHOW_PREVIEW: &str = "ui_show_3d_preview";
const SHOW_MACHINES: &str = "ui_show_machines";

/// Delay between the last keystroke and the search.
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(200);
/// How often the running CAM systems are asked what they have open.
const OPEN_PROJECT_POLL: Duration = Duration::from_secs(3);

type FilterSelect = Entity<SelectState<SearchableVec<String>>>;

/// What the list of projects can be filtered by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterKind {
    Machine,
    Version,
    Material,
    Customer,
}

impl FilterKind {
    const ALL: [FilterKind; 4] = [
        FilterKind::Machine,
        FilterKind::Material,
        FilterKind::Customer,
        FilterKind::Version,
    ];

    fn label(self) -> &'static str {
        match self {
            FilterKind::Machine => "Machine",
            FilterKind::Version => "CAM version",
            FilterKind::Material => "Material",
            FilterKind::Customer => "Customer",
        }
    }

    fn value(self, filters: &Filters) -> Option<&String> {
        match self {
            FilterKind::Machine => filters.machine.as_ref(),
            FilterKind::Version => filters.version.as_ref(),
            FilterKind::Material => filters.material.as_ref(),
            FilterKind::Customer => filters.customer.as_ref(),
        }
    }

    fn options(self, options: &FilterOptions) -> &[String] {
        match self {
            FilterKind::Machine => &options.machines,
            FilterKind::Version => &options.versions,
            FilterKind::Material => &options.materials,
            FilterKind::Customer => &options.customers,
        }
    }

    fn slot(self, filters: &mut Filters) -> &mut Option<String> {
        match self {
            FilterKind::Machine => &mut filters.machine,
            FilterKind::Version => &mut filters.version,
            FilterKind::Material => &mut filters.material,
            FilterKind::Customer => &mut filters.customer,
        }
    }
}

/// Tabs of the details panel.
const OVERVIEW: usize = 0;
const TOOLS: usize = 1;
const OPERATIONS: usize = 2;

#[expect(
    clippy::struct_excessive_bools,
    reason = "each screen and panel is shown or hidden on its own"
)]
pub struct Workspace {
    db: Database,
    db_path: PathBuf,
    focus: FocusHandle,
    search: Entity<InputState>,
    selects: Vec<(FilterKind, FilterSelect)>,
    filter_options: FilterOptions,
    results: Entity<TableState<ResultsTable>>,
    tools: Entity<TableState<ToolsTable>>,
    operations: Entity<TableState<OperationsTable>>,
    preview: Entity<Preview>,
    machines: Entity<MachinesView>,
    /// The machines are shown instead of the projects.
    on_machines: bool,
    details_tab: usize,
    filters: Filters,
    /// The filters are unfolded.
    filters_open: bool,
    selected: Option<ProjectDetails>,
    stats: Statistics,
    root_folders: Vec<String>,
    scans: Vec<ScanRecord>,
    scan: Option<RunningScan>,
    settings: AppSettings,
    status: SharedString,
    search_task: Option<Task<()>>,
    compare: Option<(AnyWindowHandle, WeakEntity<CompareView>)>,
    /// The comparison window while it opens, and the projects to add to it.
    compare_opening: Option<(Task<()>, Vec<CompareProject>)>,
    main_window: AnyWindowHandle,
    show_sidebar: bool,
    show_preview: bool,
    menu_bar: Entity<AppMenuBar>,
    /// Events of the open settings dialog.
    settings_subscriptions: Vec<Subscription>,
    compare_observer: Option<Subscription>,
    /// The open settings dialog, for the smoke script.
    #[cfg(debug_assertions)]
    settings_view: Option<WeakEntity<SettingsView>>,
    /// The last tool sheet made: where it went, or why it failed.
    last_sheet: Option<Result<PathBuf, String>>,
    /// What the last "Read the project again" found.
    last_reread: Option<String>,
    /// Watches the root folders while "Refresh when files change" is on.
    watcher: Option<RootWatcher>,
    watch_task: Option<Task<()>>,
    /// Root folders that changed while a scan ran.
    pending_refresh: Vec<PathBuf>,
    /// The documents SolidWorks has open, and the indexed project among them.
    open_seen: Vec<Seen>,
    open_project: Option<OpenInCam>,
    open_project_task: Option<Task<()>>,
    subscriptions: Vec<Subscription>,
}

/// A filter that is set, and the button that takes it away.
fn filter_chip(kind: FilterKind, value: String, cx: &mut Context<Workspace>) -> Div {
    let remove = Button::new(kind.label())
        .icon(Icon::new(IconName::X))
        .ghost()
        .xsmall()
        .tooltip(format!("{}: {value}. Show all again", kind.label()))
        .on_click(cx.listener(move |this, _, window, cx| this.set_filter(kind, None, window, cx)));
    chip(value, remove, cx).min_w(px(56.)).max_w(px(200.))
}

/// A line of text that is cut in the middle, and whole in its tooltip.
fn long_text(id: &'static str, text: &str) -> Stateful<Div> {
    let text: SharedString = text.to_string().into();
    div()
        .id(id)
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis_middle()
        .child(text.clone())
        .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
}

/// Whether there may be a model to draw: of a file there may be none.
fn has_view(p: &ProjectDetails) -> bool {
    !p.row.is_plain_file() || !p.row.target_stl.is_empty()
}

/// `text`, or a dash when there is none.
fn or_dash(text: &str) -> String {
    if text.is_empty() { "—" } else { text }.to_string()
}

/// The time of the operations, and how many of them it covers.
fn cycle_text(cycle: Option<Cycle>) -> String {
    match cycle {
        Some(c) if c.partial() => {
            format!("≥ {} ({} of {} operations timed)", c.time, c.timed, c.total)
        }
        Some(c) => c.time,
        None => or_dash(""),
    }
}

/// The index at `path`, or an empty one when it cannot be opened, and what to
/// say of it.
fn open_index(path: &Path) -> (Database, SharedString) {
    match Database::open(path) {
        Ok(db) => (db, format!("Index: {}", path.display()).into()),
        Err(e) => {
            tracing::error!(name: "index.open_failed", { db.path = %path.display(), error = %e }, "the index was not opened");
            (
                Database::open_in_memory().expect("a database in memory needs no file"),
                format!("Cannot open {}: {e}", path.display()).into(),
            )
        }
    }
}

/// The order the user dragged the columns of a table to.
fn saved_order(db: &Database, key: &str) -> Vec<String> {
    db.setting_json(key).ok().flatten().unwrap_or_default()
}

/// The table of projects.
fn results_table(
    db: &Database,
    settings: &AppSettings,
    machines: Entity<MachinesView>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> Entity<TableState<ResultsTable>> {
    let mut table = ResultsTable::default();
    table.set_column_order(&saved_order(db, keys::RESULT_COLUMN_ORDER));
    table.row_actions = Some({
        let this = cx.weak_entity();
        Rc::new(
            move |action: RowAction, window: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |ws, cx| ws.row_action(action, window, cx));
            },
        )
    });
    table.set_display(&settings.hidden_columns, settings.date_format);
    table.machines = Some(machines);
    cx.new(|cx| TableState::new(table, window, cx))
}

/// The tables of tools and of operations.
fn detail_tables(
    db: &Database,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> (
    Entity<TableState<ToolsTable>>,
    Entity<TableState<OperationsTable>>,
) {
    // Each table of the details panel can show a tool in the other one.
    let jump = |go: fn(&mut Workspace, i64, &mut Window, &mut Context<Workspace>)| {
        let this = cx.weak_entity();
        Rc::new(move |number: i64, window: &mut Window, cx: &mut App| {
            let _ = this.update(cx, |ws, cx| go(ws, number, window, cx));
        }) as crate::details::Jump
    };
    let mut tools_table = ToolsTable::new(jump(Workspace::show_operations_of));
    tools_table.set_column_order(&saved_order(db, keys::TOOL_COLUMN_ORDER));
    let mut operations_table = OperationsTable::new(jump(Workspace::show_tool));
    operations_table.set_column_order(&saved_order(db, keys::OPERATION_COLUMN_ORDER));
    let tools = cx.new(|cx| TableState::new(tools_table, window, cx));
    let operations = cx.new(|cx| TableState::new(operations_table, window, cx));
    (tools, operations)
}

/// A value the extraction did not find: say so, and open the settings
/// where a rule can find it.
fn found_or_rule(
    value: &str,
    id: &'static str,
    detail: Detail,
    cx: &Context<Workspace>,
) -> DescriptionText {
    if !value.trim().is_empty() {
        return DescriptionText::from(value.to_string());
    }
    DescriptionText::AnyElement(
        h_flex()
            .gap_2()
            .child(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child("not found"),
            )
            .child(
                Button::new(id)
                    .label("Set up a rule…")
                    .link()
                    .xsmall()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_settings_at(Page::Details, Some(detail), window, cx);
                    })),
            )
            .into_any_element(),
    )
}

fn add_folder(window: &mut Window, cx: &mut Context<Workspace>) {
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: true,
        prompt: Some("Add".into()),
    });
    cx.spawn_in(window, async move |this, cx| {
        let Ok(Ok(Some(paths))) = picked.await else {
            return;
        };
        let _ = this.update_in(cx, |this, window, cx| {
            this.add_root_folders(&paths);
            this.start_scan(paths, false, window, cx);
        });
    })
    .detach();
}

/// The comparison window's view of the index, through this workspace.
fn compare_source(cx: &mut Context<Workspace>) -> CompareSource {
    let workspace = cx.entity().downgrade();
    let (list, load, open, show) = (
        workspace.clone(),
        workspace.clone(),
        workspace.clone(),
        workspace,
    );
    CompareSource {
        list: Rc::new(move |cx: &App| {
            list.upgrade()
                .map_or_default(|w| w.read(cx).project_choices())
        }),
        load: Rc::new(move |id, cx: &App| {
            load.upgrade()
                .and_then(|w| w.read(cx).compare_project_by_id(id))
        }),
        open: Rc::new(move |id, window: &mut Window, cx: &mut App| {
            if let Some(w) = open.upgrade() {
                w.update(cx, |w, cx| w.open_by_id(id, window, cx));
            }
        }),
        show: Rc::new(move |id, _: &mut Window, cx: &mut App| {
            if let Some(w) = show.upgrade() {
                w.update(cx, |w, cx| w.show_in_main(id, cx));
            }
        }),
    }
}

/// Opens the settings that belong to the screen shown.
fn settings_button(cx: &mut Context<Workspace>) -> Button {
    Button::new("settings")
        .icon(Icon::new(IconName::Settings))
        .ghost()
        .small()
        .tooltip("Settings (Ctrl+,)")
        .on_click(cx.listener(|this, _, window, cx| {
            let page = if this.on_machines {
                Page::Machines
            } else {
                Page::Folders
            };
            this.open_settings_at(page, None, window, cx);
        }))
}

impl Workspace {
    pub fn new(db_path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        window.set_window_title("CAM-workshop");
        let (db, status) = open_index(&db_path);
        let settings = AppSettings::load(&db);
        apply_theme(settings.theme, window, cx);
        let shown = |key| db.setting_bool(key).ok().flatten().unwrap_or(true);
        let (show_sidebar, show_preview) = (shown(SHOW_SIDEBAR), shown(SHOW_PREVIEW));
        let on_machines = db.setting_bool(SHOW_MACHINES).ok().flatten() == Some(true);

        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search projects, customers, machines…   Ctrl+F")
        });
        let plan = Database::open(&db_path).map_err(|e| e.to_string());
        let machines = cx.new(|cx| MachinesView::new(plan, &settings, cx));
        let results = results_table(&db, &settings, machines.clone(), window, cx);
        let (tools, operations) = detail_tables(&db, window, cx);
        let preview = cx.new(|_| Preview::new());
        let filter_options = db.filter_options().unwrap_or_default();
        let selects = FilterKind::ALL
            .into_iter()
            .map(|kind| {
                let items = kind.options(&filter_options).to_vec();
                let select = cx.new(|cx| {
                    SelectState::new(SearchableVec::new(items), None, window, cx).searchable(true)
                });
                (kind, select)
            })
            .collect();

        let mut this = Workspace {
            db,
            db_path,
            focus: cx.focus_handle(),
            search,
            selects,
            filter_options,
            results,
            tools,
            operations,
            preview,
            machines,
            on_machines,
            details_tab: OVERVIEW,
            filters: Filters::default(),
            filters_open: false,
            selected: None,
            stats: Statistics::default(),
            root_folders: Vec::new(),
            scans: Vec::new(),
            scan: None,
            settings,
            status,
            search_task: None,
            compare: None,
            compare_opening: None,
            main_window: window.window_handle(),
            show_sidebar,
            show_preview,
            menu_bar: AppMenuBar::new(cx),
            settings_subscriptions: Vec::new(),
            compare_observer: None,
            #[cfg(debug_assertions)]
            settings_view: None,
            last_sheet: None,
            last_reread: None,
            watcher: None,
            watch_task: None,
            pending_refresh: Vec::new(),
            open_seen: Vec::new(),
            open_project: None,
            open_project_task: None,
            subscriptions: Vec::new(),
        };
        this.listen(window, cx);
        this.listen_to_tables(window, cx);
        this.reload(window, cx);
        if this.results.read(cx).delegate().len() > 0 {
            this.results.update(cx, |t, cx| t.set_selected_row(0, cx));
            this.select_row(0, cx);
        }
        if this.settings.scan.on_startup && !this.root_folders.is_empty() {
            let roots = this.root_folders.iter().map(PathBuf::from).collect();
            this.start_scan(roots, false, window, cx);
        }
        #[cfg(debug_assertions)]
        if std::env::var_os("CAM_WORKSHOP_SMOKE").is_some() {
            smoke::run(window, cx);
        }
        this
    }

    /// Follow the search, the filters and the other views.
    fn listen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let views = [
            // The 3D view's own hide button.
            cx.subscribe(&self.preview, |this, _, _: &HidePreview, cx| {
                if this.show_preview {
                    this.toggle_preview(cx);
                }
            }),
            cx.subscribe_in(
                &self.machines,
                window,
                |this, _, event: &MachinesEvent, window, cx| match event {
                    MachinesEvent::OpenProject(path) => this.open_path(path.clone(), window, cx),
                    MachinesEvent::ShowProject(id) => this.show_in_results(*id, window, cx),
                },
            ),
            cx.subscribe_in(
                &self.search,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.schedule_reload(window, cx);
                    }
                },
            ),
        ];
        self.subscriptions.extend(views);
        for (kind, select) in &self.selects {
            let kind = *kind;
            self.subscriptions.push(cx.subscribe_in(
                select,
                window,
                move |this, _, event: &SelectEvent<SearchableVec<String>>, window, cx| {
                    let SelectEvent::Confirm(value) = event;
                    this.set_filter(kind, value.clone(), window, cx);
                },
            ));
        }
    }

    /// Follow what is done in the tables.
    fn listen_to_tables(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let tables = [
            cx.subscribe_in(
                &self.results,
                window,
                |this, table, event: &TableEvent, window, cx| {
                    match event {
                        TableEvent::SelectRow(ix) => this.select_row(*ix, cx),
                        TableEvent::DoubleClickedRow(ix) => {
                            this.select_row(*ix, cx);
                            this.open_project(&OpenProject, window, cx);
                        }
                        // Context-menu actions apply to the selected project.
                        TableEvent::RightClickedRow(Some(ix)) => {
                            let ix = *ix;
                            table.update(cx, |t, cx| {
                                t.set_selected_row(ix, cx);
                                // Selecting forgets the right-clicked row, which
                                // the menu (built a frame later) is made for:
                                // without it no menu opens.
                                t.set_right_clicked_row(Some(ix), cx);
                            });
                            this.select_row(ix, cx);
                        }
                        // Dragged widths stay over the ones fitted to the rows.
                        TableEvent::ColumnWidthsChanged(widths) => {
                            table.update(cx, |t, _| t.delegate_mut().remember_widths(widths));
                        }
                        TableEvent::MoveColumn(..) => {
                            let order = table.read(cx).delegate().column_order();
                            this.save_column_order(keys::RESULT_COLUMN_ORDER, &order);
                        }
                        _ => {}
                    }
                },
            ),
            cx.subscribe(&self.tools, |this, table, event: &TableEvent, cx| {
                if let TableEvent::MoveColumn(..) = event {
                    let order = table.read(cx).delegate().column_order();
                    this.save_column_order(keys::TOOL_COLUMN_ORDER, &order);
                }
            }),
            cx.subscribe(&self.operations, |this, table, event: &TableEvent, cx| {
                if let TableEvent::MoveColumn(..) = event {
                    let order = table.read(cx).delegate().column_order();
                    this.save_column_order(keys::OPERATION_COLUMN_ORDER, &order);
                }
            }),
        ];
        self.subscriptions.extend(tables);
    }

    /// Re-run the query and refresh every panel from the database.
    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (sort, descending) = self.results.read(cx).delegate().sort();
        let query = SearchQuery {
            text: self.search.read(cx).value().to_string(),
            filters: self.filters.clone(),
            sort,
            descending,
            limit: None,
        };
        match self.db.search(&query) {
            Ok(rows) => {
                let selected = self.selected.as_ref().map(|d| d.row.id);
                self.results.update(cx, |table, cx| {
                    table.delegate_mut().set_rows(rows);
                    table.refresh(cx);
                    match selected.and_then(|id| table.delegate().position(id)) {
                        Some(ix) => table.set_selected_row(ix, cx),
                        None => table.clear_selection(cx),
                    }
                });
                let still_listed = selected
                    .is_some_and(|id| self.results.read(cx).delegate().position(id).is_some());
                if still_listed {
                    // Re-read: a scan may have changed the project.
                    self.show_project(selected, false, cx);
                } else if self.results.read(cx).delegate().len() > 0 {
                    // The selection left the results: show the first one instead.
                    self.results.update(cx, |t, cx| t.set_selected_row(0, cx));
                    self.select_row(0, cx);
                } else if selected.is_some() {
                    self.show_project(None, true, cx);
                }
            }
            Err(e) => self.status = format!("Search failed: {e}").into(),
        }
        self.stats = self.db.statistics().unwrap_or_default();
        self.root_folders = self.db.root_folders().unwrap_or_default();
        self.explain_no_rows(cx);
        self.scans = self.db.recent_scans(8).unwrap_or_default();
        self.refresh_filter_options(window, cx);
        self.update_watcher(window, cx);
        self.update_open_project_watch(window, cx);
        self.match_open_project(cx);
        if self.on_machines {
            // Projects of the plan may have changed too.
            self.machines.update(cx, MachinesView::reload);
        }
        cx.notify();
    }

    /// Tell the table what to say when it has no rows.
    fn explain_no_rows(&self, cx: &mut Context<Self>) {
        let why = if self.stats.total_projects > 0 {
            NoRows::NoMatch
        } else if self.scan.is_some() {
            NoRows::Scanning
        } else if self.root_folders.is_empty() {
            NoRows::NoFolders
        } else {
            NoRows::NoProjects
        };
        self.results.update(cx, |table, cx| {
            if table.delegate().no_rows != why {
                table.delegate_mut().no_rows = why;
                cx.notify();
            }
        });
    }

    // ── Watching the root folders ──────────────────────────────────────────

    /// Watch the root folders while "Refresh when files change" is on; a
    /// folder that changed is scanned again once it has been quiet.
    fn update_watcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let roots: Vec<PathBuf> = if self.settings.scan.watch {
            self.root_folders.iter().map(PathBuf::from).collect()
        } else {
            Vec::new()
        };
        if self.watcher.as_ref().map(|w| &w.roots) == Some(&roots) {
            return;
        }
        self.watcher = None;
        self.watch_task = None;
        if roots.is_empty() {
            return;
        }
        match watch::watch(&roots, vec![self.db_path.clone()]) {
            Ok((watcher, mut changes, failed)) => {
                if !failed.is_empty() {
                    self.status = format!("Cannot watch {}", failed.join("; ")).into();
                }
                self.watcher = Some(watcher);
                self.watch_task = Some(cx.spawn_in(window, async move |this, cx| {
                    while let Some(root) = changes.next().await {
                        let mut roots = vec![root];
                        // Wait for the folders to be quiet.
                        loop {
                            cx.background_executor().timer(watch::QUIET).await;
                            let mut more = false;
                            while let Ok(root) = changes.try_recv() {
                                more = true;
                                if !roots.contains(&root) {
                                    roots.push(root);
                                }
                            }
                            if !more {
                                break;
                            }
                        }
                        if this
                            .update_in(cx, |ws, window, cx| ws.auto_refresh(roots, window, cx))
                            .is_err()
                        {
                            break;
                        }
                    }
                }));
            }
            Err(e) => self.status = format!("Cannot watch the root folders: {e}").into(),
        }
    }

    /// Scan the root folders whose files changed, after the running scan.
    fn auto_refresh(&mut self, roots: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let roots: Vec<PathBuf> = roots
            .into_iter()
            .filter(|r| self.root_folders.iter().any(|f| Path::new(f) == r))
            .collect();
        if roots.is_empty() {
            return;
        }
        if self.scan.is_some() {
            for root in roots {
                if !self.pending_refresh.contains(&root) {
                    self.pending_refresh.push(root);
                }
            }
            return;
        }
        let names = roots
            .iter()
            .map(|r| r.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        self.start_scan(roots, false, window, cx);
        self.status = format!("Files changed in {names}: scanning again…").into();
        cx.notify();
    }

    // ── The project open in a CAM system ───────────────────────────────────

    /// Every few seconds while "Show which project is open" is on, ask the
    /// running CAM systems what they have open.
    fn update_open_project_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let connections = if self.settings.show_open_project {
            live::connections(&self.settings)
        } else {
            Vec::new()
        };
        if connections.is_empty() {
            if self.open_project_task.take().is_some() {
                self.open_seen = Vec::new();
            }
            return;
        }
        if self.open_project_task.is_some() {
            return;
        }
        self.open_project_task = Some(cx.spawn_in(window, async move |this, cx| {
            let mut last = None;
            loop {
                let connections = connections.clone();
                let seen: Vec<Seen> = cx
                    .background_executor()
                    .spawn(async move {
                        connections
                            .iter()
                            .map(|Connection { adapter, live, to }| Seen {
                                system: adapter.id(),
                                open: live.seen_open(to),
                            })
                            .collect()
                    })
                    .await;
                if last.as_ref() != Some(&seen) {
                    let shown = seen.clone();
                    if this
                        .update(cx, |ws, cx| {
                            ws.open_seen = shown;
                            ws.match_open_project(cx);
                        })
                        .is_err()
                    {
                        break;
                    }
                    last = Some(seen);
                }
                cx.background_executor().timer(OPEN_PROJECT_POLL).await;
            }
        }));
    }

    /// The project a CAM system has open, found in the index; its row is
    /// marked in the results.
    fn match_open_project(&mut self, cx: &mut Context<Self>) {
        let found = live::open_project(&self.db, &self.open_seen);
        if found != self.open_project {
            let (system, ids) = found
                .as_ref()
                .map_or_else(Default::default, |f| (f.system, f.ids.clone()));
            self.open_project = found;
            self.results.update(cx, |table, cx| {
                table.delegate_mut().set_open_in_cam(system, ids);
                cx.notify();
            });
            cx.notify();
        }
    }

    /// Select the project open in a CAM system, clearing the search and filters
    /// when they hide it.
    fn show_open_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self
            .open_project
            .as_ref()
            .and_then(|o| o.ids.first().copied())
        else {
            return;
        };
        self.show_in_results(id, window, cx);
    }

    /// Select project `id` in the results, without the search and the filters
    /// when they hide it.
    fn show_in_results(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.show_machines(false, window, cx);
        if self.results.read(cx).delegate().position(id).is_none() {
            self.search.update(cx, |s, cx| s.set_value("", window, cx));
            self.reset_filters(window, cx);
            self.reload(window, cx);
        }
        if let Some(ix) = self.results.read(cx).delegate().position(id) {
            self.results.update(cx, |t, cx| {
                t.set_selected_row(ix, cx);
                t.scroll_to_row(ix, cx);
            });
            self.select_row(ix, cx);
        }
    }

    /// Update the drop-down lists after the index changed.
    fn refresh_filter_options(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = self.db.filter_options().unwrap_or_default();
        if options == self.filter_options {
            return;
        }
        for (kind, select) in &self.selects {
            let items = kind.options(&options).to_vec();
            if items == kind.options(&self.filter_options) {
                continue;
            }
            let current = kind.slot(&mut self.filters).clone();
            select.update(cx, |s, cx| {
                s.set_items(SearchableVec::new(items.clone()), window, cx);
                match current
                    .as_ref()
                    .and_then(|v| items.iter().position(|i| i == v))
                {
                    Some(row) => s.set_selected_index(Some(IndexPath::new(row)), window, cx),
                    None => s.set_selected_index(None, window, cx),
                }
            });
        }
        self.filter_options = options;
    }

    fn schedule_reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SEARCH_DEBOUNCE).await;
            let _ = this.update_in(cx, Workspace::reload);
        }));
    }

    pub fn set_filter(
        &mut self,
        kind: FilterKind,
        value: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Keep the drop-down in step when the filter is set from code.
        let row = value.as_ref().and_then(|v| {
            kind.options(&self.filter_options)
                .iter()
                .position(|i| i == v)
        });
        if let Some((_, select)) = self.selects.iter().find(|(k, _)| *k == kind) {
            select.update(cx, |s, cx| {
                if s.selected_value() != value.as_ref() {
                    s.set_selected_index(row.map(IndexPath::new), window, cx);
                }
            });
        }
        *kind.slot(&mut self.filters) = value;
        self.reload(window, cx);
    }

    fn reset_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filters = Filters::default();
        for (_, select) in &self.selects {
            select.update(cx, |s, cx| s.set_selected_index(None, window, cx));
        }
        self.reload(window, cx);
    }

    fn select_row(&mut self, ix: usize, cx: &mut Context<Self>) {
        let id = self.results.read(cx).delegate().row(ix).map(|r| r.id);
        if id != self.selected.as_ref().map(|p| p.row.id) {
            self.show_project(id, true, cx);
        }
    }

    /// The Tools tab, with tool `number` selected.
    fn show_tool(&mut self, number: i64, _: &mut Window, cx: &mut Context<Self>) {
        let line = self
            .tools
            .read(cx)
            .delegate()
            .rows
            .iter()
            .position(|t| t.tool_number == number);
        self.details_tab = TOOLS;
        if let Some(ix) = line {
            self.tools.update(cx, |t, cx| {
                t.set_selected_row(ix, cx);
                t.scroll_to_row(ix, cx);
            });
        }
        cx.notify();
    }

    /// The Operations tab, with the first operation that uses tool `number`
    /// selected.
    fn show_operations_of(&mut self, number: i64, _: &mut Window, cx: &mut Context<Self>) {
        let line = self.operations.read(cx).delegate().line_of_tool(number);
        self.details_tab = OPERATIONS;
        if let Some(ix) = line {
            self.operations.update(cx, |t, cx| {
                t.set_selected_row(ix, cx);
                t.scroll_to_row(ix, cx);
            });
        }
        cx.notify();
    }

    /// Show a project in the details panel; `new_model` reloads the preview.
    fn show_project(&mut self, id: Option<i64>, new_model: bool, cx: &mut Context<Self>) {
        self.selected = id.and_then(|id| self.db.project(id).ok().flatten());
        if let Some(view) = self.compare_view() {
            let id = self.selected.as_ref().map(|p| p.row.id);
            view.update(cx, |v, cx| v.set_main_selection(id, cx));
        }
        let tools = id.and_then(|id| self.db.tools(id).ok()).unwrap_or_default();
        let operations = id
            .and_then(|id| self.db.operations(id).ok())
            .unwrap_or_default();
        self.tools.update(cx, |table, cx| {
            table.delegate_mut().rows = tools;
            table.refresh(cx);
        });
        self.operations.update(cx, |table, cx| {
            table.delegate_mut().set_rows(operations);
            table.refresh(cx);
        });
        if new_model {
            let source = self
                .selected
                .as_ref()
                .filter(|p| !p.row.target_stl.is_empty())
                .map(|p| (PathBuf::from(&p.row.file_path), p.row.target_stl.clone()));
            let units = self.selected.as_ref().map_or_default(|p| p.units.clone());
            self.preview
                .update(cx, |preview, cx| preview.load(source, units, cx));
        }
        cx.notify();
    }

    fn selected_path(&self) -> Option<PathBuf> {
        self.selected
            .as_ref()
            .map(|p| PathBuf::from(&p.row.file_path))
    }

    // ── Actions ────────────────────────────────────────────────────────────

    /// Show the machines, or the projects.
    fn show_machines(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.on_machines == on {
            return;
        }
        self.on_machines = on;
        let _ = self.db.set_setting_bool(SHOW_MACHINES, on);
        if on {
            // The index, or another copy of the application, may have changed.
            self.machines.update(cx, MachinesView::reload);
        }
        // What had the focus may not be shown any more, and with it the keys.
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn focus_search(&mut self, _: &FocusSearch, window: &mut Window, cx: &mut Context<Self>) {
        self.show_machines(false, window, cx);
        self.search.update(cx, |s, cx| s.focus(window, cx));
    }

    fn clear_search(&mut self, _: &ClearSearch, window: &mut Window, cx: &mut Context<Self>) {
        if self.on_machines {
            return;
        }
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        self.reset_filters(window, cx);
    }

    fn refresh(&mut self, _: &Refresh, window: &mut Window, cx: &mut Context<Self>) {
        if self.root_folders.is_empty() {
            add_folder(window, cx);
        } else {
            let roots = self.root_folders.iter().map(PathBuf::from).collect();
            self.start_scan(roots, false, window, cx);
        }
    }

    fn add_root_folders(&mut self, paths: &[PathBuf]) {
        let mut roots = self.root_folders.clone();
        for path in paths {
            let path = path.display().to_string();
            if !roots.contains(&path) {
                roots.push(path);
            }
        }
        if let Err(e) = self.db.set_root_folders(&roots) {
            self.status = format!("Cannot save folders: {e}").into();
        }
        self.root_folders = roots;
    }

    fn remove_root_folder(&mut self, folder: &str, cx: &mut Context<Self>) {
        self.root_folders.retain(|f| f != folder);
        if let Err(e) = self.db.set_root_folders(&self.root_folders) {
            self.status = format!("Cannot save folders: {e}").into();
        } else {
            self.status =
                format!("Removed {folder} from the folders (its projects stay indexed)").into();
        }
        self.explain_no_rows(cx);
        cx.notify();
    }

    fn cancel_scan(&mut self, _: &CancelScan, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(scan) = &self.scan {
            scan.cancel.store(true, Ordering::Relaxed);
            self.status = "Cancelling…".into();
            cx.notify();
        }
    }

    fn toggle_theme(&mut self, _: &ToggleTheme, window: &mut Window, cx: &mut Context<Self>) {
        let theme = if cx.theme().is_dark() {
            ThemeChoice::Light
        } else {
            ThemeChoice::Dark
        };
        apply_theme(theme, window, cx);
        self.settings.theme = theme;
        let _ = self
            .db
            .set_setting(cam_db::settings::keys::THEME_MODE, theme.as_setting());
        cx.notify();
    }

    fn open_project(&mut self, _: &OpenProject, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = self.selected_path() {
            self.open_path(path, window, cx);
        }
    }

    /// Open an indexed project, for the comparison window; `window` is
    /// the one asking, for notifications.
    fn open_by_id(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.db.project(id).ok().flatten() {
            self.open_path(PathBuf::from(p.row.file_path), window, cx);
        }
    }

    /// Open a project the way the settings say.
    fn open_path(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if !path.exists() {
            window.push_notification(
                Notification::error(format!("Not found: {}", path.display())),
                cx,
            );
            return;
        }
        // The settings say how CAM projects open.
        let any_file = ADAPTERS
            .of_path(&path)
            .is_some_and(CamAdapter::takes_any_file);
        let open_with = match self.settings.open_with {
            _ if any_file => OpenWith::System,
            open_with => open_with,
        };
        match open_with {
            OpenWith::System => {
                cx.open_with_system(&path);
                self.status = format!("Opened {}", path.display()).into();
            }
            OpenWith::Program => {
                let (program, args) = program_command(
                    &self.settings.open_program,
                    &self.settings.open_arguments,
                    &path.display().to_string(),
                );
                match std::process::Command::new(&program).args(&args).spawn() {
                    Ok(_) => {
                        self.status = format!("Opened {} with {program}", path.display()).into();
                    }
                    Err(e) => window.push_notification(
                        Notification::error(format!("Cannot start {program}: {e}")),
                        cx,
                    ),
                }
            }
            OpenWith::CamSystem => {
                if let Some(connection) = live::connection_for(&path, &self.settings) {
                    self.open_in_cam(connection, path, window, cx);
                } else {
                    cx.open_with_system(&path);
                    self.status = format!("Opened {}", path.display()).into();
                }
            }
        }
        cx.notify();
    }

    fn open_in_cam(
        &mut self,
        connection: Connection,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Connection { adapter, live, to } = connection;
        let name = adapter.name();
        let task = cx.background_spawn({
            let path = path.clone();
            async move { live.open(&to, &path).map_err(|e| e.to_string()) }
        });
        self.status = format!("Opening {} in {name}…", path.display()).into();
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(()) => this.status = format!("Opened {} in {name}", path.display()).into(),
                    Err(e) => {
                        tracing::warn!(name: "project.open_failed", { cam.name = %name, error = %e }, "the CAM system did not open the project");
                        window.push_notification(
                            Notification::warning(format!(
                                "{name}: {e}. Opening with the Windows file association instead."
                            )),
                            cx,
                        );
                        cx.open_with_system(&path);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn reveal_project(&mut self, _: &RevealProject, window: &mut Window, cx: &mut Context<Self>) {
        match self.selected_path() {
            Some(path) if path.exists() => cx.reveal_path(&path),
            Some(path) => window.push_notification(
                Notification::error(format!("Not found: {}", path.display())),
                cx,
            ),
            None => {}
        }
    }

    fn copy_path(&mut self, _: &CopyPath, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &self.selected {
            cx.write_to_clipboard(ClipboardItem::new_string(p.row.file_path.clone()));
            window.push_notification(Notification::info("Path copied"), cx);
        }
    }

    /// Select project `id` in the results (when the search shows it), show
    /// it in the details and bring the main window up.
    fn show_in_main(&mut self, id: i64, cx: &mut Context<Self>) {
        match self.results.read(cx).delegate().position(id) {
            Some(ix) => self.results.update(cx, |t, cx| {
                t.set_selected_row(ix, cx);
                t.scroll_to_row(ix, cx);
            }),
            None => {
                self.status =
                    "The project is not in the results: the search or a filter hides it".into();
            }
        }
        self.show_project(Some(id), true, cx);
        // Not `show_machines`: another window may be the one asking.
        self.on_machines = false;
        let _ = self.db.set_setting_bool(SHOW_MACHINES, false);
        cx.notify();
        let _ = self
            .main_window
            .update(cx, |_, window, _| window.activate_window());
    }

    fn compare_project(&self, _: &App) -> Option<CompareProject> {
        self.compare_project_by_id(self.selected.as_ref()?.row.id)
    }

    fn compare_project_by_id(&self, id: i64) -> Option<CompareProject> {
        let p = self.db.project(id).ok().flatten()?;
        if p.row.is_plain_file() {
            return None;
        }
        Some(CompareProject {
            id,
            name: p.row.project_name,
            path: p.row.file_path,
            machine: p.row.machine,
            tools: self.db.tools(id).unwrap_or_default(),
        })
    }

    /// `(id, "name — folder · machine")` of every indexed project whose tools
    /// are read.
    fn project_choices(&self) -> Vec<(i64, String)> {
        self.db
            .search(&SearchQuery::default())
            .unwrap_or_default()
            .into_iter()
            .filter(|r| !r.is_plain_file())
            .map(|r| {
                let mut label = format!(
                    "{} — {}",
                    r.project_name,
                    crate::results::folder(&r.file_path)
                );
                if !r.machine.is_empty() {
                    let _ = write!(label, " · {}", r.machine);
                }
                (r.id, label)
            })
            .collect()
    }

    /// The open comparison window's view.
    fn compare_view(&self) -> Option<Entity<CompareView>> {
        self.compare.as_ref().and_then(|(_, view)| view.upgrade())
    }

    fn in_comparison(&self, cx: &App) -> bool {
        match (&self.selected, self.compare_view()) {
            (Some(p), Some(view)) => view.read(cx).contains(p.row.id),
            _ => false,
        }
    }

    fn add_to_compare(&mut self, _: &AddToCompare, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tools_unread(window, cx) {
            self.open_compare(true, cx);
        }
    }

    /// Whether the selected project is a file whose tools are not read; says
    /// so if it is.
    fn tools_unread(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let unread = self
            .selected
            .as_ref()
            .is_some_and(|p| p.row.is_plain_file());
        if unread {
            window.push_notification(
                Notification::warning("Tools are read from CAM projects only, not from this file"),
                cx,
            );
        }
        unread
    }

    /// The details button: add the selected project, or take it out again.
    fn toggle_compare(&mut self, cx: &mut Context<Self>) {
        if self.in_comparison(cx)
            && let (Some(p), Some(view)) = (&self.selected, self.compare_view())
        {
            let id = p.row.id;
            view.update(cx, |v, cx| v.remove(id, cx));
            cx.notify();
        } else {
            self.open_compare(true, cx);
        }
    }

    fn show_compare(&mut self, _: &ShowCompare, _: &mut Window, cx: &mut Context<Self>) {
        self.open_compare(false, cx);
    }

    /// Bring up the comparison window, adding the selected project when
    /// `add` is set or the window is new.
    fn open_compare(&mut self, add: bool, cx: &mut Context<Self>) {
        let project = self.compare_project(cx);
        if let Some((handle, view)) = &self.compare
            && let Some(view) = view.upgrade()
        {
            if add && let Some(project) = project {
                view.update(cx, |v, cx| v.add(project, cx));
            }
            let _ = handle.update(cx, |_, window, _| window.activate_window());
            cx.notify();
            return;
        }
        // Asked again while the window opens: one window, both projects.
        if let Some((_, waiting)) = &mut self.compare_opening {
            waiting.extend(project.filter(|_| add));
            return;
        }
        let source = compare_source(cx);
        let choices = self.project_choices();
        let selected_id = self.selected.as_ref().map(|p| p.row.id);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1180.), px(720.)),
                cx,
            ))),
            window_min_size: Some(size(px(720.), px(420.))),
            ..TitleBar::window_options()
        };
        let opening = gpui_kit::open_window(options, cx, move |window, cx| {
            window.set_window_title("Tool comparison");
            cx.new(|cx| {
                let mut view = CompareView::new(source, choices, window, cx);
                view.set_main_selection(selected_id, cx);
                if let Some(project) = project {
                    view.add(project, cx);
                }
                view
            })
        });
        let task = cx.spawn(async move |this, cx| {
            let opened = opening.await;
            let _ = this.update(cx, |this, cx| {
                let waiting = this.compare_opening.take().map(|(_, projects)| projects);
                match opened {
                    Ok((handle, view)) => {
                        view.update(cx, |v, cx| {
                            for project in waiting.into_iter().flatten() {
                                v.add(project, cx);
                            }
                        });
                        // Keep the details button in step with the window.
                        this.compare_observer = Some(cx.observe(&view, |_, _, cx| cx.notify()));
                        this.compare = Some((handle, view.downgrade()));
                    }
                    Err(e) => {
                        this.status = format!("Cannot open the comparison window: {e}").into();
                    }
                }
                cx.notify();
            });
        });
        self.compare_opening = Some((task, Vec::new()));
    }

    fn export_csv(&mut self, _: &ExportCsv, window: &mut Window, cx: &mut Context<Self>) {
        if self.results.read(cx).delegate().len() == 0 {
            window.push_notification(Notification::warning("No results to export"), cx);
            return;
        }
        let directory = dirs::document_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_default();
        let picked = cx.prompt_for_new_path(&directory, Some("cam-workshop-export.csv"));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| this.export_to(&path, window, cx));
        })
        .detach();
    }

    /// Write the current results, in their current order, to `path`.
    fn export_to(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let table = self.results.read(cx).delegate();
        let rows: Vec<ProjectRow> = (0..table.len())
            .filter_map(|ix| table.row(ix).cloned())
            .collect();
        let result =
            std::fs::File::create(path).and_then(|file| cam_db::export::write_csv(&rows, file));
        let note = match result {
            Ok(()) => {
                tracing::info!(name: "results.exported", { file.path = %path.display(), rows = rows.len() }, "results were exported");
                Notification::success(format!(
                    "Exported {} projects to {}",
                    rows.len(),
                    path.display()
                ))
            }
            Err(e) => Notification::error(format!("Export failed: {e}")),
        };
        window.push_notification(note, cx);
    }

    fn toggle_sidebar(&mut self, _: &ToggleSidebar, _: &mut Window, cx: &mut Context<Self>) {
        self.show_sidebar = !self.show_sidebar;
        let _ = self.db.set_setting_bool(SHOW_SIDEBAR, self.show_sidebar);
        cx.notify();
    }

    fn tool_sheet(&mut self, _: &ToolSheet, window: &mut Window, cx: &mut Context<Self>) {
        let options = self.settings.tool_sheet.clone();
        self.make_tool_sheet(options, window, cx);
    }

    /// A sheet with the tools only, this once.
    fn tool_sheet_without_operations(
        &mut self,
        _: &ToolSheetWithoutOperations,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut options = self.settings.tool_sheet.clone();
        options.sections.operations = false;
        self.make_tool_sheet(options, window, cx);
    }

    /// An action of a project's right-click menu in the results.
    fn row_action(&mut self, action: RowAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            RowAction::Filter(kind, value) => self.set_filter(kind, Some(value), window, cx),
            RowAction::FindName(name) => {
                self.search
                    .update(cx, |s, cx| s.set_value(name, window, cx));
                self.reload(window, cx);
            }
            RowAction::Reread(id) => self.reread_project(id, window, cx),
            RowAction::Plan(id, machine) => self.machines.update(cx, |machines, cx| {
                machines.plan_project(id, machine, window, cx);
            }),
            RowAction::HideColumns(hidden) => self.hide_columns(hidden, cx),
        }
    }

    /// Hide the `hidden` columns of the results and show the others; the
    /// settings hold the same list.
    fn hide_columns(&mut self, hidden: Vec<String>, cx: &mut Context<Self>) {
        if let Err(e) = self.db.set_setting_json(keys::HIDDEN_COLUMNS, &hidden) {
            tracing::warn!(name: "settings.save_failed", { setting.key = "hidden columns", error = %e }, "a setting was not saved");
        }
        self.results.update(cx, |table, cx| {
            table
                .delegate_mut()
                .set_display(&hidden, self.settings.date_format);
            table.refresh(cx);
        });
        self.settings.hidden_columns = hidden;
        cx.notify();
    }

    /// Extract one project again (after it changed, or after new rules) and
    /// show it.
    fn reread_project(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.db.project(id).ok().flatten().map(|p| p.row) else {
            return;
        };
        let path = row.file_path;
        let options = match self.db.extract_options() {
            Ok((options, _)) => options,
            Err(e) => {
                window.push_notification(
                    Notification::error(format!("Cannot read the rules: {e}")),
                    cx,
                );
                return;
            }
        };
        self.status = format!("Reading {path} again…").into();
        cx.notify();
        let task = cx.background_spawn({
            let path = PathBuf::from(&path);
            async move {
                match ADAPTERS.by_id(&row.system) {
                    Some(adapter) => extract_as(adapter, &path, &options),
                    None => ADAPTERS.extract(&path, &options),
                }
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let project = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let contents = match project.operation_count() {
                    Some(n) => format!("{n} operations, {} tools", project.tools.len()),
                    None => project.cam_version.clone(),
                };
                let summary = format!(
                    "{}: {contents}{}",
                    project.project_name,
                    project
                        .error
                        .as_deref()
                        .map_or_default(|e| format!(" ({e})"))
                );
                match this.db.upsert_projects(std::slice::from_ref(&project)) {
                    Ok(_) => {
                        this.reload(window, cx);
                        this.show_project(Some(id), true, cx);
                        this.status = format!("Read again: {summary}").into();
                        window.push_notification(
                            Notification::success(format!("Read again: {summary}")),
                            cx,
                        );
                        this.last_reread = Some(summary);
                    }
                    Err(e) => window.push_notification(
                        Notification::error(format!("Cannot save {}: {e}", project.project_name)),
                        cx,
                    ),
                }
            });
        })
        .detach();
    }

    /// Make the selected project's tool sheet in the background, then say
    /// where it is (and open it, if the options say so).
    fn make_tool_sheet(
        &mut self,
        options: cam_sheet::SheetOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(details) = self.selected.clone() else {
            window.push_notification(
                Notification::warning("Select a project to make its tool sheet"),
                cx,
            );
            return;
        };
        if self.tools_unread(window, cx) {
            return;
        }
        let tools = self.tools.read(cx).delegate().rows.clone();
        let operations = self.operations.read(cx).delegate().rows.clone();
        let name = details.row.project_name.clone();
        self.status = format!("Making the tool sheet of {name}…").into();
        cx.notify();
        let task = cx.background_spawn(async move {
            let r = &details.row;
            let picture = (options.sections.picture && !r.target_stl.is_empty())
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
                &tools,
                &operations,
                &options,
                picture.as_deref(),
                &generated,
            );
            let page = cam_sheet::render(&cam_sheet::template(&options)?, &data)?;
            let folder = match options.folder.trim() {
                "" => cam_sheet::default_folder(),
                folder => PathBuf::from(folder),
            };
            let output = cam_sheet::save(
                &page,
                &folder,
                &cam_sheet::file_name(&r.project_name),
                cam_sheet::browser().as_deref(),
            )?;
            Ok::<_, cam_sheet::SheetError>((output, options.open_after))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok((output, open)) => {
                        let path = output.path().to_path_buf();
                        let what = match output {
                            cam_sheet::Output::Pdf(_) => "Tool sheet saved",
                            cam_sheet::Output::Html(_) => {
                                "No Edge or Chrome to print with: tool sheet saved as a web page"
                            }
                        };
                        this.status = format!("{what}: {}", path.display()).into();
                        window.push_notification(
                            Notification::success(format!("{what}: {}", path.display())),
                            cx,
                        );
                        if open {
                            cx.open_with_system(&path);
                        }
                        this.last_sheet = Some(Ok(path));
                    }
                    Err(e) => {
                        let text = format!("Tool sheet of {name}: {e}");
                        this.status = text.clone().into();
                        window.push_notification(Notification::error(text.clone()), cx);
                        this.last_sheet = Some(Err(text));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_column_order(&self, key: &str, order: &[String]) {
        if let Err(e) = self.db.set_setting_json(key, order) {
            tracing::warn!(name: "settings.save_failed", { setting.key = %key, error = %e }, "a setting was not saved");
        }
    }

    /// Put the columns of every table back in their original order.
    fn reset_column_order(
        &mut self,
        _: &ResetColumnOrder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.results.update(cx, |t, cx| {
            t.delegate_mut().set_column_order(&[]);
            t.refresh(cx);
        });
        self.tools.update(cx, |t, cx| {
            t.delegate_mut().set_column_order(&[]);
            t.refresh(cx);
        });
        self.operations.update(cx, |t, cx| {
            t.delegate_mut().set_column_order(&[]);
            t.refresh(cx);
        });
        for key in [
            keys::RESULT_COLUMN_ORDER,
            keys::TOOL_COLUMN_ORDER,
            keys::OPERATION_COLUMN_ORDER,
        ] {
            self.save_column_order(key, &[]);
        }
        window.push_notification(
            Notification::info("Columns are back in their original order"),
            cx,
        );
    }

    fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        self.show_preview = !self.show_preview;
        let _ = self.db.set_setting_bool(SHOW_PREVIEW, self.show_preview);
        cx.notify();
    }

    fn open_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings_at(Page::Folders, None, window, cx);
    }

    /// Open the settings at `page`, or at how `detail` is found when given.
    fn open_settings_at(
        &mut self,
        page: Page,
        detail: Option<Detail>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = AppSettings::load(&self.db);
        let view = cx.new(|cx| {
            let mut view = SettingsView::new(&current, &self.db, window, cx);
            match detail {
                Some(detail) => view.show_detail(detail, cx),
                None => view.show_page(page, cx),
            }
            view
        });
        self.settings_subscriptions = vec![
            cx.subscribe_in(
                &view,
                window,
                |this, _, saved: &SettingsSaved, window, cx| {
                    this.apply_settings(saved.0.clone(), window, cx);
                },
            ),
            cx.subscribe_in(
                &view,
                window,
                |this, _, make: &MakeToolSheet, window, cx| {
                    this.make_tool_sheet(make.0.clone(), window, cx);
                },
            ),
        ];
        #[cfg(debug_assertions)]
        {
            self.settings_view = Some(view.downgrade());
        };
        window.open_dialog(cx, move |dialog, window, _| {
            // Neither a click beside the dialog nor Enter in one of its lines
            // throws the changes away.
            dialog
                .title("Settings")
                .w((window.viewport_size().width - px(48.)).min(px(1040.)))
                .overlay_closable(false)
                .on_ok(|_, _, _| false)
                .child(view.clone())
        });
    }

    /// Store `new` and bring the index in line with it: names that depend
    /// only on paths or on aliases are rewritten at once; rules that read
    /// project files, and changed folder options, start a scan.
    fn apply_settings(&mut self, new: AppSettings, window: &mut Window, cx: &mut Context<Self>) {
        let before = AppSettings::load(&self.db);
        if let Err(e) = new.store(&self.db) {
            window.push_notification(
                Notification::error(format!("Cannot save the settings: {e}")),
                cx,
            );
            return;
        }
        apply_theme(new.theme, window, cx);
        self.results.update(cx, |table, cx| {
            table
                .delegate_mut()
                .set_display(&new.hidden_columns, new.date_format);
            table.refresh(cx);
        });

        let effect = Effect::of(&before, &new);
        let mut notes = Vec::new();
        if effect.customers {
            let (patterns, _) = PatternSet::parse(&new.customer_patterns);
            let aliases = Aliases::new(new.customer_aliases.iter().cloned());
            match self.db.apply_customer_names(&patterns, &aliases) {
                Ok(n) => notes.push(format!("customer names changed for {n} projects")),
                Err(e) => notes.push(format!("customer names not updated: {e}")),
            }
        }
        if effect.machines {
            let aliases = Aliases::new(new.machine_aliases.iter().cloned());
            match self.db.apply_machine_aliases(&aliases) {
                Ok(n) => notes.push(format!("{n} projects got a new machine name")),
                Err(e) => notes.push(format!("machine names not updated: {e}")),
            }
        }
        if new.connections != before.connections {
            // `reload` starts the watch again with the new ones.
            self.open_project_task = None;
        }
        self.settings = new;
        self.machines.update(cx, |machines, cx| {
            machines.apply_settings(&self.settings, cx);
        });
        self.reload(window, cx);

        let roots: Vec<PathBuf> = self.root_folders.iter().map(PathBuf::from).collect();
        if effect.reread || effect.scan {
            if self.scan.is_some() {
                notes.push("scan again when the current scan ends to apply everything".into());
            } else {
                notes.push(
                    if effect.reread {
                        "reading the projects again"
                    } else {
                        "scanning with the new folder options"
                    }
                    .into(),
                );
                self.start_scan(roots, effect.reread, window, cx);
            }
        }
        let message = if notes.is_empty() {
            "Settings saved".to_string()
        } else {
            format!("Settings saved: {}", notes.join("; "))
        };
        self.status = message.clone().into();
        window.push_notification(Notification::success(message), cx);
    }

    fn clear_index(&mut self, _: &ClearIndex, window: &mut Window, cx: &mut Context<Self>) {
        if self.scan.is_some() {
            window.push_notification(
                Notification::warning("Wait for the scan to finish or cancel it first"),
                cx,
            );
            return;
        }
        let this = cx.entity().downgrade();
        let count = self.stats.total_projects;
        window.open_alert_dialog(cx, move |alert, _, _| {
            let this = this.clone();
            alert
                .title("Clear the index?")
                .description(format!(
                    "{count} indexed projects and the scan history will be deleted. \
                     Machines, their jobs, folders and settings are kept; scan again to rebuild the \
                     index."
                ))
                .confirm()
                .ok_text("Clear index")
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| this.do_clear_index(window, cx));
                    true
                })
        });
    }

    fn do_clear_index(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let note = match self.db.clear_index() {
            Ok(()) => Notification::success("Index cleared"),
            Err(e) => Notification::error(format!("Cannot clear the index: {e}")),
        };
        self.show_project(None, true, cx);
        self.reload(window, cx);
        window.push_notification(note, cx);
    }

    fn open_data_folder(&mut self, _: &OpenDataFolder, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(dir) = self.db_path.parent() {
            cx.open_with_system(dir);
        }
    }

    fn about(&mut self, _: &About, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.db_path.display().to_string();
        let projects = self.stats.total_projects;
        window.open_alert_dialog(cx, move |alert, _, _| {
            alert.title("CAM-workshop").description(
                v_flex()
                    .gap_1()
                    .child(format!("Version {}", env!("CARGO_PKG_VERSION")))
                    .child(format!(
                        "The projects of your shop: {}, and any other files you choose.",
                        ADAPTERS.names().join(", ")
                    ))
                    .child(format!("Index: {index} ({projects} projects)"))
                    .child("Built with Rust and GPUI."),
            )
        });
    }

    /// Say of each CAM system that can be talked to whether it is running, and
    /// what it has open.
    fn cam_status(&mut self, _: &CamStatus, window: &mut Window, cx: &mut Context<Self>) {
        let off = if self.settings.open_with == OpenWith::CamSystem {
            ""
        } else {
            " (opening with it is off in Settings)"
        };
        let connections = live::connections(&self.settings);
        if connections.is_empty() {
            window.push_notification(
                Notification::info("No CAM system can be asked on this computer"),
                cx,
            );
        }
        for Connection { adapter, live, to } in connections {
            let name = adapter.name();
            let task = cx.background_spawn(async move {
                let running = live.is_running(&to).map_err(|e| e.to_string())?;
                Ok::<_, String>(running.then(|| live.seen_open(&to)))
            });
            cx.spawn_in(window, async move |this, cx| {
                let status = task.await;
                let _ = this.update_in(cx, |_, window, cx| {
                    let note = match status {
                        Ok(Some(open)) => {
                            let open = match open {
                                SeenOpen::Project(Some(project)) => project.path,
                                SeenOpen::Project(None) => "no project".to_string(),
                                SeenOpen::Documents(names) if names.is_empty() => {
                                    "nothing".to_string()
                                }
                                SeenOpen::Documents(names) => names.join(", "),
                            };
                            Notification::success(format!("{name} is running, {open} open{off}"))
                        }
                        Ok(None) => Notification::info(format!(
                            "{name} can be reached, it is not running{off}"
                        )),
                        Err(e) => Notification::warning(format!("{name}: {e}{off}")),
                    };
                    window.push_notification(note, cx);
                });
            })
            .detach();
        }
    }

    fn start_scan(
        &mut self,
        roots: Vec<PathBuf>,
        force: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.scan.is_some() || roots.is_empty() {
            return;
        }
        let (cancel, mut messages) = scan::spawn(self.db_path.clone(), roots, force);
        self.scan = Some(RunningScan {
            cancel,
            progress: ScanProgress::default(),
        });
        self.explain_no_rows(cx);
        self.status = "Looking for projects…".into();
        cx.spawn_in(window, async move |this, cx| {
            while let Some(message) = messages.next().await {
                if this
                    .update_in(cx, |this, window, cx| {
                        this.on_scan_message(message, window, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn on_scan_message(
        &mut self,
        message: ScanMessage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match message {
            ScanMessage::Event(IndexEvent::Discovered { total, unchanged }) => {
                if let Some(scan) = &mut self.scan {
                    scan.progress.total = total;
                }
                self.status = format!("{total} projects to read, {unchanged} unchanged").into();
            }
            ScanMessage::Event(IndexEvent::Progress(progress)) => {
                if let Some(scan) = &mut self.scan {
                    scan.progress = progress;
                }
            }
            ScanMessage::Done(result) => {
                self.scan = None;
                self.status = match result {
                    Ok(s) => {
                        format!("{} · {:.0} ms", s.message, s.elapsed.as_secs_f64() * 1e3).into()
                    }
                    Err(e) => format!("Scan failed: {e}").into(),
                };
                self.reload(window, cx);
                if self.selected.is_none() && self.results.read(cx).delegate().len() > 0 {
                    self.results.update(cx, |t, cx| t.set_selected_row(0, cx));
                    self.select_row(0, cx);
                }
                if !self.pending_refresh.is_empty() {
                    let roots = std::mem::take(&mut self.pending_refresh);
                    self.auto_refresh(roots, window, cx);
                }
            }
        }
        cx.notify();
    }

    // ── Rendering ──────────────────────────────────────────────────────────

    /// Chooses between the projects and the machines.
    fn screen_buttons(&self, cx: &mut Context<Self>) -> ButtonGroup {
        ButtonGroup::new("screens")
            .small()
            .child(
                Button::new("projects")
                    .label("Projects")
                    .segment(!self.on_machines)
                    .tooltip("The projects (Ctrl+1)"),
            )
            .child(
                Button::new("machines")
                    .label("Machines")
                    .segment(self.on_machines)
                    .tooltip("The machines and their jobs (Ctrl+2)"),
            )
            .on_click(cx.listener(|this, clicked: &Vec<usize>, window, cx| {
                this.show_machines(clicked.first() == Some(&1), window, cx);
            }))
    }

    /// Looks for projects, or stops looking.
    fn scan_button(&self, cx: &mut Context<Self>) -> Button {
        if self.scan.is_some() {
            Button::new("cancel-scan")
                .icon(Icon::new(IconName::CircleX))
                .label("Stop")
                .small()
                .tooltip("Stop looking for projects")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.cancel_scan(&CancelScan, window, cx);
                }))
        } else {
            Button::new("refresh")
                .icon(Icon::new(IconName::RefreshCw))
                .label("Refresh")
                .ghost()
                .small()
                .tooltip("Look for new and changed projects (F5)")
                .disabled(self.root_folders.is_empty())
                .on_click(cx.listener(|this, _, window, cx| this.refresh(&Refresh, window, cx)))
        }
    }

    /// The search and what narrows the list, then what is done to the whole
    /// list. Everything else is in the menus.
    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let settings = settings_button(cx);
        let bar = h_flex()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(h_flex().flex_none().child(self.screen_buttons(cx)));
        if self.on_machines {
            return bar.child(div().flex_1()).child(settings);
        }
        let searching = !self.search.read(cx).value().trim().is_empty();
        let filters: Vec<(FilterKind, String)> = FilterKind::ALL
            .into_iter()
            .filter_map(|kind| Some((kind, kind.value(&self.filters)?.clone())))
            .collect();
        let narrowed = searching || !filters.is_empty();
        let chips = filters
            .into_iter()
            .map(|(kind, value)| filter_chip(kind, value, cx));
        let chips: Vec<Div> = chips.collect();
        bar.child(
            Button::new("toggle-sidebar")
                .icon(Icon::new(IconName::PanelLeft))
                .ghost()
                .small()
                .selected(self.show_sidebar)
                .tooltip(if self.show_sidebar {
                    "Hide the folders (Ctrl+B)"
                } else {
                    "Show the folders (Ctrl+B)"
                })
                .on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_sidebar(&ToggleSidebar, window, cx);
                })),
        )
        .child(
            div().w(px(460.)).min_w(px(200.)).flex_shrink(1.).child(
                Input::new(&self.search)
                    .prefix(Icon::new(IconName::Search).small())
                    .cleanable(true)
                    .small(),
            ),
        )
        .child(self.render_filters(cx))
        .children(chips)
        .when(narrowed, |bar| {
            bar.child(div().flex_none().text_sm().text_color(muted).child(format!(
                "{} of {}",
                self.results.read(cx).delegate().len(),
                self.stats.total_projects
            )))
            .child(
                Button::new("show-all")
                    .label("Show all")
                    .ghost()
                    .small()
                    .tooltip("Clear the search and the filters (Esc)")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.clear_search(&ClearSearch, window, cx);
                    })),
            )
        })
        .child(div().flex_1())
        .child(self.scan_button(cx))
        .child(settings)
    }

    /// The button that opens the filters: one list for each detail that the
    /// projects have.
    fn render_filters(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let lists: Vec<(FilterKind, FilterSelect)> = self
            .selects
            .iter()
            .filter(|(kind, _)| !kind.options(&self.filter_options).is_empty())
            .cloned()
            .collect();
        let this = cx.weak_entity();
        Popover::new("filters")
            .anchor(Anchor::TopLeft)
            .open(self.filters_open)
            .on_open_change(move |open, _, cx| {
                let open = *open;
                let _ = this.update(cx, |this, cx| {
                    this.filters_open = open;
                    cx.notify();
                });
            })
            .trigger(
                Button::new("filter")
                    .icon(Icon::new(IconName::ListFilter))
                    .label("Filter")
                    .small()
                    .disabled(lists.is_empty())
                    .tooltip("Show only one machine, material, customer…"),
            )
            .content(move |_, _, _| {
                v_flex()
                    .w(px(380.))
                    .gap_2()
                    .children(lists.iter().map(|(kind, select)| {
                        h_flex()
                            .gap_3()
                            .child(div().w(px(90.)).text_sm().child(kind.label()))
                            .child(
                                div().flex_1().min_w_0().child(
                                    Select::new(select)
                                        .placeholder("Any")
                                        .cleanable(true)
                                        .menu_width(px(360.))
                                        .small(),
                                ),
                            )
                    }))
            })
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let scanning = self.scan.is_some();
        let heading =
            |text: &'static str| div().text_xs().text_color(muted).pt_2().pb_1().child(text);
        v_flex()
            .id("sidebar")
            .size_full()
            .overflow_y_scroll()
            .px_3()
            .py_1()
            .gap_1()
            .text_sm()
            .child(heading("Folders"))
            .children(self.root_folders.iter().enumerate().map(|(ix, folder)| {
                let scan_path = folder.clone();
                let remove_path = folder.clone();
                h_flex()
                    .id(("root", ix))
                    .gap_1()
                    .child(Icon::new(IconName::Folder).small().text_color(muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis_middle()
                            .child(folder.clone()),
                    )
                    .tooltip({
                        let folder: SharedString = folder.clone().into();
                        move |window, cx| Tooltip::new(folder.clone()).build(window, cx)
                    })
                    .child(
                        Button::new(("scan-root", ix))
                            .icon(Icon::new(IconName::RefreshCw))
                            .ghost()
                            .xsmall()
                            .tooltip("Scan this folder")
                            .disabled(scanning)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.start_scan(vec![PathBuf::from(&scan_path)], false, window, cx);
                            })),
                    )
                    .child(
                        Button::new(("remove-root", ix))
                            .icon(Icon::new(IconName::X))
                            .ghost()
                            .xsmall()
                            .tooltip("Remove from the folders")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.remove_root_folder(&remove_path, cx);
                                this.update_watcher(window, cx);
                            })),
                    )
            }))
            .child(
                h_flex().ml(px(-8.)).child(
                    Button::new("add-folder")
                        .icon(Icon::new(IconName::FolderPlus))
                        .label("Add folder…")
                        .ghost()
                        .small()
                        .disabled(scanning)
                        .on_click(cx.listener(|_, _, window, cx| {
                            add_folder(window, cx);
                        })),
                ),
            )
            .child(heading("Recent scans"))
            .when(self.scans.is_empty(), |list| {
                list.child(div().text_color(muted).child("No scans yet."))
            })
            .children(self.scans.iter().map(|s| {
                let when = s
                    .started_at
                    .get(..16)
                    .unwrap_or(&s.started_at)
                    .replace('T', " ");
                v_flex()
                    .child(div().child(when))
                    .child(div().text_xs().text_color(muted).child(format!(
                        "{} found · {} new · {} updated{}",
                        s.found,
                        s.added,
                        s.updated,
                        if s.errors > 0 {
                            format!(" · {} errors", s.errors)
                        } else {
                            String::new()
                        }
                    )))
            }))
    }

    /// What is known of a file of no CAM system: only that.
    fn render_file_overview(&self, p: &ProjectDetails, cx: &mut Context<Self>) -> impl IntoElement {
        let r = &p.row;
        let comments: Vec<SharedString> = p
            .version_info
            .lines()
            .map(|l| l.to_string().into())
            .collect();
        // Rules find these in the comments, and the customer in the path.
        let ruled = |value: &str, id: &'static str, detail: Detail| {
            if value.trim().is_empty() && comments.is_empty() && detail != Detail::Customer {
                None
            } else {
                Some(found_or_rule(value, id, detail, cx))
            }
        };
        let customer = ruled(&r.customer, "rule-customer", Detail::Customer);
        let machine = ruled(&r.machine, "rule-machine", Detail::Machine);
        let material = ruled(&r.material, "rule-material", Detail::Material);
        let stated = |value: &str| {
            (!value.trim().is_empty()).then(|| DescriptionText::from(value.to_string()))
        };
        let size = human_size(r.file_size.max(0).cast_unsigned());
        let modified = self.settings.date_format.format(&r.modified_date);
        let comments = (!comments.is_empty()).then(|| {
            DescriptionText::AnyElement(v_flex().w_full().children(comments).into_any_element())
        });
        let items = [
            ("Customer", customer),
            ("Machine", machine),
            ("Post-processor", stated(&r.post_processor)),
            ("Material", material),
            ("Stock", stated(&r.raw_stock_type)),
            ("Type", stated(&r.cam_version)),
            ("Size", stated(&size)),
            ("Modified", stated(&modified)),
            ("Comments", comments),
        ];
        let list = items.into_iter().fold(
            DescriptionList::new().columns(1).label_width(px(120.)),
            |list, (label, value)| match value {
                Some(value) => list.item(label, value, 1),
                None => list,
            },
        );
        div()
            .id("overview")
            .size_full()
            .overflow_y_scroll()
            .child(list)
    }

    fn render_overview(&self, p: &ProjectDetails, cx: &mut Context<Self>) -> AnyElement {
        let r = &p.row;
        if r.is_plain_file() {
            return self.render_file_overview(p, cx).into_any_element();
        }
        let or_rule = |value: &str, id: &'static str, detail| found_or_rule(value, id, detail, cx);
        let customer = or_rule(&r.customer, "rule-customer", Detail::Customer);
        let machine = or_rule(&r.machine, "rule-machine", Detail::Machine);
        let post = or_rule(&r.post_processor, "rule-post", Detail::PostProcessor);
        let material = or_rule(&r.material, "rule-material", Detail::Material);
        // The stock type a rule finds, and the stock's size from its solid.
        let stock_size = p.stock_size.map(|s| fmt_box(s, &p.units));
        let stock = match (r.raw_stock_type.trim(), stock_size) {
            ("", Some(size)) => DescriptionText::from(size),
            (kind, Some(size)) => DescriptionText::from(format!("{kind} · {size}")),
            (kind, None) => or_rule(kind, "rule-stock", Detail::StockType),
        };
        let part_size = p
            .part_size
            .map_or_else(|| "—".to_string(), |s| fmt_box(s, &p.units));
        let axes = match r.axes {
            Some(n) if !p.rotary_axes.is_empty() => format!("{n} ({})", p.rotary_axes),
            Some(n) => n.to_string(),
            None => "— (re-scan to detect)".to_string(),
        };
        let operations = self.operations.read(cx).delegate();
        let cycle = cycle_text(operations.cycle());
        let setups = match p.setups.as_slice() {
            [] => or_dash(""),
            [one] => one.clone(),
            many => format!("{}: {}", many.len(), many.join(", ")),
        };
        let model = if p.model_path.is_empty() {
            DescriptionText::from("—")
        } else {
            let path = long_text("model-path", &p.model_path).w_full();
            DescriptionText::AnyElement(path.into_any_element())
        };
        let list = DescriptionList::new()
            .columns(1)
            .label_width(px(120.))
            .item("Customer", customer, 1)
            .item("CAM", or_dash(&r.cam_version), 1)
            .item("Machine", machine, 1)
            .item("Post-processor", post, 1)
            .item("Material", material, 1)
            .item("Stock", stock, 1)
            .item("Part size", part_size, 1)
            .item("Axes", axes, 1)
            .item("Setups", setups, 1)
            .item("Operations", operations.rows.len().to_string(), 1)
            .item("Cycle time", cycle, 1)
            .item(
                "Type",
                if r.is_compressed {
                    let extension = Path::new(&r.file_path).extension().unwrap_or_default();
                    format!("Archive (.{})", extension.to_string_lossy().to_lowercase())
                } else {
                    "Project folder".to_string()
                },
                1,
            )
            .item("Size", human_size(r.file_size.max(0).cast_unsigned()), 1)
            .item(
                "Modified",
                self.settings.date_format.format(&r.modified_date),
                1,
            )
            .item("Model", model, 1)
            .item("CAD files", or_dash(&p.cad_files.join(", ")), 1);
        div()
            .id("overview")
            .size_full()
            .overflow_y_scroll()
            .child(list)
            .into_any_element()
    }

    /// What to know of a project first, in one line.
    fn facts(&self, p: &ProjectDetails, cx: &App) -> String {
        let r = &p.row;
        let plain = r.is_plain_file();
        let tools = self.tools.read(cx).delegate().rows.len();
        let ops = self.operations.read(cx).delegate();
        let (operations, setups, cycle) = (ops.rows.len(), p.setups.len(), ops.cycle());
        let axes = match r.axes {
            Some(n) if !p.rotary_axes.is_empty() => Some(format!("{n} axes ({})", p.rotary_axes)),
            Some(n) => Some(format!("{n} axes")),
            None => None,
        };
        let facts: Vec<String> = [
            (!r.machine.is_empty()).then(|| r.machine.clone()),
            plain.then(|| r.cam_version.clone()),
            axes,
            (setups > 1).then(|| format!("{setups} setups")),
            (!plain).then(|| format!("{operations} ops")),
            (!plain).then(|| format!("{tools} tools")),
            cycle.map(|c| format!("cycle {}", c.short())),
        ]
        .into_iter()
        .flatten()
        .collect();
        facts.join("  ·  ")
    }

    /// The name of the chosen project, its facts, and what to do with it.
    fn render_heading(&self, p: &ProjectDetails, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        let r = &p.row;
        v_flex()
            .gap_1()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(r.project_name.clone()),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        long_text("project-path", &r.file_path)
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(muted),
                    )
                    .child(
                        Button::new("copy-project-path")
                            .icon(Icon::new(IconName::Copy))
                            .ghost()
                            .xsmall()
                            .tooltip("Copy path (Ctrl+Shift+C)")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.copy_path(&CopyPath, window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .truncate()
                    .child(self.facts(p, cx)),
            )
            .when(!r.error.is_empty(), |d| {
                d.child(div().text_color(cx.theme().danger).child(r.error.clone()))
            })
            .child(self.render_project_buttons(p, cx))
    }

    fn render_project_buttons(&self, p: &ProjectDetails, cx: &mut Context<Self>) -> Div {
        let r = &p.row;
        let plain = r.is_plain_file();
        h_flex()
            .pt_1()
            .gap_2()
            .child(
                Button::new("open-project")
                    .icon(Icon::new(IconName::ExternalLink))
                    .label("Open")
                    .primary()
                    .small()
                    .tooltip(match ADAPTERS.by_id(&r.system) {
                        Some(adapter) if !plain => {
                            format!("Open in {} (Enter)", adapter.name())
                        }
                        _ => "Open (Enter)".to_string(),
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_project(&OpenProject, window, cx);
                    })),
            )
            .child(
                Button::new("reveal-project")
                    .icon(Icon::new(IconName::FolderOpen))
                    .label("Show in Explorer")
                    .small()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.reveal_project(&RevealProject, window, cx);
                    })),
            )
            .children((!plain).then(|| {
                Button::new("tool-sheet")
                    .icon(Icon::new(IconName::ClipboardList))
                    .small()
                    .tooltip("Tool sheet, A4 PDF (Ctrl+P; without operations: Ctrl+Shift+P)")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.tool_sheet(&ToolSheet, window, cx);
                    }))
            }))
            .children((!plain).then(|| {
                let compared = self.in_comparison(cx);
                Button::new("compare-project")
                    .icon(Icon::new(if compared {
                        IconName::Check
                    } else {
                        IconName::Columns2
                    }))
                    .label(if compared { "In comparison" } else { "Compare" })
                    .small()
                    .selected(compared)
                    .tooltip(if compared {
                        "Take it out of the tool comparison"
                    } else {
                        "Add to the tool comparison"
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_compare(cx)))
            }))
            .child(div().flex_1())
            // Hidden from the 3D view itself; shown again from here.
            .when(!self.show_preview && has_view(p), |row| {
                row.child(
                    Button::new("toggle-preview")
                        .icon(Icon::new(IconName::Eye))
                        .label("Show 3D")
                        .ghost()
                        .small()
                        .tooltip("Show the 3D view above the tables")
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_preview(cx))),
                )
            })
    }

    /// The overview, the tools and the operations of the chosen project.
    fn render_tabs(&self, p: &ProjectDetails, cx: &mut Context<Self>) -> Div {
        let plain = p.row.is_plain_file();
        let tools = self.tools.read(cx).delegate().rows.len();
        let operations = self.operations.read(cx).delegate().rows.len();
        let content = match self.details_tab {
            _ if plain => self.render_overview(p, cx),
            TOOLS => DataTable::new(&self.tools)
                .stripe(true)
                .small()
                .into_any_element(),
            OPERATIONS => DataTable::new(&self.operations)
                .stripe(true)
                .small()
                .into_any_element(),
            _ => self.render_overview(p, cx),
        };
        v_flex()
            .size_full()
            .gap_2()
            .pt_2()
            .children((!plain).then(|| {
                TabBar::new("details-tabs")
                    .underline()
                    .small()
                    .selected_index(self.details_tab)
                    .child(Tab::new().label("Overview"))
                    .child(Tab::new().label(format!("Tools ({tools})")))
                    .child(Tab::new().label(format!("Operations ({operations})")))
                    .on_click(cx.listener(|this, ix: &usize, _, cx| {
                        this.details_tab = *ix;
                        cx.notify();
                    }))
            }))
            .child(div().flex_1().min_h_0().child(content))
    }

    fn render_details(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(p) = &self.selected else {
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_color(cx.theme().muted_foreground)
                .child("Select a project")
                .into_any_element();
        };
        let tabs = self.render_tabs(p, cx);
        v_flex()
            .size_full()
            .p_3()
            .gap_2()
            .child(self.render_heading(p, cx))
            .child(div().flex_1().min_h_0().map(|d| {
                if self.show_preview && has_view(p) {
                    d.child(
                        v_resizable("details-split")
                            .child(
                                resizable_panel()
                                    .size(px(260.))
                                    .size_range(px(140.)..px(900.))
                                    .child(self.preview.clone()),
                            )
                            .child(resizable_panel().child(tabs)),
                    )
                } else {
                    d.child(tabs)
                }
            }))
            .into_any_element()
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = &self.stats;
        // Without CAM projects there is nothing to say of theirs.
        let summary = [
            (s.compressed_projects, "archives"),
            (s.total_operations, "operations"),
            (s.five_axis_projects, "5-axis"),
        ]
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .fold(
            format!("{} projects", s.total_projects),
            |text, (n, what)| format!("{text} · {n} {what}"),
        );
        let right = match &self.scan {
            Some(scan) => {
                let p = &scan.progress;
                let percent = percent(p.processed, p.total);
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .w(px(160.))
                            .child(Progress::new("scan-progress").value(percent)),
                    )
                    .child(format!("{}/{}", p.processed, p.total))
                    .child(div().max_w(px(420.)).truncate().child(self.status.clone()))
            }
            None => h_flex().child(div().max_w(px(640.)).truncate().child(self.status.clone())),
        };
        let left = h_flex()
            .gap_3()
            .child(div().text_color(cx.theme().muted_foreground).child(summary))
            .when(self.watcher.is_some(), |bar| {
                bar.child(
                    h_flex()
                        .gap_1()
                        .text_color(cx.theme().muted_foreground)
                        .child(Icon::new(IconName::Eye).xsmall())
                        .child("watching the folders"),
                )
            })
            .when_some(self.open_project.clone(), |bar, open| {
                let note = match open.ids.len() {
                    0 => " (not in the index)".to_string(),
                    1 => String::new(),
                    n => format!(" ({n} copies)"),
                };
                let mut tip = vec![if open.ids.is_empty() {
                    "Not in the index: is its folder a root folder?".to_string()
                } else {
                    "Show this project in the results".to_string()
                }];
                tip.extend(open.path.clone());
                tip.extend(open.machine.as_ref().map(|m| format!("Machine: {m}")));
                bar.child(
                    Button::new("open-in-cam")
                        .icon(Icon::new(IconName::Layers))
                        .label(format!("Open in {}: {}{note}", open.system, open.name))
                        .ghost()
                        .xsmall()
                        .tooltip(tip.join("\n"))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.show_open_project(window, cx)),
                        ),
                )
            });
        StatusBar::new().left(left).right(right)
    }
}

fn apply_theme(theme: ThemeChoice, window: &mut Window, cx: &mut App) {
    match theme {
        ThemeChoice::Dark => Theme::change(ThemeMode::Dark, Some(window), cx),
        ThemeChoice::Light => Theme::change(ThemeMode::Light, Some(window), cx),
        ThemeChoice::System => Theme::sync_system_appearance(Some(window), cx),
    }
    crate::ui::mark_selection(cx);
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .key_context("Workspace")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::focus_search))
            .on_action(cx.listener(Self::clear_search))
            .on_action(cx.listener(Self::refresh))
            .on_action(cx.listener(|_, _: &AddFolder, window, cx| add_folder(window, cx)))
            .on_action(cx.listener(Self::cancel_scan))
            .on_action(cx.listener(Self::toggle_theme))
            .on_action(cx.listener(|this, _: &TogglePreview, _, cx| this.toggle_preview(cx)))
            .on_action(cx.listener(|this, _: &ShowProjects, window, cx| {
                this.show_machines(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ShowMachines, window, cx| {
                this.show_machines(true, window, cx);
            }))
            // What is done to the selected project, or to the list, takes one
            // that can be seen.
            .when(!self.on_machines, |d| {
                d.on_action(cx.listener(Self::open_project))
                    .on_action(cx.listener(Self::reveal_project))
                    .on_action(cx.listener(Self::copy_path))
                    .on_action(cx.listener(Self::add_to_compare))
                    .on_action(cx.listener(Self::export_csv))
                    .on_action(cx.listener(Self::tool_sheet))
                    .on_action(cx.listener(Self::tool_sheet_without_operations))
            })
            .on_action(cx.listener(Self::show_compare))
            .on_action(cx.listener(Self::open_settings))
            .on_action(cx.listener(Self::clear_index))
            .on_action(cx.listener(Self::open_data_folder))
            .on_action(cx.listener(Self::about))
            .on_action(cx.listener(Self::cam_status))
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(Self::reset_column_order))
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                TitleBar::new().child(
                    h_flex()
                        .gap_2()
                        .child(img(crate::assets::APP_ICON).size_4().flex_none())
                        .child(div().text_sm().child("CAM-workshop"))
                        .child(self.menu_bar.clone()),
                ),
            )
            .child(self.render_toolbar(cx))
            .child(div().flex_1().min_h_0().map(|body| {
                if self.on_machines {
                    return body.child(self.machines.clone());
                }
                body.child(
                    h_resizable("main")
                        .child(
                            resizable_panel()
                                .size(px(210.))
                                .visible(self.show_sidebar)
                                .child(self.render_sidebar(cx)),
                        )
                        .child(
                            resizable_panel().child(
                                div()
                                    .size_full()
                                    .child(DataTable::new(&self.results).stripe(true).small()),
                            ),
                        )
                        .child(
                            resizable_panel()
                                .size(px(440.))
                                .child(self.render_details(cx)),
                        ),
                )
            }))
            .child(self.render_status_bar(cx))
    }
}
