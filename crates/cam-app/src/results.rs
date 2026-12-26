//! The results table: indexed projects matching the current search.
//!
//! Clicking a header sorts the rows already in memory by the same key the
//! database uses (`ORDER BY <column>, id`), and the chosen order is kept for
//! the next query, so sorting survives typing in the search box.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;

use cam_adapters::ADAPTERS;
use cam_core::fmt::human_size;
use cam_db::ProjectRow;
use cam_db::plan::Machine;
use cam_db::search::SortColumn;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu, PopupMenuItem};
use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::component::{ActiveTheme, Icon, SelectionKey, Sizable, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    Action, App, Bounds, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Pixels, SharedString, Styled, Window, canvas, div, px,
};

use crate::details::{copy, tsv};
use crate::machines::MachinesView;
use crate::settings::DateFormat;
use crate::ui::{ColumnOrder, text_width};
use crate::workspace::FilterKind;
use crate::{
    AddFolder, AddToCompare, ClearSearch, CopyPath, OpenProject, OpenSettings, Refresh,
    ResetColumnOrder, RevealProject, ToolSheet, ToolSheetWithoutOperations,
};

/// The order until a header is clicked: the latest projects first.
const DEFAULT_SORT: (SortColumn, bool) = (SortColumn::ModifiedDate, true);

/// What the right-click menus of the table ask the main window to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowAction {
    /// Hide these columns (keys) and show all others.
    HideColumns(Vec<String>),
    /// Show only the projects with this value.
    Filter(FilterKind, String),
    /// Search for the projects of this name.
    FindName(String),
    /// Read the project's files again (by id).
    Reread(i64),
    /// Plan the project (by id) on a machine, or ask on which.
    Plan(i64, Option<i64>),
}

/// Why the table has no rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NoRows {
    /// The search and the filters leave nothing.
    #[default]
    NoMatch,
    /// Projects are being looked for.
    Scanning,
    /// The folders hold no projects.
    NoProjects,
    /// It is not known where the projects are.
    NoFolders,
}

/// Runs a [`RowAction`] in the main window.
pub type RowActions = Rc<dyn Fn(RowAction, &mut Window, &mut App)>;

/// `text`, cut to `max` characters with `…`, for menu labels.
fn short(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let cut: String = text.chars().take(max - 1).collect();
        format!("{}…", cut.trim_end())
    }
}

struct ColumnDef {
    key: &'static str,
    name: &'static str,
    /// Width range when fitted to the content.
    width: (f32, f32),
    sort: SortColumn,
    numeric: bool,
}

/// Most useful columns first, so they stay visible in a narrow window.
const COLUMNS: [ColumnDef; 11] = [
    ColumnDef {
        key: "name",
        name: "Project",
        width: (120., 260.),
        sort: SortColumn::ProjectName,
        numeric: false,
    },
    // Tells apart same-named projects such as backup copies.
    ColumnDef {
        key: "folder",
        name: "Folder",
        width: (90., 180.),
        sort: SortColumn::FilePath,
        numeric: false,
    },
    ColumnDef {
        key: "machine",
        name: "Machine",
        width: (90., 200.),
        sort: SortColumn::Machine,
        numeric: false,
    },
    ColumnDef {
        key: "version",
        name: "CAM version",
        width: (80., 120.),
        sort: SortColumn::CamVersion,
        numeric: false,
    },
    ColumnDef {
        key: "axes",
        name: "Axes",
        width: (48., 60.),
        sort: SortColumn::Axes,
        numeric: true,
    },
    ColumnDef {
        key: "ops",
        name: "Ops",
        width: (50., 64.),
        sort: SortColumn::TotalOperations,
        numeric: true,
    },
    ColumnDef {
        key: "size",
        name: "Size",
        width: (68., 92.),
        sort: SortColumn::FileSize,
        numeric: true,
    },
    ColumnDef {
        key: "modified",
        name: "Modified",
        width: (100., 140.),
        sort: SortColumn::ModifiedDate,
        numeric: false,
    },
    ColumnDef {
        key: "customer",
        name: "Customer",
        width: (80., 190.),
        sort: SortColumn::Customer,
        numeric: false,
    },
    ColumnDef {
        key: "post",
        name: "Post-processor",
        width: (90., 190.),
        sort: SortColumn::PostProcessor,
        numeric: false,
    },
    ColumnDef {
        key: "material",
        name: "Material",
        width: (70., 160.),
        sort: SortColumn::Material,
        numeric: false,
    },
];

/// Columns that can be hidden (every column but the project name), as
/// (key, title) for the settings.
pub const OPTIONAL_COLUMNS: [(&str, &str); 10] = [
    ("folder", "Folder"),
    ("machine", "Machine"),
    ("version", "CAM version"),
    ("axes", "Axes"),
    ("ops", "Ops"),
    ("size", "Size"),
    ("modified", "Modified"),
    ("customer", "Customer"),
    ("post", "Post-processor"),
    ("material", "Material"),
];

/// Keys of `COLUMNS`, for saving the column order.
fn column_keys() -> Vec<&'static str> {
    COLUMNS.iter().map(|c| c.key).collect()
}

pub struct ResultsTable {
    rows: Vec<ProjectRow>,
    sort: SortColumn,
    descending: bool,
    /// Every column, in the order the user dragged them to.
    order: ColumnOrder,
    /// Keys of the hidden columns.
    hidden: Vec<String>,
    /// Shown columns, as indices into `COLUMNS`, in `order`.
    visible: Vec<usize>,
    date_format: DateFormat,
    /// Column widths fitted to the rows, by key.
    fitted: HashMap<&'static str, f32>,
    /// Widths the user dragged, by key; kept over the fitted ones.
    dragged: HashMap<&'static str, f32>,
    /// Projects whose name occurs more than once in the rows: (is the most
    /// recently modified one, how many).
    copies: HashMap<i64, (bool, usize)>,
    /// Projects open in a CAM system, and its name.
    open_in_cam: (SharedString, Vec<i64>),
    /// The rows are of more than one CAM system: name it with its version.
    several_systems: bool,
    /// Where each header was drawn (window coordinates), by key: lets the
    /// debug-build smoke test drag a header like a user.
    headers: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
    /// Where the name cell of each row was drawn (debug builds only).
    row_bounds: Rc<RefCell<HashMap<usize, Bounds<Pixels>>>>,
    /// Runs the actions of a project's right-click menu in the main window.
    pub row_actions: Option<RowActions>,
    /// The machines projects can be planned on, for the menu.
    pub machines: Option<Entity<MachinesView>>,
    pub no_rows: NoRows,
}

impl Default for ResultsTable {
    fn default() -> Self {
        ResultsTable {
            rows: Vec::new(),
            sort: DEFAULT_SORT.0,
            descending: DEFAULT_SORT.1,
            order: ColumnOrder::new(COLUMNS.len()),
            hidden: Vec::new(),
            visible: (0..COLUMNS.len()).collect(),
            date_format: DateFormat::default(),
            fitted: HashMap::new(),
            dragged: HashMap::new(),
            copies: HashMap::new(),
            open_in_cam: Default::default(),
            several_systems: false,
            headers: Rc::default(),
            row_bounds: Rc::default(),
            row_actions: None,
            machines: None,
            no_rows: NoRows::default(),
        }
    }
}

impl ResultsTable {
    /// Mark the projects open in the CAM system called `system`.
    pub fn set_open_in_cam(&mut self, system: &'static str, ids: Vec<i64>) {
        self.open_in_cam = (system.into(), ids);
    }

    #[cfg(debug_assertions)]
    pub fn open_in_cam(&self) -> &[i64] {
        &self.open_in_cam.1
    }

    /// Hide the columns whose keys are in `hidden` (never the project name)
    /// and show dates in `date_format`.
    pub fn set_display(&mut self, hidden: &[String], date_format: DateFormat) {
        self.hidden = hidden.to_vec();
        self.update_visible();
        self.date_format = date_format;
        self.fit();
    }

    /// Show the columns in a saved order (keys); the project name stays first.
    pub fn set_column_order(&mut self, saved: &[String]) {
        let mut saved: Vec<String> = saved.iter().filter(|k| *k != "name").cloned().collect();
        saved.insert(0, "name".into());
        self.order = ColumnOrder::from_keys(&column_keys(), &saved);
        self.update_visible();
    }

    /// The column order as keys, for saving.
    pub fn column_order(&self) -> Vec<String> {
        self.order.keys(&column_keys())
    }

    fn is_shown(hidden: &[String], ix: usize) -> bool {
        let key = COLUMNS[ix].key;
        key == "name" || !hidden.iter().any(|h| h == key)
    }

    fn update_visible(&mut self) {
        let hidden = &self.hidden;
        self.visible = self.order.shown(|ix| Self::is_shown(hidden, ix));
    }

    /// Where the header of column `key` was last drawn.
    #[cfg(debug_assertions)]
    pub fn header_bounds(&self, key: &str) -> Option<Bounds<Pixels>> {
        self.headers.borrow().get(key).copied()
    }

    /// Where the name cell of row `ix` was last drawn (debug builds).
    #[cfg(debug_assertions)]
    pub fn row_bounds(&self, ix: usize) -> Option<Bounds<Pixels>> {
        self.row_bounds.borrow().get(&ix).copied()
    }

    /// Move the shown column `from` to `to`, as its header was dragged.
    pub fn move_shown_column(&mut self, from: usize, to: usize) {
        let hidden = &self.hidden;
        self.order
            .move_shown(from, to, |ix| Self::is_shown(hidden, ix));
        self.update_visible();
    }

    /// Keys of the shown columns, in order.
    #[cfg(debug_assertions)]
    pub fn shown_keys(&self) -> Vec<&'static str> {
        self.visible.iter().map(|&ix| COLUMNS[ix].key).collect()
    }

    #[cfg(debug_assertions)]
    pub fn column_count(&self) -> usize {
        self.visible.len()
    }

    /// The text of a cell, for checks.
    #[cfg(debug_assertions)]
    pub fn cell_text(&self, row: usize, key: &str) -> Option<String> {
        let col = self.visible.iter().position(|&i| COLUMNS[i].key == key)?;
        Some(self.cell(self.rows.get(row)?, col).to_string())
    }

    /// Replace the rows (already ordered by the database).
    pub fn set_rows(&mut self, rows: Vec<ProjectRow>) {
        self.rows = rows;
        self.copies = copies(&self.rows);
        self.several_systems = self.rows.windows(2).any(|w| w[0].system != w[1].system);
        self.fit();
    }

    /// Fit every column to its title and its widest cell, within its range.
    fn fit(&mut self) {
        // Approximate advance of the table's text, and the cell padding.
        const CHAR: f32 = 7.4;
        const PADDING: f32 = 26.;
        const SORT_ICON: f32 = 18.;
        for (ix, def) in COLUMNS.iter().enumerate() {
            let widest = self
                .rows
                .iter()
                .map(|row| {
                    let text = text_width(&self.text(row, ix), CHAR);
                    let badge = if def.key == "name" && self.copies.contains_key(&row.id) {
                        BADGE
                    } else {
                        0.
                    };
                    text + badge
                })
                .fold(0., f32::max);
            let title = text_width(def.name, CHAR) + SORT_ICON;
            let (min, max) = def.width;
            self.fitted
                .insert(def.key, (widest.max(title) + PADDING).clamp(min, max));
        }
    }

    fn width(&self, def: &ColumnDef) -> f32 {
        self.dragged
            .get(def.key)
            .or_else(|| self.fitted.get(def.key))
            .copied()
            .unwrap_or(def.width.0)
    }

    /// Keep the widths the user dragged (the table reports every column's
    /// width after a change; unchanged ones are not taken as dragged).
    pub fn remember_widths(&mut self, widths: &[Pixels]) {
        for (col, width) in widths.iter().enumerate() {
            let Some(def) = self.visible.get(col).map(|&i| &COLUMNS[i]) else {
                continue;
            };
            let width = f32::from(*width);
            if (width - self.width(def)).abs() > 1. {
                self.dragged.insert(def.key, width);
            }
        }
    }

    /// Width of a shown column, for checks.
    #[cfg(debug_assertions)]
    pub fn column_width(&self, key: &str) -> Option<f32> {
        self.visible
            .iter()
            .map(|&i| &COLUMNS[i])
            .find(|c| c.key == key)
            .map(|c| self.width(c))
    }

    /// Whether a project is marked as a copy: (newest, count).
    #[cfg(debug_assertions)]
    pub fn copy_of(&self, id: i64) -> Option<(bool, usize)> {
        self.copies.get(&id).copied()
    }

    pub fn row(&self, ix: usize) -> Option<&ProjectRow> {
        self.rows.get(ix)
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn position(&self, id: i64) -> Option<usize> {
        self.rows.iter().position(|r| r.id == id)
    }

    /// Current sort column and direction, to be used for the next query.
    pub fn sort(&self) -> (SortColumn, bool) {
        (self.sort, self.descending)
    }

    fn sort_rows(&mut self) {
        let (key, descending) = (self.sort, self.descending);
        self.rows.sort_by(|a, b| {
            let order = compare(a, b, key);
            let order = if descending { order.reverse() } else { order };
            order.then(a.id.cmp(&b.id))
        });
    }

    fn cell(&self, row: &ProjectRow, col: usize) -> SharedString {
        match self.visible.get(col) {
            Some(&ix) => self.text(row, ix),
            None => SharedString::default(),
        }
    }

    /// The CAM system's version, with its name only when the rows are of
    /// several; for a file of no system its kind (`NC file`).
    fn version(&self, row: &ProjectRow) -> String {
        if row.is_plain_file() {
            return row.cam_version.clone();
        }
        let name = ADAPTERS.by_id(&row.system).map_or("", |a| a.name());
        let version = short_version(&row.cam_version, name);
        if self.several_systems {
            format!("{name} {version}").trim().to_string()
        } else {
            version
        }
    }

    /// Text of column `COLUMNS[ix]`.
    fn text(&self, row: &ProjectRow, ix: usize) -> SharedString {
        match COLUMNS[ix].key {
            "name" => row.project_name.clone().into(),
            "folder" => folder(&row.file_path).into(),
            "machine" => row.machine.clone().into(),
            "version" => self.version(row).into(),
            "axes" => match row.axes {
                Some(axes) => axes.to_string().into(),
                None if row.is_plain_file() => SharedString::default(),
                None => "?".into(),
            },
            "ops" => row
                .total_operations
                .map_or_default(|n| n.to_string())
                .into(),
            "size" => human_size(row.file_size.max(0).cast_unsigned()).into(),
            "modified" => self.date_format.format(&row.modified_date).into(),
            "customer" => row.customer.clone().into(),
            "post" => row.post_processor.clone().into(),
            "material" => row.material.clone().into(),
            _ => SharedString::default(),
        }
    }

    /// Column index of a sort key (for programmatic sorting).
    #[cfg(debug_assertions)]
    pub fn column_of(&self, sort: SortColumn) -> Option<usize> {
        self.visible.iter().position(|&i| COLUMNS[i].sort == sort)
    }
}

/// The two folders above a project: `D:\jobs\nasa\x.prz` -> `jobs\nasa`.
pub(crate) fn folder(path: &str) -> String {
    let mut parts = path.rsplit(['\\', '/']).skip(1).filter(|p| !p.is_empty());
    match (parts.next(), parts.next()) {
        (Some(parent), Some(grand)) if !grand.ends_with(':') => format!("{grand}\\{parent}"),
        (Some(parent), _) => parent.to_string(),
        _ => String::new(),
    }
}

/// Width of the copy badge after a project name.
const BADGE: f32 = 84.;

/// Same-named projects (case aside): for each, whether it is the most
/// recently modified of its name, and how many share the name.
fn copies(rows: &[ProjectRow]) -> HashMap<i64, (bool, usize)> {
    let mut by_name: HashMap<String, Vec<&ProjectRow>> = HashMap::new();
    for row in rows {
        by_name
            .entry(row.project_name.trim().to_lowercase())
            .or_default()
            .push(row);
    }
    let mut copies = HashMap::new();
    for group in by_name.values().filter(|g| g.len() > 1) {
        let newest = group
            .iter()
            .max_by(|a, b| a.modified_date.cmp(&b.modified_date).then(a.id.cmp(&b.id)))
            .map(|r| r.id);
        for row in group {
            copies.insert(row.id, (Some(row.id) == newest, group.len()));
        }
    }
    copies
}

/// `SolidCAM 2024SP3 HF1 Build : 157219` -> `2024SP3 HF1`, `system` being the
/// CAM system's name.
pub(crate) fn short_version(version: &str, system: &str) -> String {
    let v = version.strip_prefix(system).unwrap_or(version).trim();
    v.split(" Build").next().unwrap_or(v).trim().to_string()
}

fn compare(a: &ProjectRow, b: &ProjectRow, key: SortColumn) -> Ordering {
    match key {
        SortColumn::ProjectName => a.project_name.cmp(&b.project_name),
        SortColumn::Customer => a.customer.cmp(&b.customer),
        SortColumn::CamVersion => a.cam_version.cmp(&b.cam_version),
        SortColumn::Machine => a.machine.cmp(&b.machine),
        SortColumn::PostProcessor => a.post_processor.cmp(&b.post_processor),
        SortColumn::Material => a.material.cmp(&b.material),
        SortColumn::RawStockType => a.raw_stock_type.cmp(&b.raw_stock_type),
        SortColumn::TotalOperations => a.total_operations.cmp(&b.total_operations),
        SortColumn::Axes => a.axes.cmp(&b.axes),
        SortColumn::Has5Axis => a.has_5axis.cmp(&b.has_5axis),
        SortColumn::IsCompressed => a.is_compressed.cmp(&b.is_compressed),
        SortColumn::FileSize => a.file_size.cmp(&b.file_size),
        SortColumn::ModifiedDate => a.modified_date.cmp(&b.modified_date),
        SortColumn::FilePath | SortColumn::FileName => a.file_path.cmp(&b.file_path),
        SortColumn::Id | SortColumn::CreatedAt | SortColumn::UpdatedAt => a.id.cmp(&b.id),
    }
}

/// The part of a row's menu that carries the row's values: planning it, looking
/// for projects like it, and reading it again.
fn row_actions_menu(
    menu: PopupMenu,
    row: &ProjectRow,
    machines: &[Machine],
    run: &RowActions,
) -> PopupMenu {
    let item = |label: String, icon: IconName, action: RowAction| {
        let run = Rc::clone(run);
        PopupMenuItem::new(label)
            .icon(Icon::new(icon))
            .on_click(move |_, window, cx| run(action.clone(), window, cx))
    };
    let mut menu = menu.separator();
    for machine in machines.iter().filter(|m| m.takes(&row.machine)) {
        menu = menu.item(item(
            format!("Plan on {}", short(&machine.name, 36)),
            IconName::Factory,
            RowAction::Plan(row.id, Some(machine.id)),
        ));
    }
    menu = menu
        .item(item(
            "Plan on a machine…".to_string(),
            IconName::Factory,
            RowAction::Plan(row.id, None),
        ))
        .separator();
    for (kind, what, value) in [
        (FilterKind::Machine, "machine", &row.machine),
        (FilterKind::Customer, "customer", &row.customer),
        (FilterKind::Material, "material", &row.material),
    ] {
        if !value.trim().is_empty() {
            menu = menu.item(item(
                format!("Only {what} {}", short(value, 36)),
                IconName::ListFilter,
                RowAction::Filter(kind, value.clone()),
            ));
        }
    }
    menu.item(item(
        format!("Projects named {}", short(&row.project_name, 36)),
        IconName::Search,
        RowAction::FindName(row.project_name.clone()),
    ))
    .separator()
    .item(item(
        "Read the project again".to_string(),
        IconName::RefreshCw,
        RowAction::Reread(row.id),
    ))
}

/// The right-click menu of the header of column `key`: hide it, or choose the
/// columns to show.
fn columns_menu(
    menu: PopupMenu,
    key: &'static str,
    hidden: &[String],
    actions: Option<&RowActions>,
) -> PopupMenu {
    let item = |label: String, hide: Vec<String>| {
        let actions = actions.cloned();
        PopupMenuItem::new(label).on_click(move |_, window, cx| {
            if let Some(run) = &actions {
                run(RowAction::HideColumns(hide.clone()), window, cx);
            }
        })
    };
    let with = |key: &str| {
        let mut hide = hidden.to_vec();
        hide.push(key.to_string());
        hide
    };
    let without = |key: &str| hidden.iter().filter(|h| *h != key).cloned().collect();
    let mut menu = menu;
    if let Some((_, name)) = OPTIONAL_COLUMNS.iter().find(|(k, _)| *k == key) {
        menu = menu
            .item(item(format!("Hide {name}"), with(key)).icon(Icon::new(IconName::EyeOff)))
            .separator();
    }
    for (key, name) in OPTIONAL_COLUMNS {
        let shown = !hidden.iter().any(|h| h == key);
        let hide = if shown { with(key) } else { without(key) };
        menu = menu.item(item(name.to_string(), hide).checked(shown));
    }
    menu.separator()
        .item(item("Show all columns".to_string(), Vec::new()).disabled(hidden.is_empty()))
        .menu("Reset column order", Box::new(ResetColumnOrder))
}

impl TableDelegate for ResultsTable {
    fn columns_count(&self, _: &App) -> usize {
        self.visible.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    /// An empty table says what to do about it.
    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let button = |label: &'static str, action: Box<dyn Action>| {
            Button::new(label)
                .label(label)
                .small()
                .on_click(move |_, window, cx| window.dispatch_action(action.boxed_clone(), cx))
        };
        let (title, text, buttons) = match self.no_rows {
            NoRows::NoFolders => (
                "Where are your projects?",
                format!(
                    "Add the folder that holds your jobs. Everything below it is searched for {} \
                     projects, and for other files of your choice.",
                    ADAPTERS.names().join(", ")
                ),
                vec![button("Add folder…", Box::new(AddFolder)).primary()],
            ),
            NoRows::NoProjects => (
                "No projects in your folders",
                format!(
                    "If your jobs are not {} projects but other files, such as NC programs, \
                     drawings or models, choose which.",
                    ADAPTERS.names().join(", ")
                ),
                vec![
                    button("Choose files…", Box::new(OpenSettings)).primary(),
                    button("Look again", Box::new(Refresh)),
                ],
            ),
            NoRows::Scanning => ("Looking for projects…", String::new(), Vec::new()),
            NoRows::NoMatch => (
                "No project matches",
                "Try fewer words, or take a filter away.".to_string(),
                vec![button("Show all projects", Box::new(ClearSearch))],
            ),
        };
        v_flex()
            .size_full()
            .items_center()
            .pt(px(120.))
            .gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(
                div()
                    .max_w(px(380.))
                    .text_center()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(text),
            )
            .child(h_flex().gap_2().pt_2().children(buttons))
    }

    /// The selection stays on its project when the rows are sorted.
    fn row_key(&self, row_ix: usize, _: &App) -> Option<SelectionKey> {
        Some((self.rows.get(row_ix)?.id.cast_unsigned()).into())
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        let def = &COLUMNS[self.visible[col_ix]];
        let mut column = Column::new(def.key, def.name)
            .width(px(self.width(def)))
            .sortable();
        if def.numeric {
            column = column.text_right();
        }
        // The project name stays in view while the table scrolls sideways
        // (and so stays first: pinned columns do not move).
        if def.key == "name" {
            column = column.fixed_left();
        }
        if def.sort == self.sort {
            column = if self.descending {
                column.descending()
            } else {
                column.ascending()
            };
        }
        column
    }

    fn render_th(
        &mut self,
        col_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let column = self.column(col_ix, cx);
        let headers = Rc::clone(&self.headers);
        let key = COLUMNS[self.visible[col_ix]].key;
        let hidden = self.hidden.clone();
        let actions = self.row_actions.clone();
        div()
            .w_full()
            .relative()
            .child(column.name)
            .child(
                canvas(
                    move |bounds, _, _| {
                        headers.borrow_mut().insert(key, bounds);
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            // Over the whole header, its padding and sort icon included.
            .child(
                div()
                    .absolute()
                    .top(px(-10.))
                    .bottom(px(-10.))
                    .left(px(-8.))
                    .right(px(-26.))
                    .child(div().id(("columns-menu", col_ix)).size_full().context_menu(
                        move |menu, _, _| columns_menu(menu, key, &hidden, actions.as_ref()),
                    )),
            )
    }

    fn move_column(
        &mut self,
        col_ix: usize,
        to_ix: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) {
        self.move_shown_column(col_ix, to_ix);
    }

    fn perform_sort(
        &mut self,
        col_ix: usize,
        sort: ColumnSort,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        if sort == ColumnSort::Default {
            // The table marks no header now: have it mark the default one.
            let table = cx.weak_entity();
            window.defer(cx, move |_, cx| {
                let _ = table.update(cx, TableState::refresh);
            });
        }
        (self.sort, self.descending) = match sort {
            ColumnSort::Default => DEFAULT_SORT,
            ColumnSort::Ascending => (COLUMNS[self.visible[col_ix]].sort, false),
            ColumnSort::Descending => (COLUMNS[self.visible[col_ix]].sort, true),
        };
        self.sort_rows();
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let Some(row) = self.rows.get(row_ix) else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let text = self.cell(row, col_ix);
        match self.visible.get(col_ix).map(|&i| COLUMNS[i].key) {
            // The name, marked when other projects have it too.
            Some("name") => h_flex()
                .w_full()
                .gap_1p5()
                .overflow_hidden()
                // Where the row was drawn, for the debug-build smoke test.
                .when(cfg!(debug_assertions), |d| {
                    let rows = Rc::clone(&self.row_bounds);
                    d.relative().child(
                        canvas(
                            move |bounds, _, _| {
                                rows.borrow_mut().insert(row_ix, bounds);
                            },
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                    )
                })
                .when(!row.error.is_empty(), |d| d.text_color(theme.danger))
                .child(div().min_w_0().truncate().child(text))
                .when(self.open_in_cam.1.contains(&row.id), |d| {
                    d.child(
                        h_flex()
                            .flex_none()
                            .gap_1()
                            .px_1p5()
                            .rounded_sm()
                            .text_xs()
                            .bg(theme.primary)
                            .text_color(theme.primary_foreground)
                            .child(Icon::new(IconName::Layers).xsmall())
                            .child(format!("in {}", self.open_in_cam.0)),
                    )
                })
                .when_some(self.copies.get(&row.id), |d, &(newest, count)| {
                    d.child(
                        div()
                            .flex_none()
                            .px_1p5()
                            .rounded_sm()
                            .text_xs()
                            .border_1()
                            .border_color(theme.border)
                            .text_color(theme.muted_foreground)
                            .when(newest, |b| {
                                b.bg(theme.secondary).text_color(theme.foreground)
                            })
                            .child(if newest {
                                format!("newest of {count}")
                            } else {
                                "older copy".to_string()
                            }),
                    )
                })
                .into_any_element(),
            // Paths keep their start and their end: the part that tells
            // copies apart is often in the middle.
            Some("folder") => div()
                .w_full()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis_middle()
                .child(text)
                .into_any_element(),
            _ => div().w_full().truncate().child(text).into_any_element(),
        }
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        self.rows.get(row_ix).map(|r| self.cell(r, col_ix))
    }

    /// The workspace selects the right-clicked row first, so the actions
    /// with a shortcut apply to it; the others carry the row's values.
    fn context_menu(
        &mut self,
        row_ix: usize,
        menu: PopupMenu,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let Some(row) = self.rows.get(row_ix).cloned() else {
            return menu;
        };
        let name = row.project_name.clone();
        let cells: Vec<String> = (0..self.visible.len())
            .map(|col| self.cell(&row, col).to_string())
            .collect();
        let row_text = tsv([cells]);
        let mut menu = menu
            .menu_with_icon(
                "Open",
                Icon::new(IconName::ExternalLink),
                Box::new(OpenProject),
            )
            .menu_with_icon(
                "Show in Explorer",
                Icon::new(IconName::FolderOpen),
                Box::new(RevealProject),
            )
            .separator()
            .item(
                PopupMenuItem::new("Copy name")
                    .icon(Icon::new(IconName::Copy))
                    .on_click({
                        let name = name.clone();
                        move |_, window, cx| copy(name.clone(), "Name copied", window, cx)
                    }),
            )
            .menu_with_icon("Copy path", Icon::new(IconName::Copy), Box::new(CopyPath))
            .item(
                PopupMenuItem::new("Copy row")
                    .icon(Icon::new(IconName::ClipboardList))
                    .on_click(move |_, window, cx| {
                        copy(
                            row_text.clone(),
                            "Row copied: paste it into a spreadsheet",
                            window,
                            cx,
                        );
                    }),
            );
        // No tools are read from a file of no CAM system.
        if !row.is_plain_file() {
            menu = menu
                .separator()
                .menu_with_icon(
                    "Tool sheet (PDF)",
                    Icon::new(IconName::ClipboardList),
                    Box::new(ToolSheet),
                )
                .menu_with_icon(
                    "Tool sheet without operations",
                    Icon::new(IconName::ClipboardList),
                    Box::new(ToolSheetWithoutOperations),
                )
                .menu_with_icon(
                    "Add to tool comparison",
                    Icon::new(IconName::Columns2),
                    Box::new(AddToCompare),
                );
        }
        match &self.row_actions {
            Some(run) => {
                let plan = self.machines.as_ref().map(|m| m.read(cx).plan());
                let machines = plan.as_ref().map_or(&[][..], |plan| &plan.machines);
                row_actions_menu(menu, &row, machines, run)
            }
            None => menu,
        }
    }
}

#[cfg(test)]
mod tests {
    use cam_db::ProjectRow;
    use cam_db::search::SortColumn;

    use super::{COLUMNS, OPTIONAL_COLUMNS, ResultsTable, folder, short_version};
    use crate::settings::DateFormat;

    #[test]
    fn optional_columns_match_the_table() {
        let keys: Vec<(&str, &str)> = COLUMNS[1..].iter().map(|c| (c.key, c.name)).collect();
        assert_eq!(keys, OPTIONAL_COLUMNS);
        assert_eq!(COLUMNS[0].key, "name");
    }

    #[test]
    fn menu_labels_are_short() {
        assert_eq!(super::short("HAAS 5X", 36), "HAAS 5X");
        assert_eq!(
            super::short("Free Machining Steels_100BHN-62HRB", 20),
            "Free Machining Stee…"
        );
    }

    #[test]
    fn hidden_columns_and_date_format() {
        let mut t = ResultsTable::default();
        t.set_rows(vec![ProjectRow {
            id: 1,
            project_name: "p".into(),
            machine: "HAAS".into(),
            modified_date: "2024-05-31T14:30:00".into(),
            ..ProjectRow::default()
        }]);
        assert_eq!(t.column_count(), COLUMNS.len());
        t.set_display(
            &["folder".into(), "post".into(), "name".into()],
            DateFormat::Dmy,
        );
        assert_eq!(t.column_count(), COLUMNS.len() - 2, "the name stays");
        assert_eq!(t.cell_text(0, "folder"), None);
        assert_eq!(t.cell_text(0, "machine").as_deref(), Some("HAAS"));
        assert_eq!(
            t.cell_text(0, "modified").as_deref(),
            Some("31.05.2024 14:30")
        );
        assert_eq!(t.column_of(SortColumn::Machine), Some(1));
    }

    /// A dragged header takes its cells, its sort key and its width along,
    /// the order survives hiding columns and is saved by key.
    #[test]
    fn moved_columns_keep_their_cells() {
        let mut t = ResultsTable::default();
        t.set_rows(vec![ProjectRow {
            id: 1,
            project_name: "p".into(),
            machine: "HAAS".into(),
            file_size: 2048,
            ..ProjectRow::default()
        }]);
        let size = t.shown_keys().iter().position(|k| *k == "size").unwrap();
        t.move_shown_column(size, 1);
        assert_eq!(t.shown_keys()[..3], ["name", "size", "folder"]);
        let row = &t.rows[0];
        assert_eq!(t.cell(row, 1), "2.0 KB", "the cells moved with the header");
        assert_eq!(t.column_of(SortColumn::FileSize), Some(1));

        t.set_display(&["folder".into()], DateFormat::Iso);
        assert_eq!(t.shown_keys()[..3], ["name", "size", "machine"]);
        let saved = t.column_order();
        assert_eq!(saved[..3], ["name", "size", "folder"]);

        let mut fresh = ResultsTable::default();
        fresh.set_column_order(&saved);
        assert_eq!(fresh.column_order(), saved);
        // The name stays first, whatever was saved.
        fresh.set_column_order(&["size".into(), "name".into()]);
        assert_eq!(fresh.shown_keys()[..2], ["name", "size"]);
    }

    fn project(id: i64, name: &str, modified: &str) -> ProjectRow {
        ProjectRow {
            id,
            project_name: name.into(),
            modified_date: modified.into(),
            machine: "HAAS".into(),
            ..ProjectRow::default()
        }
    }

    #[test]
    fn copies_are_marked_newest_first() {
        let mut t = ResultsTable::default();
        t.set_rows(vec![
            project(1, "ABC-C", "2024-01-01T00:00:00"),
            project(2, "abc-c ", "2024-03-01T00:00:00"),
            project(3, "ABC-C", "2023-12-01T00:00:00"),
            project(4, "S10", "2024-01-01T00:00:00"),
        ]);
        assert_eq!(
            t.copy_of(2),
            Some((true, 3)),
            "the latest, case and spaces aside"
        );
        assert_eq!(t.copy_of(1), Some((false, 3)));
        assert_eq!(t.copy_of(3), Some((false, 3)));
        assert_eq!(t.copy_of(4), None, "a unique name has no mark");
    }

    #[test]
    fn widths_fit_and_dragged_ones_stay() {
        let mut t = ResultsTable::default();
        t.set_rows(vec![project(1, "P", "2024-01-01T00:00:00")]);
        let narrow = t.column_width("name").unwrap();
        assert_eq!(narrow, 120., "short names: the smallest width");
        t.set_rows(vec![project(1, &"N".repeat(80), "2024-01-01T00:00:00")]);
        assert_eq!(
            t.column_width("name"),
            Some(260.),
            "long names: the largest"
        );
        let machine = t.column_width("machine").unwrap();
        assert!((90.0..=200.).contains(&machine));
        // The table reports every width; only the changed one is dragged.
        let widths: Vec<_> = super::COLUMNS
            .iter()
            .map(|c| gpui_kit::px(t.column_width(c.key).unwrap()))
            .collect();
        let mut dragged = widths.clone();
        dragged[2] = gpui_kit::px(333.);
        t.remember_widths(&dragged);
        t.set_rows(vec![project(1, "P", "2024-01-01T00:00:00")]);
        assert_eq!(t.column_width("machine"), Some(333.), "kept over the fit");
        assert_eq!(
            t.column_width("name"),
            Some(120.),
            "the others are fitted again"
        );
    }

    #[test]
    fn folder_column() {
        assert_eq!(folder(r"D:\jobs\nasa\x.prz"), r"jobs\nasa");
        assert_eq!(folder(r"D:\jobs\x.prz"), "jobs");
        assert_eq!(folder("D:/a/b/c/proj"), r"b\c");
        assert_eq!(folder("x.prz"), "");
    }

    fn row(id: i64, name: &str, size: i64) -> ProjectRow {
        ProjectRow {
            id,
            project_name: name.into(),
            file_size: size,
            ..ProjectRow::default()
        }
    }

    #[test]
    fn the_latest_projects_come_first() {
        let t = ResultsTable::default();
        assert_eq!(t.sort(), (SortColumn::ModifiedDate, true));
    }

    #[test]
    fn sorting_matches_the_database_order() {
        let mut t = ResultsTable::default();
        t.set_rows(vec![row(1, "b", 10), row(2, "a", 30), row(3, "a", 20)]);
        (t.sort, t.descending) = (SortColumn::FileSize, true);
        t.sort_rows();
        assert_eq!(t.rows.iter().map(|r| r.id).collect::<Vec<_>>(), [2, 3, 1]);
        (t.sort, t.descending) = (SortColumn::ProjectName, false);
        t.sort_rows();
        assert_eq!(
            t.rows.iter().map(|r| r.id).collect::<Vec<_>>(),
            [2, 3, 1],
            "ties by id"
        );
        assert_eq!(t.position(1), Some(2));
    }

    #[test]
    fn version_is_shortened() {
        assert_eq!(
            short_version("SolidCAM 2024SP3 HF1 Build : 157219", "SolidCAM"),
            "2024SP3 HF1"
        );
        assert_eq!(short_version("", "SolidCAM"), "");
        assert_eq!(short_version("7.1", ""), "7.1");
    }
}
