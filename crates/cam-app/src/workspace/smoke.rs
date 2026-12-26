//! Debug-only scripted walk through the UI (`CAM_WORKSHOP_SMOKE=1`).
//!
//! It is driven through the same methods the controls call, with checks. Each
//! step logs to stderr; failures are logged as `[smoke] FAIL` and the application quits
//! at the end. `CAM_WORKSHOP_SMOKE_ROOT` names a folder to index first;
//! `CAM_WORKSHOP_SMOKE_PAUSE` (ms, default 1500) is the wait between steps,
//! long enough for window captures; `CAM_WORKSHOP_SMOKE_MACHINES=1` walks
//! through the Machines screen only, `CAM_WORKSHOP_SMOKE_PICTURES=1` stops where
//! the pictures of the README are taken.

#![expect(
    clippy::too_many_lines,
    clippy::many_single_char_names,
    reason = "a script: its steps are read, and run, one after the other"
)]

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::time::Duration;

use cam_adapters::ADAPTERS;
use cam_core::adapter::SeenOpen;
use cam_core::fmt::human_size;
use cam_db::plan::{Endpoint, Job, Machine, MachineSetup, Place};
use cam_db::search::{Filters, SearchQuery};
use cam_db::settings::keys;
use cam_db::{Database, Detail, ProjectRow};
use gpui_kit::component::WindowExt;
use gpui_kit::component::table::{ColumnSort, TableDelegate};
use gpui_kit::{
    App, AsyncWindowContext, ClipboardItem, Context, KeyDownEvent, Keystroke, Modifiers,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point,
    WeakEntity, Window, point, px, size,
};

use super::{FilterKind, OPERATIONS, OVERVIEW, SHOW_SIDEBAR, TOOLS, Workspace};
use crate::live::{self, Seen};
use crate::preview::HidePreview;
use crate::results::{NoRows, RowAction};
use crate::settings::{AppSettings, Effect, Page};
use crate::{
    About, ClearIndex, ClearSearch, OpenSettings, Refresh, ResetColumnOrder, ToggleSidebar,
    ToggleTheme,
};

fn log(step: &str, ws: &Workspace, cx: &App) {
    let table = ws.results.read(cx).delegate();
    let first = table.row(0).map(|r| {
        format!(
            "{} {}",
            r.project_name,
            human_size(r.file_size.max(0).cast_unsigned())
        )
    });
    eprintln!(
        "[smoke] {step}: {} rows, first={first:?}, selected={:?}, tools={}, ops={}, status={:?}",
        table.len(),
        ws.selected.as_ref().map(|p| p.row.project_name.as_str()),
        ws.tools.read(cx).delegate().rows.len(),
        ws.operations.read(cx).delegate().rows.len(),
        ws.status
    );
}

#[derive(Default)]
struct Checks {
    run: Cell<usize>,
    failed: Cell<usize>,
}

impl Checks {
    fn check(&self, ok: bool, what: &str) {
        self.run.set(self.run.get() + 1);
        if ok {
            eprintln!("[smoke] ok: {what}");
        } else {
            self.failed.set(self.failed.get() + 1);
            eprintln!("[smoke] FAIL: {what}");
        }
    }
}

impl Checks {
    fn done(&self, cx: &mut AsyncWindowContext) {
        eprintln!(
            "[smoke] done: {} checks, {} failed",
            self.run.get(),
            self.failed.get()
        );
        if std::env::var_os("CAM_WORKSHOP_SMOKE_KEEP").is_none() {
            let _ = cx.update(|_, cx| cx.quit());
        }
    }
}

/// The sample projects the checks use, found in the index by what they
/// are: the script names none.
#[derive(Debug, Clone, Default)]
struct Samples {
    /// The name most project folders share (3-axis jobs), and how many.
    copies: String,
    copy_count: usize,
    /// A project folder alone of its name, with two setups.
    folder: String,
    /// Its tools: one of a single operation, the one of the most.
    single_use: i64,
    most_used: i64,
    /// The first archive by name, and its machine.
    archive: String,
    archive_machine: String,
}

impl Samples {
    fn find(db: &Database) -> Samples {
        let mut rows = db.search(&SearchQuery::default()).unwrap_or_default();
        rows.sort_by(|a, b| a.project_name.cmp(&b.project_name));
        let count = |name: &str| rows.iter().filter(|r| r.project_name == name).count();
        let mut found = Samples::default();
        for row in &rows {
            let n = count(&row.project_name);
            if row.is_compressed {
                if found.archive.is_empty() && !row.machine.is_empty() {
                    found.archive.clone_from(&row.project_name);
                    found.archive_machine.clone_from(&row.machine);
                }
            } else if n > found.copy_count.max(1) && row.axes == Some(3) {
                found.copies.clone_from(&row.project_name);
                found.copy_count = n;
            } else if n == 1 && found.folder.is_empty() {
                let details = db.project(row.id).ok().flatten().unwrap_or_default();
                if details.setups.len() == 2 {
                    found.folder.clone_from(&row.project_name);
                    let tools = db.tools(row.id).unwrap_or_default();
                    let single = tools
                        .iter()
                        .find(|t| t.uses == Some(1) && t.stick_out.is_some());
                    found.single_use = single.map_or(0, |t| t.tool_number);
                    let most = tools.iter().max_by_key(|t| t.uses);
                    found.most_used = most.map_or(0, |t| t.tool_number);
                }
            }
        }
        found
    }

    fn complete(&self) -> bool {
        self.copy_count > 1
            && !self.folder.is_empty()
            && self.single_use > 0
            && self.most_used > 0
            && !self.archive.is_empty()
    }
}

/// One walk through the window: what it checks, and how long it waits.
struct Walk {
    this: WeakEntity<Workspace>,
    checks: Checks,
    samples: Samples,
    /// The folder to index first.
    root: Option<PathBuf>,
    /// Between steps.
    pause: Duration,
}

impl Walk {
    async fn wait(&self, cx: &AsyncWindowContext) {
        cx.background_executor().timer(self.pause).await;
    }

    /// Tell the script that takes the pictures to take one now.
    async fn capture(&self, cx: &AsyncWindowContext, name: &str) {
        self.wait(cx).await;
        eprintln!("[smoke] capture: {name}");
        self.wait(cx).await;
    }

    /// Wait until `what` holds, for 15 seconds at most; returns whether it does.
    async fn wait_for(
        &self,
        cx: &AsyncWindowContext,
        what: &dyn Fn(&Workspace, &App) -> bool,
    ) -> bool {
        for _ in 0..150 {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            if self
                .this
                .read_with(cx, |ws, cx| what(ws, cx))
                .unwrap_or(true)
            {
                return true;
            }
        }
        false
    }
}

/// What SolidCAM is made out to have open.
fn in_solidcam(open: SeenOpen) -> Vec<Seen> {
    vec![Seen {
        system: "solidcam",
        open,
    }]
}

/// The first project file (archive) under `dir`, in name order.
fn first_archive(dir: &Path) -> Option<PathBuf> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();
    entries
        .iter()
        .find(|p| {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            p.is_file() && ADAPTERS.of_file(&name).is_some()
        })
        .cloned()
        .or_else(|| {
            entries
                .iter()
                .filter(|p| p.is_dir())
                .find_map(|d| first_archive(d))
        })
}

/// The Machines screen, with made-up names.
///
/// The forms, planning from the projects, dragging, and that the plan is there
/// after a cleared index.
async fn machines(w: &Walk, cx: &mut AsyncWindowContext) {
    let this = &w.this;
    let c = &w.checks;
    let samples = &w.samples;
    let enter = |cx: &mut AsyncWindowContext| {
        let _ = cx
            .update(|window, cx| window.dispatch_keystroke(Keystroke::parse("enter").unwrap(), cx));
    };
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.show_machines(true, window, cx);
        c.check(
            ws.machines.read(cx).plan().machines.is_empty(),
            "there are no machines at first",
        );
    });
    w.capture(cx, "machines-none").await;
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.machines
            .update(cx, |m, cx| m.edit_machine(None, window, cx));
    });
    w.wait(cx).await;
    // Without a name it cannot be saved: the form stays.
    enter(cx);
    w.capture(cx, "machine-form").await;
    let _ = this.update_in(cx, |ws, window, cx| {
        c.check(
            window.has_active_dialog(cx) && ws.machines.read(cx).plan().machines.is_empty(),
            "a machine without a name is not saved, and the form stays",
        );
        let texts = ["Mill 1", "5-axis mill", "4", &samples.archive_machine];
        ws.machines.update(cx, |m, cx| {
            m.type_machine(texts, window, cx);
            m.type_endpoint(Some(["FTP", "192.168.1.20"]), window, cx);
            m.type_endpoint(Some(["FOCAS", "192.168.1.300:8193"]), window, cx);
        });
    });
    enter(cx);
    w.capture(cx, "machine-addresses").await;
    let _ = this.update_in(cx, |ws, window, cx| {
        c.check(
            window.has_active_dialog(cx) && ws.machines.read(cx).plan().machines.is_empty(),
            "an address that is none is not saved, and the form stays",
        );
        ws.machines.update(cx, |m, cx| {
            m.type_endpoint(None, window, cx);
            m.type_endpoint(Some(["FOCAS", "192.168.1.20:8193"]), window, cx);
        });
    });
    enter(cx);
    w.wait(cx).await;
    let project = |ws: &Workspace, name: &str| {
        let rows = ws.db.search(&SearchQuery::default()).unwrap_or_default();
        rows.into_iter().find(|r| r.project_name == name)
    };
    let mill = this
        .update_in(cx, |ws, window, cx| {
            let plan = ws.machines.read(cx).plan();
            let mill = plan.machines.first().cloned().unwrap_or_default();
            c.check(
                !window.has_active_dialog(cx)
                    && mill.name == "Mill 1"
                    && mill.pockets == Some(4)
                    && mill
                        .endpoints
                        .iter()
                        .map(|e| e.address.to_string())
                        .eq(["192.168.1.20", "192.168.1.20:8193"])
                    && project(ws, &samples.archive).is_some_and(|p| mill.takes(&p.machine)),
                "Enter saves the machine and closes the form",
            );
            ws.machines.update(cx, |m, cx| m.new_setup(window, cx));
            mill.id
        })
        .unwrap_or_default();
    w.wait(cx).await;
    let _ = this.update_in(cx, |ws, window, cx| {
        let texts = ["Pallet A", "Alternating", "Zero in the corner"];
        ws.machines
            .update(cx, |m, cx| m.type_setup(texts, window, cx));
    });
    w.capture(cx, "setup-form").await;
    enter(cx);
    w.wait(cx).await;

    // Plan projects from their list: at once, and through the form.
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.show_machines(false, window, cx);
        let Some(archive) = project(ws, &samples.archive) else {
            return;
        };
        ws.row_action(RowAction::Plan(archive.id, Some(mill)), window, cx);
        let plan = ws.machines.read(cx).plan();
        c.check(
            plan.setups.len() == 1
                && plan.jobs.len() == 1
                && plan.jobs[0].project_path == archive.file_path
                && plan.machine_of(plan.jobs[0].place).map(|m| m.id) == Some(mill),
            "a project is planned on a machine from the list",
        );
        ws.row_action(RowAction::Plan(archive.id, None), window, cx);
    });
    w.wait(cx).await;
    let _ = this.update_in(cx, |ws, window, cx| {
        let texts = ["O1234", "20 pieces", "0:18", "30", "2020-01-31"];
        ws.machines
            .update(cx, |m, cx| m.type_job(texts, window, cx));
    });
    w.wait(cx).await;
    enter(cx);
    w.capture(cx, "job-form").await;
    let _ = this.update_in(cx, |ws, window, cx| {
        c.check(
            window.has_active_dialog(cx) && ws.machines.read(cx).plan().jobs.len() == 1,
            "a job with a quantity that is no number is not saved",
        );
        let texts = ["O1234", "20", "0:18", "30", "2020-01-31"];
        ws.machines
            .update(cx, |m, cx| m.type_job(texts, window, cx));
    });
    enter(cx);
    w.wait(cx).await;
    let folder = this
        .update_in(cx, |ws, window, cx| {
            let plan = ws.machines.read(cx).plan();
            let job = plan.jobs.last().cloned().unwrap_or_default();
            c.check(
                !window.has_active_dialog(cx)
                    && plan.jobs.len() == 2
                    && plan.machine_of(job.place).map(|m| m.id) == Some(mill)
                    && (job.quantity, job.part_seconds, job.setup_seconds)
                        == (Some(20), Some(1080), Some(1800))
                    && job.due == "2020-01-31"
                    && job.program == "O1234",
                "the form of a job fills in the fitting machine and saves what is typed",
            );
            project(ws, &samples.folder)
        })
        .ok()
        .flatten()
        .unwrap_or_default();

    // A plan as a shop has it, to look at.
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.show_machines(true, window, cx);
        let plan = ws.machines.read(cx).plan();
        let pallet = plan.setups.first().map_or_default(|s| s.id);
        let jobs: Vec<i64> = plan.jobs.iter().map(|j| j.id).collect();
        let folder = folder.clone();
        let copies = project(ws, &samples.copies).unwrap_or_default();
        let made = ws.machines.update(cx, |m, cx| {
            m.change_for_smoke(window, cx, |db| {
                for job in &jobs {
                    db.move_job(*job, Place::Setup(pallet), None)?;
                }
                let vise = db.save_setup(&MachineSetup {
                    machine_id: mill,
                    name: "Vise 1".into(),
                    ..MachineSetup::default()
                })?;
                let lathe = db.save_machine(&Machine {
                    name: "Lathe 1".into(),
                    kind: "Lathe".into(),
                    // The first machine's as well, which is told there.
                    endpoints: vec![Endpoint {
                        kind: "Shared folder".into(),
                        address: "192.168.1.20".parse().unwrap(),
                    }],
                    ..Machine::default()
                })?;
                db.save_machine(&Machine {
                    name: "Mill 2, a machine with a rather long name".into(),
                    ..Machine::default()
                })?;
                let of = |p: &ProjectRow, place, quantity, note: &str| Job {
                    place,
                    project_path: p.file_path.clone(),
                    project_name: p.project_name.clone(),
                    quantity,
                    note: note.into(),
                    ..Job::default()
                };
                let second = db.save_job(&of(&folder, Place::Setup(vise), Some(5), ""))?;
                db.save_job(&of(&copies, Place::Machine(mill), None, "after the vise"))?;
                let done = db.save_job(&Job {
                    place: Place::Machine(mill),
                    program: "O0001".into(),
                    quantity: Some(1),
                    ..Job::default()
                })?;
                db.save_job(&Job {
                    place: Place::Machine(lathe),
                    program: "Bushings".into(),
                    quantity: Some(200),
                    part_seconds: Some(95),
                    due: "2999-12-31".into(),
                    ..Job::default()
                })?;
                db.save_job(&Job::default())?;
                db.pin_jobs(&[jobs[0], jobs[1], second], true)?;
                db.finish_job(done, true)
            })
        });
        c.check(made, "the plan is made");
        ws.machines
            .update(cx, |m, cx| m.show(Some(mill), false, cx));
    });
    w.capture(cx, "machines").await;

    // By mouse: a job before another one, into another setup, and to
    // another machine.
    let mouse = async |cx: &mut AsyncWindowContext, event: PlatformInput| {
        let _ = cx.update(|window, cx| window.dispatch_event(event, cx));
        cx.background_executor()
            .timer(Duration::from_millis(60))
            .await;
    };
    let modifiers = Modifiers::default();
    let at = |x: f32, y: f32| point(px(x), px(y));
    let button = |button, position, down: bool| {
        if down {
            PlatformInput::MouseDown(MouseDownEvent {
                button,
                position,
                modifiers,
                click_count: 1,
                first_mouse: false,
            })
        } else {
            PlatformInput::MouseUp(MouseUpEvent {
                button,
                position,
                modifiers,
                click_count: 1,
            })
        }
    };
    let moved = |position, pressed_button| {
        PlatformInput::MouseMove(MouseMoveEvent {
            position,
            pressed_button,
            modifiers,
        })
    };
    let notes = |ws: &Workspace, cx: &App, place| -> Vec<String> {
        let plan = ws.machines.read(cx).plan();
        let jobs = plan.jobs_at(place);
        jobs.map(|j| format!("{}{}", j.program, j.note)).collect()
    };
    let (pallet, vise, lathe) = this
        .read_with(cx, |ws, cx| {
            let plan = ws.machines.read(cx).plan();
            (plan.setups[0].id, plan.setups[1].id, plan.machines[1].id)
        })
        .unwrap_or_default();
    let left = Some(MouseButton::Left);
    for (from, to, capture) in [
        // The second job of the pallet, before the first.
        (at(473., 284.), at(473., 252.), None),
        // The one without a setup, on the title of the vise.
        (at(473., 427.), at(473., 326.), Some("machines-drag")),
        // The first of the vise, to the lathe in the list.
        (at(473., 356.), at(100., 212.), None),
    ] {
        mouse(cx, moved(from, None)).await;
        mouse(cx, button(MouseButton::Left, from, true)).await;
        mouse(cx, moved(from + at(6., 6.), left)).await;
        mouse(cx, moved(to, left)).await;
        if let Some(name) = capture {
            eprintln!("[smoke] capture: {name}");
            w.wait(cx).await;
        }
        mouse(cx, moved(to + at(1., 0.), left)).await;
        mouse(cx, button(MouseButton::Left, to + at(1., 0.), false)).await;
    }
    w.wait(cx).await;
    let _ = this.update(cx, |ws, cx| {
        let on = |place| notes(ws, cx, place);
        let (a, b, l) = (
            on(Place::Setup(pallet)),
            on(Place::Setup(vise)),
            on(Place::Machine(lathe)),
        );
        eprintln!("[smoke] dragged: pallet {a:?}, vise {b:?}, lathe {l:?}");
        c.check(a == ["O1234", ""], "a job is dragged before another");
        c.check(b == ["after the vise"], "a job is dragged into a setup");
        c.check(l == ["Bushings", ""], "a job is dragged to another machine");
    });
    // The menu of the first job; its third line is Done.
    let row = at(473., 256.);
    mouse(cx, moved(row, None)).await;
    mouse(cx, button(MouseButton::Right, row, true)).await;
    mouse(cx, button(MouseButton::Right, row, false)).await;
    w.capture(cx, "machines-menu").await;
    for key in ["down", "down", "down", "enter"] {
        let _ =
            cx.update(|window, cx| window.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx));
    }
    w.wait(cx).await;
    let _ = this.update(cx, |ws, cx| {
        let plan = ws.machines.read(cx).plan();
        let done: Vec<&str> = plan
            .jobs
            .iter()
            .filter(|j| j.is_done())
            .map(|j| j.program.as_str())
            .collect();
        eprintln!("[smoke] done jobs: {done:?}");
        c.check(done.contains(&"O1234"), "the menu of a job marks it done");
    });
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.machines.update(cx, |m, cx| m.show(Some(mill), true, cx));
        ws.toggle_theme(&ToggleTheme, window, cx);
    });
    w.capture(cx, "machines-light").await;
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.toggle_theme(&ToggleTheme, window, cx);
        window.resize(size(px(960.), px(600.)));
    });
    w.capture(cx, "machines-small").await;
    let _ = this.update_in(cx, |ws, window, cx| {
        window.resize(size(px(1440.), px(900.)));
        ws.machines.update(cx, |m, cx| m.show(None, false, cx));
    });
    w.capture(cx, "machines-waiting").await;

    // Its lists come from the settings.
    let _ = this.update_in(cx, |ws, window, cx| {
        let mut settings = AppSettings::load(&ws.db);
        settings.plan.kinds = vec!["Router".into()];
        settings.plan.modes.clear();
        ws.apply_settings(settings, window, cx);
        let read = AppSettings::load(&ws.db).plan;
        c.check(
            read.kinds == ["Router"] && read.modes.is_empty(),
            "the choices of the machines are kept in the settings",
        );
        ws.open_settings_at(Page::Machines, None, window, cx);
    });
    w.capture(cx, "settings-machines").await;
    // Enter in a line of the settings does not throw the changes away.
    let _ = this.update_in(cx, |ws, window, cx| {
        if let Some(view) = ws.settings_view.as_ref().and_then(WeakEntity::upgrade) {
            view.update(cx, |view, cx| view.type_kinds(window, cx));
        }
    });
    w.wait(cx).await;
    let _ = cx.update(|window, cx| {
        window.dispatch_keystroke(Keystroke::parse("enter").unwrap(), cx);
    });
    w.wait(cx).await;
    let _ = this.update_in(cx, |_, window, cx| {
        c.check(
            window.has_active_dialog(cx),
            "Enter leaves the settings open",
        );
    });
    let plan = this
        .update_in(cx, |ws, window, cx| {
            window.close_dialog(cx);
            ws.machines.read(cx).plan()
        })
        .unwrap_or_default();

    let _ = this.update_in(cx, |ws, window, cx| {
        ws.do_clear_index(window, cx);
        ws.machines
            .update(cx, |m, cx| m.show(Some(mill), false, cx));
        let left = ws.machines.read(cx).plan();
        c.check(
            left.projects.is_empty()
                && !left.jobs.is_empty()
                && (&left.machines, &left.setups, &left.jobs)
                    == (&plan.machines, &plan.setups, &plan.jobs),
            "clear index keeps the plan",
        );
    });
    w.capture(cx, "machines-cleared").await;
    let _ = this.update_in(cx, |ws, window, cx| ws.refresh(&Refresh, window, cx));
    for _ in 0..150 {
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
        if this
            .read_with(cx, |ws, _| ws.scan.is_none())
            .unwrap_or(true)
        {
            break;
        }
    }
    let _ = this.update_in(cx, |ws, window, cx| {
        let back = ws.machines.read(cx).plan();
        c.check(
            back.jobs == plan.jobs && back.projects.len() == plan.projects.len(),
            "the jobs find their projects after a new scan",
        );
        ws.show_machines(false, window, cx);
    });
}

/// Files of no CAM system, all made up.
///
/// A shop without one starts with an empty list, names its files in the
/// settings, and finds, shows and plans them.
async fn files(w: &Walk, cx: &mut AsyncWindowContext) {
    let this = &w.this;
    let c = &w.checks;
    let scanned = async |cx: &mut AsyncWindowContext| {
        for _ in 0..100 {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            if this
                .read_with(cx, |ws, _| ws.scan.is_none())
                .unwrap_or(true)
            {
                break;
            }
        }
    };
    let folder =
        std::env::temp_dir().join(format!("cam-workshop-smoke-files-{}", std::process::id()));
    let job = folder.join("Acme").join("Flange");
    let program = "%\nO1000 (FLANGE 12-34 REV B)\n(MATERIAL: S235)\n(MACHINE: ROUTER 1)\n\
                   (T1 6MM ENDMILL)\nG21 G90\nT1 M6 (ROUGH POCKET)\nG0 X0 Y0\nM30\n%\n";
    let (o, x, y, z) = ("0 0 0", "40 0 0", "0 30 0", "0 0 20");
    let facet = |a, b, c| {
        format!(
            "facet normal 0 0 0\nouter loop\nvertex {a}\nvertex {b}\nvertex {c}\nendloop\nendfacet\n"
        )
    };
    let model = format!(
        "solid part\n{}{}{}{}endsolid part\n",
        facet(o, y, x),
        facet(o, x, z),
        facet(o, z, y),
        facet(x, y, z)
    );
    let written = std::fs::create_dir_all(&job)
        .and_then(|()| std::fs::write(job.join("Flange 12-34.nc"), program))
        .and_then(|()| std::fs::write(job.join("Drawing.pdf"), b"%PDF-1.7\n\0"))
        .and_then(|()| std::fs::write(job.join("Fixture.stl"), model));
    c.check(written.is_ok(), "the made-up files are written");

    let _ = this.update_in(cx, |ws, window, cx| {
        ws.do_clear_index(window, cx);
        for root in ws.root_folders.clone() {
            ws.remove_root_folder(&root, cx);
        }
        ws.add_root_folders(std::slice::from_ref(&folder));
        ws.refresh(&Refresh, window, cx);
    });
    scanned(cx).await;
    let _ = this.update(cx, |ws, cx| {
        let table = ws.results.read(cx).delegate();
        c.check(
            table.len() == 0 && table.no_rows == NoRows::NoProjects,
            "other files are no projects until they are asked for",
        );
    });
    w.capture(cx, "files-none").await;
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.open_settings(&OpenSettings, window, cx);
        if let Some(view) = ws.settings_view.as_ref().and_then(WeakEntity::upgrade) {
            view.update(cx, |v, cx| {
                v.type_files(".NC, *.pdf stl", window, cx);
                c.check(
                    v.effect(cx).is_some_and(|e| e.scan),
                    "naming other files scans the folders",
                );
            });
        }
    });
    w.capture(cx, "files-settings").await;
    let _ = this.update_in(cx, |ws, window, cx| {
        if let Some(view) = ws.settings_view.as_ref().and_then(WeakEntity::upgrade) {
            view.update(cx, |v, cx| v.save(window, cx));
        }
    });
    scanned(cx).await;
    let id = |ws: &Workspace, name: &str| ws.db.projects_named(name).ok()?.into_iter().next();
    let _ = this.update_in(cx, |ws, window, cx| {
        let table = ws.results.read(cx).delegate();
        let mut kinds: Vec<String> = (0..table.len())
            .filter_map(|ix| Some(table.row(ix)?.cam_version.clone()))
            .collect();
        kinds.sort();
        c.check(
            kinds == ["NC file", "PDF file", "STL file"],
            "each file of a chosen kind is a project",
        );
        // Found by a number that only its comment has.
        ws.search
            .update(cx, |s, cx| s.set_value("rev b", window, cx));
        ws.reload(window, cx);
        let table = ws.results.read(cx).delegate();
        c.check(
            table.len() == 1
                && table
                    .row(0)
                    .is_some_and(|r| r.project_name == "Flange 12-34"),
            "a program is found by its comments",
        );
        ws.search.update(cx, |s, cx| s.set_value("", window, cx));
        ws.reload(window, cx);
        ws.details_tab = TOOLS;
        let program = id(ws, "Flange 12-34");
        ws.show_project(program, true, cx);
        c.check(
            ws.selected.as_ref().is_some_and(|p| {
                p.row.is_plain_file() && p.version_info.starts_with("FLANGE 12-34 REV B")
            }),
            "the comments of a program are shown",
        );
        c.check(
            ws.tools_unread(window, cx) && ws.compare_project(cx).is_none(),
            "a file has no tool sheet and no tool comparison",
        );
    });
    w.capture(cx, "files-program").await;
    // A model is its own 3D view.
    let _ = this.update(cx, |ws, cx| {
        let model = id(ws, "Fixture");
        ws.show_project(model, true, cx);
    });
    let mut drawn = false;
    for _ in 0..50 {
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
        drawn = this
            .read_with(cx, |ws, cx| ws.preview.read(cx).is_ready())
            .unwrap_or(false);
        if drawn {
            break;
        }
    }
    c.check(drawn, "an STL file is shown in 3D");
    w.capture(cx, "files-model").await;
    // Planned like any project.
    let _ = this.update_in(cx, |ws, window, cx| {
        if let Some(program) = id(ws, "Flange 12-34") {
            ws.row_action(RowAction::Plan(program, None), window, cx);
        }
        c.check(
            ws.on_machines || window.has_active_dialog(cx),
            "a file can be planned",
        );
    });
    w.capture(cx, "files-plan").await;
    let _ = this.update_in(cx, |ws, window, cx| {
        window.close_dialog(cx);
        ws.details_tab = 0;
        ws.show_machines(false, window, cx);
    });
    let _ = std::fs::remove_dir_all(&folder);
}

/// Index the sample folder into the (temporary) database.
async fn index(w: &Walk, cx: &mut AsyncWindowContext) {
    let this = &w.this;
    let c = &w.checks;
    let root = &w.root;
    if let Some(root) = root.clone() {
        let _ = this.update_in(cx, |ws, window, cx| {
            ws.add_root_folders(std::slice::from_ref(&root));
            ws.start_scan(vec![root.clone()], false, window, cx);
            log("scan started", ws, cx);
        });
        let done = w.wait_for(cx, &|ws, _| ws.scan.is_none()).await;
        c.check(done, "initial scan finishes");
    }
    let _ = this.update(cx, |ws, cx| {
        log("start", ws, cx);
        c.check(
            ws.results.read(cx).delegate().len() > 0,
            "index has projects",
        );
        let table = ws.results.read(cx).delegate();
        let dates: Vec<&str> = (0..table.len())
            .filter_map(|ix| table.row(ix).map(|r| r.modified_date.as_str()))
            .collect();
        c.check(
            dates.windows(2).all(|w| w[0] >= w[1]),
            "the latest projects come first",
        );
    });
}

/// What the README shows, on the index `cargo run -p cam-cli --example demo`
/// makes: a project, the machines and a comparison of tools.
async fn pictures(w: &Walk, cx: &mut AsyncWindowContext) {
    const SHOWN: &str = "AP-1061 Impeller 120";
    const COMPARED: [&str; 4] = [
        "AP-1042 Bearing housing",
        "AP-1056 Pump flange DN80",
        "IR-310 Joint bracket",
        "IR-318 Motor heat sink",
    ];
    let this = &w.this;
    let c = &w.checks;
    let row = |ws: &Workspace, name: &str, cx: &App| {
        let table = ws.results.read(cx).delegate();
        (0..table.len()).find(|ix| table.row(*ix).is_some_and(|r| r.project_name == name))
    };
    let found = w.wait_for(cx, &|ws, cx| row(ws, SHOWN, cx).is_some()).await;
    c.check(found, "it is the demo index");
    if !found {
        return;
    }
    let select = |name: &str, cx: &mut AsyncWindowContext| {
        let _ = this.update(cx, |ws, cx| {
            if let Some(ix) = row(ws, name, cx) {
                ws.results.update(cx, |t, cx| t.set_selected_row(ix, cx));
                ws.select_row(ix, cx);
                ws.details_tab = OPERATIONS;
            }
        });
    };
    select(SHOWN, cx);
    let ready = w
        .wait_for(cx, &|ws, cx| ws.preview.read(cx).is_ready())
        .await;
    c.check(ready, "the model of the project is shown");
    w.capture(cx, "projects").await;

    let _ = this.update_in(cx, |ws, window, cx| {
        ws.show_machines(true, window, cx);
        let plan = ws.db.plan().unwrap_or_default();
        let shown = plan.machines.iter().find(|m| m.name == "Makino a51");
        ws.machines
            .update(cx, |m, cx| m.show(shown.map(|m| m.id), false, cx));
        window.resize(size(px(1240.), px(720.)));
    });
    w.capture(cx, "machines").await;
    let _ = this.update_in(cx, |ws, window, cx| ws.show_machines(false, window, cx));

    select(COMPARED[0], cx);
    let _ = this.update(cx, |ws, cx| ws.open_compare(true, cx));
    w.wait_for(cx, &|ws, _| ws.compare.is_some()).await;
    let _ = this.update(cx, |ws, cx| {
        for name in &COMPARED[1..] {
            let project = row(ws, name, cx)
                .and_then(|ix| Some(ws.results.read(cx).delegate().row(ix)?.id))
                .and_then(|id| ws.compare_project_by_id(id));
            if let (Some(view), Some(project)) = (ws.compare_view(), project) {
                view.update(cx, |v, cx| v.add(project, cx));
            }
        }
        let count = ws.compare_view().map(|v| v.read(cx).project_count());
        c.check(count == Some(COMPARED.len()), "the projects are compared");
        if let Some((handle, _)) = ws.compare {
            let _ = handle.update(cx, |_, window, _| {
                window.resize(size(px(1320.), px(740.)));
            });
        }
    });
    w.capture(cx, "tools").await;
}

/// The first project is shown with its model.
async fn first_shown(w: &Walk, cx: &mut AsyncWindowContext) {
    let c = &w.checks;
    let ready = w
        .wait_for(cx, &|ws, cx| {
            ws.selected.is_some() && ws.preview.read(cx).is_ready()
        })
        .await;
    c.check(ready, "first project selected and its 3D model loaded");
    w.capture(cx, "main").await;
}

/// Layout: copies of one name are marked, columns are fitted,
/// the folders panel and the 3D view can be hidden, and a
/// missing value opens the settings where a rule finds it.
async fn layout(w: &Walk, cx: &mut AsyncWindowContext) {
    let this = &w.this;
    let c = &w.checks;
    let _ = this.update(cx, |ws, cx| {
        let table = ws.results.read(cx).delegate();
        let marks: Vec<(bool, usize)> = (0..table.len())
            .filter_map(|ix| table.copy_of(table.row(ix)?.id))
            .collect();
        let newest = marks.iter().filter(|(newest, _)| *newest).count();
        eprintln!("[smoke] copies: {marks:?}");
        c.check(
            !marks.is_empty() && newest >= 1 && marks.iter().all(|(_, n)| *n >= 2),
            "same-named projects are marked, one of each as the newest",
        );
        let name = table.column_width("name").unwrap_or_default();
        eprintln!("[smoke] fitted name column: {name} px");
        c.check(
            (120.0..=260.).contains(&name),
            "the name column is fitted to the names",
        );
    });
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.toggle_sidebar(&ToggleSidebar, window, cx);
        // The hide button on the 3D view.
        ws.preview.update(cx, |_, cx| cx.emit(HidePreview));
        ws.details_tab = OPERATIONS;
    });
    let _ = this.update(cx, |ws, _| {
        c.check(
            !ws.show_sidebar && !ws.show_preview,
            "the folders panel and the 3D view (from its own button) hide",
        );
    });
    w.capture(cx, "compact").await;
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.toggle_sidebar(&ToggleSidebar, window, cx);
        ws.toggle_preview(cx);
        ws.details_tab = OVERVIEW;
        eprintln!(
            "[smoke] shown again: sidebar {}, 3D {}, saved {:?}",
            ws.show_sidebar,
            ws.show_preview,
            ws.db.setting_bool(SHOW_SIDEBAR)
        );
        c.check(
            ws.show_sidebar
                && ws.show_preview
                && ws.db.setting_bool(SHOW_SIDEBAR).ok().flatten() == Some(true),
            "both come back, and the choice is saved",
        );
        // "Set up a rule…" next to a missing material.
        ws.open_settings_at(Page::Details, Some(Detail::Material), window, cx);
        let at = ws
            .settings_view
            .as_ref()
            .and_then(WeakEntity::upgrade)
            .map(|v| v.read(cx).place());
        eprintln!("[smoke] settings opened at {at:?}");
        c.check(
            at == Some((Page::Details, Detail::Material)),
            "a missing material opens the material rules",
        );
    });
    w.capture(cx, "rule-link").await;
    let _ = this.update_in(cx, |_, window, cx| window.close_dialog(cx));
    // Until it has faded out, it takes the clicks.
    cx.background_executor()
        .timer(w.pause.max(Duration::from_millis(500)))
        .await;

    // A right-click on a header offers the columns; its first line
    // hides the one clicked.
    let machine = this
        .read_with(cx, |ws, cx| {
            ws.results.read(cx).delegate().header_bounds("machine")
        })
        .ok()
        .flatten();
    let main = this.read_with(cx, |ws, _| ws.main_window).ok();
    if let Some((bounds, main)) = machine.zip(main) {
        let at = bounds.center();
        let _ = main.update(cx, |_, window, cx| {
            let modifiers = Modifiers::default();
            for event in [
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: at,
                    pressed_button: None,
                    modifiers,
                }),
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Right,
                    position: at,
                    modifiers,
                    click_count: 1,
                    first_mouse: false,
                }),
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Right,
                    position: at,
                    modifiers,
                    click_count: 1,
                }),
            ] {
                window.dispatch_event(event, cx);
            }
        });
        w.capture(cx, "columns-menu").await;
        let _ = main.update(cx, |_, window, cx| {
            for name in ["down", "enter"] {
                let keystroke = Keystroke::parse(name).unwrap();
                window.dispatch_event(
                    PlatformInput::KeyDown(KeyDownEvent {
                        keystroke,
                        is_held: false,
                        prefer_character_input: false,
                    }),
                    cx,
                );
            }
        });
        w.wait(cx).await;
        let _ = this.update(cx, |ws, cx| {
            let shown = ws.results.read(cx).delegate().shown_keys();
            let stored = AppSettings::load(&ws.db).hidden_columns;
            eprintln!("[smoke] after Hide Machine: {shown:?}, stored {stored:?}");
            c.check(
                !shown.contains(&"machine") && stored == ["machine"],
                "a header's menu hides its column, and the settings know it",
            );
            ws.hide_columns(Vec::new(), cx);
            c.check(
                ws.results
                    .read(cx)
                    .delegate()
                    .shown_keys()
                    .contains(&"machine"),
                "the column comes back in its place",
            );
        });
        w.wait(cx).await;
    }
}

/// Drag the SolidCAM header in front of Folder (mouse events sent to
/// the window itself): the cells move with it, and the order
/// is saved; View › Reset column order puts it back.
async fn columns(w: &Walk, cx: &mut AsyncWindowContext) {
    let this = &w.this;
    let c = &w.checks;
    let headers = this
        .read_with(cx, |ws, cx| {
            let t = ws.results.read(cx).delegate();
            t.header_bounds("version").zip(t.header_bounds("folder"))
        })
        .ok()
        .flatten();
    eprintln!("[smoke] headers version/folder: {headers:?}");
    let main = this.read_with(cx, |ws, _| ws.main_window).ok();
    if let (Some((version, folder)), Some(main)) = (headers, main) {
        let from = version.center();
        let to = point(folder.left() + px(10.), folder.center().y);
        let mouse = |event: PlatformInput, window: &mut Window, cx: &mut App| {
            window.dispatch_event(event, cx);
        };
        let moved = |at: Point<Pixels>| {
            PlatformInput::MouseMove(MouseMoveEvent {
                position: at,
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::default(),
            })
        };
        let press = |at: Point<Pixels>| {
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            })
        };
        let release = |at: Point<Pixels>| {
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::default(),
                click_count: 1,
            })
        };
        // Pressed where the header is drawn; a little off it too, in
        // case the layout moved.
        let mut dy = px(0.);
        for offset in [0., -6., 6.] {
            dy = px(offset);
            let at = from + point(px(0.), dy);
            let _ = main.update(cx, |_, window, cx| {
                mouse(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position: at,
                        pressed_button: None,
                        modifiers: Modifiers::default(),
                    }),
                    window,
                    cx,
                );
                mouse(press(at), window, cx);
            });
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let started = main
                .update(cx, |_, window, cx| {
                    mouse(moved(at + point(px(-8.), px(0.))), window, cx);
                    cx.has_active_drag()
                })
                .unwrap_or(false);
            eprintln!("[smoke] drag started at dy {offset}: {started}");
            if started {
                break;
            }
            let _ = main.update(cx, |_, window, cx| mouse(release(at), window, cx));
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
        }
        let (from, to) = (from + point(px(0.), dy), to + point(px(0.), dy));
        for step in 1..=6_u8 {
            cx.background_executor()
                .timer(Duration::from_millis(60))
                .await;
            let f = f32::from(step) / 6.;
            let at = point(from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f);
            let _ = main.update(cx, |_, window, cx| mouse(moved(at), window, cx));
        }
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
        let _ = main.update(cx, |_, window, cx| mouse(release(to), window, cx));
        cx.background_executor()
            .timer(Duration::from_millis(200))
            .await;
    }
    let _ = this.update(cx, |ws, cx| {
        let t = ws.results.read(cx).delegate();
        let shown = t.shown_keys();
        let saved: Option<Vec<String>> =
            ws.db.setting_json(keys::RESULT_COLUMN_ORDER).ok().flatten();
        let version = t
            .row(0)
            .map(|r| crate::results::short_version(&r.cam_version, "SolidCAM"));
        eprintln!("[smoke] columns after the drag: {shown:?}, saved {saved:?}");
        c.check(
            shown.get(..3) == Some(&["name", "version", "folder"][..])
                && saved
                    .as_ref()
                    .is_some_and(|s| s.get(1).map(String::as_str) == Some("version"))
                && t.cell_text(0, "version") == version,
            "a dragged header takes its cells along, and the order is saved",
        );
    });
    w.capture(cx, "moved-column").await;
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.reset_column_order(&ResetColumnOrder, window, cx);
        let shown = ws.results.read(cx).delegate().shown_keys();
        c.check(
            shown.get(1) == Some(&"folder")
                && ws
                    .db
                    .setting_json::<Vec<String>>(keys::RESULT_COLUMN_ORDER)
                    .ok()
                    .flatten()
                    .is_some_and(|s| s.is_empty()),
            "Reset column order puts the columns back",
        );
    });
}

/// The results' right-click menu: a right-click on a row opens
/// it, the keyboard picks Copy name (the clipboard is put back
/// afterwards); then its row actions: only this machine,
/// projects of this name, read the project again.
async fn results_menu(w: &Walk, cx: &mut AsyncWindowContext) {
    let this = &w.this;
    let c = &w.checks;
    let samples = &w.samples;
    let target = this
        .read_with(cx, |ws, cx| {
            let t = ws.results.read(cx).delegate();
            t.row_bounds(0).map(|b| b.center()).zip(t.row(0).cloned())
        })
        .ok()
        .flatten();
    let main = this.read_with(cx, |ws, _| ws.main_window).ok();
    let _ = this.read_with(cx, |ws, cx| {
        let t = ws.results.read(cx).delegate();
        eprintln!(
            "[smoke] row 0 {:?}, row 1 {:?}, name header {:?}, rows {}",
            t.row_bounds(0),
            t.row_bounds(1),
            t.header_bounds("name"),
            t.len()
        );
    });
    if let (Some((at, first)), Some(main)) = (target, main) {
        let saved_clipboard = cx.update(|_, cx| cx.read_from_clipboard()).ok().flatten();
        let key = |name: &'static str, window: &mut Window, cx: &mut App| {
            if let Ok(keystroke) = Keystroke::parse(name) {
                window.dispatch_event(
                    PlatformInput::KeyDown(KeyDownEvent {
                        keystroke,
                        is_held: false,
                        prefer_character_input: false,
                    }),
                    cx,
                );
            }
        };
        let _ = main.update(cx, |_, window, cx| {
            let modifiers = Modifiers::default();
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: at,
                    pressed_button: None,
                    modifiers,
                }),
                cx,
            );
            for event in [
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Right,
                    position: at,
                    modifiers,
                    click_count: 1,
                    first_mouse: false,
                }),
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Right,
                    position: at,
                    modifiers,
                    click_count: 1,
                }),
            ] {
                window.dispatch_event(event, cx);
            }
        });
        w.wait(cx).await;
        let clicked = this
            .read_with(cx, |ws, cx| {
                (
                    ws.results.read(cx).right_clicked_row(),
                    ws.selected.as_ref().map(|p| p.row.id),
                )
            })
            .ok();
        eprintln!("[smoke] results right-click: (row, selected) = {clicked:?}");
        c.check(
            clicked == Some((Some(0), Some(first.id))),
            "a right-click on a result row opens its menu and selects it",
        );
        eprintln!("[smoke] capture: results-menu");
        w.wait(cx).await;
        // Open, Show in Explorer, then Copy name.
        let _ = main.update(cx, |_, window, cx| {
            for name in ["down", "down", "down", "enter"] {
                key(name, window, cx);
            }
        });
        cx.background_executor()
            .timer(Duration::from_millis(300))
            .await;
        let copied = cx
            .update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()))
            .ok()
            .flatten();
        eprintln!("[smoke] Copy name from the menu: {copied:?}");
        // Windows refuses the clipboard at times (a locked desktop,
        // another program holding it): then nothing can be checked.
        let clipboard_works = copied.is_some() || {
            let probe = "cam-workshop smoke clipboard probe";
            cx.update(|_, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(probe.into()));
                cx.read_from_clipboard().and_then(|c| c.text())
            })
            .ok()
            .flatten()
            .as_deref()
                == Some(probe)
        };
        if clipboard_works {
            c.check(
                copied.as_deref() == Some(first.project_name.as_str()),
                "the menu's Copy name copies the project name",
            );
        } else {
            eprintln!("[smoke] skipped: the menu's Copy name (Windows refuses the clipboard now)");
        }
        if let Some(item) = saved_clipboard {
            let _ = cx.update(|_, cx| cx.write_to_clipboard(item));
        }
        let _ = main.update(cx, |_, window, cx| key("escape", window, cx));
    }
    let _ = this.update_in(cx, |ws, window, cx| {
        let first = ws
            .results
            .read(cx)
            .delegate()
            .row(0)
            .cloned()
            .unwrap_or_default();
        ws.row_action(
            crate::results::RowAction::Filter(FilterKind::Machine, first.machine.clone()),
            window,
            cx,
        );
        let t = ws.results.read(cx).delegate();
        let machines: Vec<String> = (0..t.len())
            .filter_map(|ix| t.row(ix).map(|r| r.machine.clone()))
            .collect();
        eprintln!("[smoke] only machine {:?}: {machines:?}", first.machine);
        c.check(
            !machines.is_empty() && machines.iter().all(|m| *m == first.machine),
            "Only machine … keeps that machine's projects",
        );
        ws.reset_filters(window, cx);
        ws.row_action(
            crate::results::RowAction::FindName(samples.copies.clone()),
            window,
            cx,
        );
        let t = ws.results.read(cx).delegate();
        c.check(
            t.len() == samples.copy_count
                && (0..t.len())
                    .all(|ix| t.row(ix).is_some_and(|r| r.project_name == samples.copies)),
            "Projects named … finds the copies",
        );
        ws.search
            .update(cx, |s, cx| s.set_value(samples.folder.clone(), window, cx));
        ws.reload(window, cx);
        let id = ws.results.read(cx).delegate().row(0).map(|r| r.id);
        ws.last_reread = None;
        if let Some(id) = id {
            ws.row_action(crate::results::RowAction::Reread(id), window, cx);
        }
    });
    let reread = w.wait_for(cx, &|ws, _| ws.last_reread.is_some()).await;
    let _ = this.update_in(cx, |ws, window, cx| {
        eprintln!("[smoke] read again: {:?}", ws.last_reread);
        let operations = ws
            .db
            .projects_named(&samples.folder)
            .ok()
            .and_then(|ids| ws.db.operations(*ids.first()?).ok())
            .map_or(0, |o| o.len());
        let expected = format!("{operations} operations");
        c.check(
            reread
                && operations > 0
                && ws
                    .last_reread
                    .as_deref()
                    .is_some_and(|s| s.contains(&expected)),
            "Read the project again extracts it anew",
        );
        ws.search.update(cx, |s, cx| s.set_value("", window, cx));
        ws.reload(window, cx);
    });
}

/// Rotate and switch the preview to wireframe.
async fn preview(w: &Walk, cx: &mut AsyncWindowContext) {
    let this = &w.this;
    let _ = this.update(cx, |ws, cx| {
        ws.preview.update(cx, |p, cx| {
            p.view_mut().orbit(120.0, -20.0);
            p.view_mut().style = cam_mesh::Style::Wireframe;
            cx.notify();
        });
    });
    w.capture(cx, "wireframe").await;
}

/// Search, filters and sorting.
async fn search(w: &Walk, cx: &mut AsyncWindowContext) {
    let this = &w.this;
    let c = &w.checks;
    let samples = &w.samples;
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.search
            .update(cx, |s, cx| s.set_value(samples.copies.clone(), window, cx));
        ws.reload(window, cx);
        log("search for the copies", ws, cx);
        let rows = ws.results.read(cx).delegate().len();
        c.check(
            rows > 0
                && (0..rows).all(|ix| {
                    ws.results
                        .read(cx)
                        .delegate()
                        .row(ix)
                        .is_some_and(|r| r.project_name == samples.copies)
                }),
            "a search for a name finds only its projects",
        );
        let table = ws.results.read(cx).delegate();
        c.check(
            (0..table.len()).all(|ix| table.row(ix).is_some_and(|r| r.axes == Some(3))),
            "the copies are 3-axis jobs",
        );
        ws.clear_search(&ClearSearch, window, cx);
        let machine = ws.filter_options.machines.first().cloned();
        c.check(machine.is_some(), "machine filter has options");
        ws.set_filter(FilterKind::Machine, machine.clone(), window, cx);
        log("machine filter", ws, cx);
        let table = ws.results.read(cx).delegate();
        c.check(
            table.len() > 0
                && (0..table.len()).all(|ix| {
                    table.row(ix).map(|r| &r.machine) == machine.as_ref()
                        || table
                            .row(ix)
                            .is_some_and(|r| r.machine.contains(machine.as_deref().unwrap_or("")))
                }),
            "machine filter keeps only that machine",
        );
    });
    w.capture(cx, "filtered").await;
    // With the mouse: unfold the filters, choose the first machine of
    // the list, and click beside them.
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.clear_search(&ClearSearch, window, cx);
    });
    if let Ok(main) = this.read_with(cx, |ws, _| ws.main_window) {
        let click = |at: Point<Pixels>, window: &mut Window, cx: &mut App| {
            let modifiers = Modifiers::default();
            for event in [
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: at,
                    pressed_button: None,
                    modifiers,
                }),
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Left,
                    position: at,
                    modifiers,
                    click_count: 1,
                    first_mouse: false,
                }),
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Left,
                    position: at,
                    modifiers,
                    click_count: 1,
                }),
            ] {
                window.dispatch_event(event, cx);
            }
        };
        let state = |ws: &Workspace| (ws.filters_open, ws.filters.machine.is_some());
        let mut seen = Vec::new();
        // The Filter button, the machines' list, its first line.
        for at in [(694., 54.), (889., 94.), (889., 156.), (300., 700.)] {
            let at = point(px(at.0), px(at.1));
            let _ = main.update(cx, |_, window, cx| click(at, window, cx));
            w.wait(cx).await;
            seen.extend(this.read_with(cx, |ws, _| state(ws)).ok());
            if seen.len() == 2 {
                eprintln!("[smoke] capture: filter-list");
                w.wait(cx).await;
            }
        }
        eprintln!("[smoke] filters by mouse (open, machine): {seen:?}");
        c.check(
            seen == [(true, false), (true, false), (true, true), (false, true)],
            "the filters open, take a choice and close with the mouse",
        );
    }
    // The filters unfolded, every one of them set, on a window as wide
    // as usual and on the smallest one; then a search for nothing.
    let _ = this.update_in(cx, |ws, window, cx| {
        let row = ws.results.read(cx).delegate().row(0).cloned();
        if let Some(row) = row {
            for (kind, value) in [
                (FilterKind::Version, row.cam_version),
                (FilterKind::Material, row.material),
            ] {
                if !value.is_empty() {
                    ws.set_filter(kind, Some(value), window, cx);
                }
            }
        }
        ws.filters_open = true;
        let chosen = FilterKind::ALL
            .iter()
            .filter(|k| k.value(&ws.filters).is_some())
            .count();
        log("several filters", ws, cx);
        c.check(
            chosen >= 2 && ws.results.read(cx).delegate().len() > 0,
            "several filters work together",
        );
    });
    w.capture(cx, "filters-open").await;
    let _ = this.update_in(cx, |_, window, _| window.resize(size(px(960.), px(600.))));
    let _ = this.update(cx, |ws, cx| {
        ws.filters_open = false;
        cx.notify();
    });
    w.capture(cx, "bar-small").await;
    let _ = this.update_in(cx, |ws, window, cx| {
        window.resize(size(px(1440.), px(900.)));
        ws.set_filter(FilterKind::Version, None, window, cx);
        c.check(
            FilterKind::Version.value(&ws.filters).is_none()
                && FilterKind::Machine.value(&ws.filters).is_some(),
            "one filter is taken away, the others stay",
        );
        ws.search
            .update(cx, |s, cx| s.set_value("no such project", window, cx));
        ws.reload(window, cx);
        let table = ws.results.read(cx).delegate();
        c.check(
            table.len() == 0 && table.no_rows == NoRows::NoMatch,
            "a search for nothing says that nothing matches",
        );
    });
    w.capture(cx, "no-match").await;
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.clear_search(&ClearSearch, window, cx);
        let table = ws.results.read(cx).delegate();
        c.check(
            ws.filters == Filters::default() && table.len() == ws.stats.total_projects,
            "Show all clears the search and the filters",
        );
    });
    // The other theme, for the colours, and back.
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.reset_filters(window, cx);
        ws.reload(window, cx);
        ws.toggle_theme(&ToggleTheme, window, cx);
    });
    w.capture(cx, "other-theme").await;
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.toggle_theme(&ToggleTheme, window, cx);
    });
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.reset_filters(window, cx);
        ws.results.update(cx, |t, cx| {
            let col = t
                .delegate()
                .column_of(cam_db::search::SortColumn::FileSize)
                .unwrap();
            t.delegate_mut()
                .perform_sort(col, ColumnSort::Descending, window, cx);
            t.refresh(cx);
        });
        // Sorting moves the rows, the selection goes with its project.
        let marked = |ws: &Workspace, cx: &App| {
            let table = ws.results.read(cx);
            table
                .delegate()
                .row(table.selected_row()?)
                .map(|r| r.project_name.clone())
        };
        let shown = ws.selected.as_ref().map(|p| p.row.project_name.clone());
        eprintln!(
            "[smoke] sorted: marked {:?}, shown {shown:?}",
            marked(ws, cx)
        );
        c.check(
            shown.is_some() && marked(ws, cx) == shown,
            "the marked row is the project shown after sorting",
        );
        ws.search.update(cx, |s, cx| s.set_value("0", window, cx));
        ws.reload(window, cx);
        log("sorted by size desc, then searched", ws, cx);
        let table = ws.results.read(cx).delegate();
        let sizes: Vec<i64> = (0..table.len())
            .filter_map(|ix| table.row(ix).map(|r| r.file_size))
            .collect();
        c.check(
            sizes.windows(2).all(|w| w[0] >= w[1]),
            "size order survives a new search",
        );
        ws.search.update(cx, |s, cx| s.set_value("", window, cx));
        ws.reload(window, cx);
    });
}

/// Details tabs.
async fn tabs(w: &Walk, cx: &mut AsyncWindowContext) {
    let this = &w.this;
    let c = &w.checks;
    let _ = this.update(cx, |ws, cx| {
        ws.details_tab = TOOLS;
        cx.notify();
    });
    w.capture(cx, "tools").await;
    let _ = this.update(cx, |ws, cx| {
        ws.details_tab = OPERATIONS;
        cx.notify();
        c.check(
            i64::try_from(ws.operations.read(cx).delegate().rows.len()).ok()
                == ws.selected.as_ref().and_then(|p| p.row.total_operations),
            "operations tab lists every operation",
        );
    });
    w.capture(cx, "operations").await;
    let _ = this.update(cx, |ws, cx| {
        ws.details_tab = OVERVIEW;
        cx.notify();
    });
}

/// What the part file and the programs add: setups open with a
/// line, each operation has its tool, the tool its lengths;
/// an operation's tool is a click away, and back.
async fn programs(w: &Walk, cx: &mut AsyncWindowContext) {
    let this = &w.this;
    let c = &w.checks;
    let samples = &w.samples;
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.search
            .update(cx, |s, cx| s.set_value(samples.folder.clone(), window, cx));
        ws.reload(window, cx);
        let id = ws.results.read(cx).delegate().row(0).map(|r| r.id);
        ws.show_project(id, false, cx);
        let p = ws.selected.clone().unwrap_or_default();
        eprintln!(
            "[smoke] {}: material={:?} stock={:?} part={:?}",
            p.row.project_name, p.row.material, p.stock_size, p.part_size
        );
        c.check(
            !p.row.material.is_empty()
                && p.stock_size.is_some_and(|s| s.iter().all(|v| *v > 0.0))
                && p.part_size.is_some(),
            "the part file gives the material, the solids the sizes",
        );
        let ops = ws.operations.read(cx).delegate();
        let with_tool = ops.rows.iter().filter(|o| o.tool_number.is_some()).count();
        eprintln!(
            "[smoke] setups {:?}, {} of {} operations with a tool",
            p.setups,
            with_tool,
            ops.rows.len()
        );
        c.check(
            p.setups.len() == 2 && with_tool > ops.rows.len() / 2,
            "operations are grouped by setup and know their tool",
        );
        ws.details_tab = OPERATIONS;
        cx.notify();
    });
    w.capture(cx, "setups").await;
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.show_tool(samples.single_use, window, cx);
        let tools = ws.tools.read(cx);
        let selected = tools
            .selected_row()
            .and_then(|ix| tools.delegate().rows.get(ix));
        c.check(
            ws.details_tab == TOOLS
                && selected.is_some_and(|t| {
                    t.tool_number == samples.single_use
                        && t.stick_out.is_some()
                        && t.uses == Some(1)
                }),
            "an operation's tool opens in the tools table, with its lengths",
        );
    });
    w.capture(cx, "tool-lengths").await;
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.show_operations_of(samples.most_used, window, cx);
        let ops = ws.operations.read(cx);
        c.check(
            ws.details_tab == OPERATIONS
                && ops.selected_row().is_some()
                && ops.selected_row() == ops.delegate().line_of_tool(samples.most_used),
            "a tool's operations open in the operations table",
        );
    });
}

/// The tool sheet: its settings page, then an A4 PDF of the
/// selected project in a temporary folder.
async fn tool_sheet(w: &Walk, cx: &mut AsyncWindowContext) {
    let this = &w.this;
    let c = &w.checks;
    let sheets =
        std::env::temp_dir().join(format!("cam-workshop-smoke-sheets-{}", std::process::id()));
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.open_settings_at(Page::ToolSheet, None, window, cx);
    });
    w.capture(cx, "settings-sheet").await;
    let _ = this.update_in(cx, |ws, window, cx| {
        window.close_dialog(cx);
        let mut options = cam_sheet::SheetOptions {
            folder: sheets.display().to_string(),
            open_after: false,
            ..ws.settings.tool_sheet.clone()
        };
        options.sections.setups = true;
        ws.last_sheet = None;
        ws.make_tool_sheet(options, window, cx);
    });
    let made = w.wait_for(cx, &|ws, _| ws.last_sheet.is_some()).await;
    let _ = this.update(cx, |ws, _| {
        let result = ws.last_sheet.clone();
        eprintln!("[smoke] tool sheet: {result:?}");
        let bytes = result
            .and_then(Result::ok)
            .and_then(|path| std::fs::read(path).ok())
            .unwrap_or_default();
        let a4 = b"/MediaBox [0 0 594.95996 841.91998]";
        c.check(
            made && bytes.starts_with(b"%PDF") && bytes.windows(a4.len()).any(|w| w == a4),
            "the tool sheet is an A4 portrait PDF",
        );
    });
    let _ = std::fs::remove_dir_all(&sheets);
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.details_tab = OVERVIEW;
        ws.search.update(cx, |s, cx| s.set_value("", window, cx));
        ws.reload(window, cx);
    });
}

/// CSV export of the current results.
fn export(w: &Walk, cx: &mut AsyncWindowContext) {
    let this = &w.this;
    let c = &w.checks;
    let csv = std::env::temp_dir().join(format!("cam-workshop-smoke-{}.csv", std::process::id()));
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.export_to(&csv, window, cx);
        let text = std::fs::read_to_string(&csv).unwrap_or_default();
        let lines = text.lines().count();
        eprintln!("[smoke] exported {} lines to {}", lines, csv.display());
        c.check(
            text.starts_with('\u{feff}') && lines == ws.results.read(cx).delegate().len() + 1,
            "CSV has a BOM, a header and one line per result",
        );
    });
    let _ = std::fs::remove_file(&csv);
}

/// Tool comparison: two projects from the main window, a third
/// from the window's own picker, both views, filters, search
/// and export.
async fn comparison(w: &Walk, cx: &mut AsyncWindowContext) {
    let this = &w.this;
    let c = &w.checks;
    let _ = this.update(cx, |ws, cx| {
        ws.add_to_compare_for_smoke(cx);
        ws.results.update(cx, |t, cx| t.set_selected_row(1, cx));
        ws.select_row(1, cx);
        // Asked again while the window still opens.
        ws.add_to_compare_for_smoke(cx);
    });
    w.wait_for(cx, &|ws, _| ws.compare.is_some()).await;
    let _ = this.update(cx, |ws, cx| {
        c.check(
            ws.in_comparison(cx),
            "the details button shows that the project is compared",
        );
        // As the window's picker does (it reads the index through
        // this workspace, which is busy here).
        let third = ws.results.read(cx).delegate().row(2).map(|r| r.id);
        let third = third.and_then(|id| ws.compare_project_by_id(id));
        if let (Some(view), Some(project)) = (ws.compare_view(), third) {
            view.update(cx, |v, cx| v.add(project, cx));
        }
        let summary = ws
            .compare_view()
            .map(|v| (v.read(cx).project_count(), v.read(cx).summary()));
        eprintln!("[smoke] compare by pocket: {summary:?}");
        c.check(
            matches!(summary, Some((3, ((all, _, _), shown))) if all > 0 && shown == all),
            "comparison holds three projects, every pocket shown",
        );
    });
    w.capture(cx, "compare-pocket").await;

    // Tool kinds, the right-click menus (events sent to the window
    // itself, not the system's mouse), the jump to the same tool in
    // the other view, and moving a column.
    let compare = this
        .read_with(cx, |ws, _| {
            ws.compare.as_ref().map(|(h, v)| (*h, v.clone()))
        })
        .ok()
        .flatten();
    if let Some((handle, view)) = compare {
        use crate::compare::Grouping;
        use cam_core::tool_kind::ToolKind;
        let kinds: Vec<ToolKind> = view
            .read_with(cx, |v, cx| {
                let mut kinds: Vec<ToolKind> = v
                    .shown(cx)
                    .0
                    .iter()
                    .flat_map(|r| r.cells.iter().flatten().map(|c| c.kind))
                    .collect();
                kinds.sort_by_key(|k| k.slug());
                kinds.dedup();
                kinds
            })
            .unwrap_or_default();
        eprintln!("[smoke] compare tool kinds: {kinds:?}");
        c.check(
            kinds.contains(&ToolKind::Drill)
                && kinds.contains(&ToolKind::EndMill)
                && !kinds.contains(&ToolKind::Other),
            "every compared tool has a kind (and its drawing)",
        );

        let right_click = |at: Point<Pixels>, window: &mut Window, cx: &mut App| {
            let modifiers = Modifiers::default();
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: at,
                    pressed_button: None,
                    modifiers,
                }),
                cx,
            );
            window.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    button: MouseButton::Right,
                    position: at,
                    modifiers,
                    click_count: 1,
                    first_mouse: false,
                }),
                cx,
            );
            window.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    button: MouseButton::Right,
                    position: at,
                    modifiers,
                    click_count: 1,
                }),
                cx,
            );
        };
        let escape = |window: &mut Window, cx: &mut App| {
            if let Ok(keystroke) = Keystroke::parse("escape") {
                window.dispatch_event(
                    PlatformInput::KeyDown(KeyDownEvent {
                        keystroke,
                        is_held: false,
                        prefer_character_input: false,
                    }),
                    cx,
                );
            }
        };
        // A cell in the second project's column (T# 64 + status
        // 120, then 260 per project).
        let _ = handle.update(cx, |_, window, cx| {
            right_click(point(px(560.), px(300.)), window, cx);
        });
        w.wait(cx).await;
        let clicked = view
            .read_with(cx, crate::compare::CompareView::right_clicked)
            .ok();
        eprintln!("[smoke] right-click on a cell: (row, project) = {clicked:?}");
        c.check(
            matches!(clicked, Some((Some(_), Some(1)))),
            "a right-click on a cell targets its row and its project",
        );
        eprintln!("[smoke] capture: compare-menu");
        w.wait(cx).await;
        let _ = handle.update(cx, |_, window, cx| {
            escape(window, cx);
            // The first project card.
            right_click(point(px(60.), px(62.)), window, cx);
        });
        w.capture(cx, "compare-card-menu").await;
        let _ = handle.update(cx, |_, window, cx| escape(window, cx));

        let _ = handle.update(cx, |_, window, cx| {
            let _ = view.update(cx, |v, cx| {
                let link = v
                    .shown(cx)
                    .0
                    .iter()
                    .flat_map(|r| r.cells.iter().flatten())
                    .find(|c| c.kind == ToolKind::Drill)
                    .map_or_default(|c| c.link.clone());
                v.go_to(Grouping::Tool, &link, window, cx);
                let selected = v.selected_key(cx);
                eprintln!("[smoke] go to {link:?} by tool: selected {selected:?}");
                c.check(
                    !link.is_empty() && selected.as_deref() == Some(link.as_str()),
                    "a pocket's tool is found and selected in By tool",
                );
            });
        });
        w.capture(cx, "compare-goto").await;

        let _ = view.update(cx, |v, cx| {
            let before = v.shown(cx).1;
            v.move_project(before[0], 1, cx);
            let after = v.shown(cx).1;
            v.move_project(before[0], -1, cx);
            eprintln!("[smoke] move right: {before:?} -> {after:?}");
            c.check(
                after.len() == before.len()
                    && after[0] == before[1]
                    && after[1] == before[0]
                    && v.shown(cx).1 == before,
                "Move right and Move left reorder the columns",
            );
        });
    }

    let _ = this.update(cx, |ws, cx| {
        let Some(view) = ws.compare_view() else {
            return;
        };
        view.update(cx, |v, cx| {
            v.set_view(crate::compare::Grouping::Tool, crate::compare::Show::Different, cx);
        });
        let ((all, different, same), shown) = view.read(cx).summary();
        eprintln!("[smoke] compare by tool: {all} tools, {different} different, {same} same, {shown} shown");
        c.check(
            all > 0 && shown == different && all == different + same,
            "by tool, only the differences are shown",
        );
    });
    w.capture(cx, "compare-tool").await;

    let csv = std::env::temp_dir().join(format!("cam-workshop-compare-{}.csv", std::process::id()));
    let _ = this.update(cx, |ws, cx| {
        let Some((handle, view)) = ws
            .compare
            .as_ref()
            .and_then(|(h, v)| Some((*h, v.upgrade()?)))
        else {
            return;
        };
        let _ = handle.update(cx, |_, window, cx| {
            view.update(cx, |v, cx| {
                v.set_view(
                    crate::compare::Grouping::Pocket,
                    crate::compare::Show::All,
                    cx,
                );
                v.set_query("drill", window, cx);
            });
        });
        let shown = view.read(cx).summary().1;
        let exported = view.read(cx).export_to(&csv, cx);
        let lines = std::fs::read_to_string(&csv).map_or(0, |t| t.split("\r\n").count());
        eprintln!("[smoke] compare search 'drill': {shown} rows, export {exported:?}");
        c.check(
            shown > 0 && exported.is_ok_and(|n| n == shown) && lines == shown + 2,
            "search narrows the rows and the export holds exactly them",
        );
    });
    let _ = std::fs::remove_file(&csv);
    w.capture(cx, "compare-search").await;
    let _ = this.update(cx, |ws, cx| {
        let Some((handle, view)) = ws
            .compare
            .as_ref()
            .and_then(|(h, v)| Some((*h, v.upgrade()?)))
        else {
            return;
        };
        let _ = handle.update(cx, |_, window, cx| {
            view.update(cx, |v, cx| v.set_query("", window, cx));
        });
    });
}

/// Settings, driven through the dialog: one change per page,
/// a capture of every page, then Save and its effect on the index.
async fn settings(w: &Walk, cx: &mut AsyncWindowContext) {
    let this = &w.this;
    let c = &w.checks;
    let samples = &w.samples;
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.open_settings(&OpenSettings, window, cx);
    });
    w.wait(cx).await;
    for (page, name) in [
        (Page::Folders, "folders"),
        (Page::Details, "customer"),
        (Page::Appearance, "appearance"),
        (Page::Opening, "opening"),
    ] {
        let _ = this.update_in(cx, |ws, window, cx| {
            let Some(view) = ws.settings_view.as_ref().and_then(WeakEntity::upgrade) else {
                return;
            };
            view.update(cx, |v, cx| {
                v.show_page(page, cx);
                match page {
                    Page::Folders => {
                        let untouched = v.effect(cx);
                        c.check(
                            untouched == Some(Effect::default()),
                            "nothing to save when the settings open",
                        );
                        v.add_exclusion("noncompressed*", cx);
                        v.set_prune(true, cx);
                        c.check(
                            v.effect(cx).is_some_and(|e| e.scan && !e.reread),
                            "the settings say that saving scans the folders",
                        );
                    }
                    // The project itself, then the folder that holds
                    // it: the second click takes the first one's place.
                    Page::Details => {
                        let parts = v.sample_segments(cx);
                        v.choose_folder(parts - 1, window, cx);
                        v.choose_folder(parts - 2, window, cx);
                        let rules = v.customers(cx).0;
                        eprintln!("[smoke] customer rules: {rules:?}");
                        c.check(
                            rules == ["seg:-2"],
                            "another folder replaces the one chosen before",
                        );
                    }
                    Page::Appearance => {
                        v.set_display(crate::settings::DateFormat::Dmy, &["folder", "post"], cx);
                    }
                    _ => {}
                }
            });
        });
        w.wait(cx).await;
        eprintln!("[smoke] capture: settings-{name}");
        w.wait(cx).await;
    }
    // The other details of a project; a machine gets the shop's name.
    for (detail, name) in [(Detail::Machine, "machine"), (Detail::StockType, "stock")] {
        let _ = this.update_in(cx, |ws, window, cx| {
            let Some(view) = ws.settings_view.as_ref().and_then(WeakEntity::upgrade) else {
                return;
            };
            view.update(cx, |v, cx| {
                let named = v.customers(cx).1;
                eprintln!("[smoke] customers of {named} projects");
                c.check(
                    named == ws.stats.total_projects,
                    "the customers found are counted while the rule is edited",
                );
                if detail == Detail::Machine {
                    v.rename(detail, &samples.archive_machine, "Mill #2", window, cx);
                }
                v.show_detail(detail, cx);
            });
        });
        w.wait(cx).await;
        eprintln!("[smoke] capture: settings-{name}");
        w.wait(cx).await;
    }
    // How project files are read.
    let _ = this.update_in(cx, |ws, window, cx| {
        let Some(view) = ws.settings_view.as_ref().and_then(WeakEntity::upgrade) else {
            return;
        };
        view.update(cx, |v, cx| {
            v.show_reading(window, cx);
            let read = v.values(cx).map_or_default(|s| s.read.programs);
            eprintln!("[smoke] program files: {read:?}");
            c.check(
                read == ["tap", "nc", "mpf"] && v.effect(cx).is_some_and(|e| e.reread),
                "another program extension reads the projects again",
            );
        });
    });
    w.capture(cx, "settings-reading").await;
    let _ = this.update_in(cx, |ws, window, cx| {
        if let Some(view) = ws.settings_view.as_ref().and_then(WeakEntity::upgrade) {
            view.update(cx, |v, cx| v.usual_programs(window, cx));
        }
    });
    // The other theme, on the smallest window.
    let _ = this.update_in(cx, |ws, window, cx| {
        if let Some(view) = ws.settings_view.as_ref().and_then(WeakEntity::upgrade) {
            view.update(cx, |v, cx| v.show_detail(Detail::Customer, cx));
        }
        ws.toggle_theme(&ToggleTheme, window, cx);
        window.resize(size(px(960.), px(600.)));
    });
    w.capture(cx, "settings-small").await;
    let _ = this.update_in(cx, |ws, window, cx| {
        window.resize(size(px(1440.), px(900.)));
        if let Some(view) = ws.settings_view.as_ref().and_then(WeakEntity::upgrade) {
            view.update(cx, |v, cx| v.show_page(Page::ToolSheet, cx));
        }
    });
    w.capture(cx, "settings-light").await;
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.toggle_theme(&ToggleTheme, window, cx);
        if let Some(view) = ws.settings_view.as_ref().and_then(WeakEntity::upgrade) {
            view.update(cx, |v, cx| v.show_page(Page::Opening, cx));
        }
    });
    // "Another program" with its command preview, then back.
    let set_program = |program: Option<&'static str>| {
        move |ws: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>| {
            if let Some(view) = ws.settings_view.as_ref().and_then(WeakEntity::upgrade) {
                view.update(cx, |v, cx| v.set_program(program, window, cx));
            }
        }
    };
    let _ = this.update_in(
        cx,
        set_program(Some(r"C:\Program Files\SolidCAM2024\SolidCAM.exe")),
    );
    w.capture(cx, "settings-program").await;
    // The CAM systems themselves: each connection test gets an answer
    // (here most likely that the system is not installed).
    let answers = |ws: &Workspace, cx: &App| {
        let view = ws.settings_view.as_ref()?.upgrade()?;
        view.read(cx).connection_answers()
    };
    let _ = this.update(cx, |ws, cx| {
        if let Some(view) = ws.settings_view.as_ref().and_then(WeakEntity::upgrade) {
            view.update(cx, crate::settings::SettingsView::use_cam_systems);
        }
    });
    let answered = w.wait_for(cx, &|ws, cx| answers(ws, cx).is_some()).await;
    let _ = this.update(cx, |ws, cx| {
        let found = answers(ws, cx).unwrap_or_default();
        eprintln!("[smoke] connection tests: {found:?}");
        c.check(
            answered && found.len() == live::adapters().count(),
            "every CAM system's connection can be tested",
        );
    });
    w.capture(cx, "settings-cam").await;
    let _ = this.update_in(cx, set_program(None));
    // The projects before the exclusion (`noncompressed*`), and those in
    // the folders it skips.
    let (all, skipped) = this
        .read_with(cx, |ws, _| {
            let paths = ws.db.project_paths(100_000).unwrap_or_default();
            let skipped = paths
                .iter()
                .filter(|p| p.to_lowercase().contains(r"\noncompressed"))
                .count();
            (paths.len(), skipped)
        })
        .unwrap_or_default();
    let _ = this.update_in(cx, |ws, window, cx| {
        let Some(view) = ws.settings_view.as_ref().and_then(WeakEntity::upgrade) else {
            c.check(false, "settings dialog is open");
            return;
        };
        let valid = view.read(cx).values(cx);
        c.check(
            valid.is_ok(),
            &format!("settings are valid: {:?}", valid.err()),
        );
        view.update(cx, |v, cx| v.save(window, cx));
    });
    let done = w.wait_for(cx, &|ws, _| ws.scan.is_none()).await;
    let _ = this.update(cx, |ws, cx| {
        log("after saving the settings", ws, cx);
        c.check(done, "the scan started by the settings finishes");
        eprintln!(
            "[smoke] projects before the exclusion {all}, in skipped folders {skipped}, now {}",
            ws.stats.total_projects
        );
        c.check(
            skipped > 0 && ws.stats.total_projects == all - skipped,
            "skipped folders leave the index (prune on)",
        );
        let options = ws.db.filter_options().unwrap_or_default();
        eprintln!(
            "[smoke] machines: {:?}; customers: {:?}",
            options.machines, options.customers
        );
        c.check(
            options.machines.iter().any(|m| m == "Mill #2")
                && !options.machines.contains(&samples.archive_machine),
            "machine alias renames the indexed projects",
        );
        c.check(
            !options.customers.is_empty(),
            "a customer rule from a clicked path part names customers",
        );
        let table = ws.results.read(cx).delegate();
        c.check(table.column_count() == 9, "two columns hidden");
        let date = table.cell_text(0, "modified").unwrap_or_default();
        eprintln!("[smoke] first modified date: {date}");
        c.check(
            date.as_bytes().get(2) == Some(&b'.'),
            "dates in day.month.year",
        );
    });
    w.capture(cx, "after-settings").await;

    // Undo the exclusion: the projects come back.
    let _ = this.update_in(cx, |ws, window, cx| {
        let mut settings = AppSettings::load(&ws.db);
        settings.scan.discover.exclude.clear();
        ws.apply_settings(settings, window, cx);
    });
    let done = w.wait_for(cx, &|ws, _| ws.scan.is_none()).await;
    let _ = this.update(cx, |ws, cx| {
        log("exclusion removed", ws, cx);
        c.check(
            done && ws.stats.total_projects == all,
            "removing the exclusion brings the projects back",
        );
    });
}

/// About and the clear-index confirmation.
async fn about(w: &Walk, cx: &mut AsyncWindowContext) {
    let this = &w.this;
    let c = &w.checks;
    let _ = this.update_in(cx, |ws, window, cx| ws.about(&About, window, cx));
    w.capture(cx, "about").await;
    let _ = this.update_in(cx, |ws, window, cx| {
        window.close_dialog(cx);
        ws.clear_index(&ClearIndex, window, cx);
    });
    w.capture(cx, "clear-index").await;
    let _ = this.update_in(cx, |ws, window, cx| {
        window.close_dialog(cx);
        ws.do_clear_index(window, cx);
        log("index cleared", ws, cx);
        c.check(
            ws.stats.total_projects == 0,
            "clear index empties the index",
        );
        c.check(!ws.root_folders.is_empty(), "clear index keeps the folders");
        let table = ws.results.read(cx).delegate();
        c.check(
            table.no_rows == NoRows::NoProjects,
            "an empty index offers to look again",
        );
    });
    // As on the first start: no projects and no folders.
    let folders = this
        .update(cx, |ws, cx| {
            let folders = std::mem::take(&mut ws.root_folders);
            ws.explain_no_rows(cx);
            c.check(
                ws.results.read(cx).delegate().no_rows == NoRows::NoFolders,
                "without folders the table asks for one",
            );
            cx.notify();
            folders
        })
        .unwrap_or_default();
    w.capture(cx, "first-start").await;
    let _ = this.update(cx, |ws, cx| {
        ws.root_folders = folders;
        ws.explain_no_rows(cx);
    });
}

/// Re-scan the saved folders.
async fn scan_again(w: &Walk, cx: &mut AsyncWindowContext) {
    let this = &w.this;
    let c = &w.checks;
    let _ = this.update_in(cx, |ws, window, cx| ws.refresh(&Refresh, window, cx));
    let done = w.wait_for(cx, &|ws, _| ws.scan.is_none()).await;
    let _ = this.update(cx, |ws, cx| {
        log("after re-scan", ws, cx);
        c.check(
            done && ws.stats.total_projects > 0,
            "refresh re-indexes the folders",
        );
    });
}

/// SolidWorks has a project open (its documents stand in for
/// SolidWorks' windows): the status bar names it, its row is
/// marked, and Show finds it behind a search.
async fn open_documents(w: &Walk, cx: &mut AsyncWindowContext) {
    let this = &w.this;
    let c = &w.checks;
    let samples = &w.samples;
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.settings.show_open_project = false;
        ws.update_open_project_watch(window, cx);
        ws.open_seen = in_solidcam(SeenOpen::Documents(vec![
            samples.folder.to_lowercase(),
            "Part1".into(),
        ]));
        ws.match_open_project(cx);
        ws.search
            .update(cx, |s, cx| s.set_value(samples.archive.clone(), window, cx));
        ws.reload(window, cx);
        let hidden = ws.results.read(cx).delegate().len();
        ws.show_open_project(window, cx);
        let open = ws.open_project.clone();
        let selected = ws.selected.as_ref().map(|p| p.row.project_name.clone());
        let marked = ws.results.read(cx).delegate().open_in_cam().to_vec();
        eprintln!(
            "[smoke] open in SolidCAM: {open:?}, selected {selected:?}, marked {marked:?}, \
             rows behind the search {hidden}"
        );
        c.check(
            open.as_ref().is_some_and(|o| o.ids.len() == 1)
                && selected.as_ref() == Some(&samples.folder)
                && marked == open.map_or_default(|o| o.ids),
            "the project open in SolidCAM is named, marked and shown",
        );
    });
    w.capture(cx, "open-in-cam").await;
    // The automation names the part by its path: the project folder
    // of `….prz` is found among the copies, and a part outside the
    // index is named all the same.
    let _ = this.update_in(cx, |ws, _, cx| {
        let at = |name: &str| {
            let id = ws.db.projects_named(name).ok()?.into_iter().next()?;
            Some(ws.db.project(id).ok()??.row.file_path)
        };
        let copy = at(&samples.copies).unwrap_or_default();
        ws.open_seen = in_solidcam(SeenOpen::Project(Some(cam_core::adapter::OpenProject {
            path: format!("{copy}.prz"),
            machine: "MILL-4X".into(),
        })));
        ws.match_open_project(cx);
        let found = ws.open_project.clone();
        let expected = ws.db.project_id(&copy).ok().flatten();
        ws.open_seen = in_solidcam(SeenOpen::Project(Some(cam_core::adapter::OpenProject {
            path: r"D:\Elsewhere\NOT-INDEXED-01.prz".into(),
            machine: String::new(),
        })));
        ws.match_open_project(cx);
        let elsewhere = ws.open_project.clone();
        eprintln!("[smoke] automation: {found:?}; elsewhere {elsewhere:?}");
        c.check(
            found.as_ref().map(|f| f.ids.clone()) == expected.map(|id| vec![id])
                && found.and_then(|f| f.machine).as_deref() == Some("MILL-4X")
                && elsewhere.is_some_and(|e| e.ids.is_empty() && e.name == "NOT-INDEXED-01"),
            "SolidCAM's automation names the very copy that is open",
        );
    });
    w.capture(cx, "open-not-indexed").await;
    let _ = this.update_in(cx, |ws, window, cx| {
        ws.open_seen = in_solidcam(SeenOpen::Project(None));
        ws.match_open_project(cx);
        ws.settings.show_open_project = true;
        ws.update_open_project_watch(window, cx);
        c.check(
            ws.open_project.is_none(),
            "closed in SolidWorks: no longer named",
        );
    });
}

/// Watching a root folder: a project copied into it is indexed
/// a few seconds later, without a scan being asked for.
async fn watching(w: &Walk, cx: &mut AsyncWindowContext) {
    let this = &w.this;
    let c = &w.checks;
    let root = &w.root;
    let folder =
        std::env::temp_dir().join(format!("cam-workshop-smoke-watch-{}", std::process::id()));
    let sample = root.as_deref().and_then(first_archive);
    if let (Ok(()), Some(sample)) = (std::fs::create_dir_all(&folder), sample) {
        let before = this
            .read_with(cx, |ws, _| ws.stats.total_projects)
            .unwrap_or(0);
        let _ = this.update_in(cx, |ws, window, cx| {
            ws.settings.scan.watch = true;
            ws.add_root_folders(std::slice::from_ref(&folder));
            ws.update_watcher(window, cx);
            c.check(ws.watcher.is_some(), "the root folders are watched");
        });
        w.wait(cx).await;
        let copy = folder
            .join("watched-copy")
            .join(sample.file_name().unwrap_or_default());
        let copied = std::fs::create_dir_all(copy.parent().unwrap_or(&folder))
            .and_then(|()| std::fs::copy(&sample, &copy));
        eprintln!(
            "[smoke] copied {} into the watched folder: {copied:?}",
            sample.display()
        );
        let indexed = w
            .wait_for(cx, &|ws, _| {
                ws.scan.is_none() && ws.stats.total_projects == before + 1
            })
            .await;
        let _ = this.update_in(cx, |ws, window, cx| {
            log("after the copy", ws, cx);
            c.check(indexed, "a project copied into a watched folder is indexed");
            ws.settings.scan.watch = false;
            ws.remove_root_folder(&folder.display().to_string(), cx);
            ws.update_watcher(window, cx);
        });
    }
    let _ = std::fs::remove_dir_all(&folder);

    w.capture(cx, "final").await;
}

pub(super) fn run(window: &mut Window, cx: &mut Context<Workspace>) {
    let set = |name: &str| std::env::var_os(name).is_some();
    let pause = std::env::var("CAM_WORKSHOP_SMOKE_PAUSE")
        .ok()
        .and_then(|v| v.parse().ok())
        .map_or(Duration::from_millis(1500), Duration::from_millis);
    cx.spawn_in(window, async move |this, cx| {
        let mut w = Walk {
            this,
            checks: Checks::default(),
            samples: Samples::default(),
            root: std::env::var_os("CAM_WORKSHOP_SMOKE_ROOT").map(PathBuf::from),
            pause,
        };
        w.wait(cx).await;
        if set("CAM_WORKSHOP_SMOKE_PICTURES") {
            pictures(&w, cx).await;
            return w.checks.done(cx);
        }
        if set("CAM_WORKSHOP_SMOKE_FILES") {
            files(&w, cx).await;
            return w.checks.done(cx);
        }
        index(&w, cx).await;
        w.samples = w
            .this
            .read_with(cx, |ws, _| Samples::find(&ws.db))
            .unwrap_or_default();
        eprintln!("[smoke] samples: {:?}", w.samples);
        w.checks.check(
            w.samples.complete(),
            "the index has the projects the checks need",
        );
        if set("CAM_WORKSHOP_SMOKE_MACHINES") {
            machines(&w, cx).await;
            return w.checks.done(cx);
        }
        first_shown(&w, cx).await;
        layout(&w, cx).await;
        columns(&w, cx).await;
        results_menu(&w, cx).await;
        preview(&w, cx).await;
        search(&w, cx).await;
        tabs(&w, cx).await;
        programs(&w, cx).await;
        tool_sheet(&w, cx).await;
        export(&w, cx);
        comparison(&w, cx).await;
        settings(&w, cx).await;
        machines(&w, cx).await;
        about(&w, cx).await;
        scan_again(&w, cx).await;
        open_documents(&w, cx).await;
        watching(&w, cx).await;
        files(&w, cx).await;
        w.checks.done(cx);
    })
    .detach();
}

impl Workspace {
    fn add_to_compare_for_smoke(&mut self, cx: &mut Context<Self>) {
        self.open_compare(true, cx);
    }
}
