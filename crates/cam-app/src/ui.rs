//! Small pieces of the interface shared by the windows.

use gpui_kit::component::Selectable;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::theme::Theme;
use gpui_kit::component::{ActiveTheme, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Div, FontWeight, Hsla, IntoElement, ParentElement, RenderOnce, SharedString,
    Styled, Window, div, px, rgb,
};

/// The blue that marks what is chosen or changed.
pub fn accent() -> Hsla {
    rgb(0x3b_82_f6).into()
}

/// About how wide `text` is drawn, when a character takes `advance` pixels.
#[expect(
    clippy::cast_precision_loss,
    reason = "the characters of a cell or a title, never millions"
)]
pub fn text_width(text: &str, advance: f32) -> f32 {
    text.chars().count() as f32 * advance
}

/// How much of `all` is `done`, in percent.
#[expect(
    clippy::cast_precision_loss,
    reason = "for the length of a bar on the screen"
)]
pub fn percent(done: usize, all: usize) -> f32 {
    if all == 0 {
        return 0.0;
    }
    done as f32 * 100.0 / all as f32
}

/// A small label that `remove` takes away.
pub fn chip(text: impl Into<SharedString>, remove: Button, cx: &App) -> Div {
    h_flex()
        .gap_1()
        .pl_2()
        .rounded_md()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().secondary)
        .text_sm()
        .child(div().min_w_0().truncate().child(text.into()))
        .child(remove)
}

/// Make the selected row of tables and lists stand out. The themes' own colour
/// is all but the background (contrast 1.1, less than the row under the mouse
/// has): GPUI Kit caps its opacity at 20 %. To be called after every change of
/// the theme, which sets the colours anew.
pub fn mark_selection(cx: &mut App) {
    let opacity = if cx.theme().is_dark() { 0.4 } else { 0.3 };
    let selected = accent().opacity(opacity);
    Theme::update(cx, |theme| {
        theme.table_active = selected;
        theme.list_active = selected;
    });
}

/// A small note under a control.
pub fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(px(13.))
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

/// One line of a page or a form: what it is about, and its controls. The
/// labels stand in one column, so a page can be skimmed along its left edge.
#[derive(IntoElement)]
pub struct Line {
    label: SharedString,
    content: Div,
}

impl Line {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Line {
            label: label.into(),
            content: v_flex().flex_1().min_w_0().gap_2(),
        }
    }
}

impl ParentElement for Line {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.content.extend(elements);
    }
}

impl RenderOnce for Line {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        h_flex()
            .items_start()
            .gap_4()
            .child(
                div()
                    .w(px(130.))
                    .flex_none()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(self.label),
            )
            .child(self.content)
    }
}

/// One choice of a segmented control (a `ButtonGroup` without its own
/// variant): the chosen one is filled, the others are outlined, so the
/// current choice reads at a glance (the group's own selected style is
/// barely darker than the rest).
pub trait Segment {
    fn segment(self, selected: bool) -> Self;
}

impl Segment for Button {
    fn segment(self, selected: bool) -> Self {
        if selected {
            self.primary().selected(true)
        } else {
            self.outline()
        }
    }
}

/// The order a table shows its columns in, as indices into the table's
/// column definitions. Dragging a header moves the header; the table's
/// delegate must move its cells the same way, through this.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnOrder(Vec<usize>);

impl ColumnOrder {
    /// The definition order of `count` columns.
    pub fn new(count: usize) -> Self {
        ColumnOrder((0..count).collect())
    }

    /// The columns named in `saved` first (unknown names are skipped), then
    /// the others in definition order; `keys` names the definitions.
    pub fn from_keys(keys: &[&str], saved: &[String]) -> Self {
        let mut order = Vec::with_capacity(keys.len());
        for ix in saved
            .iter()
            .filter_map(|s| keys.iter().position(|k| k == s))
            .chain(0..keys.len())
        {
            if !order.contains(&ix) {
                order.push(ix);
            }
        }
        ColumnOrder(order)
    }

    /// The order as definition names, for saving.
    pub fn keys(&self, keys: &[&str]) -> Vec<String> {
        self.0
            .iter()
            .filter_map(|&ix| keys.get(ix).map(ToString::to_string))
            .collect()
    }

    #[cfg(test)]
    pub fn is_default(&self) -> bool {
        self.0.iter().enumerate().all(|(pos, &ix)| pos == ix)
    }

    /// The definition index of the column shown at `col` (all shown).
    pub fn get(&self, col: usize) -> usize {
        self.0.get(col).copied().unwrap_or(col)
    }

    /// The shown columns, in order: definition indices for which `shown`
    /// holds.
    pub fn shown(&self, shown: impl Fn(usize) -> bool) -> Vec<usize> {
        self.0.iter().copied().filter(|&ix| shown(ix)).collect()
    }

    /// Move the shown column at `from` so that it ends up at `to` among the
    /// shown columns (as the table moves its header: remove, then insert).
    /// A hidden column keeps its place after the column it followed.
    pub fn move_shown(&mut self, from: usize, to: usize, shown: impl Fn(usize) -> bool) {
        let mut moved = self.shown(&shown);
        if from >= moved.len() || to >= moved.len() || from == to {
            return;
        }
        let column = moved.remove(from);
        moved.insert(to, column);
        let mut order = moved;
        for (pos, &ix) in self.0.iter().enumerate() {
            if shown(ix) {
                continue;
            }
            let after = self.0[..pos].iter().rev().find(|p| order.contains(p));
            let at = after.map_or(0, |p| order.iter().position(|x| x == p).unwrap() + 1);
            order.insert(at, ix);
        }
        self.0 = order;
    }

    /// [`move_shown`](Self::move_shown) for a table that shows every column.
    pub fn move_column(&mut self, from: usize, to: usize) {
        self.move_shown(from, to, |_| true);
    }
}

#[cfg(test)]
mod tests {
    use super::ColumnOrder;

    #[test]
    fn columns_move_like_their_headers() {
        let mut order = ColumnOrder::new(4);
        order.move_column(0, 2);
        assert_eq!(order.shown(|_| true), [1, 2, 0, 3]);
        order.move_column(3, 0);
        assert_eq!(order.shown(|_| true), [3, 1, 2, 0]);
        order.move_column(1, 9);
        assert_eq!(order.shown(|_| true), [3, 1, 2, 0], "out of range: no move");
    }

    #[test]
    fn hidden_columns_keep_their_place() {
        // 0 1 2 3 4, with 2 hidden: shown 0 1 3 4. Move 4 to the front.
        let mut order = ColumnOrder::new(5);
        order.move_shown(3, 0, |ix| ix != 2);
        assert_eq!(order.shown(|ix| ix != 2), [4, 0, 1, 3]);
        assert_eq!(order.shown(|_| true), [4, 0, 1, 2, 3], "2 still follows 1");
    }

    #[test]
    fn saved_by_name() {
        let keys = ["name", "folder", "machine", "size"];
        let mut order = ColumnOrder::new(keys.len());
        order.move_column(3, 1);
        let saved = order.keys(&keys);
        assert_eq!(saved, ["name", "size", "folder", "machine"]);
        assert_eq!(ColumnOrder::from_keys(&keys, &saved), order);
        // A column added later, and a removed one, in an old saved order.
        let old = vec!["size".to_string(), "gone".into(), "name".into()];
        assert_eq!(
            ColumnOrder::from_keys(&keys, &old).shown(|_| true),
            [3, 0, 1, 2]
        );
        assert!(ColumnOrder::new(3).is_default() && !order.is_default());
    }
}
