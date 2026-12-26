//! Tables of the details panel: tools and operations of the selected project.

use std::rc::Rc;

use cam_core::fmt::{fmt_diameter, fmt_hms, fmt_kind, fmt_number, parse_hms};
use cam_core::tool_kind::ToolKind;
use cam_db::{OperationRow, ToolRow};
use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::table::{Column, TableDelegate, TableState};
use gpui_kit::component::{ActiveTheme, Icon, Sizable, WindowExt, h_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, ClipboardItem, Context, Div, FontWeight, IntoElement, ParentElement, SharedString, Styled,
    Window, div, px,
};

use crate::AddToCompare;
use crate::assets::tool_icon;
use crate::ui::ColumnOrder;

/// Column definition: key, title, width, right-aligned.
type ColumnDef = (&'static str, &'static str, f32, bool);

/// Show a tool (by number) in the other table of the details panel.
pub type Jump = Rc<dyn Fn(i64, &mut Window, &mut App)>;

fn column((key, name, width, right): ColumnDef) -> Column {
    let column = Column::new(key, name).width(px(width));
    if right { column.text_right() } else { column }
}

fn text_cell(text: SharedString) -> Div {
    div().w_full().truncate().child(text)
}

/// Put `text` on the clipboard and say so with `what` ("Tool copied").
pub(crate) fn copy(text: String, what: &str, window: &mut Window, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    window.push_notification(Notification::info(what.to_string()), cx);
}

/// Tab-separated lines (one per row, `\r\n` ends) that paste into a
/// spreadsheet as cells.
pub(crate) fn tsv(lines: impl IntoIterator<Item = Vec<String>>) -> String {
    lines
        .into_iter()
        .map(|cells| {
            cells
                .iter()
                .map(|c| c.replace(['\t', '\r', '\n'], " ").trim().to_string())
                .collect::<Vec<_>>()
                .join("\t")
        })
        .collect::<Vec<_>>()
        .join("\r\n")
}

/// A length or a Z, to two decimals at most; empty when absent.
fn number(value: Option<f64>) -> String {
    value.map_or_default(|v| fmt_number(v, 2))
}

const TOOL_COLUMNS: [ColumnDef; 10] = [
    ("number", "T#", 50., false),
    ("diameter", "Ø", 64., true),
    ("radius", "R", 50., true),
    ("type", "Type", 150., false),
    ("name", "Name", 220., false),
    ("uses", "Ops", 48., true),
    ("min_z", "Min Z", 64., true),
    ("cut_length", "CL", 56., true),
    ("stick_out", "OHL", 56., true),
    ("holder", "Holder", 140., false),
];

pub struct ToolsTable {
    pub rows: Vec<ToolRow>,
    /// Show the operations that use a tool.
    pub show_operations: Option<Jump>,
    /// The order the user dragged the columns to.
    order: ColumnOrder,
}

impl Default for ToolsTable {
    fn default() -> Self {
        ToolsTable {
            rows: Vec::new(),
            show_operations: None,
            order: ColumnOrder::new(TOOL_COLUMNS.len()),
        }
    }
}

/// Keys of `TOOL_COLUMNS`, for saving their order.
pub const TOOL_KEYS: [&str; 10] = {
    let mut keys = [""; 10];
    let mut i = 0;
    while i < keys.len() {
        keys[i] = TOOL_COLUMNS[i].0;
        i += 1;
    }
    keys
};

impl ToolsTable {
    pub fn new(show_operations: Jump) -> Self {
        ToolsTable {
            show_operations: Some(show_operations),
            ..Self::default()
        }
    }

    /// Show the columns in a saved order (keys).
    pub fn set_column_order(&mut self, saved: &[String]) {
        self.order = ColumnOrder::from_keys(&TOOL_KEYS, saved);
    }

    pub fn column_order(&self) -> Vec<String> {
        self.order.keys(&TOOL_KEYS)
    }

    fn kind(row: &ToolRow) -> ToolKind {
        ToolKind::of(&row.tool_type, &row.name)
    }

    /// Rows `rows` as tab-separated text, with the column titles first
    /// when `header` is set.
    pub fn text(&self, rows: impl IntoIterator<Item = usize>, header: bool) -> String {
        // Columns as shown.
        let columns = self.order.shown(|_| true);
        let titles = header.then(|| {
            columns
                .iter()
                .map(|&c| TOOL_COLUMNS[c].1.to_string())
                .collect()
        });
        let lines = rows.into_iter().filter_map(|ix| {
            let row = self.rows.get(ix)?;
            Some(
                columns
                    .iter()
                    .map(|&col| Self::cell(row, col).to_string())
                    .collect::<Vec<_>>(),
            )
        });
        tsv(titles.into_iter().chain(lines))
    }

    fn cell(row: &ToolRow, col: usize) -> SharedString {
        match col {
            0 => format!("T{}", row.tool_number).into(),
            1 => fmt_diameter(row.diameter).into(),
            2 => number(row.corner_radius.filter(|r| *r > 0.0)).into(),
            3 if row.tool_type.trim().is_empty() => Self::kind(row).label().into(),
            3 => row.tool_type.clone().into(),
            4 => row.name.clone().into(),
            5 => row.uses.map_or_default(|n| n.to_string()).into(),
            6 => number(row.min_z).into(),
            7 => number(row.cutting_length).into(),
            8 => number(row.stick_out).into(),
            9 => row.holder.clone().into(),
            _ => SharedString::default(),
        }
    }

    /// In the library, but no posted operation uses it.
    fn unused(row: &ToolRow) -> bool {
        row.uses == Some(0)
    }
}

impl TableDelegate for ToolsTable {
    fn columns_count(&self, _: &App) -> usize {
        TOOL_COLUMNS.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        column(TOOL_COLUMNS[self.order.get(col_ix)])
    }

    fn move_column(
        &mut self,
        col_ix: usize,
        to_ix: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) {
        self.order.move_column(col_ix, to_ix);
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
        let muted = cx.theme().muted_foreground;
        let unused = Self::unused(row);
        let col = self.order.get(col_ix);
        if col != 3 {
            return text_cell(Self::cell(row, col))
                .when(unused, |d| d.text_color(muted))
                .into_any_element();
        }
        // Type: the drawing of the kind, then the type as the project names
        // it (or the kind, muted, when the project gives none).
        let named = !row.tool_type.trim().is_empty();
        h_flex()
            .gap_1p5()
            .w_full()
            .overflow_hidden()
            .child(tool_icon(Self::kind(row)).size(px(16.)).flex_none())
            .child(
                div()
                    .truncate()
                    .when(!named || unused, |d| d.text_color(muted))
                    .child(Self::cell(row, col)),
            )
            .into_any_element()
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        self.rows
            .get(row_ix)
            .map(|r| Self::cell(r, self.order.get(col_ix)))
    }

    fn context_menu(
        &mut self,
        row_ix: usize,
        menu: PopupMenu,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let one = self.text([row_ix], false);
        let all = self.text(0..self.rows.len(), true);
        let count = self.rows.len();
        let tool = self.rows.get(row_ix);
        let jump = tool
            .filter(|t| t.uses.is_some_and(|n| n > 0))
            .and_then(|t| Some((t.tool_number, self.show_operations.clone()?)));
        menu.item(
            PopupMenuItem::new("Copy tool")
                .icon(Icon::new(IconName::Copy))
                .on_click(move |_, window, cx| copy(one.clone(), "Tool copied", window, cx)),
        )
        .item(
            PopupMenuItem::new(format!("Copy tool list ({count})"))
                .icon(Icon::new(IconName::ClipboardList))
                .on_click(move |_, window, cx| {
                    copy(
                        all.clone(),
                        "Tool list copied: paste it into a spreadsheet",
                        window,
                        cx,
                    );
                }),
        )
        .when_some(jump, |menu, (number, jump)| {
            menu.item(
                PopupMenuItem::new(format!("Show operations with T{number}"))
                    .icon(Icon::new(IconName::Layers))
                    .on_click(move |_, window, cx| jump(number, window, cx)),
            )
        })
        .separator()
        .menu_with_icon(
            "Add project to tool comparison",
            Icon::new(IconName::Columns2),
            Box::new(AddToCompare),
        )
    }
}

const OPERATION_COLUMNS: [ColumnDef; 7] = [
    ("tool", "T#", 48., false),
    ("job", "Operation", 190., false),
    ("kind", "Type", 104., false),
    ("time", "Time", 64., true),
    ("z", "Min Z", 64., true),
    ("spindle", "RPM", 60., true),
    ("length", "Length, mm", 84., true),
];

/// One line of the operations table.
#[derive(Debug, Clone, PartialEq)]
enum Line {
    /// The first line of a setup: its name, operation count and time.
    Setup {
        name: String,
        count: usize,
        time: Option<Cycle>,
    },
    /// An operation, by index into the rows.
    Operation(usize),
}

/// Machining time of some operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cycle {
    /// `h:mm:ss`.
    pub time: String,
    /// Operations whose time is known, and all of them.
    pub timed: usize,
    pub total: usize,
}

impl Cycle {
    fn of<'a>(ops: impl IntoIterator<Item = &'a OperationRow>) -> Option<Cycle> {
        let (mut seconds, mut timed, mut total) = (0, 0, 0);
        for op in ops {
            total += 1;
            if let Some(s) = parse_hms(&op.time_total) {
                seconds += s;
                timed += 1;
            }
        }
        (timed > 0).then(|| Cycle {
            time: fmt_hms(seconds),
            timed,
            total,
        })
    }

    /// Some operations have no time: the sum is a lower bound.
    pub fn partial(&self) -> bool {
        self.timed < self.total
    }

    /// `0:12:30`, or `≥ 0:12:30` when some operations have no time.
    pub fn short(&self) -> String {
        if self.partial() {
            format!("≥ {}", self.time)
        } else {
            self.time.clone()
        }
    }
}

/// Name of the setup line of operations the CAM tree does not list.
const NOT_IN_TREE: &str = "Not in the CAM tree";

pub struct OperationsTable {
    pub rows: Vec<OperationRow>,
    lines: Vec<Line>,
    /// Show a tool in the tools table.
    pub show_tool: Option<Jump>,
    /// The order the user dragged the columns to.
    order: ColumnOrder,
}

impl Default for OperationsTable {
    fn default() -> Self {
        OperationsTable {
            rows: Vec::new(),
            lines: Vec::new(),
            show_tool: None,
            order: ColumnOrder::new(OPERATION_COLUMNS.len()),
        }
    }
}

/// Keys of `OPERATION_COLUMNS`, for saving their order.
pub const OPERATION_KEYS: [&str; 7] = {
    let mut keys = [""; 7];
    let mut i = 0;
    while i < keys.len() {
        keys[i] = OPERATION_COLUMNS[i].0;
        i += 1;
    }
    keys
};

impl OperationsTable {
    pub fn new(show_tool: Jump) -> Self {
        OperationsTable {
            show_tool: Some(show_tool),
            ..Self::default()
        }
    }

    /// Show the columns in a saved order (keys).
    pub fn set_column_order(&mut self, saved: &[String]) {
        self.order = ColumnOrder::from_keys(&OPERATION_KEYS, saved);
    }

    pub fn column_order(&self) -> Vec<String> {
        self.order.keys(&OPERATION_KEYS)
    }

    /// Show `rows`; a project with several setups gets a line per setup.
    pub fn set_rows(&mut self, rows: Vec<OperationRow>) {
        self.rows = rows;
        let setups = {
            let mut names: Vec<&str> = self.rows.iter().map(|r| r.setup.as_str()).collect();
            names.dedup();
            names.len()
        };
        self.lines = Vec::with_capacity(self.rows.len() + setups);
        let grouped = setups > 1;
        let mut start = 0;
        while start < self.rows.len() {
            let setup = &self.rows[start].setup;
            let end = self.rows[start..]
                .iter()
                .position(|r| r.setup != *setup)
                .map_or(self.rows.len(), |n| start + n);
            // The CAM tree comes first: operations before its first name are
            // in it, those without one after its last are not.
            if grouped && !(start == 0 && setup.is_empty()) {
                self.lines.push(Line::Setup {
                    name: if setup.is_empty() {
                        NOT_IN_TREE.to_string()
                    } else {
                        setup.clone()
                    },
                    count: end - start,
                    time: Cycle::of(&self.rows[start..end]),
                });
            }
            self.lines.extend((start..end).map(Line::Operation));
            start = end;
        }
    }

    /// Sum of the operation times that are known.
    pub fn cycle(&self) -> Option<Cycle> {
        Cycle::of(&self.rows)
    }

    /// The line showing the first operation that uses tool `number`.
    pub fn line_of_tool(&self, number: i64) -> Option<usize> {
        self.lines.iter().position(
            |l| matches!(l, Line::Operation(ix) if self.rows[*ix].tool_number == Some(number)),
        )
    }

    fn operation(&self, line: usize) -> Option<&OperationRow> {
        match self.lines.get(line)? {
            Line::Operation(ix) => self.rows.get(*ix),
            Line::Setup { .. } => None,
        }
    }

    fn cell(row: &OperationRow, col: usize) -> SharedString {
        match col {
            0 => row.tool_number.map_or_default(|t| format!("T{t}")).into(),
            1 => row.job_name.clone().into(),
            2 => fmt_kind(&row.kind).into(),
            3 => row.time_total.clone().into(),
            // The program's lowest Z, or the depth of the timed extent.
            4 => number(
                row.min_z
                    .or_else(|| (row.has_extent()).then_some(row.bbox_min[2])),
            )
            .into(),
            5 => row.spindle.map_or_default(|s| s.to_string()).into(),
            6 if row.length_total > 0.0 => format!("{:.1}", row.length_total).into(),
            _ => SharedString::default(),
        }
    }

    fn line_cell(&self, line: usize, col: usize) -> SharedString {
        match self.lines.get(line) {
            Some(Line::Operation(ix)) => Self::cell(&self.rows[*ix], col),
            Some(Line::Setup { name, count, time }) => match col {
                1 => format!("{name} · {count} ops").into(),
                3 => time.as_ref().map_or_default(Cycle::short).into(),
                _ => SharedString::default(),
            },
            None => SharedString::default(),
        }
    }

    /// The operations as tab-separated text, setup first, with the column
    /// titles first when `header` is set.
    pub fn text(&self, rows: impl IntoIterator<Item = usize>, header: bool) -> String {
        // Columns as shown.
        let columns = self.order.shown(|_| true);
        let titles = header.then(|| {
            std::iter::once("Setup".to_string())
                .chain(columns.iter().map(|&c| OPERATION_COLUMNS[c].1.to_string()))
                .collect()
        });
        let lines = rows.into_iter().filter_map(|ix| {
            let row = self.rows.get(ix)?;
            Some(
                std::iter::once(row.setup.clone())
                    .chain(columns.iter().map(|&col| Self::cell(row, col).to_string()))
                    .collect::<Vec<_>>(),
            )
        });
        tsv(titles.into_iter().chain(lines))
    }
}

impl TableDelegate for OperationsTable {
    fn columns_count(&self, _: &App) -> usize {
        OPERATION_COLUMNS.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.lines.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        column(OPERATION_COLUMNS[self.order.get(col_ix)])
    }

    fn move_column(
        &mut self,
        col_ix: usize,
        to_ix: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) {
        self.order.move_column(col_ix, to_ix);
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let col = self.order.get(col_ix);
        let text = self.line_cell(row_ix, col);
        match self.lines.get(row_ix) {
            Some(Line::Setup { time, .. }) => {
                let muted = cx.theme().muted_foreground;
                let partial = time.as_ref().is_some_and(Cycle::partial);
                match col {
                    1 => h_flex()
                        .gap_1p5()
                        .w_full()
                        .overflow_hidden()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(Icon::new(IconName::Layers).small().text_color(muted))
                        .child(div().truncate().child(text))
                        .into_any_element(),
                    _ => text_cell(text)
                        .font_weight(FontWeight::SEMIBOLD)
                        .when(partial, |d| d.text_color(muted))
                        .into_any_element(),
                }
            }
            _ => text_cell(text).into_any_element(),
        }
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        (row_ix < self.lines.len()).then(|| self.line_cell(row_ix, self.order.get(col_ix)))
    }

    fn context_menu(
        &mut self,
        row_ix: usize,
        menu: PopupMenu,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let all = self.text(0..self.rows.len(), true);
        let count = self.rows.len();
        let ix = match self.lines.get(row_ix) {
            Some(Line::Operation(ix)) => Some(*ix),
            _ => None,
        };
        let one = ix.map(|ix| self.text([ix], false));
        let jump = self
            .operation(row_ix)
            .and_then(|op| op.tool_number)
            .and_then(|number| Some((number, self.show_tool.clone()?)));
        menu.when_some(one, |menu, one| {
            menu.item(
                PopupMenuItem::new("Copy operation")
                    .icon(Icon::new(IconName::Copy))
                    .on_click(move |_, window, cx| {
                        copy(one.clone(), "Operation copied", window, cx);
                    }),
            )
        })
        .item(
            PopupMenuItem::new(format!("Copy operation list ({count})"))
                .icon(Icon::new(IconName::ClipboardList))
                .on_click(move |_, window, cx| {
                    copy(
                        all.clone(),
                        "Operation list copied: paste it into a spreadsheet",
                        window,
                        cx,
                    );
                }),
        )
        .when_some(jump, |menu, (number, jump)| {
            menu.item(
                PopupMenuItem::new(format!("Show tool T{number}"))
                    .icon(Icon::new(IconName::Wrench))
                    .on_click(move |_, window, cx| jump(number, window, cx)),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use cam_db::{OperationRow, ToolRow};

    use super::{Cycle, Line, OperationsTable, ToolsTable};

    #[test]
    fn tools_copy_as_tab_separated_text() {
        let table = ToolsTable {
            rows: vec![
                ToolRow {
                    tool_number: 3,
                    diameter: Some(6.0),
                    tool_type: "DRILL".into(),
                    name: "HSS\tdrill".into(),
                    cutting_length: Some(24.0),
                    stick_out: Some(35.0),
                    uses: Some(2),
                    min_z: Some(-25.5),
                    ..ToolRow::default()
                },
                ToolRow {
                    tool_number: 7,
                    diameter: Some(10.0),
                    name: "D10 SPOT DRILL".into(),
                    ..ToolRow::default()
                },
            ],
            ..ToolsTable::default()
        };
        assert_eq!(
            table.text([0], false),
            "T3\tØ6\t\tDRILL\tHSS drill\t2\t-25.5\t24\t35\t"
        );
        let all = table.text(0..2, true);
        let lines: Vec<&str> = all.split("\r\n").collect();
        assert_eq!(
            lines[0],
            "T#\tØ\tR\tType\tName\tOps\tMin Z\tCL\tOHL\tHolder"
        );
        assert_eq!(
            lines[2], "T7\tØ10\t\tSpot drill\tD10 SPOT DRILL\t\t\t\t\t",
            "no type: the kind read from the name"
        );
    }

    fn op(setup: &str, name: &str, time: &str) -> OperationRow {
        OperationRow {
            setup: setup.into(),
            job_name: name.into(),
            time_total: time.into(),
            ..OperationRow::default()
        }
    }

    #[test]
    fn cycle_adds_the_known_times() {
        let mut table = OperationsTable::default();
        table.set_rows(vec![op("", "a", "0:02:18"), op("", "b", "1:59:50")]);
        let cycle = table.cycle().unwrap();
        assert_eq!((cycle.short(), cycle.partial()), ("2:02:08".into(), false));
        table.set_rows(vec![op("", "a", "0:02:18"), op("", "b", "")]);
        let cycle = table.cycle().unwrap();
        assert_eq!(
            cycle.short(),
            "≥ 0:02:18",
            "a lower bound when a time is missing"
        );
        table.set_rows(vec![op("", "a", "")]);
        assert_eq!(table.cycle(), None);
    }

    #[test]
    fn setups_open_with_a_line() {
        let mut table = OperationsTable::default();
        table.set_rows(vec![op("", "a", ""), op("", "b", "")]);
        assert_eq!(
            table.lines,
            [Line::Operation(0), Line::Operation(1)],
            "one setup: no line"
        );

        table.set_rows(vec![op("", "a", ""), op("TURNED OVER", "b", "")]);
        assert_eq!(table.lines[0], Line::Operation(0), "in the tree, no name");
        assert_eq!(table.line_cell(1, 1), "TURNED OVER · 1 ops");
        table.set_rows(vec![op("Setup", "a", ""), op("", "b", "")]);
        assert_eq!(table.line_cell(2, 1), "Not in the CAM tree · 1 ops");

        table.set_rows(vec![
            op("Setup", "a", "0:01:00"),
            op("Setup", "b", ""),
            op("SIDE 2", "c", "0:00:30"),
        ]);
        assert_eq!(table.lines.len(), 5);
        assert_eq!(table.line_cell(0, 1), "Setup · 2 ops");
        assert_eq!(table.line_cell(0, 3), "≥ 0:01:00");
        assert_eq!(table.line_cell(3, 1), "SIDE 2 · 1 ops");
        assert_eq!(table.line_cell(4, 1), "c");
        assert_eq!(table.operation(3), None);
        assert_eq!(table.operation(4).map(|o| o.job_name.as_str()), Some("c"));
        assert_eq!(
            table.text([2], false),
            "SIDE 2\t\tc\t\t0:00:30\t\t\t",
            "copied with its setup"
        );
        let _ = Cycle::of(&table.rows);
    }

    #[test]
    fn tools_are_found_in_the_lines() {
        let mut table = OperationsTable::default();
        let mut a = op("Setup", "a", "");
        a.tool_number = Some(5);
        let mut b = op("SIDE 2", "b", "");
        b.tool_number = Some(7);
        table.set_rows(vec![a, b]);
        assert_eq!(table.line_of_tool(7), Some(3));
        assert_eq!(table.line_of_tool(9), None);
    }

    #[test]
    fn moved_columns_copy_as_shown() {
        let mut table = OperationsTable::default();
        let mut a = op("Setup", "a", "0:01:00");
        a.tool_number = Some(5);
        table.set_rows(vec![a]);
        // T# after the operation name.
        table.order.move_column(0, 1);
        assert_eq!(table.text([0], false), "Setup\ta\tT5\t\t0:01:00\t\t\t");
        assert_eq!(table.column_order()[..2], ["job", "tool"]);
        let mut fresh = OperationsTable::default();
        fresh.set_column_order(&table.column_order());
        assert_eq!(fresh.order, table.order);
    }
}
