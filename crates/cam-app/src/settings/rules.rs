//! Lists of rules: which part of a path or a text holds a detail.

use cam_core::patterns::{PatternSet, Rule, RuleKind};
use cam_db::Detail;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_kit::component::{ActiveTheme, Disableable, Icon, IndexPath, Sizable, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, AppContext, Context, Div, Entity, ParentElement, SharedString, Styled, Subscription,
    Window, div, px,
};

use super::view::{Picker, SettingsView, text_input, watch};

/// Customers are found in the paths of projects, other details in the text of
/// their files.
fn on_paths(detail: Detail) -> bool {
    detail == Detail::Customer
}

fn kind_label(kind: RuleKind, on_paths: bool) -> &'static str {
    match (kind, on_paths) {
        (RuleKind::SegmentFromStart, true) => "Folder N from the drive",
        (RuleKind::SegmentFromEnd, true) => "Folder N from the project",
        (RuleKind::SegmentFromStart, false) => "Line N from the top",
        (RuleKind::SegmentFromEnd, false) => "Line N from the bottom",
        (RuleKind::After, true) => "Folder after text",
        (RuleKind::After, false) => "Text after",
        (RuleKind::Before, true) => "Folder before text",
        (RuleKind::Before, false) => "Line before text",
        (RuleKind::Between, _) => "Text between",
        (RuleKind::Regex, _) => "Regular expression",
    }
}

fn value_placeholder(kind: RuleKind, on_paths: bool) -> &'static str {
    match (kind, on_paths) {
        (RuleKind::SegmentFromStart, true) => "N (0 = drive)",
        (RuleKind::SegmentFromEnd, true) => "N (1 = the project itself)",
        (RuleKind::SegmentFromStart | RuleKind::SegmentFromEnd, false) => "N",
        (RuleKind::After, true) => "Jobs\\",
        (RuleKind::After, false) => "MACHINE:",
        (RuleKind::Before, true) => "\\Programs",
        (RuleKind::Before, false) => "text after the wanted line",
        (RuleKind::Between, _) => "start text",
        (RuleKind::Regex, true) => "Jobs/([^/]+)",
        (RuleKind::Regex, false) => "MACHINE\\s*=\\s*(.+)",
    }
}

pub(super) struct RuleRow {
    pub kind: RuleKind,
    picker: Picker,
    value: Entity<InputState>,
    end: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl RuleRow {
    pub fn rule(&self, cx: &App) -> Rule {
        Rule {
            kind: self.kind,
            value: self.value.read(cx).value().to_string(),
            end: self.end.read(cx).value().to_string(),
        }
    }

    pub fn is_blank(&self, cx: &App) -> bool {
        self.value.read(cx).value().trim().is_empty() && self.end.read(cx).value().trim().is_empty()
    }
}

/// What `rule` finds in `sample`, or what is wrong with it.
fn outcome(rule: &Rule, blank: bool, detail: Detail, sample: &str, cx: &App) -> Div {
    if blank {
        div()
    } else if let Some(problem) = rule.problem() {
        div().text_color(cx.theme().danger).child(problem)
    } else {
        let (set, _) = PatternSet::parse(&[rule.to_line()]);
        let found = if on_paths(detail) {
            set.customer_name(sample)
        } else {
            set.field_value(sample)
        };
        match found {
            Some(value) => div().child(format!("finds {value}")),
            None => div()
                .text_color(cx.theme().muted_foreground)
                .child("finds nothing in the example"),
        }
    }
}

impl SettingsView {
    pub(super) fn add_rule(
        &mut self,
        detail: Detail,
        rule: &Rule,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let on_paths = on_paths(detail);
        let labels: Vec<String> = RuleKind::ALL
            .iter()
            .map(|k| kind_label(*k, on_paths).to_string())
            .collect();
        let selected = RuleKind::ALL.iter().position(|k| *k == rule.kind);
        let picker = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(labels),
                selected.map(IndexPath::new),
                window,
                cx,
            )
        });
        let value = text_input(
            rule.value.clone(),
            value_placeholder(rule.kind, on_paths),
            window,
            cx,
        );
        let end = text_input(rule.end.clone(), "end text", window, cx);
        let subscriptions = vec![
            cx.subscribe_in(
                &picker,
                window,
                move |this, picker, event: &SelectEvent<SearchableVec<String>>, window, cx| {
                    let SelectEvent::Confirm(Some(label)) = event else {
                        return;
                    };
                    let Some(kind) = RuleKind::ALL
                        .into_iter()
                        .find(|k| kind_label(*k, on_paths) == label)
                    else {
                        return;
                    };
                    if let Some(row) = this
                        .rules_mut(detail)
                        .iter_mut()
                        .find(|r| r.picker.entity_id() == picker.entity_id())
                    {
                        row.kind = kind;
                        let placeholder = value_placeholder(kind, on_paths);
                        row.value
                            .update(cx, |v, cx| v.set_placeholder(placeholder, window, cx));
                    }
                    cx.notify();
                },
            ),
            watch(&value, cx),
            watch(&end, cx),
        ];
        self.rules_mut(detail).push(RuleRow {
            kind: rule.kind,
            picker,
            value,
            end,
            _subscriptions: subscriptions,
        });
        cx.notify();
    }

    fn move_rule(&mut self, detail: Detail, ix: usize, down: bool, cx: &mut Context<Self>) {
        let rows = self.rules_mut(detail);
        let to = if down { ix + 1 } else { ix.wrapping_sub(1) };
        if to < rows.len() {
            rows.swap(ix, to);
            cx.notify();
        }
    }

    fn remove_rule(&mut self, detail: Detail, ix: usize, cx: &mut Context<Self>) {
        let rows = self.rules_mut(detail);
        if ix < rows.len() {
            rows.remove(ix);
            cx.notify();
        }
    }

    /// The rules of `detail`, each with what it finds in `sample`.
    pub(super) fn render_rules(&self, detail: Detail, sample: &str, cx: &mut Context<Self>) -> Div {
        let rows = self.rules(detail);
        let count = rows.len();
        let key = detail.key();
        let muted = cx.theme().muted_foreground;
        let row_views: Vec<Div> = rows
            .iter()
            .enumerate()
            .map(|(ix, row)| {
                let rule = row.rule(cx);
                let outcome = outcome(&rule, row.is_blank(cx), detail, sample, cx);
                v_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_2()
                            // A rule is only numbered when the order matters.
                            .when(count > 1, |r| {
                                r.child(
                                    div()
                                        .w(px(16.))
                                        .text_sm()
                                        .text_color(muted)
                                        .child(format!("{}.", ix + 1)),
                                )
                            })
                            .child(
                                div()
                                    .w(px(220.))
                                    .child(Select::new(&row.picker).small().menu_width(px(260.))),
                            )
                            .child(div().flex_1().child(Input::new(&row.value).small()))
                            .when(row.kind == RuleKind::Between, |r| {
                                r.child(div().w(px(120.)).child(Input::new(&row.end).small()))
                            })
                            .when(count > 1, |r| {
                                r.child(
                                    Button::new(SharedString::from(format!("{key}-up-{ix}")))
                                        .icon(Icon::new(IconName::ArrowUp))
                                        .ghost()
                                        .xsmall()
                                        .tooltip("Try earlier")
                                        .disabled(ix == 0)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.move_rule(detail, ix, false, cx);
                                        })),
                                )
                                .child(
                                    Button::new(SharedString::from(format!("{key}-down-{ix}")))
                                        .icon(Icon::new(IconName::ArrowDown))
                                        .ghost()
                                        .xsmall()
                                        .tooltip("Try later")
                                        .disabled(ix + 1 == count)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.move_rule(detail, ix, true, cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new(SharedString::from(format!("{key}-remove-{ix}")))
                                    .icon(Icon::new(IconName::X))
                                    .ghost()
                                    .xsmall()
                                    .tooltip("Remove the rule")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.remove_rule(detail, ix, cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .pl(px(if count > 1 { 24. } else { 0. }))
                            .text_size(px(13.))
                            .truncate()
                            .child(outcome),
                    )
            })
            .collect();
        let new_rule = Rule::new(RuleKind::After, "");
        v_flex().gap_2().children(row_views).child(
            h_flex().child(
                Button::new(SharedString::from(format!("{key}-add")))
                    .icon(Icon::new(IconName::Plus))
                    .label("Add a rule")
                    .small()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.add_rule(detail, &new_rule, window, cx);
                    })),
            ),
        )
    }
}
