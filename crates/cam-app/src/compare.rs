//! Tool comparison window: the tools of several projects side by side.
//!
//! Two views of the same tools:
//! - **By pocket**: one row per tool number with the tool each project loads
//!   there; a cell that differs from what most projects load is marked.
//! - **By tool**: one row per tool (diameter and name) with the pocket each
//!   project uses for it — what the jobs share and what is unique, even when
//!   the same tool sits in different pockets.
//!
//! Every row has a status (same, different, in N of M), rows can be narrowed
//! to differences or matches and searched, and the matrix exports to CSV.
//! Projects are added from the main window or from the window's own picker.
//! Tools show the drawing of their kind; right-clicking a cell or a project
//! card offers copying, a jump to the same tool or pocket in the other view,
//! and the project's actions (open, show, reorder, remove).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use cam_core::fmt::fmt_diameter;
use cam_core::text::collapse_whitespace;
use cam_core::tool_kind::ToolKind;
use cam_db::ToolRow;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableEvent, TableState};
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, Sizable, TitleBar, WindowExt, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, AppContext, Context, Div, Entity, FontWeight, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Render, SharedString, Stateful, Styled, Subscription, WeakEntity,
    Window, div, px,
};

use crate::ui::{Segment, text_width};

use crate::assets::tool_icon;
use crate::details::{copy, tsv};

// ── Data ──────────────────────────────────────────────────────────────────

/// A project as the comparison needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct CompareProject {
    pub id: i64,
    pub name: String,
    pub path: String,
    pub machine: String,
    pub tools: Vec<ToolRow>,
}

/// `(id, label)` of every indexed project.
pub type ListProjects = Rc<dyn Fn(&App) -> Vec<(i64, String)>>;
/// One indexed project with its tools.
pub type LoadProject = Rc<dyn Fn(i64, &App) -> Option<CompareProject>>;
/// Something the main window does with an indexed project; the window is
/// the one asking (the comparison window), for its notifications.
pub type ProjectAction = Rc<dyn Fn(i64, &mut Window, &mut App)>;

/// Where the window gets projects from: the main window's index.
#[derive(Clone)]
pub struct CompareSource {
    pub list: ListProjects,
    pub load: LoadProject,
    /// Open the project the way the settings say (SolidCAM, a program…).
    pub open: ProjectAction,
    /// Select the project in the main window and bring that window up.
    pub show: ProjectAction,
}

/// A tool across projects: kind, display diameter, display name, pockets
/// per project.
type ToolUse = (ToolKind, String, String, Vec<Vec<i64>>);

/// How rows are formed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Grouping {
    /// One row per tool number.
    #[default]
    Pocket,
    /// One row per tool (diameter and name).
    Tool,
}

/// Which rows are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Show {
    #[default]
    All,
    /// Rows that are not the same in every project.
    Different,
    Same,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowStatus {
    /// In every project, the same everywhere.
    Same,
    /// In every project, but not the same everywhere.
    Different,
    /// Missing from some projects.
    Partial { present: usize, total: usize },
}

impl RowStatus {
    fn label(self, grouping: Grouping) -> String {
        match (self, grouping) {
            (RowStatus::Same, Grouping::Pocket) => "Same".into(),
            (RowStatus::Same, Grouping::Tool) => "Same pocket".into(),
            (RowStatus::Different, Grouping::Pocket) => "Different".into(),
            (RowStatus::Different, Grouping::Tool) => "Other pockets".into(),
            (RowStatus::Partial { present, total }, _) => format!("In {present} of {total}"),
        }
    }
}

/// One project's entry in a row.
#[derive(Debug, Clone, PartialEq)]
pub struct Cell {
    /// `Ø12` (by pocket) or `T5` (by tool).
    pub main: String,
    /// Tool name (by pocket).
    pub detail: String,
    /// Kind of the tool (by pocket; by tool, the row has it).
    pub kind: ToolKind,
    /// Differs from what most projects have in this row.
    pub odd: bool,
    /// [`MatrixRow::key`] of the same entry in the other view: the tool's
    /// row (by pocket) or the pocket's row (by tool).
    pub link: String,
}

impl Cell {
    fn text(&self) -> String {
        format!("{} {}", self.main, self.detail).trim().to_string()
    }

    /// `query` (lower case) is in the text or names the tool's kind.
    fn matches(&self, query: &str) -> bool {
        self.text().to_lowercase().contains(query)
            || (self.kind != ToolKind::Other && self.kind.label().to_lowercase().contains(query))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MatrixRow {
    /// Identity of the row within its view (`T5`, or the tool's key).
    pub key: String,
    /// `T5` (by pocket) or `Ø12` (by tool).
    pub label: String,
    /// Tool name (by tool).
    pub detail: String,
    /// Kind of the tool (by tool).
    pub kind: Option<ToolKind>,
    pub cells: Vec<Option<Cell>>,
    pub status: RowStatus,
}

impl MatrixRow {
    fn title(&self) -> String {
        format!("{} {}", self.label, self.detail).trim().to_string()
    }

    /// `query` is in the row title, a cell, or a tool kind (`drill`).
    fn matches(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        query.is_empty()
            || self.title_matches(&query)
            || self.cells.iter().flatten().any(|c| c.matches(&query))
    }

    /// `query` (lower case) is in the row title or names the row's kind.
    fn title_matches(&self, query: &str) -> bool {
        self.title().to_lowercase().contains(query)
            || self
                .kind
                .is_some_and(|k| k != ToolKind::Other && k.label().to_lowercase().contains(query))
    }

    /// The row as text cells: title, status, then one per project.
    fn text_cells(&self, grouping: Grouping) -> Vec<String> {
        let mut cells = vec![self.title(), self.status.label(grouping)];
        cells.extend(
            self.cells
                .iter()
                .map(|c| c.as_ref().map_or_default(Cell::text)),
        );
        cells
    }
}

/// Tool name for display and matching: the name, else the type.
fn tool_name(tool: &ToolRow) -> String {
    let name = if tool.name.trim().is_empty() {
        &tool.tool_type
    } else {
        &tool.name
    };
    collapse_whitespace(name.trim())
}

/// Identity of a tool across projects: diameter to the micrometre and name.
#[expect(
    clippy::cast_possible_truncation,
    reason = "no tool is a million kilometres wide"
)]
fn tool_key(tool: &ToolRow) -> (i64, String) {
    let diameter = tool.diameter.map_or(-1, |d| (d * 1000.0).round() as i64);
    (diameter, tool_name(tool).to_uppercase())
}

/// [`tool_key`] as a [`MatrixRow::key`] of the by-tool view.
fn tool_row_key((diameter, name): &(i64, String)) -> String {
    format!("{diameter}|{name}")
}

fn kind(tool: &ToolRow) -> ToolKind {
    ToolKind::of(&tool.tool_type, &tool.name)
}

/// Status and odd cells of a row from per-project keys.
fn judge(keys: &[Option<String>]) -> (RowStatus, Vec<bool>) {
    let total = keys.len();
    let present: Vec<&String> = keys.iter().flatten().collect();
    let mut counts: HashMap<&String, usize> = HashMap::new();
    for key in &present {
        *counts.entry(key).or_default() += 1;
    }
    // The most common entry; ties go to the earliest project.
    let majority = present.iter().copied().max_by_key(|k| {
        (
            counts[k],
            std::cmp::Reverse(present.iter().position(|p| p == k)),
        )
    });
    let odd = keys
        .iter()
        .map(|k| k.as_ref().is_some_and(|k| Some(k) != majority))
        .collect();
    let status = if present.len() < total {
        RowStatus::Partial {
            present: present.len(),
            total,
        }
    } else if counts.len() <= 1 {
        RowStatus::Same
    } else {
        RowStatus::Different
    };
    (status, odd)
}

/// One row per tool number in any project, ascending.
pub fn by_pocket(projects: &[CompareProject]) -> Vec<MatrixRow> {
    let mut numbers: Vec<i64> = projects
        .iter()
        .flat_map(|p| p.tools.iter().map(|t| t.tool_number))
        .collect();
    numbers.sort_unstable();
    numbers.dedup();
    numbers
        .into_iter()
        .map(|number| {
            // Per project: the cell and the identity of what is loaded.
            let entries: Vec<Option<(Cell, String)>> = projects
                .iter()
                .map(|p| {
                    // A number used twice in one project (tool table and a
                    // program) shows both tools.
                    let mut tools: Vec<&ToolRow> =
                        p.tools.iter().filter(|t| t.tool_number == number).collect();
                    tools.dedup_by_key(|t| tool_key(t));
                    let first = tools.first()?;
                    let names: Vec<String> = tools.iter().map(|t| tool_name(t)).collect();
                    let identity = tools
                        .iter()
                        .map(|t| tool_row_key(&tool_key(t)))
                        .collect::<Vec<_>>()
                        .join("/");
                    let cell = Cell {
                        main: fmt_diameter(first.diameter),
                        detail: names.join(" / "),
                        kind: kind(first),
                        odd: false,
                        link: tool_row_key(&tool_key(first)),
                    };
                    Some((cell, identity))
                })
                .collect();
            let keys: Vec<Option<String>> = entries
                .iter()
                .map(|e| e.as_ref().map(|(_, k)| k.clone()))
                .collect();
            let (status, odd) = judge(&keys);
            MatrixRow {
                key: format!("T{number}"),
                label: format!("T{number}"),
                detail: String::new(),
                kind: None,
                cells: entries
                    .into_iter()
                    .zip(odd)
                    .map(|(entry, odd)| entry.map(|(cell, _)| Cell { odd, ..cell }))
                    .collect(),
                status,
            }
        })
        .collect()
}

/// One row per distinct tool, by diameter then name.
pub fn by_tool(projects: &[CompareProject]) -> Vec<MatrixRow> {
    let mut tools: BTreeMap<(i64, String), ToolUse> = BTreeMap::new();
    for (ix, project) in projects.iter().enumerate() {
        for tool in &project.tools {
            let entry = tools.entry(tool_key(tool)).or_insert_with(|| {
                (
                    kind(tool),
                    fmt_diameter(tool.diameter),
                    tool_name(tool),
                    vec![Vec::new(); projects.len()],
                )
            });
            entry.3[ix].push(tool.tool_number);
        }
    }
    tools
        .into_iter()
        .map(|(key, (kind, diameter, name, pockets))| {
            let pockets: Vec<Vec<i64>> = pockets
                .into_iter()
                .map(|mut p| {
                    p.sort_unstable();
                    p.dedup();
                    p
                })
                .collect();
            let keys: Vec<Option<String>> = pockets
                .iter()
                .map(|p| {
                    (!p.is_empty()).then(|| {
                        p.iter()
                            .map(|n| format!("T{n}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                })
                .collect();
            let (status, odd) = judge(&keys);
            MatrixRow {
                key: tool_row_key(&key),
                label: diameter,
                detail: name,
                kind: Some(kind),
                cells: keys
                    .into_iter()
                    .zip(odd)
                    .zip(&pockets)
                    .map(|((main, odd), pockets)| {
                        main.map(|main| Cell {
                            main,
                            detail: String::new(),
                            kind,
                            odd,
                            link: pockets.first().map_or_default(|n| format!("T{n}")),
                        })
                    })
                    .collect(),
                status,
            }
        })
        .collect()
}

/// Column titles: project names, with the machine (or else the folder)
/// added where two compared projects share a name, e.g. backup copies.
pub fn column_names(projects: &[CompareProject]) -> Vec<String> {
    projects
        .iter()
        .map(|p| {
            let twins: Vec<&CompareProject> =
                projects.iter().filter(|q| q.name == p.name).collect();
            if twins.len() == 1 {
                return p.name.clone();
            }
            let machine_is_unique = !p.machine.is_empty()
                && twins.iter().filter(|q| q.machine == p.machine).count() == 1;
            let hint = if machine_is_unique {
                p.machine.clone()
            } else {
                crate::results::folder(&p.path)
            };
            format!("{} · {hint}", p.name)
        })
        .collect()
}

/// Column widths fitted to the titles and to every row (not only the
/// shown ones, so filtering does not make the columns jump).
pub fn column_widths(titles: &[String], rows: &[MatrixRow], grouping: Grouping) -> Vec<f32> {
    // Approximate advance of the table's text, cell padding, tool drawing.
    const CHAR: f32 = 7.4;
    const PADDING: f32 = 30.;
    const ICON: f32 = 22.;
    let chars = |s: &str| text_width(s, CHAR);
    let label = match grouping {
        Grouping::Pocket => 64.,
        Grouping::Tool => {
            let widest = rows.iter().map(|r| chars(&r.title())).fold(0., f32::max);
            (widest + ICON + PADDING).clamp(200., 360.)
        }
    };
    let (icon, range) = match grouping {
        Grouping::Pocket => (ICON, 140.0..=340.),
        Grouping::Tool => (0., 110.0..=240.),
    };
    let projects = titles.iter().enumerate().map(|(ix, title)| {
        let widest = rows
            .iter()
            .filter_map(|r| r.cells.get(ix).cloned().flatten())
            .map(|c| chars(&c.text()) + icon)
            .fold(0., f32::max);
        (widest.max(chars(title)) + PADDING).clamp(*range.start(), *range.end())
    });
    [label, 120.].into_iter().chain(projects).collect()
}

/// Rows of `grouping`, before filtering.
pub fn matrix(projects: &[CompareProject], grouping: Grouping) -> Vec<MatrixRow> {
    match grouping {
        Grouping::Pocket => by_pocket(projects),
        Grouping::Tool => by_tool(projects),
    }
}

/// Rows that pass `show` and contain `query`.
pub fn filter(rows: &[MatrixRow], show: Show, query: &str) -> Vec<MatrixRow> {
    rows.iter()
        .filter(|r| match show {
            Show::All => true,
            Show::Different => r.status != RowStatus::Same,
            Show::Same => r.status == RowStatus::Same,
        })
        .filter(|r| r.matches(query))
        .cloned()
        .collect()
}

/// Row counts: (all, different, same).
pub fn counts(rows: &[MatrixRow]) -> (usize, usize, usize) {
    let same = rows.iter().filter(|r| r.status == RowStatus::Same).count();
    (rows.len(), rows.len() - same, same)
}

/// The header and the rows as text cells.
pub fn matrix_lines(names: &[String], rows: &[MatrixRow], grouping: Grouping) -> Vec<Vec<String>> {
    let first = match grouping {
        Grouping::Pocket => "Pocket",
        Grouping::Tool => "Tool",
    };
    let header: Vec<String> = [first.to_string(), "Status".to_string()]
        .into_iter()
        .chain(names.iter().cloned())
        .collect();
    std::iter::once(header)
        .chain(rows.iter().map(|r| r.text_cells(grouping)))
        .collect()
}

/// The rows as CSV (UTF-8 with BOM for Excel, `\r\n` line ends).
pub fn matrix_csv(names: &[String], rows: &[MatrixRow], grouping: Grouping) -> String {
    let field = |s: &String| {
        if s.contains([',', '"', '\n', '\r']) {
            format!("\"{}\"", s.replace('"', "\"\""))
        } else {
            s.clone()
        }
    };
    let mut out = String::from("\u{feff}");
    for line in matrix_lines(names, rows, grouping) {
        out.push_str(&line.iter().map(field).collect::<Vec<_>>().join(","));
        out.push_str("\r\n");
    }
    out
}

// ── Menus ─────────────────────────────────────────────────────────────────

/// A compared project as a column and a card.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnProject {
    pub id: i64,
    /// Column title ([`column_names`]).
    pub title: String,
    pub path: String,
}

/// What the project menus act through.
#[derive(Clone)]
struct MenuTarget {
    view: WeakEntity<CompareView>,
    source: CompareSource,
}

fn menu_item(
    label: impl Into<SharedString>,
    icon: IconName,
    handler: impl Fn(&mut Window, &mut App) + 'static,
) -> PopupMenuItem {
    PopupMenuItem::new(label)
        .icon(Icon::new(icon))
        .on_click(move |_, window, cx| handler(window, cx))
}

/// Show `path` in Explorer, or say it is gone.
fn reveal(path: &str, window: &mut Window, cx: &mut App) {
    let path = PathBuf::from(path);
    if path.exists() {
        cx.reveal_path(&path);
    } else {
        window.push_notification(
            Notification::error(format!("Not found: {}", path.display())),
            cx,
        );
    }
}

/// The actions on one compared project (column `position` of `count`).
fn project_menu(
    menu: PopupMenu,
    project: &ColumnProject,
    position: usize,
    count: usize,
    target: &MenuTarget,
) -> PopupMenu {
    let id = project.id;
    let (open, show) = (
        Rc::clone(&target.source.open),
        Rc::clone(&target.source.show),
    );
    let (path, path_copy) = (project.path.clone(), project.path.clone());
    let (left, right, remove) = (
        target.view.clone(),
        target.view.clone(),
        target.view.clone(),
    );
    // Menus do not wrap or cut their labels: keep the title within the width.
    let title = match cam_core::text::truncate_chars(&project.title, 48) {
        short if short.len() < project.title.len() => format!("{}…", short.trim_end()),
        _ => project.title.clone(),
    };
    menu.label(title)
        .item(menu_item(
            "Open",
            IconName::ExternalLink,
            move |window, cx| open(id, window, cx),
        ))
        .item(menu_item(
            "Show in main window",
            IconName::LocateFixed,
            move |window, cx| show(id, window, cx),
        ))
        .item(menu_item(
            "Show in Explorer",
            IconName::FolderOpen,
            move |window, cx| reveal(&path, window, cx),
        ))
        .item(menu_item("Copy path", IconName::Copy, move |window, cx| {
            copy(path_copy.clone(), "Path copied", window, cx);
        }))
        .separator()
        .item(
            menu_item("Move left", IconName::ArrowLeft, move |_, cx| {
                let _ = left.update(cx, |v, cx| v.move_project(id, -1, cx));
            })
            .disabled(position == 0),
        )
        .item(
            menu_item("Move right", IconName::ArrowRight, move |_, cx| {
                let _ = right.update(cx, |v, cx| v.move_project(id, 1, cx));
            })
            .disabled(position + 1 >= count),
        )
        .item(menu_item(
            "Remove from comparison",
            IconName::X,
            move |_, cx| {
                let _ = remove.update(cx, |v, cx| v.remove(id, cx));
            },
        ))
}

// ── Table ─────────────────────────────────────────────────────────────────

/// The table column under the last right-click (set by the cell before the
/// menu is built, cleared by the row so a click on padding is not stale).
type ClickedColumn = Rc<std::cell::Cell<Option<usize>>>;

#[derive(Default)]
pub struct CompareTable {
    grouping: Grouping,
    projects: Vec<ColumnProject>,
    rows: Vec<MatrixRow>,
    /// Per column, from [`column_widths`].
    widths: Vec<f32>,
    /// The filter text, lower case: cells it is not in are dimmed in rows
    /// that matched through another cell.
    query: String,
    target: Option<MenuTarget>,
    clicked: ClickedColumn,
}

impl CompareTable {
    fn text(&self, row_ix: usize, col_ix: usize) -> SharedString {
        let Some(row) = self.rows.get(row_ix) else {
            return SharedString::default();
        };
        match col_ix {
            0 => match row.kind {
                Some(kind) if kind != ToolKind::Other => {
                    format!("{} ({})", row.title(), kind.label()).into()
                }
                _ => row.title().into(),
            },
            1 => row.status.label(self.grouping).into(),
            _ => row
                .cells
                .get(col_ix - 2)
                .cloned()
                .flatten()
                .map_or_else(|| "—".into(), |c| c.text())
                .into(),
        }
    }

    fn names(&self) -> Vec<String> {
        self.projects.iter().map(|p| p.title.clone()).collect()
    }

    /// Move table column `from` to `to` (both project columns): the project,
    /// its width and its cell in every row.
    fn move_project_column(&mut self, from: usize, to: usize) {
        let (Some(from_p), Some(to_p)) = (from.checked_sub(2), to.checked_sub(2)) else {
            return;
        };
        if from_p >= self.projects.len() || to_p >= self.projects.len() || from == to {
            return;
        }
        let project = self.projects.remove(from_p);
        self.projects.insert(to_p, project);
        if from < self.widths.len() && to < self.widths.len() {
            let width = self.widths.remove(from);
            self.widths.insert(to, width);
        }
        for row in &mut self.rows {
            if from_p < row.cells.len() && to_p < row.cells.len() {
                let cell = row.cells.remove(from_p);
                row.cells.insert(to_p, cell);
            }
        }
    }

    /// Right-click menu of row `row_ix`, at project column `project` if the
    /// click was on one.
    fn menu(&self, row_ix: usize, project: Option<usize>, menu: PopupMenu) -> PopupMenu {
        let (Some(row), Some(target)) = (self.rows.get(row_ix), self.target.clone()) else {
            return menu;
        };
        let cell = project.and_then(|p| row.cells.get(p).cloned().flatten());
        let grouping = self.grouping;
        let row_text = tsv([row.text_cells(grouping)]);
        let table_text = tsv(matrix_lines(&self.names(), &self.rows, grouping));
        let rows = self.rows.len();

        let mut menu = menu;
        if let Some(cell) = &cell {
            let text = cell.text();
            menu = menu.item(menu_item(
                format!("Copy “{text}”"),
                IconName::Copy,
                move |window, cx| copy(text.clone(), "Copied", window, cx),
            ));
        }
        menu = menu
            .item(menu_item(
                format!("Copy row {}", row.title()),
                IconName::Copy,
                move |window, cx| copy(row_text.clone(), "Row copied", window, cx),
            ))
            .item(menu_item(
                format!("Copy table ({rows} rows)"),
                IconName::ClipboardList,
                move |window, cx| {
                    copy(
                        table_text.clone(),
                        "Table copied: paste it into a spreadsheet",
                        window,
                        cx,
                    );
                },
            ));

        // The same tool, or the same pocket, in the other view.
        if let Some(cell) = cell.filter(|c| !c.link.is_empty()) {
            let (label, other) = match grouping {
                Grouping::Pocket => (format!("Find {} in By tool", cell.text()), Grouping::Tool),
                Grouping::Tool => (
                    format!("Show pocket {} in By pocket", cell.link),
                    Grouping::Pocket,
                ),
            };
            let (view, link) = (target.view.clone(), cell.link.clone());
            menu = menu.separator().item(menu_item(
                label,
                IconName::ArrowLeftRight,
                move |window, cx| {
                    let _ = view.update(cx, |v, cx| v.go_to(other, &link, window, cx));
                },
            ));
        }

        if let Some(p) = project.and_then(|p| self.projects.get(p).map(|c| (p, c))) {
            let (position, column) = p;
            menu = project_menu(
                menu.separator(),
                column,
                position,
                self.projects.len(),
                &target,
            );
        }
        menu
    }
}

impl TableDelegate for CompareTable {
    fn columns_count(&self, _: &App) -> usize {
        2 + self.projects.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        let width = px(self.widths.get(col_ix).copied().unwrap_or(160.));
        // The row label and status stay in view while the projects scroll
        // sideways; only the project columns are dragged (among themselves).
        match (col_ix, self.grouping) {
            (0, Grouping::Pocket) => Column::new("label", "T#").width(width).fixed_left(),
            (0, Grouping::Tool) => Column::new("label", "Tool").width(width).fixed_left(),
            (1, _) => Column::new("status", "Status").width(width).fixed_left(),
            _ => {
                let name = self
                    .projects
                    .get(col_ix - 2)
                    .map_or_default(|p| p.title.clone());
                Column::new(SharedString::from(format!("p{col_ix}")), name).width(width)
            }
        }
    }

    /// A project column dragged to another place: its cells go with it at
    /// once; the window then moves the project (as *Move left/right* does).
    fn move_column(
        &mut self,
        col_ix: usize,
        to_ix: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) {
        self.move_project_column(col_ix, to_ix);
    }

    fn render_tr(
        &mut self,
        row_ix: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> Stateful<Div> {
        // Capture runs before the cells' bubble handlers: a right-click on
        // the padding between cells leaves no column from an earlier click.
        let clicked = Rc::clone(&self.clicked);
        div()
            .id(("row", row_ix))
            .capture_any_mouse_down(move |_, _, _| clicked.set(None))
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, warning) = (theme.muted_foreground, theme.warning);
        let Some(row) = self.rows.get(row_ix) else {
            return div().into_any_element();
        };
        let clicked = Rc::clone(&self.clicked);
        // With a filter, a row found through some cells dims the others.
        let dim_unmatched = !self.query.is_empty() && !row.title_matches(&self.query);
        let content = match col_ix {
            0 => h_flex()
                .gap_2()
                .w_full()
                .overflow_hidden()
                .when_some(row.kind, |d, kind| {
                    d.child(tool_icon(kind).size(px(16.)).flex_none())
                })
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(row.label.clone()),
                )
                .when(!row.detail.is_empty(), |d| {
                    d.child(div().truncate().child(row.detail.clone()))
                })
                .into_any_element(),
            1 => {
                let color = match row.status {
                    RowStatus::Same => theme.success,
                    RowStatus::Different => warning,
                    RowStatus::Partial { .. } => muted,
                };
                h_flex()
                    .gap_1()
                    .text_color(color)
                    .child(div().size(px(7.)).rounded_full().bg(color))
                    .child(row.status.label(self.grouping))
                    .into_any_element()
            }
            _ => match row.cells.get(col_ix - 2).cloned().flatten() {
                None => div().text_color(muted).child("—").into_any_element(),
                Some(cell) => h_flex()
                    .gap_1p5()
                    .px_1()
                    .rounded_sm()
                    .overflow_hidden()
                    .when(dim_unmatched && !cell.matches(&self.query), |d| {
                        d.opacity(0.4)
                    })
                    .when(cell.odd, |d| d.bg(warning.opacity(0.22)))
                    // By tool, the row shows the drawing once.
                    .when(self.grouping == Grouping::Pocket, |d| {
                        d.child(tool_icon(cell.kind).size(px(16.)).flex_none())
                    })
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(cell.main))
                    .when(!cell.detail.is_empty(), |d| {
                        d.child(div().truncate().child(cell.detail))
                    })
                    .into_any_element(),
            },
        };
        h_flex()
            .size_full()
            .on_mouse_down(MouseButton::Right, move |_, _, _| clicked.set(Some(col_ix)))
            .child(content)
            .into_any_element()
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        Some(self.text(row_ix, col_ix))
    }

    fn context_menu(
        &mut self,
        row_ix: usize,
        menu: PopupMenu,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let project = self.clicked.get().and_then(|col| col.checked_sub(2));
        self.menu(row_ix, project, menu)
    }
}

// ── Window ────────────────────────────────────────────────────────────────

type Picker = Entity<SelectState<SearchableVec<String>>>;

pub struct CompareView {
    source: CompareSource,
    projects: Vec<CompareProject>,
    grouping: Grouping,
    show: Show,
    search: Entity<InputState>,
    picker: Picker,
    choices: Vec<(i64, String)>,
    table: Entity<TableState<CompareTable>>,
    /// All rows of the current grouping, before filtering.
    rows: Vec<MatrixRow>,
    shown: usize,
    /// The project selected in the main window, which pushes it here (this
    /// view never reads the main window while drawing).
    main_selection: Option<i64>,
    _subscriptions: Vec<Subscription>,
}

fn export(window: &mut Window, cx: &mut Context<CompareView>) {
    let directory = dirs::document_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_default();
    let picked = cx.prompt_for_new_path(&directory, Some("tool-comparison.csv"));
    cx.spawn_in(window, async move |this, cx| {
        let Ok(Ok(Some(path))) = picked.await else {
            return;
        };
        let _ = this.update_in(cx, |this, window, cx| {
            let note = match this.export_to(&path, cx) {
                Ok(n) => Notification::success(format!("Exported {n} rows to {}", path.display())),
                Err(e) => Notification::error(format!("Export failed: {e}")),
            };
            window.push_notification(note, cx);
        });
    })
    .detach();
}

fn render_empty(cx: &mut Context<CompareView>) -> impl IntoElement {
    let muted = cx.theme().muted_foreground;
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_3()
        .p_6()
        .child(
            Icon::new(IconName::Columns2)
                .size(px(40.))
                .text_color(muted),
        )
        .child(
            div()
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .child("Compare the tools of several projects"),
        )
        .child(
            v_flex()
                .items_center()
                .gap_1()
                .text_sm()
                .text_color(muted)
                .child("Pick projects with “Add a project…” above,")
                .child("or in the main window: right-click a project › Add to tool comparison,")
                .child("or select it and press Compare in its details."),
        )
}

impl CompareView {
    /// `choices` is the project list for the picker: the source cannot be
    /// asked while the main window is still busy opening this one.
    pub fn new(
        source: CompareSource,
        choices: Vec<(i64, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let labels: Vec<String> = choices.iter().map(|(_, l)| l.clone()).collect();
        let picker = cx.new(|cx| {
            SelectState::new(SearchableVec::new(labels), None, window, cx).searchable(true)
        });
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter: Ø6, drill, T12…"));
        let subscriptions = vec![
            cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.rebuild(cx);
                }
            }),
            cx.subscribe_in(
                &picker,
                window,
                |this, picker, event: &SelectEvent<SearchableVec<String>>, window, cx| {
                    let SelectEvent::Confirm(Some(label)) = event else {
                        return;
                    };
                    if let Some(id) = this.choices.iter().find(|(_, l)| l == label).map(|c| c.0) {
                        this.add_id(id, cx);
                    }
                    picker.update(cx, |p, cx| p.set_selected_index(None, window, cx));
                },
            ),
            // Projects scanned while the window was in the background. Later,
            // not here: activation can happen inside a main-window update,
            // and the source reads the main window.
            cx.observe_window_activation(window, |_, window, cx| {
                if window.is_window_active() {
                    cx.spawn_in(window, async move |this, cx| {
                        let _ = this.update_in(cx, CompareView::refresh_choices);
                    })
                    .detach();
                }
            }),
        ];
        let delegate = CompareTable {
            target: Some(MenuTarget {
                view: cx.weak_entity(),
                source: source.clone(),
            }),
            ..CompareTable::default()
        };
        let table = cx.new(|cx| TableState::new(delegate, window, cx));
        let mut subscriptions = subscriptions;
        // A dragged project column moves the project, as Move left/right do.
        subscriptions.push(cx.subscribe(&table, |this, _, event: &TableEvent, cx| {
            if let TableEvent::MoveColumn(from, to) = *event
                && let (Some(from), Some(to)) = (from.checked_sub(2), to.checked_sub(2))
                && from < this.projects.len()
                && to < this.projects.len()
            {
                let project = this.projects.remove(from);
                this.projects.insert(to, project);
                this.rebuild(cx);
            }
        }));
        CompareView {
            source,
            projects: Vec::new(),
            grouping: Grouping::default(),
            show: Show::default(),
            search,
            picker,
            choices,
            table,
            rows: Vec::new(),
            shown: 0,
            main_selection: None,
            _subscriptions: subscriptions,
        }
    }

    fn refresh_choices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let choices = (self.source.list)(cx);
        if choices != self.choices {
            let labels: Vec<String> = choices.iter().map(|(_, l)| l.clone()).collect();
            self.picker.update(cx, |p, cx| {
                p.set_items(SearchableVec::new(labels), window, cx);
            });
            self.choices = choices;
        }
        // Names, machines and tools may have changed with a scan.
        let ids: Vec<i64> = self.projects.iter().map(|p| p.id).collect();
        let fresh: Vec<CompareProject> = ids
            .iter()
            .filter_map(|id| (self.source.load)(*id, cx))
            .collect();
        if fresh != self.projects {
            self.projects = fresh;
            self.rebuild(cx);
        }
    }

    /// Add a project (or refresh it when already compared).
    pub fn add(&mut self, project: CompareProject, cx: &mut Context<Self>) {
        match self.projects.iter_mut().find(|p| p.id == project.id) {
            Some(existing) => *existing = project,
            None => self.projects.push(project),
        }
        self.rebuild(cx);
    }

    /// Add an indexed project by id.
    pub fn add_id(&mut self, id: i64, cx: &mut Context<Self>) {
        if let Some(project) = (self.source.load)(id, cx) {
            self.add(project, cx);
        }
    }

    pub fn remove(&mut self, id: i64, cx: &mut Context<Self>) {
        self.projects.retain(|p| p.id != id);
        self.rebuild(cx);
    }

    /// Move a project's column `delta` places (−1 left, 1 right).
    pub fn move_project(&mut self, id: i64, delta: isize, cx: &mut Context<Self>) {
        let Some(from) = self.projects.iter().position(|p| p.id == id) else {
            return;
        };
        let to = from
            .saturating_add_signed(delta)
            .min(self.projects.len() - 1);
        if to != from {
            let project = self.projects.remove(from);
            self.projects.insert(to, project);
            self.rebuild(cx);
        }
    }

    /// Switch to `grouping` with every row shown and select the row `key`
    /// (a cell's [`Cell::link`]).
    pub fn go_to(
        &mut self,
        grouping: Grouping,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.grouping = grouping;
        self.show = Show::All;
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        self.rebuild(cx);
        let found = self
            .table
            .read(cx)
            .delegate()
            .rows
            .iter()
            .position(|r| r.key == key);
        if let Some(ix) = found {
            self.table.update(cx, |t, cx| {
                t.set_selected_row(ix, cx);
                t.scroll_to_row(ix, cx);
            });
        }
    }

    /// The selected row's key, for the smoke script.
    #[cfg(debug_assertions)]
    pub fn selected_key(&self, cx: &App) -> Option<String> {
        let table = self.table.read(cx);
        let ix = table.selected_row()?;
        table.delegate().rows.get(ix).map(|r| r.key.clone())
    }

    /// The table's current rows and project ids, for the smoke script.
    #[cfg(debug_assertions)]
    pub fn shown(&self, cx: &App) -> (Vec<MatrixRow>, Vec<i64>) {
        let table = self.table.read(cx).delegate();
        (
            table.rows.clone(),
            table.projects.iter().map(|p| p.id).collect(),
        )
    }

    /// Row and project column of the last right-click on the table.
    #[cfg(debug_assertions)]
    pub fn right_clicked(&self, cx: &App) -> (Option<usize>, Option<usize>) {
        let table = self.table.read(cx);
        (
            table.right_clicked_row(),
            table
                .delegate()
                .clicked
                .get()
                .and_then(|c| c.checked_sub(2)),
        )
    }

    pub fn set_main_selection(&mut self, id: Option<i64>, cx: &mut Context<Self>) {
        if self.main_selection != id {
            self.main_selection = id;
            cx.notify();
        }
    }

    pub fn contains(&self, id: i64) -> bool {
        self.projects.iter().any(|p| p.id == id)
    }

    #[cfg(debug_assertions)]
    pub fn project_count(&self) -> usize {
        self.projects.len()
    }

    /// Counts of the current grouping: (all, different, same) and shown rows.
    #[cfg(debug_assertions)]
    pub fn summary(&self) -> ((usize, usize, usize), usize) {
        (counts(&self.rows), self.shown)
    }

    #[cfg(debug_assertions)]
    pub fn set_view(&mut self, grouping: Grouping, show: Show, cx: &mut Context<Self>) {
        self.grouping = grouping;
        self.show = show;
        self.rebuild(cx);
    }

    #[cfg(debug_assertions)]
    pub fn set_query(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        let query = query.to_string();
        self.search
            .update(cx, |s, cx| s.set_value(query, window, cx));
        self.rebuild(cx);
    }

    fn names(&self) -> Vec<String> {
        column_names(&self.projects)
    }

    fn shown_rows(&self, cx: &App) -> Vec<MatrixRow> {
        filter(&self.rows, self.show, &self.search.read(cx).value())
    }

    fn columns(&self) -> Vec<ColumnProject> {
        self.projects
            .iter()
            .zip(self.names())
            .map(|(p, title)| ColumnProject {
                id: p.id,
                title,
                path: p.path.clone(),
            })
            .collect()
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        self.rows = matrix(&self.projects, self.grouping);
        let shown = self.shown_rows(cx);
        self.shown = shown.len();
        let (grouping, columns) = (self.grouping, self.columns());
        let titles: Vec<String> = columns.iter().map(|c| c.title.clone()).collect();
        let widths = column_widths(&titles, &self.rows, grouping);
        let query = self.search.read(cx).value().trim().to_lowercase();
        self.table.update(cx, |table, cx| {
            let delegate = table.delegate_mut();
            delegate.grouping = grouping;
            delegate.projects = columns;
            delegate.rows = shown;
            delegate.widths = widths;
            delegate.query = query;
            table.refresh(cx);
        });
        cx.notify();
    }

    /// Write the shown rows to `path`; returns the number of rows.
    pub fn export_to(&self, path: &Path, cx: &App) -> std::io::Result<usize> {
        let rows = self.shown_rows(cx);
        std::fs::write(path, matrix_csv(&self.names(), &rows, self.grouping))?;
        Ok(rows.len())
    }

    // ── Rendering ──────────────────────────────────────────────────────────

    fn render_projects(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let selected = self.main_selection;
        let can_add_selected = selected.is_some_and(|id| !self.contains(id));
        let columns = self.columns();
        let count = columns.len();
        let target = MenuTarget {
            view: cx.weak_entity(),
            source: self.source.clone(),
        };
        h_flex()
            .flex_wrap()
            .gap_2()
            .items_center()
            .children(self.projects.iter().zip(columns).enumerate().map(
                |(position, (p, column))| {
                    let id = p.id;
                    let info = match (p.machine.is_empty(), p.tools.len()) {
                        (true, n) => format!("{n} tools"),
                        (false, n) => format!("{} · {n} tools", p.machine),
                    };
                    let target = target.clone();
                    h_flex()
                        .id(("compared", id.cast_unsigned()))
                        .gap_2()
                        .pl_3()
                        .pr_1()
                        .py_1()
                        .rounded_md()
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().secondary)
                        // No path tooltip: it would cover the right-click
                        // menu, which has Copy path and Show in Explorer.
                        .child(
                            v_flex()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(p.name.clone()),
                                )
                                .child(div().text_xs().text_color(muted).child(info)),
                        )
                        .child(
                            Button::new(("remove", id.cast_unsigned()))
                                .icon(Icon::new(IconName::X))
                                .ghost()
                                .xsmall()
                                .tooltip("Remove from the comparison")
                                .on_click(cx.listener(move |this, _, _, cx| this.remove(id, cx))),
                        )
                        .context_menu(move |menu, _, _| {
                            project_menu(menu, &column, position, count, &target)
                        })
                },
            ))
            .child(
                div().w(px(300.)).child(
                    Select::new(&self.picker)
                        .placeholder("Add a project…")
                        .small()
                        .menu_width(px(520.)),
                ),
            )
            .child(
                Button::new("add-selected")
                    .icon(Icon::new(IconName::Plus))
                    .label("Add selected")
                    .small()
                    .tooltip("Add the project selected in the main window")
                    .disabled(!can_add_selected)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(id) = selected {
                            this.add_id(id, cx);
                        }
                    })),
            )
    }

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (all, different, same) = counts(&self.rows);
        let empty = self.projects.is_empty();
        h_flex()
            .gap_3()
            .items_center()
            .flex_wrap()
            .child(
                ButtonGroup::new("grouping")
                    .small()
                    .child(
                        Button::new("by-pocket")
                            .label("By pocket (T#)")
                            .segment(self.grouping == Grouping::Pocket),
                    )
                    .child(
                        Button::new("by-tool")
                            .label("By tool")
                            .segment(self.grouping == Grouping::Tool),
                    )
                    .on_click(cx.listener(|this, clicked: &Vec<usize>, _, cx| {
                        this.grouping = if clicked.contains(&1) {
                            Grouping::Tool
                        } else {
                            Grouping::Pocket
                        };
                        this.rebuild(cx);
                    })),
            )
            .child(
                ButtonGroup::new("show")
                    .small()
                    .child(
                        Button::new("show-all")
                            .label(format!("All {all}"))
                            .segment(self.show == Show::All),
                    )
                    .child(
                        Button::new("show-different")
                            .label(format!("Different {different}"))
                            .segment(self.show == Show::Different),
                    )
                    .child(
                        Button::new("show-same")
                            .label(format!("Same {same}"))
                            .segment(self.show == Show::Same),
                    )
                    .on_click(cx.listener(|this, clicked: &Vec<usize>, _, cx| {
                        this.show = match clicked.first() {
                            Some(1) => Show::Different,
                            Some(2) => Show::Same,
                            _ => Show::All,
                        };
                        this.rebuild(cx);
                    })),
            )
            .child(
                div().w(px(260.)).child(
                    Input::new(&self.search)
                        .prefix(Icon::new(IconName::Search).small())
                        .cleanable(true)
                        .small(),
                ),
            )
            .child(div().flex_1())
            .child(
                Button::new("export-compare")
                    .icon(Icon::new(IconName::FileDown))
                    .label("Export…")
                    .small()
                    .disabled(empty)
                    .tooltip("Save the rows shown as CSV")
                    .on_click(cx.listener(|_, _, window, cx| export(window, cx))),
            )
            .child(
                Button::new("clear-compare")
                    .icon(Icon::new(IconName::Eraser))
                    .label("Clear all")
                    .small()
                    .disabled(empty)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.projects.clear();
                        this.rebuild(cx);
                    })),
            )
    }

    fn render_legend(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let explanation = match (self.projects.len(), self.grouping) {
            (1, _) => "Add another project to see what differs.",
            (_, Grouping::Pocket) => {
                "Each row is a pocket (T number) and the tool every project loads there."
            }
            (_, Grouping::Tool) => {
                "Each row is a tool (diameter and name) and the pocket every project uses for it."
            }
        };
        h_flex()
            .gap_4()
            .px_3()
            .py_1p5()
            .border_t_1()
            .border_color(theme.border)
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(div().flex_1().truncate().child(explanation))
            .child("Right-click a cell or a project for actions")
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        div()
                            .size(px(10.))
                            .rounded_sm()
                            .bg(theme.warning.opacity(0.35)),
                    )
                    .child("differs from most projects"),
            )
            .child("— not in the project")
            .child(format!("{} of {} rows shown", self.shown, self.rows.len()))
    }
}

impl Render for CompareView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.projects.len();
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                TitleBar::new().child(
                    h_flex()
                        .gap_2()
                        .child(Icon::new(IconName::Columns2).small())
                        .child(div().text_sm().child(match count {
                            0 => "Tool comparison".to_string(),
                            1 => "Tool comparison · 1 project".to_string(),
                            n => format!("Tool comparison · {n} projects"),
                        })),
                ),
            )
            .child(
                v_flex()
                    .gap_3()
                    .p_3()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(self.render_projects(cx))
                    .when(count > 0, |d| d.child(self.render_toolbar(cx))),
            )
            .child(div().flex_1().min_h_0().map(|d| {
                if count == 0 {
                    d.child(render_empty(cx))
                } else {
                    d.child(DataTable::new(&self.table).stripe(true).small())
                }
            }))
            .when(count > 0, |d| d.child(self.render_legend(cx)))
    }
}

#[cfg(test)]
mod tests {
    use cam_db::ToolRow;

    use cam_core::tool_kind::ToolKind;

    use super::{
        CompareProject, Grouping, RowStatus, Show, by_pocket, by_tool, column_names, column_widths,
        counts, filter, matrix_csv, matrix_lines,
    };

    fn tool(number: i64, diameter: f64, name: &str) -> ToolRow {
        ToolRow {
            tool_number: number,
            diameter: Some(diameter),
            name: name.into(),
            ..ToolRow::default()
        }
    }

    fn project(id: i64, tools: Vec<ToolRow>) -> CompareProject {
        CompareProject {
            id,
            name: format!("p{id}"),
            path: String::new(),
            machine: String::new(),
            tools,
        }
    }

    fn three() -> Vec<CompareProject> {
        vec![
            project(1, vec![tool(1, 12.0, "END MILL"), tool(5, 6.0, "DRILL")]),
            project(2, vec![tool(1, 12.0, "end  mill"), tool(7, 6.0, "DRILL")]),
            project(3, vec![tool(1, 10.0, "END MILL"), tool(5, 6.0, "DRILL")]),
        ]
    }

    #[test]
    fn by_pocket_marks_the_odd_cell() {
        let rows = by_pocket(&three());
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, ["T1", "T5", "T7"]);
        let t1 = &rows[0];
        assert_eq!(t1.status, RowStatus::Different);
        let odd: Vec<bool> = t1.cells.iter().map(|c| c.as_ref().unwrap().odd).collect();
        assert_eq!(odd, [false, false, true], "Ø10 differs from the two Ø12");
        assert_eq!(t1.cells[0].as_ref().unwrap().main, "Ø12");
        assert_eq!(t1.cells[1].as_ref().unwrap().detail, "end mill");
        assert_eq!(
            rows[1].status,
            RowStatus::Partial {
                present: 2,
                total: 3
            }
        );
        assert!(rows[1].cells[1].is_none());
    }

    #[test]
    fn by_tool_finds_shared_tools_in_other_pockets() {
        let rows = by_tool(&three());
        let labels: Vec<String> = rows
            .iter()
            .map(|r| format!("{} {}", r.label, r.detail))
            .collect();
        assert_eq!(labels, ["Ø6 DRILL", "Ø10 END MILL", "Ø12 END MILL"]);
        let drill = &rows[0];
        assert_eq!(drill.status, RowStatus::Different, "in all, pocket differs");
        let pockets: Vec<String> = drill
            .cells
            .iter()
            .map(|c| c.as_ref().unwrap().main.clone())
            .collect();
        assert_eq!(pockets, ["T5", "T7", "T5"]);
        assert!(drill.cells[1].as_ref().unwrap().odd);
        assert_eq!(
            rows[2].status,
            RowStatus::Partial {
                present: 2,
                total: 3
            },
            "the Ø12 end mill is in two projects, case and spaces aside"
        );
    }

    #[test]
    fn filters_counts_and_search() {
        let rows = by_pocket(&three());
        assert_eq!(counts(&rows), (3, 3, 0));
        assert_eq!(filter(&rows, Show::Same, "").len(), 0);
        assert_eq!(filter(&rows, Show::Different, "").len(), 3);
        assert_eq!(filter(&rows, Show::All, "drill").len(), 2);
        assert_eq!(filter(&rows, Show::All, "ø10").len(), 1);
        assert_eq!(filter(&rows, Show::All, "t7").len(), 1);
        let same = by_pocket(&[
            project(1, vec![tool(2, 8.0, "A")]),
            project(2, vec![tool(2, 8.0, "a")]),
        ]);
        assert_eq!(same[0].status, RowStatus::Same);
        assert!(same[0].cells.iter().all(|c| !c.as_ref().unwrap().odd));
        assert_eq!(by_pocket(&[]).len(), 0);
    }

    #[test]
    fn twins_get_told_apart() {
        let mut a = project(1, vec![]);
        let mut b = project(2, vec![]);
        let mut c = project(3, vec![]);
        (a.name, a.machine, a.path) = ("ABC".into(), "HAAS-4X".into(), r"D:\jobs\new\ABC".into());
        (b.name, b.machine, b.path) = ("ABC".into(), "Haas 3X".into(), r"D:\jobs\old\ABC".into());
        c.name = "S10".into();
        assert_eq!(
            column_names(&[a.clone(), b.clone(), c]),
            ["ABC · HAAS-4X", "ABC · Haas 3X", "S10"]
        );
        b.machine = a.machine.clone();
        assert_eq!(
            column_names(&[a, b]),
            [r"ABC · jobs\new", r"ABC · jobs\old"],
            "same machine: the folder"
        );
    }

    #[test]
    fn csv_of_the_matrix() {
        let projects = three();
        let names: Vec<String> = projects.iter().map(|p| p.name.clone()).collect();
        let csv = matrix_csv(&names, &by_pocket(&projects), Grouping::Pocket);
        let lines: Vec<&str> = csv.split("\r\n").collect();
        assert_eq!(lines[0], "\u{feff}Pocket,Status,p1,p2,p3");
        assert_eq!(
            lines[1],
            "T1,Different,Ø12 END MILL,Ø12 end mill,Ø10 END MILL"
        );
        assert_eq!(lines[2], "T5,In 2 of 3,Ø6 DRILL,,Ø6 DRILL");
        assert_eq!(lines.len(), 5, "three rows and the final line end");
    }

    #[test]
    fn kinds_and_links_between_the_views() {
        let projects = three();
        let pockets = by_pocket(&projects);
        let tools = by_tool(&projects);
        let t5 = &pockets[1];
        assert_eq!(t5.key, "T5");
        let drill = t5.cells[0].as_ref().unwrap();
        assert_eq!(drill.kind, ToolKind::Drill);
        assert_eq!(
            pockets[0].cells[0].as_ref().unwrap().kind,
            ToolKind::EndMill,
            "kind from the name when the type is empty"
        );
        // The pocket's tool is a row by tool, and back.
        let row = tools.iter().find(|r| r.key == drill.link).unwrap();
        assert_eq!(row.title(), "Ø6 DRILL");
        assert_eq!(row.kind, Some(ToolKind::Drill));
        let pocket = row.cells[1].as_ref().unwrap();
        assert_eq!((pocket.main.as_str(), pocket.link.as_str()), ("T7", "T7"));
        assert!(pockets.iter().any(|r| r.key == pocket.link));
    }

    #[test]
    fn search_by_title_and_kind() {
        let mut projects = three();
        projects[0].tools.push(ToolRow {
            tool_type: "SPOT DRILL".into(),
            ..tool(9, 10.0, "NC 90")
        });
        let tools = by_tool(&projects);
        assert_eq!(
            filter(&tools, Show::All, "ø6 drill").len(),
            1,
            "diameter and name"
        );
        assert_eq!(
            filter(&tools, Show::All, "spot drill").len(),
            1,
            "the kind of a tool whose name does not say it"
        );
        assert_eq!(filter(&tools, Show::All, "drill").len(), 2);
    }

    #[test]
    fn widths_fit_the_content() {
        let projects = three();
        let titles: Vec<String> = projects.iter().map(|p| p.name.clone()).collect();
        let pockets = by_pocket(&projects);
        let widths = column_widths(&titles, &pockets, Grouping::Pocket);
        assert_eq!(widths.len(), 2 + 3);
        assert_eq!(widths[..2], [64., 120.]);
        assert!(widths[2..].iter().all(|w| (140.0..=340.).contains(w)));
        let mut long = projects.clone();
        long[0].tools[0].name = "VERY LONG FINISHING END MILL FOR DEEP POCKETS".into();
        let wide = column_widths(&titles, &by_pocket(&long), Grouping::Pocket);
        assert!(wide[2] > widths[2], "a longer name widens its column");
        assert_eq!(wide[3], widths[3], "and only that column");
        let tools = column_widths(&titles, &by_tool(&projects), Grouping::Tool);
        assert!(tools[0] >= 200.);
    }

    #[test]
    fn cells_and_titles_match_separately() {
        let rows = by_pocket(&three());
        let t5 = &rows[1];
        assert!(!t5.title_matches("drill"), "T5 itself does not say drill");
        assert!(t5.cells[0].as_ref().unwrap().matches("drill"));
        let rows = by_tool(&three());
        assert!(
            rows[0].title_matches("drill"),
            "by tool, the row is the drill"
        );
    }

    #[test]
    fn rows_as_text() {
        let projects = three();
        let names: Vec<String> = projects.iter().map(|p| p.name.clone()).collect();
        let lines = matrix_lines(&names, &by_tool(&projects), Grouping::Tool);
        assert_eq!(lines[0], ["Tool", "Status", "p1", "p2", "p3"]);
        assert_eq!(lines[1], ["Ø6 DRILL", "Other pockets", "T5", "T7", "T5"]);
        assert_eq!(lines[3], ["Ø12 END MILL", "In 2 of 3", "T1", "T1", ""]);
    }
}
