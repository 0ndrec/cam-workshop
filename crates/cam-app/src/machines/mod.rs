//! The Machines screen: the machines of the shop, the setups on them and the
//! jobs, as [`cam_db::plan`] keeps them.
//!
//! The view has a connection of its own to the index file, where the plan is.
//! Every change is stored at once and the plan is read again, so the screen
//! shows what is stored. Without the file there is no plan: the screen says
//! why and offers nothing to edit.

mod board;
mod form;

use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;

use cam_db::Database;
use cam_db::plan::{Job, MachineSetup, Place, Plan, PlanOptions};
use gpui_kit::component::WindowExt;
use gpui_kit::component::button::ButtonVariant;
use gpui_kit::component::notification::Notification;
#[cfg(debug_assertions)]
use gpui_kit::{AnyWeakEntity, App, Entity};
use gpui_kit::{AppContext, Context, EventEmitter, Window};

use crate::settings::{AppSettings, DateFormat};
use form::{JobContext, JobForm, MachineForm, SetupForm};

/// What the screen asks the main window to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MachinesEvent {
    /// Open the project at this path.
    OpenProject(PathBuf),
    /// Show the project (by id) among the others.
    ShowProject(i64),
}

pub struct MachinesView {
    /// Or why it cannot be opened.
    db: Result<Database, String>,
    plan: Rc<Plan>,
    /// Why the plan could not be read the last time.
    problem: Option<String>,
    options: PlanOptions,
    date_format: DateFormat,
    /// The machine shown; none for the jobs on no machine.
    chosen: Option<i64>,
    /// Setups whose jobs are folded away.
    folded: HashSet<i64>,
    show_done: bool,
    /// The open form, for the smoke script.
    #[cfg(debug_assertions)]
    form: Option<AnyWeakEntity>,
}

impl EventEmitter<MachinesEvent> for MachinesView {}

/// Where to put something in its list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn {
    Before(i64),
    Last,
}

impl Turn {
    /// As the plan takes it: what to put it before, if anything.
    fn before(self) -> Option<i64> {
        match self {
            Turn::Before(id) => Some(id),
            Turn::Last => None,
        }
    }
}

/// Where to put `id` to move it one up or down in `order`; `None` when it is at
/// that end already.
fn shifted(order: &[i64], id: i64, up: bool) -> Option<Turn> {
    let at = order.iter().position(|i| *i == id)?;
    if up {
        Some(Turn::Before(*order.get(at.checked_sub(1)?)?))
    } else {
        order.get(at + 1)?;
        Some(order.get(at + 2).map_or(Turn::Last, |id| Turn::Before(*id)))
    }
}

/// `1 job`, `3 jobs`.
fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

/// Today as the plan stores dates.
fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

impl MachinesView {
    pub fn new(
        db: Result<Database, String>,
        settings: &AppSettings,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = MachinesView {
            db,
            plan: Rc::default(),
            problem: None,
            options: settings.plan.clone(),
            date_format: settings.date_format,
            chosen: None,
            folded: HashSet::new(),
            show_done: false,
            #[cfg(debug_assertions)]
            form: None,
        };
        this.reload(cx);
        this.chosen = this.plan.machines.first().map(|m| m.id);
        this
    }

    pub fn apply_settings(&mut self, settings: &AppSettings, cx: &mut Context<Self>) {
        self.options = settings.plan.clone();
        self.date_format = settings.date_format;
        // The names of the projects' machines may be other ones now.
        self.reload(cx);
    }

    /// The plan as last read.
    pub fn plan(&self) -> Rc<Plan> {
        Rc::clone(&self.plan)
    }

    /// Read the plan again; the last one stays when that fails.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let read = match &mut self.db {
            Ok(db) => db.plan().map_err(|e| e.to_string()),
            Err(e) => Err(e.clone()),
        };
        match read {
            Ok(plan) => {
                self.plan = Rc::new(plan);
                self.problem = None;
            }
            Err(e) => {
                tracing::error!(name: "plan.read_failed", { error = %e }, "the plan could not be read");
                self.problem = Some(e);
            }
        }
        // The machine shown may be gone.
        if self
            .chosen
            .is_some_and(|id| self.plan.machine(id).is_none())
        {
            self.chosen = self.plan.machines.first().map(|m| m.id);
        }
        cx.notify();
    }

    /// Change the plan and read it again, also when the change fails: then
    /// something else has changed it.
    fn store<T>(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Database) -> cam_db::Result<T>,
    ) -> Result<T, String> {
        let done = change(self.db.as_mut().map_err(|e| e.clone())?).map_err(|e| e.to_string());
        self.reload(cx);
        done
    }

    /// [`store`](Self::store), telling the user when it fails.
    fn change<T>(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Database) -> cam_db::Result<T>,
    ) -> Option<T> {
        self.store(cx, change)
            .map_err(|e| {
                tracing::warn!(name: "plan.change_failed", { error = %e }, "the plan was not changed");
                window.push_notification(Notification::error(format!("Not changed: {e}")), cx);
            })
            .ok()
    }

    fn choose(&mut self, machine: Option<i64>, cx: &mut Context<Self>) {
        self.chosen = machine;
        cx.notify();
    }

    /// Where a new job goes: the machine shown.
    fn here(&self) -> Place {
        self.chosen.map_or(Place::Unassigned, Place::Machine)
    }

    // ── Forms ──────────────────────────────────────────────────────────────

    /// Edit a machine, or add one.
    pub fn edit_machine(&mut self, id: Option<i64>, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(db) = &self.db else { return };
        let known = db
            .detail_counts(cam_db::Detail::Machine)
            .unwrap_or_default();
        let machine = id.and_then(|id| self.plan.machine(id)).cloned();
        let title = match &machine {
            Some(m) => m.name.clone(),
            None => "New machine".to_string(),
        };
        let options = self.options.clone();
        let view = cx.weak_entity();
        let form = cx.new(|cx| {
            MachineForm::new(
                machine.unwrap_or_default(),
                known,
                options,
                view,
                window,
                cx,
            )
        });
        #[cfg(debug_assertions)]
        {
            self.form = Some(form.downgrade().into());
        };
        form::open(title, form, window, cx);
    }

    /// Edit a setup, or add one to the machine shown.
    fn edit_setup(&mut self, id: Option<i64>, window: &mut Window, cx: &mut Context<Self>) {
        let setup = match id {
            Some(id) => self.plan.setup(id).cloned(),
            None => self.chosen.map(|machine_id| MachineSetup {
                machine_id,
                ..MachineSetup::default()
            }),
        };
        let Some(setup) = setup else { return };
        let machine = self.plan.machine(setup.machine_id);
        let on = machine.map_or_default(|m| m.name.as_str());
        let title = match setup.id {
            0 => format!("New setup on {on}"),
            _ => format!("Setup on {on}"),
        };
        let modes = self.options.modes.clone();
        let view = cx.weak_entity();
        let form = cx.new(|cx| SetupForm::new(setup, modes, view, window, cx));
        #[cfg(debug_assertions)]
        {
            self.form = Some(form.downgrade().into());
        };
        form::open(title, form, window, cx);
    }

    /// Edit `job`, or add it when it is new (id 0); `announce` says where it
    /// went, when this screen is not the one shown.
    fn edit_job(&mut self, job: Job, announce: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(db) = &self.db else { return };
        let projects = db
            .search(&cam_db::search::SearchQuery {
                sort: cam_db::search::SortColumn::ModifiedDate,
                descending: true,
                ..Default::default()
            })
            .unwrap_or_default();
        let facts = db.project_facts(&job.project_path).ok().flatten();
        let title = if job.id == 0 { "New job" } else { "Job" };
        let plan = Rc::clone(&self.plan);
        let format = self.date_format;
        let view = cx.weak_entity();
        let form = cx.new(|cx| {
            let context = JobContext {
                facts,
                announce,
                projects,
                plan: &plan,
                format,
            };
            JobForm::new(job, context, view, window, cx)
        });
        #[cfg(debug_assertions)]
        {
            self.form = Some(form.downgrade().into());
        };
        form::open(title.to_string(), form, window, cx);
    }

    fn edit_job_by_id(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(job) = self.plan.job(id).cloned() {
            self.edit_job(job, false, window, cx);
        }
    }

    fn add_job(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let job = Job {
            place,
            ..Job::default()
        };
        self.edit_job(job, false, window, cx);
    }

    /// Plan the project `id` on `machine`, or ask where.
    pub fn plan_project(
        &mut self,
        id: i64,
        machine: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let project = match &self.db {
            Ok(db) => db.project(id).map_err(|e| e.to_string()),
            Err(e) => Err(e.clone()),
        };
        let project = match project {
            Ok(Some(project)) => project.row,
            Ok(None) => return,
            Err(e) => {
                let note = Notification::error(format!("The plan cannot be opened: {e}"));
                return window.push_notification(note, cx);
            }
        };
        let fitting = || {
            let mut machines = self.plan.machines.iter();
            machines.find(|m| m.takes(&project.machine)).map(|m| m.id)
        };
        let place = machine.or_else(fitting);
        let job = Job {
            place: place.map_or(Place::Unassigned, Place::Machine),
            project_path: project.file_path,
            project_name: project.project_name,
            ..Job::default()
        };
        if machine.is_none() {
            return self.edit_job(job, true, window, cx);
        }
        if self.change(window, cx, |db| db.save_job(&job)).is_some() {
            self.tell_added(&job, window, cx);
        }
    }

    /// Say where a job added from another screen went.
    fn tell_added(&self, job: &Job, window: &mut Window, cx: &mut Context<Self>) {
        let place = match self.plan.machine_of(job.place) {
            Some(machine) => format!("to {}", machine.name),
            None => "to the jobs on no machine".to_string(),
        };
        let text = format!("{} added {place}", self.plan.title(job));
        window.push_notification(Notification::success(text), cx);
    }

    // ── Changes ────────────────────────────────────────────────────────────

    fn pin(&mut self, ids: &[i64], pinned: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.change(window, cx, |db| db.pin_jobs(ids, pinned));
    }

    fn finish(&mut self, id: i64, done: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.change(window, cx, |db| db.finish_job(id, done));
    }

    fn move_job(
        &mut self,
        id: i64,
        place: Place,
        before: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change(window, cx, |db| db.move_job(id, place, before));
    }

    fn move_setup(
        &mut self,
        id: i64,
        machine: i64,
        before: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change(window, cx, |db| db.move_setup(id, machine, before));
    }

    fn move_machine(
        &mut self,
        id: i64,
        before: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change(window, cx, |db| db.move_machine(id, before));
    }

    fn delete_machine(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(machine) = self.plan.machine(id) else {
            return;
        };
        let title = format!("Delete {}?", machine.name);
        let jobs = self.plan.jobs_on(Some(id)).count();
        let setups = self.plan.setups_of(id).count();
        let what = match (setups, jobs) {
            (0, 0) => "It has no setups and no jobs.".to_string(),
            (s, 0) => format!("Its {} will be deleted too.", count(s, "setup")),
            (0, j) => format!("Its {} will stay, on no machine.", count(j, "job")),
            (s, j) => format!(
                "Its {} will be deleted too. Its {} will stay, on no machine.",
                count(s, "setup"),
                count(j, "job")
            ),
        };
        confirm(title, what, window, cx, move |this, window, cx| {
            this.change(window, cx, |db| db.delete_machine(id));
        });
    }

    fn delete_setup(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let jobs = self.plan.jobs_at(Place::Setup(id)).count();
        let what = match jobs {
            0 => "It has no jobs.".to_string(),
            n => format!("Its {} will stay on the machine.", count(n, "job")),
        };
        let name = self.plan.setup(id).map_or_default(setup_name);
        let title = format!("Delete {name}?");
        confirm(title, what, window, cx, move |this, window, cx| {
            this.change(window, cx, |db| db.delete_setup(id));
        });
    }

    fn delete_job(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(job) = self.plan.job(id) else {
            return;
        };
        let title = format!("Delete {} from the plan?", self.plan.title(job));
        let what = if job.project_path.is_empty() {
            "This cannot be undone."
        } else {
            "The project itself is not touched."
        };
        confirm(
            title,
            what.to_string(),
            window,
            cx,
            move |this, window, cx| {
                this.change(window, cx, |db| db.delete_job(id));
            },
        );
    }
}

/// What to call a setup.
fn setup_name(setup: &MachineSetup) -> String {
    [&setup.name, &setup.mode]
        .into_iter()
        .find(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| "Unnamed setup".to_string())
}

/// The jobs in `jobs` that can be pinned or taken off: those not done.
fn open_ids<'a>(jobs: impl Iterator<Item = &'a Job>) -> Vec<i64> {
    jobs.filter(|j| !j.is_done()).map(|j| j.id).collect()
}

/// Ask before deleting.
fn confirm(
    title: String,
    what: String,
    window: &mut Window,
    cx: &mut Context<MachinesView>,
    run: impl Fn(&mut MachinesView, &mut Window, &mut Context<MachinesView>) + 'static,
) {
    let view = cx.weak_entity();
    let run = Rc::new(run);
    window.open_alert_dialog(cx, move |alert, _, _| {
        let (view, run) = (view.clone(), Rc::clone(&run));
        alert
            .title(title.clone())
            .description(what.clone())
            .confirm()
            .ok_text("Delete")
            .ok_variant(ButtonVariant::Danger)
            .on_ok(move |_, window, cx| {
                let _ = view.update(cx, |this, cx| run(this, window, cx));
                true
            })
    });
}

// ── What the smoke script needs ────────────────────────────────────────────

#[cfg(debug_assertions)]
impl MachinesView {
    /// The form opened last, if it is one of `F` and still open.
    fn form<F: 'static>(&self) -> Option<Entity<F>> {
        self.form.as_ref()?.upgrade()?.downcast().ok()
    }

    /// Type into the open form of a machine, and choose a name of projects.
    pub fn type_machine(&self, texts: [&str; 4], window: &mut Window, cx: &mut App) {
        if let Some(form) = self.form::<MachineForm>() {
            form.update(cx, |form, cx| form.type_for_smoke(texts, window, cx));
        }
    }

    /// Add an address in the open form of a machine, or take the last away.
    pub fn type_endpoint(&self, endpoint: Option<[&str; 2]>, window: &mut Window, cx: &mut App) {
        if let Some(form) = self.form::<MachineForm>() {
            form.update(cx, |form, cx| match endpoint {
                Some([kind, address]) => form.type_endpoint(kind, address, window, cx),
                None => form.drop_endpoint(cx),
            });
        }
    }

    /// Type into the open form of a setup.
    pub fn type_setup(&self, texts: [&str; 3], window: &mut Window, cx: &mut App) {
        if let Some(form) = self.form::<SetupForm>() {
            form.update(cx, |form, cx| form.type_for_smoke(texts, window, cx));
        }
    }

    /// Type into the open form of a job.
    pub fn type_job(&self, texts: [&str; 5], window: &mut Window, cx: &mut App) {
        if let Some(form) = self.form::<JobForm>() {
            form.update(cx, |form, cx| form.type_for_smoke(texts, window, cx));
        }
    }

    /// Open the form of a new setup of the machine shown.
    pub fn new_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit_setup(None, window, cx);
    }

    /// Change the plan as the controls do.
    pub fn change_for_smoke(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Database) -> cam_db::Result<()>,
    ) -> bool {
        self.change(window, cx, change).is_some()
    }

    pub fn show(&mut self, machine: Option<i64>, done: bool, cx: &mut Context<Self>) {
        self.show_done = done;
        self.choose(machine, cx);
    }
}

#[cfg(test)]
mod tests {
    use cam_db::plan::MachineSetup;

    use super::{Turn, count, setup_name, shifted};

    #[test]
    fn one_up_one_down() {
        let order = [1, 2, 3];
        assert_eq!(shifted(&order, 2, true), Some(Turn::Before(1)));
        assert_eq!(shifted(&order, 1, true), None);
        assert_eq!(shifted(&order, 1, false), Some(Turn::Before(3)));
        assert_eq!(shifted(&order, 2, false), Some(Turn::Last), "to the end");
        assert_eq!(shifted(&order, 3, false), None);
        assert_eq!(shifted(&order, 9, true), None);
    }

    #[test]
    fn setups_without_a_name_go_by_their_mode() {
        let mut setup = MachineSetup::default();
        assert_eq!(setup_name(&setup), "Unnamed setup");
        setup.mode = "Parallel".into();
        assert_eq!(setup_name(&setup), "Parallel");
        setup.name = "Vise 1".into();
        assert_eq!(setup_name(&setup), "Vise 1");
        assert_eq!(count(1, "job"), "1 job");
        assert_eq!(count(0, "job"), "0 jobs");
    }
}
