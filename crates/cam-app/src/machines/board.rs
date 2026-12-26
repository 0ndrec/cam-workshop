//! What the Machines screen shows: the machines on the left with what is on
//! them now, the setups and jobs of the chosen one on the right.
//!
//! Jobs, setups and machines are dragged into order, to another setup or to
//! another machine; the right-click menus and the `…` buttons do the same.

use std::rc::Rc;

use cam_core::fmt::{fmt_hms, fmt_span};
use cam_db::plan::{Endpoint, Job, Machine, MachineSetup, Place, Plan, PlanTime};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::resizable::{h_resizable, resizable_panel};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme, Icon, Selectable, Sizable, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    Anchor, AnyElement, App, AppContext, ClickEvent, ClipboardItem, Context, Div, ElementId,
    FontWeight, InteractiveElement, IntoElement, ParentElement, Pixels, Render, SharedString,
    Stateful, StatefulInteractiveElement, StyleRefinement, Styled, WeakEntity, Window, div, px,
    relative, transparent_black,
};

use super::{MachinesEvent, MachinesView, Turn, count, open_ids, setup_name, shifted, today};
use crate::ui::accent;

/// Widths of the columns of the jobs, after the name.
const QUANTITY: Pixels = px(84.);
const PER_PART: Pixels = px(84.);
const TOTAL: Pixels = px(108.);
const DUE: Pixels = px(92.);
const BUTTON: Pixels = px(28.);

/// What is being dragged.
#[derive(Clone)]
struct DragJob(i64, SharedString);
#[derive(Clone)]
struct DragSetup(i64, SharedString);
#[derive(Clone)]
struct DragMachine(i64, SharedString);

/// The label under the mouse while something is dragged.
struct Dragged(SharedString);

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(accent())
            .bg(cx.theme().popover)
            .text_color(cx.theme().popover_foreground)
            .text_sm()
            .child(self.0.clone())
    }
}

/// Where something is dropped is marked by a line above it…
fn before(style: StyleRefinement) -> StyleRefinement {
    style.border_color(accent())
}

/// …or by its background, when it goes inside.
fn inside(style: StyleRefinement) -> StyleRefinement {
    style.bg(accent().opacity(0.15))
}

/// `≥ 14 h 20 min`; `—` when nothing is known, nothing when there is nothing
/// to do.
fn time_text(time: PlanTime) -> String {
    match (time.seconds, time.complete) {
        (0, true) => String::new(),
        (0, false) => "—".to_string(),
        (seconds, true) => fmt_span(seconds),
        (seconds, false) => format!("≥ {}", fmt_span(seconds)),
    }
}

/// The last column: the button of the menu.
fn menu_cell(button: impl IntoElement) -> Div {
    h_flex().w(BUTTON).flex_none().justify_end().child(button)
}

const AT_LEAST: &str = "Some jobs have no time or no quantity, so it takes longer";

type Act = Rc<dyn Fn(&mut MachinesView, &mut Window, &mut Context<MachinesView>)>;

/// A menu item that does something with the view.
fn item(
    view: &WeakEntity<MachinesView>,
    label: impl Into<SharedString>,
    icon: IconName,
    act: impl Fn(&mut MachinesView, &mut Window, &mut Context<MachinesView>) + 'static,
) -> PopupMenuItem {
    let view = view.clone();
    PopupMenuItem::new(label)
        .icon(Icon::new(icon))
        .on_click(move |_, window, cx| {
            let _ = view.update(cx, |this, cx| act(this, window, cx));
        })
}

/// What the menu of a job is made of.
#[derive(Clone)]
struct JobMenu {
    view: WeakEntity<MachinesView>,
    plan: Rc<Plan>,
    id: i64,
    /// Where to put it to move it up or down.
    up: Option<Turn>,
    down: Option<Turn>,
}

impl JobMenu {
    fn build(
        &self,
        menu: PopupMenu,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenu {
        let (view, id) = (&self.view, self.id);
        let Some(job) = self.plan.job(id) else {
            return menu;
        };
        let (place, done, pinned) = (job.place, job.is_done(), job.pinned);
        let on_machine = self.plan.machine_of(place).is_some();
        let mut menu = menu.item(item(
            view,
            "Edit…",
            IconName::Pencil,
            move |this, w, cx| this.edit_job_by_id(id, w, cx),
        ));
        if on_machine && !done {
            let (label, icon) = if pinned {
                ("Unpin", IconName::PinOff)
            } else {
                ("Pin", IconName::Pin)
            };
            menu = menu.item(item(view, label, icon, move |this, w, cx| {
                this.pin(&[id], !pinned, w, cx);
            }));
        }
        let (label, icon) = if done {
            ("Not done", IconName::Undo2)
        } else {
            ("Done", IconName::CircleCheck)
        };
        menu = menu.item(item(view, label, icon, move |this, w, cx| {
            this.finish(id, !done, w, cx);
        }));
        menu = menu.separator();
        for (label, icon, to) in [
            ("Move up", IconName::ArrowUp, self.up),
            ("Move down", IconName::ArrowDown, self.down),
        ] {
            menu = menu.item(
                item(view, label, icon, move |this, w, cx| {
                    if let Some(turn) = to {
                        this.move_job(id, place, turn.before(), w, cx);
                    }
                })
                .disabled(to.is_none()),
            );
        }
        let (plan, to_view) = (Rc::clone(&self.plan), view.clone());
        menu = menu.submenu_with_icon(
            Some(Icon::new(IconName::MoveRight)),
            "Move to",
            window,
            cx,
            move |menu, _, _| {
                let mut menu = menu.scrollable(true).max_h(px(420.));
                for (place, label) in places(&plan, place) {
                    menu = match label {
                        Some(label) => menu.item(item(
                            &to_view,
                            label,
                            IconName::MoveRight,
                            move |this, w, cx| this.move_job(id, place, None, w, cx),
                        )),
                        None => menu.separator(),
                    };
                }
                menu
            },
        );
        if !job.project_path.is_empty() {
            let path = job.project_path.clone();
            menu = menu.separator().item(item(
                view,
                "Open project",
                IconName::ExternalLink,
                move |_, _, cx| cx.emit(MachinesEvent::OpenProject((&path).into())),
            ));
            if let Some(project) = self.plan.project(job).map(|p| p.id) {
                menu = menu.item(item(
                    view,
                    "Show in projects",
                    IconName::LocateFixed,
                    move |_, _, cx| cx.emit(MachinesEvent::ShowProject(project)),
                ));
            }
        }
        menu.separator().item(
            item(view, "Delete…", IconName::Trash, move |this, w, cx| {
                this.delete_job(id, w, cx);
            })
            .danger(),
        )
    }
}

/// Where a job at `from` can go: the setups of its machine, then the other
/// machines; `None` stands for a line between them.
fn places(plan: &Plan, from: Place) -> Vec<(Place, Option<String>)> {
    let here = plan.machine_of(from).map(|m| m.id);
    let mut places = Vec::new();
    if let Some(here) = here {
        for setup in plan.setups_of(here) {
            places.push((Place::Setup(setup.id), Some(setup_name(setup))));
        }
        if matches!(from, Place::Setup(_)) {
            places.push((Place::Machine(here), Some("No setup".to_string())));
        }
        places.retain(|(place, _)| *place != from);
        if !places.is_empty() {
            places.push((from, None));
        }
    }
    for machine in plan.machines.iter().filter(|m| Some(m.id) != here) {
        places.push((Place::Machine(machine.id), Some(machine.name.clone())));
    }
    if from != Place::Unassigned {
        places.push((Place::Unassigned, Some("No machine".to_string())));
    }
    places
}

/// Drop what is dragged as `T` with `drop`.
fn on_drop<T: 'static>(
    cx: &mut Context<MachinesView>,
    drop: impl Fn(&mut MachinesView, &T, &mut Window, &mut Context<MachinesView>) + 'static,
) -> impl Fn(&T, &mut Window, &mut App) + 'static {
    cx.listener(move |this, dragged: &T, window, cx| drop(this, dragged, window, cx))
}

fn list_row(id: impl Into<ElementId>, chosen: bool, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    let hover = theme.list_hover;
    v_flex()
        .id(id)
        .px_2()
        .py_1p5()
        .gap_0p5()
        .rounded_md()
        .border_t_2()
        .border_color(transparent_black())
        .text_sm()
        .cursor_pointer()
        .map(|d| {
            if chosen {
                d.bg(theme.list_active)
            } else {
                d.hover(move |s| s.bg(hover))
            }
        })
}

fn machine_menu(
    machine: &Machine,
    order: &[i64],
    cx: &mut Context<MachinesView>,
) -> impl Fn(PopupMenu) -> PopupMenu + Clone + use<> {
    let (view, id) = (cx.weak_entity(), machine.id);
    let (up, down) = (shifted(order, id, true), shifted(order, id, false));
    move |menu| {
        let mut menu = menu
            .item(item(
                &view,
                "Edit…",
                IconName::Pencil,
                move |this, w, cx| this.edit_machine(Some(id), w, cx),
            ))
            .item(item(
                &view,
                "Add job…",
                IconName::Plus,
                move |this, w, cx| this.add_job(Place::Machine(id), w, cx),
            ))
            .item(item(
                &view,
                "Add setup…",
                IconName::Plus,
                move |this, w, cx| {
                    this.choose(Some(id), cx);
                    this.edit_setup(None, w, cx);
                },
            ))
            .separator();
        for (label, icon, to) in [
            ("Move up", IconName::ArrowUp, up),
            ("Move down", IconName::ArrowDown, down),
        ] {
            menu = menu.item(
                item(&view, label, icon, move |this, w, cx| {
                    if let Some(turn) = to {
                        this.move_machine(id, turn.before(), w, cx);
                    }
                })
                .disabled(to.is_none()),
            );
        }
        menu.separator().item(
            item(&view, "Delete…", IconName::Trash, move |this, w, cx| {
                this.delete_machine(id, w, cx);
            })
            .danger(),
        )
    }
}

/// The button that pins a job to its machine; a tick when the job is done.
fn pin_button(job: &Job, on_machine: bool, cx: &mut Context<MachinesView>) -> AnyElement {
    let (id, pinned) = (job.id, job.pinned);
    let muted = cx.theme().muted_foreground;
    if job.is_done() {
        h_flex()
            .w(BUTTON)
            .justify_center()
            .text_color(muted)
            .child(Icon::new(IconName::CircleCheck).small())
            .into_any_element()
    } else if on_machine {
        Button::new(("pin", id.cast_unsigned()))
            .icon(Icon::new(IconName::Pin).text_color(if pinned {
                accent()
            } else {
                muted.opacity(0.5)
            }))
            .ghost()
            .xsmall()
            .selected(pinned)
            .tooltip(if pinned {
                "Pinned: on the machine now. Click to unpin"
            } else {
                "Pin: it is on the machine now"
            })
            .on_click(cx.listener(move |this, _, window, cx| this.pin(&[id], !pinned, window, cx)))
            .into_any_element()
    } else {
        div().into_any_element()
    }
}

/// The titles over the columns of the jobs.
fn render_columns(cx: &App) -> impl IntoElement {
    let cell = |width, text: &'static str| div().w(width).flex_none().text_right().child(text);
    h_flex()
        .gap_2()
        .px_1()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(div().w(BUTTON).flex_none())
        .child(div().flex_1().child("Job"))
        .child(cell(QUANTITY, "Quantity"))
        .child(cell(PER_PART, "Per part"))
        .child(cell(TOTAL, "Total"))
        .child(cell(DUE, "Due"))
        .child(div().w(BUTTON).flex_none())
}

/// The name of a setup, how it works with the others, and its note.
fn setup_title(setup: &MachineSetup, cx: &App) -> Div {
    let (muted, border) = (cx.theme().muted_foreground, cx.theme().border);
    // The mode is the name of a setup without one.
    let mode = (!setup.name.is_empty()).then(|| setup.mode.clone());
    h_flex()
        .flex_1()
        .min_w_0()
        .gap_2()
        .text_sm()
        .child(
            div()
                .flex_none()
                .max_w(relative(0.6))
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(setup_name(setup)),
        )
        .children(mode.filter(|m| !m.is_empty()).map(|mode| {
            div()
                .flex_none()
                .px_1p5()
                .rounded_sm()
                .border_1()
                .border_color(border)
                .text_xs()
                .text_color(muted)
                .child(mode)
        }))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(muted)
                .child(setup.note.clone()),
        )
}

/// What to do with a setup.
fn setup_menu(
    plan: &Rc<Plan>,
    setup: &MachineSetup,
    order: &[i64],
    open: Vec<i64>,
    all_pinned: bool,
    cx: &mut Context<MachinesView>,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + Clone + use<> {
    let (view, plan) = (cx.weak_entity(), Rc::clone(plan));
    let (id, machine) = (setup.id, setup.machine_id);
    let (up, down) = (shifted(order, id, true), shifted(order, id, false));
    move |menu, window, cx| {
        let pin: Act = {
            let open = open.clone();
            Rc::new(move |this, w, cx| this.pin(&open, !all_pinned, w, cx))
        };
        let (label, icon) = if all_pinned {
            ("Unpin all jobs", IconName::PinOff)
        } else {
            ("Pin all jobs", IconName::Pin)
        };
        let mut menu = menu
            .item(item(
                &view,
                "Edit…",
                IconName::Pencil,
                move |this, w, cx| this.edit_setup(Some(id), w, cx),
            ))
            .item(item(
                &view,
                "Add job…",
                IconName::Plus,
                move |this, w, cx| this.add_job(Place::Setup(id), w, cx),
            ))
            .item(
                item(&view, label, icon, move |this, w, cx| pin(this, w, cx))
                    .disabled(open.is_empty()),
            )
            .separator();
        for (label, icon, to) in [
            ("Move up", IconName::ArrowUp, up),
            ("Move down", IconName::ArrowDown, down),
        ] {
            menu = menu.item(
                item(&view, label, icon, move |this, w, cx| {
                    if let Some(turn) = to {
                        this.move_setup(id, machine, turn.before(), w, cx);
                    }
                })
                .disabled(to.is_none()),
            );
        }
        if plan.machines.len() > 1 {
            let (plan, to_view) = (Rc::clone(&plan), view.clone());
            menu = menu.submenu_with_icon(
                Some(Icon::new(IconName::MoveRight)),
                "Move to",
                window,
                cx,
                move |menu, _, _| {
                    let others = plan.machines.iter().filter(|m| m.id != machine);
                    others.fold(menu.scrollable(true).max_h(px(420.)), |menu, m| {
                        let to = m.id;
                        menu.item(item(
                            &to_view,
                            m.name.clone(),
                            IconName::MoveRight,
                            move |this, w, cx| this.move_setup(id, to, None, w, cx),
                        ))
                    })
                },
            );
        }
        menu.separator().item(
            item(&view, "Delete…", IconName::Trash, move |this, w, cx| {
                this.delete_setup(id, w, cx);
            })
            .danger(),
        )
    }
}

/// What to do on a screen without machines.
fn render_welcome(cx: &mut Context<MachinesView>) -> impl IntoElement + use<> {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_3()
        .child(
            Icon::new(IconName::Factory)
                .size_8()
                .text_color(cx.theme().muted_foreground),
        )
        .child(div().text_lg().child("Add the machines of the shop"))
        .child(
            div()
                .max_w(px(440.))
                .text_center()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(
                    "Then plan jobs on them: from the projects with a right click, or here. \
                     Pin the jobs that are on a machine now.",
                ),
        )
        .child(
            Button::new("add-first-machine")
                .icon(Icon::new(IconName::Plus))
                .label("Add machine")
                .primary()
                .on_click(cx.listener(|this, _, window, cx| this.edit_machine(None, window, cx))),
        )
}

/// The frame of the jobs at `place`: what is dropped in it goes to its
/// end.
fn group(place: Place, cx: &mut Context<MachinesView>) -> Stateful<Div> {
    let id = match place {
        Place::Setup(id) => ("group", id.cast_unsigned()),
        _ => ("group", 0),
    };
    v_flex()
        .id(id)
        .rounded_md()
        .border_1()
        .border_color(cx.theme().border)
        .drag_over::<DragJob>(|s, _, _, _| inside(s))
        .on_drop(on_drop(cx, move |this, job: &DragJob, w, cx| {
            this.move_job(job.0, place, None, w, cx);
        }))
}

impl MachinesView {
    // ── The machines ───────────────────────────────────────────────────────

    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let plan = &self.plan;
        let order: Vec<i64> = plan.machines.iter().map(|m| m.id).collect();
        let waiting = plan.jobs_at(Place::Unassigned).filter(|j| !j.is_done());
        let waiting = waiting.count();
        let machines: Vec<AnyElement> = plan
            .machines
            .iter()
            .map(|m| self.render_machine(m, &order, cx).into_any_element())
            .collect();
        let muted = cx.theme().muted_foreground;
        v_flex()
            .size_full()
            .child(
                div().flex_1().min_h_0().child(
                    v_flex()
                        .id("machine-list")
                        .size_full()
                        .p_2()
                        .gap_0p5()
                        .children(machines)
                        .child(
                            list_row("no-machine", self.chosen.is_none(), cx)
                                .mt_2()
                                .child(h_flex().justify_between().child("No machine").when(
                                    waiting > 0,
                                    |d| {
                                        d.child(
                                            div().text_color(muted).child(count(waiting, "job")),
                                        )
                                    },
                                ))
                                .on_click(cx.listener(|this, _, _, cx| this.choose(None, cx)))
                                .drag_over::<DragJob>(|s, _, _, _| inside(s))
                                .on_drop(on_drop(cx, |this, job: &DragJob, w, cx| {
                                    this.move_job(job.0, Place::Unassigned, None, w, cx);
                                })),
                        )
                        .overflow_y_scrollbar(),
                ),
            )
            .child(
                h_flex()
                    .p_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new("add-machine")
                            .icon(Icon::new(IconName::Plus))
                            .label("Add machine")
                            .ghost()
                            .small()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.edit_machine(None, window, cx);
                            })),
                    ),
            )
    }

    fn render_machine(
        &self,
        machine: &Machine,
        order: &[i64],
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let plan = &self.plan;
        let id = machine.id;
        let today = today();
        // A project is named once, however many of its jobs are pinned.
        let mut pinned: Vec<&str> = Vec::new();
        for job in plan.jobs_on(Some(id)).filter(|j| j.pinned) {
            let title = plan.title(job);
            if !pinned.contains(&title) {
                pinned.push(title);
            }
        }
        let late = plan.jobs_on(Some(id)).filter(|j| j.is_late(&today)).count();
        let load = time_text(plan.time_of(plan.jobs_on(Some(id))));
        let (muted, danger) = (cx.theme().muted_foreground, cx.theme().danger);
        let menu = machine_menu(machine, order, cx);
        list_row(("machine", id.cast_unsigned()), self.chosen == Some(id), cx)
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(machine.name.clone()),
                    )
                    .child(div().flex_none().text_color(muted).child(load)),
            )
            .when(!machine.kind.is_empty(), |d| {
                d.child(
                    div()
                        .truncate()
                        .text_xs()
                        .text_color(muted)
                        .child(machine.kind.clone()),
                )
            })
            .when(!pinned.is_empty(), |d| {
                d.child(
                    h_flex()
                        .gap_1()
                        .text_xs()
                        .child(Icon::new(IconName::Pin).xsmall().text_color(accent()))
                        .child(div().min_w_0().truncate().child(pinned.join(", "))),
                )
            })
            .when(late > 0, |d| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(danger)
                        .child(format!("{} late", count(late, "job"))),
                )
            })
            .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                this.choose(Some(id), cx);
                if click.click_count() == 2 {
                    this.edit_machine(Some(id), window, cx);
                }
            }))
            .on_drag(
                DragMachine(id, machine.name.clone().into()),
                |drag, _, _, cx| cx.new(|_| Dragged(drag.1.clone())),
            )
            .drag_over::<DragJob>(|s, _, _, _| inside(s))
            .drag_over::<DragSetup>(|s, _, _, _| inside(s))
            .drag_over::<DragMachine>(|s, _, _, _| before(s))
            .on_drop(on_drop(cx, move |this, job: &DragJob, w, cx| {
                this.move_job(job.0, Place::Machine(id), None, w, cx);
            }))
            .on_drop(on_drop(cx, move |this, setup: &DragSetup, w, cx| {
                this.move_setup(setup.0, id, None, w, cx);
            }))
            .on_drop(on_drop(cx, move |this, machine: &DragMachine, w, cx| {
                this.move_machine(machine.0, Some(id), w, cx);
            }))
            .context_menu(move |m, _, _| menu(m))
    }

    // ── The chosen machine ─────────────────────────────────────────────────

    /// The jobs at `place` that are shown.
    fn shown(&self, place: Place) -> Vec<&Job> {
        self.plan
            .jobs_at(place)
            .filter(|j| self.show_done || !j.is_done())
            .collect()
    }

    fn render_chosen(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let machine = self.chosen.and_then(|id| self.plan.machine(id));
        let mut groups: Vec<AnyElement> = Vec::new();
        match machine {
            Some(machine) => {
                let setups: Vec<&MachineSetup> = self.plan.setups_of(machine.id).collect();
                let order: Vec<i64> = setups.iter().map(|s| s.id).collect();
                for setup in &setups {
                    groups.push(self.render_setup(setup, &order, cx).into_any_element());
                }
                let place = Place::Machine(machine.id);
                if setups.is_empty() || !self.shown(place).is_empty() {
                    let heading = (!setups.is_empty()).then_some("No setup");
                    groups.push(self.render_jobs(place, heading, cx).into_any_element());
                }
            }
            None => groups.push(
                self.render_jobs(Place::Unassigned, None, cx)
                    .into_any_element(),
            ),
        }
        v_flex()
            .size_full()
            .child(self.render_header(machine, cx))
            .child(
                div().flex_1().min_h_0().child(
                    v_flex()
                        .id("groups")
                        .size_full()
                        .px_4()
                        .pb_4()
                        .gap_3()
                        .child(render_columns(cx))
                        .children(groups)
                        .overflow_y_scrollbar(),
                ),
            )
    }

    fn render_header(&self, machine: Option<&Machine>, cx: &mut Context<Self>) -> Div {
        let plan = &self.plan;
        let on = machine.map(|m| m.id);
        let muted = cx.theme().muted_foreground;
        let done = plan.jobs_on(on).filter(|j| j.is_done()).count();
        let menu = machine.map(|m| {
            let order: Vec<i64> = plan.machines.iter().map(|m| m.id).collect();
            machine_menu(m, &order, cx)
        });
        v_flex()
            .px_4()
            .pt_3()
            .pb_2()
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(machine.map_or("No machine".into(), |m| m.name.clone())),
                    )
                    .children(machine.filter(|m| !m.kind.is_empty()).map(|m| {
                        div()
                            .flex_none()
                            .text_sm()
                            .text_color(muted)
                            .child(m.kind.clone())
                    }))
                    .child(div().flex_1())
                    .when(done > 0, |d| {
                        d.child(
                            Button::new("show-done")
                                .icon(Icon::new(IconName::CircleCheck))
                                .label(format!("Done ({done})"))
                                .ghost()
                                .small()
                                .selected(self.show_done)
                                .tooltip("Show the jobs that are done too")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_done = !this.show_done;
                                    cx.notify();
                                })),
                        )
                    })
                    .when(machine.is_some(), |d| {
                        d.child(
                            Button::new("add-setup")
                                .icon(Icon::new(IconName::Plus))
                                .label("Add setup")
                                .small()
                                .tooltip("A vise, a pallet, a fixture… with its own jobs")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.edit_setup(None, window, cx);
                                })),
                        )
                    })
                    .child(
                        Button::new("add-job")
                            .icon(Icon::new(IconName::Plus))
                            .label("Add job")
                            .primary()
                            .small()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_job(this.here(), window, cx);
                            })),
                    )
                    .children(menu.map(|menu| {
                        Button::new("machine-menu")
                            .icon(Icon::new(IconName::Ellipsis))
                            .ghost()
                            .small()
                            .tooltip("Edit, move or delete the machine")
                            .dropdown_menu_with_anchor(Anchor::TopRight, move |m, _, _| menu(m))
                    })),
            )
            .child(self.render_load(machine, cx))
            .children(machine.and_then(|m| self.render_endpoints(m, cx)))
    }

    /// How much waits for a machine: its jobs and their time.
    fn render_load(&self, machine: Option<&Machine>, cx: &App) -> Div {
        let plan = &self.plan;
        let on = machine.map(|m| m.id);
        let muted = cx.theme().muted_foreground;
        let open = plan.jobs_on(on).filter(|j| !j.is_done()).count();
        let load = plan.time_of(plan.jobs_on(on));
        let mut facts = vec![count(open, "job")];
        facts.extend(
            machine
                .and_then(|m| m.pockets)
                .map(|n| count(n as usize, "tool pocket")),
        );
        let note = match machine {
            Some(m) => m.note.clone(),
            None => "Jobs that have no machine yet. Drag them to one.".to_string(),
        };
        let time = time_text(load);
        h_flex()
            .gap_3()
            .text_sm()
            .text_color(muted)
            .when(!time.is_empty(), |d| {
                d.child(
                    div()
                        .id("load")
                        .flex_none()
                        .text_color(cx.theme().foreground)
                        .child(match load.seconds {
                            0 => "Time not known".to_string(),
                            _ => format!("{time} of work"),
                        })
                        .when(!load.complete, |d| {
                            d.tooltip(|w, cx| Tooltip::new(AT_LEAST).build(w, cx))
                        }),
                )
            })
            .children(facts.into_iter().map(|f| div().flex_none().child(f)))
            .child(div().min_w_0().truncate().child(note))
    }

    /// The network addresses of a machine; a click copies one.
    fn render_endpoints(&self, machine: &Machine, cx: &App) -> Option<Div> {
        if machine.endpoints.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let chips = machine.endpoints.iter().enumerate().map(|(ix, endpoint)| {
            let Endpoint { kind, address } = endpoint;
            let others: Vec<&str> = self
                .plan
                .others_at(*address, machine.id)
                .map(|m| m.name.as_str())
                .collect();
            let shared = !others.is_empty();
            let hint: SharedString = if shared {
                format!("Click to copy. {} has this address too", others.join(", ")).into()
            } else {
                "Click to copy".into()
            };
            let text = address.to_string();
            h_flex()
                .id(("endpoint", ix))
                .gap_1p5()
                .px_2()
                .rounded_md()
                .border_1()
                .border_color(if shared { theme.warning } else { theme.border })
                .cursor_pointer()
                .hover(|d| d.bg(theme.secondary))
                .when(shared, |d| {
                    d.child(
                        Icon::new(IconName::TriangleAlert)
                            .xsmall()
                            .text_color(theme.warning),
                    )
                })
                .when(!kind.is_empty(), |d| {
                    d.child(div().text_color(theme.muted_foreground).child(kind.clone()))
                })
                .child(text.clone())
                .tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
                .on_click(move |_, window, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    window.push_notification(Notification::info(format!("{text} copied")), cx);
                })
        });
        Some(h_flex().flex_wrap().gap_2().text_sm().children(chips))
    }

    fn render_setup(
        &self,
        setup: &MachineSetup,
        order: &[i64],
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (id, machine) = (setup.id, setup.machine_id);
        let place = Place::Setup(id);
        let plan = &self.plan;
        let open = open_ids(plan.jobs_at(place));
        let all_pinned = !open.is_empty()
            && plan
                .jobs_at(place)
                .filter(|j| !j.is_done())
                .all(|j| j.pinned);
        let folded = self.folded.contains(&id);
        let muted = cx.theme().muted_foreground;
        let time = plan.time_of(plan.jobs_at(place));
        let menu = setup_menu(plan, setup, order, open.clone(), all_pinned, cx);
        let row_menu = menu.clone();
        let header = h_flex()
            .id(("setup", id.cast_unsigned()))
            .gap_2()
            .px_1()
            .py_1()
            .border_t_2()
            .border_color(transparent_black())
            .cursor_pointer()
            .child(
                h_flex().w(BUTTON).flex_none().justify_center().child(
                    Icon::new(if folded {
                        IconName::ChevronRight
                    } else {
                        IconName::ChevronDown
                    })
                    .small(),
                ),
            )
            .child(setup_title(setup, cx))
            .child(
                div()
                    .w(TOTAL)
                    .flex_none()
                    .text_right()
                    .text_sm()
                    .text_color(muted)
                    .child(time_text(time)),
            )
            .child(
                div()
                    .w(DUE)
                    .flex_none()
                    .text_right()
                    .text_sm()
                    .text_color(muted)
                    .when(folded, |d| d.child(count(open.len(), "job"))),
            )
            .child(menu_cell(
                Button::new(("setup-menu", id.cast_unsigned()))
                    .icon(Icon::new(IconName::Ellipsis))
                    .ghost()
                    .xsmall()
                    .dropdown_menu_with_anchor(Anchor::TopRight, menu),
            ))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.folded.remove(&id) {
                    this.folded.insert(id);
                }
                cx.notify();
            }))
            .on_drag(DragSetup(id, setup_name(setup).into()), |drag, _, _, cx| {
                cx.new(|_| Dragged(drag.1.clone()))
            })
            .drag_over::<DragSetup>(|s, _, _, _| before(s))
            .on_drop(on_drop(cx, move |this, setup: &DragSetup, w, cx| {
                this.move_setup(setup.0, machine, Some(id), w, cx);
            }))
            .context_menu(row_menu);
        group(place, cx)
            .child(header)
            .when(!folded, |d| d.children(self.job_rows(place, cx)))
    }

    /// The jobs of a place without a header of its own.
    fn render_jobs(
        &self,
        place: Place,
        heading: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let muted = cx.theme().muted_foreground;
        group(place, cx)
            .children(heading.map(|text| {
                div()
                    .pl(BUTTON + px(12.))
                    .py_1()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(muted)
                    .child(text)
            }))
            .children(self.job_rows(place, cx))
    }

    fn job_rows(&self, place: Place, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let jobs = self.shown(place);
        if jobs.is_empty() {
            let text = match place {
                Place::Setup(_) => "No jobs. Drag one here, or add it with the menu on the right.",
                _ => "No jobs. Add one here, or right-click a project and plan it.",
            };
            return vec![
                div()
                    .pl(BUTTON + px(12.))
                    .py_2()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(text)
                    .into_any_element(),
            ];
        }
        let order: Vec<i64> = jobs.iter().map(|j| j.id).collect();
        let today = today();
        jobs.into_iter()
            .map(|job| self.render_job(job, &order, &today, cx).into_any_element())
            .collect()
    }

    /// The name of a job, what is remarkable about it, and its note.
    fn job_title(&self, job: &Job, cx: &App) -> Div {
        let plan = &self.plan;
        let (key, done) = (job.id.cast_unsigned(), job.is_done());
        let (muted, warning) = (cx.theme().muted_foreground, cx.theme().warning);
        let title: SharedString = plan.title(job).to_string().into();
        let program = (*title != *job.program).then(|| job.program.clone());
        let missing = !job.project_path.is_empty() && plan.project(job).is_none();
        let doubts = plan.doubts(job).join("\n");
        h_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .child(
                div()
                    .flex_none()
                    .max_w(relative(0.7))
                    .truncate()
                    .when(!done, |d| d.font_weight(FontWeight::MEDIUM))
                    .child(title),
            )
            .children(
                program
                    .filter(|p| !p.is_empty())
                    .map(|p| div().flex_none().max_w(relative(0.3)).truncate().child(p)),
            )
            .when(missing, |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_xs()
                        .text_color(muted)
                        .child("not in the index"),
                )
            })
            .when(!doubts.is_empty() && !done, |d| {
                d.child(
                    div()
                        .id(("doubts", key))
                        .flex_none()
                        .text_color(warning)
                        .child(Icon::new(IconName::TriangleAlert).xsmall())
                        .tooltip(move |w, cx| {
                            Tooltip::new(SharedString::from(doubts.clone())).build(w, cx)
                        }),
                )
            })
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(muted)
                    .child(job.note.clone()),
            )
    }

    /// Quantity, times and due date of a job, in the columns.
    fn job_figures(&self, job: &Job, today: &str, cx: &App) -> [AnyElement; 4] {
        let plan = &self.plan;
        let key = job.id.cast_unsigned();
        let (muted, danger) = (cx.theme().muted_foreground, cx.theme().danger);
        let cell = |width: Pixels| div().w(width).flex_none().text_right();
        let quantity = cell(QUANTITY).children(job.quantity.map(|n| match n {
            1 => "1 pc".to_string(),
            n => format!("{n} pcs"),
        }));
        let per_part = cell(PER_PART)
            .id(("per-part", key))
            .map(|d| match plan.part_time(job) {
                Some((seconds, true)) => {
                    d.text_color(muted)
                        .child(fmt_hms(seconds))
                        .tooltip(|w, cx| {
                            Tooltip::new("Calculated in the project, not typed here").build(w, cx)
                        })
                }
                Some((seconds, false)) => d.child(fmt_hms(seconds)),
                None => d.text_color(muted).child("—"),
            });
        let total = cell(TOTAL).child(time_text(plan.job_time(job)));
        let due = cell(DUE)
            .when(job.is_late(today), |d| d.text_color(danger))
            .child(match job.due.as_str() {
                "" => String::new(),
                due => self.date_format.format(due),
            });
        [
            quantity.into_any_element(),
            per_part.into_any_element(),
            total.into_any_element(),
            due.into_any_element(),
        ]
    }

    fn render_job(
        &self,
        job: &Job,
        order: &[i64],
        today: &str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let plan = &self.plan;
        let (id, place, pinned, done) = (job.id, job.place, job.pinned, job.is_done());
        let key = id.cast_unsigned();
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let hover = theme.list_hover;
        let title: SharedString = plan.title(job).to_string().into();
        let menu = JobMenu {
            view: cx.weak_entity(),
            plan: Rc::clone(plan),
            id,
            up: shifted(order, id, true),
            down: shifted(order, id, false),
        };
        let row_menu = menu.clone();
        h_flex()
            .id(("job", key))
            .gap_2()
            .px_1()
            .py_0p5()
            .border_t_2()
            .border_color(transparent_black())
            .text_sm()
            .when(pinned, |d| d.bg(accent().opacity(0.1)))
            .when(done, |d| d.text_color(muted))
            .hover(move |s| s.bg(hover))
            .child(
                h_flex()
                    .w(BUTTON)
                    .flex_none()
                    .justify_center()
                    .child(pin_button(job, plan.machine_of(place).is_some(), cx)),
            )
            .child(self.job_title(job, cx))
            .children(self.job_figures(job, today, cx))
            .child(menu_cell(
                Button::new(("job-menu", key))
                    .icon(Icon::new(IconName::Ellipsis))
                    .ghost()
                    .xsmall()
                    .dropdown_menu_with_anchor(Anchor::TopRight, move |m, window, cx| {
                        menu.build(m, window, cx)
                    }),
            ))
            .on_click(cx.listener(move |this, click: &ClickEvent, window, cx| {
                if click.click_count() == 2 {
                    this.edit_job_by_id(id, window, cx);
                }
            }))
            .on_drag(DragJob(id, title), |drag, _, _, cx| {
                cx.new(|_| Dragged(drag.1.clone()))
            })
            .drag_over::<DragJob>(|s, _, _, _| before(s))
            .on_drop(on_drop(cx, move |this, job: &DragJob, w, cx| {
                this.move_job(job.0, place, Some(id), w, cx);
            }))
            .context_menu(move |m, window, cx| row_menu.build(m, window, cx))
    }
}

impl Render for MachinesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let empty = self.plan.machines.is_empty() && self.plan.jobs.is_empty();
        let body = if self.db.is_err() {
            div().into_any_element()
        } else if empty {
            render_welcome(cx).into_any_element()
        } else {
            h_resizable("machines")
                .child(resizable_panel().size(px(290.)).child(self.render_list(cx)))
                .child(resizable_panel().child(self.render_chosen(cx)))
                .into_any_element()
        };
        v_flex()
            .size_full()
            .children(self.problem.as_ref().map(|e| {
                div()
                    .px_4()
                    .py_3()
                    .text_sm()
                    .text_color(cx.theme().danger)
                    .child(format!("The plan cannot be read: {e}"))
            }))
            .child(div().flex_1().min_h_0().child(body))
    }
}

#[cfg(test)]
mod tests {
    use cam_db::plan::{Machine, MachineSetup, Place, Plan, PlanTime};

    use super::{places, time_text};

    #[test]
    fn times_say_what_is_missing() {
        let text = |seconds, complete| time_text(PlanTime { seconds, complete });
        assert_eq!(text(51_600, true), "14 h 20 min");
        assert_eq!(text(51_600, false), "≥ 14 h 20 min");
        assert_eq!(text(0, false), "—");
        assert_eq!(text(0, true), "");
    }

    #[test]
    fn a_job_can_go_anywhere_else() {
        let machine = |id, name: &str| Machine {
            id,
            name: name.into(),
            ..Machine::default()
        };
        let setup = |id, name: &str| MachineSetup {
            id,
            machine_id: 1,
            name: name.into(),
            ..MachineSetup::default()
        };
        let plan = Plan {
            machines: vec![machine(1, "Mill 1"), machine(2, "Mill 2")],
            setups: vec![setup(7, "A"), setup(8, "B")],
            ..Plan::default()
        };
        let from = |place| -> Vec<String> {
            places(&plan, place)
                .into_iter()
                .map(|(_, label)| label.unwrap_or("-".into()))
                .collect()
        };
        assert_eq!(
            from(Place::Setup(7)),
            ["B", "No setup", "-", "Mill 2", "No machine"]
        );
        assert_eq!(
            from(Place::Machine(1)),
            ["A", "B", "-", "Mill 2", "No machine"]
        );
        assert_eq!(from(Place::Machine(2)), ["Mill 1", "No machine"]);
        assert_eq!(from(Place::Unassigned), ["Mill 1", "Mill 2"]);
    }
}
