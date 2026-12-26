//! Project details: the customer, machine and material of the projects, where
//! they are found and what they are called.
//!
//! One detail at a time, and everything about it in one place: how many
//! projects have it, where it comes from, its names.

use cam_core::patterns::{PatternSet, path_segments};
use cam_db::Detail;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants};
use gpui_kit::component::input::{Input, InputState, Textarea};
use gpui_kit::component::select::Select;
use gpui_kit::component::{ActiveTheme, Icon, Sizable, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FontWeight, IntoElement, ParentElement, Styled, div, px,
};

use super::view::{Fold, SettingsView};
use crate::ui::Segment;

/// How many values of a detail that cannot be renamed are listed.
const VALUES_SHOWN: usize = 10;

pub(super) fn label(detail: Detail) -> &'static str {
    match detail {
        Detail::Customer => "Customer",
        Detail::Machine => "Machine",
        Detail::Material => "Material",
        Detail::PostProcessor => "Post-processor",
        Detail::StockType => "Stock type",
    }
}

fn projects(count: usize) -> String {
    match count {
        1 => "1 project".to_string(),
        n => format!("{n} projects"),
    }
}

impl SettingsView {
    pub(super) fn render_details(&self, cx: &mut Context<Self>) -> Div {
        let detail = self.detail;
        let tabs = ButtonGroup::new("detail")
            .small()
            .children(Detail::ALL.iter().map(|d| {
                Button::new(d.key())
                    .label(label(*d))
                    .segment(!self.reading && detail == *d)
            }))
            .child(
                Button::new("reading")
                    .label("Programs and tools")
                    .segment(self.reading),
            )
            .on_click(cx.listener(|this, clicked: &Vec<usize>, _, cx| {
                if let Some(ix) = clicked.first() {
                    this.reading = *ix == Detail::ALL.len();
                    this.detail = Detail::ALL.get(*ix).copied().unwrap_or(this.detail);
                    this.all_names = false;
                    cx.notify();
                }
            }));
        if self.reading {
            return v_flex()
                .gap_6()
                .child(h_flex().child(tabs))
                .children(self.render_reading(cx));
        }
        v_flex()
            .gap_6()
            .child(
                v_flex()
                    .gap_3()
                    .child(h_flex().child(tabs))
                    .child(self.render_coverage(cx)),
            )
            .map(|d| match detail {
                Detail::Customer => d.children(self.render_customer(cx)),
                _ => d.children(self.render_detail(detail, cx)),
            })
    }

    /// How the files of a project are read.
    fn render_reading(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let field = |input: &Entity<InputState>| div().w(px(320.)).child(Input::new(input).small());
        vec![
            Self::line("Program files")
                .child(field(&self.programs))
                .child(Self::note(
                    "The extensions your post-processors give their programs. A program tells \
                     the tool, depth and speed of each operation, and which axes move.",
                    cx,
                ))
                .into_any_element(),
            Self::line("Tool names")
                .child(field(&self.tool_words))
                .child(Self::note(
                    "Words that come with a number and are no part of the name: with KEGEL, the \
                     tool DRILL 6 KEGEL 90 is called DRILL 6. Only for tools that programs \
                     alone name.",
                    cx,
                ))
                .into_any_element(),
            Self::line("Letters")
                .children(
                    self.letters_picker
                        .as_ref()
                        .map(|p| div().w(px(320.)).child(Select::new(p).small())),
                )
                .child(Self::note(
                    "Choose your language if names of machines, setups or tools are garbled. \
                     Automatic goes by the language of Windows.",
                    cx,
                ))
                .into_any_element(),
        ]
    }

    /// How many projects have the detail: whether there is anything to do.
    fn render_coverage(&self, cx: &App) -> Div {
        let what = label(self.detail).to_lowercase();
        let total = self.projects();
        let have: usize = self.found(self.detail).iter().map(|(_, n)| n).sum();
        let text = if total == 0 {
            "No projects yet. Add folders and scan them first.".to_string()
        } else if have == 0 {
            format!("No project has a {what} yet.")
        } else if have >= total {
            format!("All {} have a {what}.", projects(total))
        } else {
            format!("{have} of {} have a {what}.", projects(total))
        };
        div()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child(text)
    }

    fn render_customer(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let sample = self.sample_path.read(cx).value().to_string();
        let segments: Vec<String> = path_segments(&sample)
            .into_iter()
            .map(str::to_string)
            .collect();
        let (patterns, _) = PatternSet::parse(&self.lines(Detail::Customer, cx));
        let raw = patterns.customer_name(&sample).map(|r| r.to_lowercase());
        let chosen = segments
            .iter()
            .position(|s| raw.as_deref() == Some(s.to_lowercase().as_str()));
        let muted = cx.theme().muted_foreground;
        let count = segments.len();
        let parts: Vec<Div> = segments
            .iter()
            .enumerate()
            .map(|(ix, segment)| {
                h_flex()
                    .gap_1()
                    .child(
                        Button::new(("segment", ix))
                            .label(segment.clone())
                            .small()
                            .map(|b| {
                                if chosen == Some(ix) {
                                    b.primary()
                                } else {
                                    b.outline()
                                }
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.choose_folder(ix, window, cx);
                            })),
                    )
                    .when(ix + 1 < count, |d| {
                        d.child(Icon::new(IconName::ChevronRight).xsmall().text_color(muted))
                    })
            })
            .collect();
        let customer = self.customer_of(&sample, cx);
        let rules = Fold::Rules(Detail::Customer);
        vec![
            Self::line("Example")
                .map(|d| match &self.path_picker {
                    Some(picker) => d.child(Select::new(picker).small().menu_width(px(640.))),
                    None => d.child(Input::new(&self.sample_path).small()),
                })
                .into_any_element(),
            Self::line("Its customer")
                .child(Self::note("Click the folder named after the customer.", cx))
                .child(h_flex().flex_wrap().gap_1().children(parts))
                .child(
                    h_flex()
                        .gap_2()
                        .text_sm()
                        .child(match &customer {
                            Some(_) => "Customer:",
                            None => "Customer: none",
                        })
                        .children(
                            customer
                                .map(|name| div().font_weight(FontWeight::SEMIBOLD).child(name)),
                        ),
                )
                .into_any_element(),
            Self::line("Customers found")
                .child(self.render_names(Detail::Customer, cx))
                .into_any_element(),
            Self::line("")
                .child(self.fold_button(rules, "Customers in different places", cx))
                .when(self.is_open(rules), |d| {
                    d.child(Self::note(
                        "When one folder is not enough: rules are tried from the top, the first \
                         that finds something wins.",
                        cx,
                    ))
                    .child(self.render_rules(Detail::Customer, &sample, cx))
                })
                .into_any_element(),
        ]
    }

    /// A detail that is read from the project files.
    fn render_detail(&self, detail: Detail, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let sample = self.sample_text.read(cx).value().to_string();
        let what = label(detail).to_lowercase();
        let rules = Fold::Rules(detail);
        let (set, _) = PatternSet::parse(&self.lines(detail, cx));
        let outcome = match set.field_value(&sample) {
            Some(value) => format!("The rules find: {value}"),
            None => "The rules find nothing here, so the built-in search is used.".to_string(),
        };
        let found = match detail {
            _ if self.found(detail).is_empty() => None,
            Detail::Machine => {
                Some(Self::line("Machines found").child(self.render_names(detail, cx)))
            }
            _ => Some(Self::line("Found").child(self.render_values(detail, cx))),
        };
        let mut lines: Vec<AnyElement> = Vec::new();
        lines.extend(found.map(IntoElement::into_any_element));
        lines.push(
            Self::line("")
                .child(self.fold_button(rules, format!("If a {what} is missing or wrong"), cx))
                .when(self.is_open(rules), |d| {
                    d.child(Self::note(
                        format!(
                            "A rule finds the {what} in the text of the project files. Rules are \
                             tried from the top, before the built-in search."
                        ),
                        cx,
                    ))
                    .child(self.render_rules(detail, &sample, cx))
                    .child(
                        v_flex()
                            .gap_2()
                            .pt_2()
                            .child(div().text_sm().child("Try it on the text of a project"))
                            .when_some(self.text_picker.as_ref(), |d, picker| {
                                d.child(div().w(px(360.)).child(Select::new(picker).small()))
                            })
                            .child(Textarea::new(&self.sample_text))
                            .when(!set.is_empty(), |d| d.child(Self::note(outcome, cx))),
                    )
                })
                .into_any_element(),
        );
        lines
    }

    /// The names found, and what to show for each.
    fn render_names(&self, detail: Detail, cx: &mut Context<Self>) -> Div {
        let (listed, more) = self.listed_names(detail, cx);
        let muted = cx.theme().muted_foreground;
        if listed.is_empty() {
            return v_flex().child(Self::note(
                match detail {
                    Detail::Customer => "None yet: choose a folder above.",
                    _ => "None yet.",
                },
                cx,
            ));
        }
        let rows = self.names(detail);
        let lines: Vec<Div> = listed
            .iter()
            .filter_map(|(name, count)| {
                let row = rows.iter().find(|r| r.from.eq_ignore_ascii_case(name))?;
                Some(
                    h_flex()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_sm()
                                .child(name.clone()),
                        )
                        .child(
                            div()
                                .w(px(80.))
                                .text_size(px(13.))
                                .text_color(muted)
                                .child(projects(*count)),
                        )
                        .child(div().flex_1().min_w_0().child(Input::new(&row.to).small())),
                )
            })
            .collect();
        v_flex()
            .gap_1p5()
            .child(
                h_flex()
                    .gap_3()
                    .text_size(px(13.))
                    .text_color(muted)
                    .child(div().flex_1().child("In the projects"))
                    .child(div().w(px(80.)))
                    .child(div().flex_1().child("Show as")),
            )
            .children(lines)
            .when(more > 0, |d| {
                d.child(
                    h_flex().ml(px(-8.)).child(
                        Button::new("all-names")
                            .label(format!("Show {more} more"))
                            .ghost()
                            .small()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.all_names = true;
                                cx.notify();
                            })),
                    ),
                )
            })
            .child(Self::note(
                match detail {
                    Detail::Customer => {
                        "Give two spellings of one customer the same name to merge them."
                    }
                    _ => "Give a machine the name your shop uses for it.",
                },
                cx,
            ))
    }

    /// The values of a detail that keeps its names.
    fn render_values(&self, detail: Detail, cx: &App) -> Div {
        let found = self.found(detail);
        let muted = cx.theme().muted_foreground;
        let more = found.len().saturating_sub(VALUES_SHOWN);
        v_flex()
            .gap_1()
            .children(found.iter().take(VALUES_SHOWN).map(|(value, count)| {
                h_flex()
                    .gap_3()
                    .text_sm()
                    .child(div().flex_1().min_w_0().truncate().child(value.clone()))
                    .child(
                        div()
                            .w(px(80.))
                            .text_size(px(13.))
                            .text_color(muted)
                            .child(projects(*count)),
                    )
            }))
            .when(more > 0, |d| {
                d.child(Self::note(format!("and {more} more"), cx))
            })
    }
}
