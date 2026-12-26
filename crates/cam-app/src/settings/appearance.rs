//! Appearance: the theme, dates, and the columns of the projects table.

use gpui_kit::component::button::{Button, ButtonGroup};
use gpui_kit::component::{Sizable, h_flex, v_flex};
use gpui_kit::{Context, Div, ParentElement, Styled, div, px};

use super::view::SettingsView;
use super::{DateFormat, ThemeChoice};
use crate::results::OPTIONAL_COLUMNS;
use crate::ui::Segment;

impl SettingsView {
    pub(super) fn render_appearance(&self, cx: &mut Context<Self>) -> Div {
        let columns: Vec<Div> = OPTIONAL_COLUMNS
            .iter()
            .map(|(key, name)| {
                let shown = !self.hidden_columns.iter().any(|h| h == key);
                div().w(px(180.)).child(Self::check(
                    format!("column-{key}"),
                    *name,
                    shown,
                    None,
                    move |this, on| {
                        this.hidden_columns.retain(|h| h != key);
                        if !on {
                            this.hidden_columns.push(key.to_string());
                        }
                    },
                    cx,
                ))
            })
            .collect();
        v_flex()
            .gap_6()
            .child(
                Self::line("Theme")
                    .child(
                        h_flex().child(
                            ButtonGroup::new("theme-choice")
                                .small()
                                .children(ThemeChoice::ALL.iter().map(|t| {
                                    Button::new(t.as_setting())
                                        .label(t.label())
                                        .segment(self.theme == *t)
                                }))
                                .on_click(cx.listener(|this, clicked: &Vec<usize>, _, cx| {
                                    if let Some(ix) = clicked.first() {
                                        this.theme = ThemeChoice::ALL[*ix];
                                        cx.notify();
                                    }
                                })),
                        ),
                    )
                    .child(Self::note(
                        "System follows the light or dark setting of Windows.",
                        cx,
                    )),
            )
            .child(
                Self::line("Dates").child(
                    h_flex().child(
                        ButtonGroup::new("date-format")
                            .small()
                            .children(DateFormat::ALL.iter().map(|f| {
                                Button::new(f.as_setting())
                                    .label(f.format("2024-05-31T14:30"))
                                    .segment(self.date_format == *f)
                            }))
                            .on_click(cx.listener(|this, clicked: &Vec<usize>, _, cx| {
                                if let Some(ix) = clicked.first() {
                                    this.date_format = DateFormat::ALL[*ix];
                                    cx.notify();
                                }
                            })),
                    ),
                ),
            )
            .child(
                Self::line("Table columns")
                    .child(h_flex().flex_wrap().gap_y_2().children(columns))
                    .child(Self::note(
                        "Search and filters use hidden columns too. In the table, a right click on a \
                         header offers the same list, and dragging it moves the column.",
                        cx,
                    )),
            )
    }
}
