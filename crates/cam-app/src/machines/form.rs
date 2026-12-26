//! The forms of a machine, a setup and a job.
//!
//! Save (or Enter) stores what is typed and closes the form; what cannot be
//! stored is said at the bottom and the form stays, with everything typed.

use std::fmt::Write as _;

use cam_core::fmt::{fmt_hms, parse_duration};
use cam_db::ProjectRow;
use cam_db::address::Address;
use cam_db::plan::{Endpoint, Job, Machine, MachineSetup, Place, Plan, PlanOptions, ProjectFacts};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::calendar::Date;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::date_picker::{DatePicker, DatePickerState};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::searchable_list::SearchableListItem;
use gpui_kit::component::select::{SearchableVec, Select, SelectEvent, SelectState};
use gpui_kit::component::{ActiveTheme, Icon, IndexPath, Sizable, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, AppContext, Context, Div, Entity, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div, px,
};

use super::{MachinesView, setup_name};
use crate::settings::DateFormat;
use crate::ui::{Line, Segment, note};

pub(super) trait Form: Render + Sized {
    /// Where typing starts.
    fn first(&self) -> Entity<InputState>;

    /// Store what is typed. When that is not possible the form shows why.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool;
}

/// Open `form` in a dialog.
pub(super) fn open<F: Form>(title: String, form: Entity<F>, window: &mut Window, cx: &mut App) {
    let first = form.read(cx).first();
    window.open_dialog(cx, move |dialog, window, _| {
        let entered = form.clone();
        // A click beside the dialog does not throw away what is typed.
        dialog
            .title(title.clone())
            .w((window.viewport_size().width - px(48.)).min(px(620.)))
            .overlay_closable(false)
            .on_ok(move |_, window, cx| entered.update(cx, |form, cx| form.save(window, cx)))
            .child(form.clone())
    });
    // Once it is open: opening takes the focus.
    first.update(cx, |input, cx| input.focus(window, cx));
}

/// The frame of a form: its lines, why it was not saved, and the buttons.
fn frame<F: Form>(
    lines: impl IntoIterator<Item = Line>,
    problem: Option<&String>,
    window: &Window,
    cx: &mut Context<F>,
) -> Div {
    let height = (window.viewport_size().height * 0.9 - px(150.)).max(px(200.));
    v_flex()
        .gap_4()
        .child(
            v_flex()
                .id("lines")
                .gap_4()
                // Room for the focus ring of the controls.
                .p_1()
                .max_h(height)
                .overflow_y_scroll()
                .children(lines),
        )
        .child(
            h_flex()
                .gap_2()
                .pt_3()
                .border_t_1()
                .border_color(cx.theme().border)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .children(problem.cloned()),
                )
                .child(
                    Button::new("form-cancel")
                        .label("Cancel")
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                )
                .child(
                    Button::new("form-save")
                        .label("Save")
                        .primary()
                        .on_click(cx.listener(|form, _, window, cx| {
                            if form.save(window, cx) {
                                window.close_dialog(cx);
                            }
                        })),
                ),
        )
}

fn text_input<F: 'static>(
    value: &str,
    placeholder: &'static str,
    window: &mut Window,
    cx: &mut Context<F>,
) -> Entity<InputState> {
    let value = value.to_string();
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .default_value(value)
    })
}

fn typed(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().trim().to_string()
}

/// Show again what depends on the text of `input`.
fn watch<F: 'static>(input: &Entity<InputState>, cx: &mut Context<F>) -> Subscription {
    cx.subscribe(input, |_, _, _: &InputEvent, cx| cx.notify())
}

/// The usual texts for `input`, to choose with a click; any other can be
/// typed.
fn offers(id: &'static str, input: &Entity<InputState>, texts: &[String], cx: &App) -> Div {
    let current = typed(input, cx);
    h_flex()
        .flex_wrap()
        .gap_1()
        .children(texts.iter().enumerate().map(|(ix, text)| {
            let chosen = *text == current;
            let (input, text) = (input.clone(), text.clone());
            Button::new((id, ix))
                .label(text.clone())
                .xsmall()
                .segment(chosen)
                .on_click(move |_, window, cx| {
                    // A second click takes it away.
                    let text = if chosen { String::new() } else { text.clone() };
                    input.update(cx, |s, cx| s.set_value(text, window, cx));
                })
        }))
}

// ── Machine ───────────────────────────────────────────────────────────────

/// A line of the form with an address of the machine.
struct EndpointLine {
    /// Of its own, so that removing one leaves the others alone.
    id: usize,
    kind: Entity<InputState>,
    address: Entity<InputState>,
}

impl EndpointLine {
    /// What is typed; none when nothing is.
    fn value(&self, cx: &App) -> Result<Option<Endpoint>, String> {
        let (kind, address) = (typed(&self.kind, cx), typed(&self.address, cx));
        if address.is_empty() {
            return if kind.is_empty() {
                Ok(None)
            } else {
                Err(format!("{kind}: type its address, or remove the line"))
            };
        }
        let address: Address = address.parse().map_err(|e| format!("Address {e}"))?;
        Ok(Some(Endpoint { kind, address }))
    }
}

pub(super) struct MachineForm {
    view: WeakEntity<MachinesView>,
    machine: Machine,
    name: Entity<InputState>,
    kind: Entity<InputState>,
    pockets: Entity<InputState>,
    endpoints: Vec<EndpointLine>,
    /// Counts the lines of `endpoints` ever shown.
    endpoint_count: usize,
    note: Entity<InputState>,
    options: PlanOptions,
    /// The machines the projects name, with their number of projects.
    known: Vec<(String, usize)>,
    problem: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl MachineForm {
    pub fn new(
        machine: Machine,
        mut known: Vec<(String, usize)>,
        options: PlanOptions,
        view: WeakEntity<MachinesView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        known.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        // Chosen before, and no longer in any project.
        for name in &machine.project_names {
            if !known.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
                known.push((name.clone(), 0));
            }
        }
        let name = text_input(&machine.name, "What the shop calls it", window, cx);
        let kind = text_input(&machine.kind, "Not set", window, cx);
        let pockets = machine.pockets.map_or_default(|n| n.to_string());
        let subscriptions = vec![watch(&kind, cx)];
        let mut form = MachineForm {
            view,
            name,
            kind,
            pockets: text_input(&pockets, "Not known", window, cx),
            endpoints: Vec::new(),
            endpoint_count: 0,
            note: text_input(&machine.note, "", window, cx),
            machine,
            options,
            known,
            problem: None,
            _subscriptions: subscriptions,
        };
        for Endpoint { kind, address } in form.machine.endpoints.clone() {
            form.add_endpoint(&kind, &address.to_string(), window, cx);
        }
        form
    }

    /// Add a line for an address; returns where the address is typed.
    fn add_endpoint(
        &mut self,
        kind: &str,
        address: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let address = text_input(
            address,
            "E.g. 192.168.1.20 or 192.168.1.20:8193",
            window,
            cx,
        );
        self.endpoints.push(EndpointLine {
            id: self.endpoint_count,
            kind: text_input(kind, "Connection", window, cx),
            address: address.clone(),
        });
        self.endpoint_count += 1;
        cx.notify();
        address
    }

    /// The addresses, and a button for each type of connection to add one.
    fn render_endpoints(&self, cx: &mut Context<Self>) -> Line {
        let add = |id: usize, label: String, kind: String, cx: &mut Context<Self>| {
            Button::new(("add-endpoint", id))
                .icon(Icon::new(IconName::Plus))
                .label(label)
                .xsmall()
                .outline()
                .on_click(cx.listener(move |form, _, window, cx| {
                    let address = form.add_endpoint(&kind, "", window, cx);
                    address.update(cx, |input, cx| input.focus(window, cx));
                }))
        };
        let kinds = &self.options.connections;
        let mut buttons: Vec<Button> = Vec::with_capacity(kinds.len() + 1);
        for (id, kind) in kinds.iter().enumerate() {
            buttons.push(add(id, kind.clone(), kind.clone(), cx));
        }
        let other = if kinds.is_empty() { "Address" } else { "Other" };
        buttons.push(add(kinds.len(), other.to_string(), String::new(), cx));
        let lines: Vec<Div> = self
            .endpoints
            .iter()
            .map(|line| {
                let id = line.id;
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .w(px(140.))
                            .flex_none()
                            .child(Input::new(&line.kind).small()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&line.address).small()),
                    )
                    .child(
                        Button::new(("remove-endpoint", id))
                            .icon(Icon::new(IconName::X))
                            .ghost()
                            .xsmall()
                            .tooltip("Remove this address")
                            .on_click(cx.listener(move |form, _, _, cx| {
                                form.endpoints.retain(|line| line.id != id);
                                cx.notify();
                            })),
                    )
            })
            .collect();
        Line::new("Network addresses")
            .children(lines)
            .child(h_flex().flex_wrap().gap_1().children(buttons))
            .child(note(
                "Kept here to look up: CAM-workshop does not connect to them.",
                cx,
            ))
    }

    fn values(&self, cx: &App) -> Result<Machine, String> {
        let pockets = typed(&self.pockets, cx);
        let pockets = match pockets.as_str() {
            "" => None,
            text => Some(
                text.parse()
                    .ok()
                    .filter(|n: &u32| *n > 0)
                    .ok_or("Tool pockets: type a whole number, or nothing")?,
            ),
        };
        let name = typed(&self.name, cx);
        if name.is_empty() {
            return Err("Type a name".to_string());
        }
        let mut endpoints = Vec::with_capacity(self.endpoints.len());
        for line in &self.endpoints {
            endpoints.extend(line.value(cx)?);
        }
        Ok(Machine {
            name,
            kind: typed(&self.kind, cx),
            pockets,
            endpoints,
            note: typed(&self.note, cx),
            ..self.machine.clone()
        })
    }
}

impl Form for MachineForm {
    fn first(&self) -> Entity<InputState> {
        self.name.clone()
    }

    fn save(&mut self, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let stored = self.values(cx).and_then(|machine| {
            self.view
                .update(cx, |view, cx| {
                    let id = view.store(cx, |db| db.save_machine(&machine))?;
                    view.choose(Some(id), cx);
                    Ok(())
                })
                .unwrap_or(Ok(()))
        });
        self.problem = stored.err();
        cx.notify();
        self.problem.is_none()
    }
}

impl Render for MachineForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let names: Vec<Checkbox> = self
            .known
            .iter()
            .enumerate()
            .map(|(ix, (name, projects))| {
                let chosen = self.machine.takes(name);
                let label = match projects {
                    0 => format!("{name} (in no project now)"),
                    1 => format!("{name} (1 project)"),
                    n => format!("{name} ({n} projects)"),
                };
                let name = name.clone();
                Checkbox::new(("project-name", ix))
                    .label(label)
                    .checked(chosen)
                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                        let names = &mut this.machine.project_names;
                        names.retain(|n| !n.eq_ignore_ascii_case(&name));
                        if *checked {
                            names.push(name.clone());
                        }
                        cx.notify();
                    }))
            })
            .collect();
        let lines = [
            Line::new("Name").child(Input::new(&self.name).small()),
            Line::new("Purpose or kinematics")
                .child(Input::new(&self.kind).small().cleanable(true))
                .child(offers("kind", &self.kind, &self.options.kinds, cx)),
            Line::new("Name in projects").map(|line| {
                if names.is_empty() {
                    return line.child(note("The index has no machines yet.", cx));
                }
                line.child(
                    v_flex()
                        .id("project-names")
                        .gap_1p5()
                        .max_h(px(150.))
                        .overflow_y_scroll()
                        .children(names),
                )
                .child(note(
                    "Projects made for these are offered this machine first.",
                    cx,
                ))
            }),
            Line::new("Tool pockets")
                .child(h_flex().child(div().w(px(140.)).child(Input::new(&self.pockets).small())))
                .child(note("Jobs that need more tools are marked.", cx)),
            self.render_endpoints(cx),
            Line::new("Note").child(Input::new(&self.note).small()),
        ];
        frame(lines, self.problem.as_ref(), window, cx)
    }
}

// ── Setup ─────────────────────────────────────────────────────────────────

pub(super) struct SetupForm {
    view: WeakEntity<MachinesView>,
    setup: MachineSetup,
    name: Entity<InputState>,
    mode: Entity<InputState>,
    note: Entity<InputState>,
    modes: Vec<String>,
    problem: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl SetupForm {
    pub fn new(
        setup: MachineSetup,
        modes: Vec<String>,
        view: WeakEntity<MachinesView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = text_input(&setup.name, "E.g. Vise 1, Pallet A", window, cx);
        let mode = text_input(&setup.mode, "Not set", window, cx);
        let subscriptions = vec![watch(&mode, cx)];
        SetupForm {
            view,
            name,
            mode,
            note: text_input(&setup.note, "", window, cx),
            setup,
            modes,
            problem: None,
            _subscriptions: subscriptions,
        }
    }
}

impl Form for SetupForm {
    fn first(&self) -> Entity<InputState> {
        self.name.clone()
    }

    fn save(&mut self, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let setup = MachineSetup {
            name: typed(&self.name, cx),
            mode: typed(&self.mode, cx),
            note: typed(&self.note, cx),
            ..self.setup.clone()
        };
        let stored = self
            .view
            .update(cx, |view, cx| view.store(cx, |db| db.save_setup(&setup)));
        self.problem = stored.ok().and_then(Result::err);
        cx.notify();
        self.problem.is_none()
    }
}

impl Render for SetupForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lines = [
            Line::new("Name").child(Input::new(&self.name).small()),
            Line::new("Mode")
                .child(Input::new(&self.mode).small().cleanable(true))
                .child(offers("mode", &self.mode, &self.modes, cx))
                .child(note(
                    "How its jobs, or the setups of the machine, take turns.",
                    cx,
                )),
            Line::new("Note").child(Input::new(&self.note).small()),
        ];
        frame(lines, self.problem.as_ref(), window, cx)
    }
}

// ── Job ───────────────────────────────────────────────────────────────────

/// Something to choose from a list.
#[derive(Clone)]
pub(super) struct Choice<T> {
    value: T,
    label: SharedString,
}

impl<T: Clone + PartialEq> SearchableListItem for Choice<T> {
    type Value = T;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &T {
        &self.value
    }
}

type Choices<T> = Entity<SelectState<SearchableVec<Choice<T>>>>;

fn choices<T: Clone + PartialEq + 'static>(
    items: Vec<Choice<T>>,
    chosen: &T,
    window: &mut Window,
    cx: &mut Context<JobForm>,
) -> Choices<T> {
    let at = items.iter().position(|c| c.value == *chosen);
    cx.new(|cx| {
        SelectState::new(
            SearchableVec::new(items),
            at.map(IndexPath::new),
            window,
            cx,
        )
        .searchable(true)
    })
}

/// Every place of the plan: the machines, and the setups after theirs.
fn places(plan: &Plan) -> Vec<Choice<Place>> {
    let mut places = vec![Choice {
        value: Place::Unassigned,
        label: "No machine".into(),
    }];
    for machine in &plan.machines {
        places.push(Choice {
            value: Place::Machine(machine.id),
            label: machine.name.clone().into(),
        });
        places.extend(plan.setups_of(machine.id).map(|setup| Choice {
            value: Place::Setup(setup.id),
            label: format!("{} / {}", machine.name, setup_name(setup)).into(),
        }));
    }
    places
}

/// Seconds typed as a time; an empty text is none.
fn typed_time(text: &str) -> Result<Option<u32>, &'static str> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    parse_duration(text)
        .and_then(|s| u32::try_from(s).ok())
        .map(Some)
        .ok_or("type a time like 1:30:00, 1h 30m or 45 min")
}

/// How a date is written, for the calendar.
fn date_pattern(format: DateFormat) -> &'static str {
    match format {
        DateFormat::Iso => "%Y-%m-%d",
        DateFormat::Dmy => "%d.%m.%Y",
        DateFormat::Mdy => "%m/%d/%Y",
    }
}

pub(super) struct JobForm {
    view: WeakEntity<MachinesView>,
    job: Job,
    /// The project's path and name when the form opened.
    before: (String, String),
    /// What the index knows about the chosen project.
    facts: Option<ProjectFacts>,
    /// Say where a new job went: it is added from another screen.
    announce: bool,
    project: Choices<String>,
    place: Choices<Place>,
    program: Entity<InputState>,
    quantity: Entity<InputState>,
    part: Entity<InputState>,
    setup: Entity<InputState>,
    due: Entity<DatePickerState>,
    note: Entity<InputState>,
    problem: Option<String>,
    _subscriptions: Vec<Subscription>,
}

/// How a typed time is understood, or what stands for it.
fn time_note(input: &Entity<InputState>, empty: Option<String>, cx: &App) -> Option<Div> {
    match typed_time(&typed(input, cx)) {
        Ok(None) => empty.map(|text| note(text, cx)),
        Ok(Some(seconds)) => Some(note(format!("= {}", fmt_hms(seconds.into())), cx)),
        Err(e) => Some(note(e, cx).text_color(cx.theme().danger)),
    }
}

/// What the form of a job needs to know besides the job.
pub struct JobContext<'a> {
    /// What the index knows about the job's project.
    pub facts: Option<ProjectFacts>,
    /// Say where the job went once it is saved.
    pub announce: bool,
    /// The projects to choose from.
    pub projects: Vec<ProjectRow>,
    pub plan: &'a Plan,
    pub format: DateFormat,
}

impl JobForm {
    pub fn new(
        job: Job,
        context: JobContext,
        view: WeakEntity<MachinesView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        const TIME: &str = "E.g. 1:30:00, 1h 30m, 45 min";
        let JobContext {
            facts,
            announce,
            projects,
            plan,
            format,
        } = context;
        let mut listed: Vec<Choice<String>> = Vec::with_capacity(projects.len() + 1);
        // A project that left the index can be kept, not chosen anew.
        if !job.project_path.is_empty() && facts.is_none() {
            listed.push(Choice {
                value: job.project_path.clone(),
                label: format!("{} (not in the index)", job.project_name).into(),
            });
        }
        listed.extend(projects.into_iter().map(|p| {
            let folder = crate::results::folder(&p.file_path);
            let mut label = format!("{} — {folder}", p.project_name);
            if !p.machine.is_empty() {
                let _ = write!(label, " · {}", p.machine);
            }
            Choice {
                value: p.file_path,
                label: label.into(),
            }
        }));
        let project = choices(listed, &job.project_path, window, cx);
        let place = choices(places(plan), &job.place, window, cx);
        let number = |n: Option<u32>| n.map_or_default(|n| n.to_string());
        let time = |s: Option<u32>| s.map_or_default(|s| fmt_hms(s.into()));
        let part = text_input(&time(job.part_seconds), TIME, window, cx);
        let setup = text_input(&time(job.setup_seconds), TIME, window, cx);
        let due = cx.new(|cx| {
            let mut due = DatePickerState::new(window, cx)
                .date_format(date_pattern(format))
                .first_day_of_week(match format {
                    DateFormat::Mdy => jiff::civil::Weekday::Sunday,
                    _ => jiff::civil::Weekday::Monday,
                });
            if let Ok(date) = job.due.parse::<jiff::civil::Date>() {
                due.set_date(date, window, cx);
            }
            due
        });
        let subscriptions = vec![
            watch(&part, cx),
            watch(&setup, cx),
            cx.subscribe(
                &project,
                |this, _, event: &SelectEvent<SearchableVec<Choice<String>>>, cx| {
                    let SelectEvent::Confirm(path) = event;
                    this.project_chosen(path.clone().unwrap_or_default(), cx);
                },
            ),
            cx.subscribe(
                &place,
                |this, _, event: &SelectEvent<SearchableVec<Choice<Place>>>, cx| {
                    let SelectEvent::Confirm(place) = event;
                    this.job.place = place.unwrap_or_default();
                    cx.notify();
                },
            ),
        ];
        JobForm {
            view,
            before: (job.project_path.clone(), job.project_name.clone()),
            facts,
            announce,
            project,
            place,
            program: text_input(&job.program, "Its name or number", window, cx),
            quantity: text_input(&number(job.quantity), "Not set", window, cx),
            part,
            setup,
            due,
            note: text_input(&job.note, "", window, cx),
            job,
            problem: None,
            _subscriptions: subscriptions,
        }
    }

    fn project_chosen(&mut self, path: String, cx: &mut Context<Self>) {
        let facts = self
            .view
            .read_with(cx, |view, _| {
                let db = view.db.as_ref().ok()?;
                db.project_facts(&path).ok().flatten()
            })
            .ok()
            .flatten();
        self.job.project_name = match &facts {
            Some(facts) => facts.name.clone(),
            // One that left the index keeps the name it had.
            None if path == self.before.0 => self.before.1.clone(),
            None => String::new(),
        };
        self.job.project_path = path;
        self.facts = facts;
        cx.notify();
    }

    fn values(&self, cx: &App) -> Result<Job, String> {
        let quantity = typed(&self.quantity, cx);
        let quantity = match quantity.as_str() {
            "" => None,
            text => Some(
                text.parse()
                    .ok()
                    .filter(|n: &u32| *n > 0)
                    .ok_or("Quantity: type a whole number, or nothing")?,
            ),
        };
        let time =
            |input, what: &str| typed_time(&typed(input, cx)).map_err(|e| format!("{what}: {e}"));
        Ok(Job {
            program: typed(&self.program, cx),
            quantity,
            part_seconds: time(&self.part, "Time per part")?,
            setup_seconds: time(&self.setup, "Setup time")?,
            due: match self.due.read(cx).date() {
                Date::Single(Some(date)) => date.to_string(),
                _ => String::new(),
            },
            note: typed(&self.note, cx),
            ..self.job.clone()
        })
    }
}

impl Form for JobForm {
    fn first(&self) -> Entity<InputState> {
        // Whoever comes with a project goes on with how many.
        if self.job.project_path.is_empty() {
            self.program.clone()
        } else {
            self.quantity.clone()
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let stored = self.values(cx).and_then(|job| {
            self.view
                .update(cx, |view, cx| {
                    view.store(cx, |db| db.save_job(&job))?;
                    // Show where a new one is. A changed one may have gone
                    // elsewhere; the list it was in is being worked through.
                    if job.id == 0 {
                        let machine = view.plan.machine_of(job.place).map(|m| m.id);
                        view.choose(machine, cx);
                    }
                    if self.announce {
                        view.tell_added(&job, window, cx);
                    }
                    Ok(())
                })
                .unwrap_or(Ok(()))
        });
        self.problem = stored.err();
        cx.notify();
        self.problem.is_none()
    }
}

impl Render for JobForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let about = self.facts.as_ref().and_then(|f| {
            let machine = (!f.machine.is_empty()).then(|| format!("Made for {}", f.machine));
            let tools = f.tools.map(|n| super::count(n, "tool"));
            let known: Vec<String> = [machine, tools].into_iter().flatten().collect();
            (!known.is_empty()).then(|| known.join(", "))
        });
        let calculated = self.facts.as_ref().map(|f| match f.cycle {
            Some(cycle) => format!("Empty: {}, as the project calculates", fmt_hms(cycle)),
            None if f.tools.is_none() => "The file does not give a time".to_string(),
            None => "The project does not give a time for every operation".to_string(),
        });
        let short = |input: Div| h_flex().child(div().w(px(200.)).child(input));
        let field = |input: &Entity<InputState>| div().child(Input::new(input).small());
        let lines = [
            Line::new("Project")
                .child(
                    Select::new(&self.project)
                        .placeholder("None")
                        .search_placeholder("Name, folder or machine")
                        .cleanable(true)
                        .small(),
                )
                .when_some(about, |line, text| line.child(note(text, cx))),
            Line::new("NC program").child(field(&self.program)),
            Line::new("Where").child(Select::new(&self.place).placeholder("No machine").small()),
            Line::new("Quantity").child(short(field(&self.quantity))),
            Line::new("Time per part")
                .child(short(field(&self.part)))
                .children(time_note(&self.part, calculated, cx)),
            Line::new("Setup time")
                .child(short(field(&self.setup)))
                .children(time_note(&self.setup, None, cx)),
            Line::new("Due").child(short(
                div().child(
                    DatePicker::new(&self.due)
                        .placeholder("No date")
                        .cleanable(true)
                        .small(),
                ),
            )),
            Line::new("Note").child(field(&self.note)),
        ];
        frame(lines, self.problem.as_ref(), window, cx)
    }
}

// ── What the smoke script needs ────────────────────────────────────────────

#[cfg(debug_assertions)]
fn type_all<const N: usize>(
    inputs: [&Entity<InputState>; N],
    texts: [&str; N],
    window: &mut Window,
    cx: &mut App,
) {
    for (input, text) in inputs.into_iter().zip(texts) {
        let text = text.to_string();
        input.update(cx, |s, cx| s.set_value(text, window, cx));
    }
}

#[cfg(debug_assertions)]
impl MachineForm {
    /// Name, kind, pockets; and a name of projects to choose.
    pub fn type_for_smoke(&mut self, texts: [&str; 4], window: &mut Window, cx: &mut App) {
        let [name, kind, pockets, project] = texts;
        let inputs = [&self.name, &self.kind, &self.pockets];
        type_all(inputs, [name, kind, pockets], window, cx);
        if !project.is_empty() {
            self.machine.project_names = vec![project.to_string()];
        }
    }

    /// Add an address, as its button does, and type it.
    pub fn type_endpoint(
        &mut self,
        kind: &str,
        address: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.add_endpoint(kind, address, window, cx);
    }

    /// Take the last address away again.
    pub fn drop_endpoint(&mut self, cx: &mut Context<Self>) {
        self.endpoints.pop();
        cx.notify();
    }
}

#[cfg(debug_assertions)]
impl SetupForm {
    /// Name, mode, note.
    pub fn type_for_smoke(&mut self, texts: [&str; 3], window: &mut Window, cx: &mut App) {
        type_all([&self.name, &self.mode, &self.note], texts, window, cx);
    }
}

#[cfg(debug_assertions)]
impl JobForm {
    /// Program, quantity, time per part, setup time, due date.
    pub fn type_for_smoke(&mut self, texts: [&str; 5], window: &mut Window, cx: &mut App) {
        let [program, quantity, part, setup, due] = texts;
        let inputs = [&self.program, &self.quantity, &self.part, &self.setup];
        type_all(inputs, [program, quantity, part, setup], window, cx);
        if let Ok(date) = due.parse::<jiff::civil::Date>() {
            self.due.update(cx, |s, cx| s.set_date(date, window, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use cam_db::plan::{Machine, MachineSetup, Plan};

    use super::{date_pattern, places, typed_time};
    use crate::settings::DateFormat;

    #[test]
    fn times_as_typed() {
        assert_eq!(typed_time("  "), Ok(None));
        assert_eq!(typed_time("0:18"), Ok(Some(1080)));
        typed_time("soon").unwrap_err();
        typed_time("9999999h").expect_err("more than can be stored");
    }

    #[test]
    fn the_calendar_writes_dates_as_the_tables_do() {
        let date: jiff::civil::Date = "2026-01-31".parse().unwrap();
        for format in DateFormat::ALL {
            let shown = date.strftime(date_pattern(format)).to_string();
            assert_eq!(shown, format.format("2026-01-31"));
        }
    }

    #[test]
    fn setups_are_listed_after_their_machine() {
        let machine = |id, name: &str| Machine {
            id,
            name: name.into(),
            ..Machine::default()
        };
        let plan = Plan {
            machines: vec![machine(1, "Mill 1"), machine(2, "Mill 2")],
            setups: vec![MachineSetup {
                id: 7,
                machine_id: 1,
                name: "Vise 1".into(),
                ..MachineSetup::default()
            }],
            ..Plan::default()
        };
        let labels: Vec<String> = places(&plan).iter().map(|c| c.label.to_string()).collect();
        assert_eq!(
            labels,
            ["No machine", "Mill 1", "Mill 1 / Vise 1", "Mill 2"]
        );
    }
}
