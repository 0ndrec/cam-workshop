//! The plan: machines, setups and jobs, and what happens to them when the
//! index changes.

use cam_core::model::{CamProject, OperationData, ToolData};
use cam_db::plan::{
    Endpoint, Job, MAX_QUANTITY, MAX_SECONDS, Machine, MachineSetup, Place, Plan, PlanOptions,
    PlanTime,
};
use cam_db::settings::keys;
use cam_db::{Database, DbError};
use pretty_assertions::assert_eq;

const PATH: &str = r"C:\jobs\acme\bracket.prz";

/// A project with an operation for each of `times` and `tools` tools, all of
/// them used but the last.
fn project(path: &str, machine: &str, times: &[&str], tools: u32) -> CamProject {
    let mut p = CamProject {
        source_path: path.into(),
        project_name: "bracket".into(),
        machine: machine.into(),
        system: "solidcam".into(),
        tools: (1..=tools)
            .map(|n| ToolData {
                tool_number: n,
                uses: Some(u32::from(n < tools)),
                ..ToolData::default()
            })
            .collect(),
        ..CamProject::default()
    };
    for (n, time) in times.iter().enumerate() {
        let name = format!("op{n}");
        p.operations.insert(
            name.clone(),
            OperationData {
                job_name: name,
                time_total: time.to_string(),
                ..OperationData::default()
            },
        );
    }
    p
}

fn machine(db: &mut Database, name: &str) -> i64 {
    let machine = Machine {
        name: name.into(),
        ..Machine::default()
    };
    db.save_machine(&machine).unwrap()
}

fn endpoint(kind: &str, address: &str) -> Endpoint {
    Endpoint {
        kind: kind.into(),
        address: address.parse().unwrap(),
    }
}

fn setup(db: &mut Database, machine_id: i64, name: &str) -> i64 {
    let setup = MachineSetup {
        machine_id,
        name: name.into(),
        ..MachineSetup::default()
    };
    db.save_setup(&setup).unwrap()
}

fn job(db: &mut Database, place: Place, note: &str) -> i64 {
    let job = Job {
        place,
        note: note.into(),
        ..Job::default()
    };
    db.save_job(&job).unwrap()
}

/// The notes of the jobs at `place`, in order.
fn at(plan: &Plan, place: Place) -> Vec<&str> {
    plan.jobs_at(place).map(|j| j.note.as_str()).collect()
}

fn refused<T: std::fmt::Debug>(result: Result<T, DbError>) -> String {
    let error = result.unwrap_err();
    assert!(error.is_refused(), "{error}");
    error.to_string()
}

#[test]
fn everything_is_read_back() {
    let mut db = Database::open_in_memory().unwrap();
    assert_eq!(db.plan().unwrap(), Plan::default());
    let mut m = Machine {
        id: 0,
        name: "Mill 1".into(),
        kind: "5-axis mill".into(),
        project_names: vec!["MILL-5X".into(), "MILL 5X, old \"post\"".into()],
        pockets: Some(30),
        endpoints: vec![endpoint("FTP", "192.168.1.20:21"), endpoint("", "fd00::20")],
        note: "by the door".into(),
    };
    m.id = db.save_machine(&m).unwrap();
    let mut s = MachineSetup {
        id: 0,
        machine_id: m.id,
        name: "Pallet A".into(),
        mode: "Alternating".into(),
        note: "zero in the corner".into(),
    };
    s.id = db.save_setup(&s).unwrap();
    let mut j = Job {
        place: Place::Setup(s.id),
        project_path: PATH.into(),
        project_name: "bracket".into(),
        program: "O1234".into(),
        quantity: Some(20),
        part_seconds: Some(1080),
        setup_seconds: Some(1800),
        due: "2026-01-31".into(),
        note: "deburr".into(),
        ..Job::default()
    };
    j.id = db.save_job(&j).unwrap();
    // Nothing at all is a job too.
    let empty = db.save_job(&Job::default()).unwrap();

    let plan = db.plan().unwrap();
    assert_eq!(plan.machines, [m.clone()]);
    assert_eq!(plan.setups, [s.clone()]);
    assert_eq!(plan.job(j.id), Some(&j));
    let nothing = Job {
        id: empty,
        ..Job::default()
    };
    assert_eq!(plan.job(empty), Some(&nothing));
    assert_eq!(plan.machine_of(j.place), Some(&m));

    // Changes take the place of what was there.
    m.kind.clear();
    m.pockets = None;
    m.project_names.clear();
    m.endpoints.remove(0);
    s.mode.clear();
    j.quantity = None;
    j.due.clear();
    assert_eq!(db.save_machine(&m).unwrap(), m.id);
    assert_eq!(db.save_setup(&s).unwrap(), s.id);
    assert_eq!(db.save_job(&j).unwrap(), j.id);
    let plan = db.plan().unwrap();
    assert_eq!((&plan.machines[0], &plan.setups[0]), (&m, &s));
    assert_eq!(plan.job(j.id), Some(&j));
}

#[test]
fn addresses_are_each_there_once() {
    let mut db = Database::open_in_memory().unwrap();
    let mut mill = Machine {
        name: "Mill 1".into(),
        endpoints: vec![
            endpoint(" FTP ", "192.168.1.20"),
            endpoint("FOCAS", "192.168.1.20"),
            endpoint("FTP", "192.168.1.20:2121"),
        ],
        ..Machine::default()
    };
    mill.id = db.save_machine(&mill).unwrap();
    let before = db.plan().unwrap();
    assert_eq!(before.machines[0].endpoints[0].kind, "FTP", "trimmed");
    assert_eq!(before.machines[0].endpoints.len(), 3);

    mill.endpoints.push(endpoint("ftp", "192.168.1.20"));
    let why = refused(db.save_machine(&mill));
    assert_eq!(why, "ftp 192.168.1.20 is there twice");
    assert_eq!(db.plan().unwrap(), before, "nothing is stored");

    // Another machine may share it, which the plan can tell.
    let lathe = Machine {
        name: "Lathe".into(),
        endpoints: vec![endpoint("", "192.168.1.20")],
        ..Machine::default()
    };
    let lathe = db.save_machine(&lathe).unwrap();
    let plan = db.plan().unwrap();
    let others = |address: &str, machine| {
        let others = plan.others_at(address.parse().unwrap(), machine);
        others.map(|m| m.name.as_str()).collect::<Vec<_>>()
    };
    assert_eq!(others("192.168.1.20", mill.id), ["Lathe"]);
    assert_eq!(others("192.168.1.20", lathe), ["Mill 1"]);
    assert_eq!(others("192.168.1.20:2121", mill.id), [] as [&str; 0]);
}

#[test]
fn machines_from_before_the_addresses_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("projects.db");
    machine(&mut Database::open(&file).unwrap(), "Mill 1");
    let old = rusqlite::Connection::open(&file).unwrap();
    old.execute_batch("ALTER TABLE machines DROP COLUMN endpoints; PRAGMA user_version = 7;")
        .unwrap();
    drop(old);

    let plan = Database::open(&file).unwrap().plan().unwrap();
    assert_eq!(plan.machines[0].name, "Mill 1");
    assert_eq!(
        plan.machines[0].endpoints,
        [] as [cam_db::plan::Endpoint; 0]
    );
}

#[test]
fn the_plan_outlives_the_index() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("projects.db");
    let mut db = Database::open(&file).unwrap();
    db.upsert_projects(&[project(PATH, "MILL-5X", &["0:10:00"], 3)])
        .unwrap();
    let mill = machine(&mut db, "Mill 1");
    let id = db
        .save_job(&Job {
            place: Place::Machine(mill),
            project_path: PATH.into(),
            project_name: "bracket".into(),
            ..Job::default()
        })
        .unwrap();
    db.pin_jobs(&[id], true).unwrap();
    let before = db.plan().unwrap();
    assert_eq!(before.projects[PATH].cycle, Some(600));

    db.clear_index().unwrap();
    let cleared = db.plan().unwrap();
    assert_eq!(cleared.machines, before.machines);
    assert_eq!(cleared.jobs, before.jobs, "by its name, still pinned");
    assert!(cleared.projects.is_empty());

    // Indexed again, under another id: the job finds it.
    db.upsert_projects(&[
        project(r"C:\jobs\other.prz", "MILL-5X", &[], 0),
        project(PATH, "MILL-5X", &["0:20:00"], 3),
    ])
    .unwrap();
    db.delete_projects(&[r"C:\jobs\other.prz".into()]).unwrap();
    drop(db);
    let again = Database::open(&file).unwrap().plan().unwrap();
    assert_eq!(again.jobs, before.jobs);
    assert_eq!(again.projects[PATH].cycle, Some(1200), "the time of now");
}

#[test]
fn jobs_keep_their_order() {
    let mut db = Database::open_in_memory().unwrap();
    let mill = machine(&mut db, "Mill 1");
    let pallet = setup(&mut db, mill, "Pallet A");
    let on_mill = Place::Machine(mill);
    let a = job(&mut db, on_mill, "a");
    let b = job(&mut db, on_mill, "b");
    let c = job(&mut db, on_mill, "c");
    db.move_job(c, on_mill, Some(a)).unwrap();
    assert_eq!(at(&db.plan().unwrap(), on_mill), ["c", "a", "b"]);
    db.move_job(c, on_mill, None).unwrap();
    db.move_job(b, on_mill, Some(b)).unwrap();
    assert_eq!(at(&db.plan().unwrap(), on_mill), ["a", "b", "c"]);

    db.move_job(b, Place::Setup(pallet), None).unwrap();
    db.move_job(a, Place::Setup(pallet), Some(b)).unwrap();
    let plan = db.plan().unwrap();
    assert_eq!(at(&plan, Place::Setup(pallet)), ["a", "b"]);
    assert_eq!(at(&plan, on_mill), ["c"]);
    assert_eq!(plan.jobs_on(Some(mill)).count(), 3);

    // Changing a job keeps its turn; giving it another place puts it last.
    let mut changed = plan.job(a).unwrap().clone();
    changed.quantity = Some(5);
    db.save_job(&changed).unwrap();
    let place = Place::Setup(pallet);
    assert_eq!(at(&db.plan().unwrap(), place), ["a", "b"]);
    changed.place = on_mill;
    db.save_job(&changed).unwrap();
    assert_eq!(at(&db.plan().unwrap(), on_mill), ["c", "a"]);
    // A neighbour that has gone elsewhere meanwhile: to the end.
    db.move_job(c, place, Some(a)).unwrap();
    assert_eq!(at(&db.plan().unwrap(), place), ["b", "c"]);
}

#[test]
fn setups_move_with_their_jobs() {
    let mut db = Database::open_in_memory().unwrap();
    let (one, two) = (machine(&mut db, "Mill 1"), machine(&mut db, "Mill 2"));
    let (a, b) = (setup(&mut db, one, "A"), setup(&mut db, one, "B"));
    let c = setup(&mut db, two, "C");
    let j = job(&mut db, Place::Setup(a), "j");
    db.pin_jobs(&[j], true).unwrap();
    db.move_setup(b, one, Some(a)).unwrap();
    let names = |plan: &Plan, machine| -> Vec<String> {
        plan.setups_of(machine).map(|s| s.name.clone()).collect()
    };
    let plan = db.plan().unwrap();
    assert_eq!(names(&plan, one), ["B", "A"]);
    assert!(plan.job(j).unwrap().pinned, "still on its machine");
    db.move_setup(a, two, Some(c)).unwrap();
    let plan = db.plan().unwrap();
    assert_eq!(names(&plan, one), ["B"]);
    assert_eq!(names(&plan, two), ["A", "C"]);
    assert_eq!(plan.jobs_on(Some(two)).count(), 1);
    assert!(!plan.job(j).unwrap().pinned, "not on the other one yet");

    db.move_machine(two, Some(one)).unwrap();
    let order: Vec<i64> = db.plan().unwrap().machines.iter().map(|m| m.id).collect();
    assert_eq!(order, [two, one]);
}

#[test]
fn deleting_loses_no_job() {
    let mut db = Database::open_in_memory().unwrap();
    let mill = machine(&mut db, "Mill 1");
    let (a, b) = (setup(&mut db, mill, "A"), setup(&mut db, mill, "B"));
    job(&mut db, Place::Unassigned, "waiting");
    let on_mill = job(&mut db, Place::Machine(mill), "on the mill");
    job(&mut db, Place::Setup(b), "on B");
    let on_a = job(&mut db, Place::Setup(a), "on A");
    let done = job(&mut db, Place::Setup(a), "done on A");
    db.pin_jobs(&[on_mill, on_a], true).unwrap();
    db.finish_job(done, true).unwrap();

    db.delete_setup(b).unwrap();
    let plan = db.plan().unwrap();
    assert_eq!(at(&plan, Place::Machine(mill)), ["on the mill", "on B"]);

    db.delete_machine(mill).unwrap();
    let plan = db.plan().unwrap();
    assert!(plan.machines.is_empty() && plan.setups.is_empty());
    assert_eq!(
        at(&plan, Place::Unassigned),
        ["waiting", "on A", "done on A", "on the mill", "on B"]
    );
    assert!(plan.jobs.iter().all(|j| !j.pinned));
    assert!(plan.job(done).unwrap().is_done());
    db.delete_job(done).unwrap();
    assert_eq!(db.plan().unwrap().jobs.len(), 4);
}

#[test]
fn pinned_is_on_a_machine_and_not_done() {
    let mut db = Database::open_in_memory().unwrap();
    let mill = machine(&mut db, "Mill 1");
    let a = job(&mut db, Place::Machine(mill), "a");
    let b = job(&mut db, Place::Machine(mill), "b");
    let waiting = job(&mut db, Place::Unassigned, "waiting");
    // Any number at once; one on no machine cannot be.
    assert_eq!(db.pin_jobs(&[a, b, waiting], true).unwrap(), 2);
    assert_eq!(db.pin_jobs(&[a], true).unwrap(), 0, "it is already");
    let pinned = |db: &mut Database| -> Vec<i64> {
        let plan = db.plan().unwrap();
        plan.jobs
            .iter()
            .filter(|j| j.pinned)
            .map(|j| j.id)
            .collect()
    };
    assert_eq!(pinned(&mut db), [a, b]);
    db.finish_job(a, true).unwrap();
    assert_eq!(db.pin_jobs(&[a], true).unwrap(), 0, "it is done");
    db.finish_job(a, false).unwrap();
    assert_eq!(pinned(&mut db), [b]);
    // It stays so in any setup of the machine, not on another one.
    let vise = setup(&mut db, mill, "Vise 1");
    db.move_job(b, Place::Setup(vise), None).unwrap();
    assert_eq!(pinned(&mut db), [b]);
    let lathe = machine(&mut db, "Lathe 1");
    for place in [Place::Machine(lathe), Place::Unassigned] {
        db.move_job(b, place, None).unwrap();
        assert_eq!(pinned(&mut db), [] as [i64; 0]);
        db.move_job(b, Place::Machine(mill), None).unwrap();
        db.pin_jobs(&[b], true).unwrap();
    }
}

#[test]
fn what_makes_no_sense_is_refused() {
    let mut db = Database::open_in_memory().unwrap();
    let mill = machine(&mut db, "Mill 1");
    let named = |id, name: &str| Machine {
        id,
        name: name.into(),
        ..Machine::default()
    };
    assert!(refused(db.save_machine(&named(0, "  "))).contains("name"));
    assert!(refused(db.save_machine(&named(0, " MILL 1 "))).contains("already"));
    assert_eq!(db.save_machine(&named(mill, "MILL 1")).unwrap(), mill);
    assert!(refused(db.save_machine(&named(99, "Mill 9"))).contains("no longer"));
    assert!(refused(db.delete_machine(99)).contains("no longer"));
    assert!(refused(db.move_machine(99, None)).contains("no longer"));

    let id = job(&mut db, Place::Machine(mill), "a");
    let before = db.plan().unwrap();
    let with = |change: fn(&mut Job)| {
        let mut job = Job {
            id,
            place: Place::Machine(1),
            ..Job::default()
        };
        change(&mut job);
        job
    };
    for wrong in [
        with(|j| j.quantity = Some(0)),
        with(|j| j.quantity = Some(MAX_QUANTITY + 1)),
        with(|j| j.part_seconds = Some(MAX_SECONDS + 1)),
        with(|j| j.setup_seconds = Some(u32::MAX)),
        with(|j| j.due = "31.01.2026".into()),
        with(|j| j.due = "2026-02-30".into()),
        with(|j| j.due = "2026-1-3".into()),
        with(|j| j.place = Place::Machine(99)),
        with(|j| j.place = Place::Setup(99)),
        with(|j| j.id = 99),
    ] {
        refused(db.save_job(&wrong));
        refused(db.save_job(&Job {
            id: if wrong.id == 99 { 99 } else { 0 },
            ..wrong
        }));
    }
    refused(db.move_job(id, Place::Setup(99), None));
    refused(db.move_job(99, Place::Machine(mill), None));
    refused(db.finish_job(99, true));
    refused(db.delete_job(99));
    refused(db.delete_setup(99));
    refused(db.move_setup(99, mill, None));
    refused(db.save_setup(&MachineSetup {
        machine_id: 99,
        ..MachineSetup::default()
    }));
    assert_eq!(db.plan().unwrap(), before, "nothing was half done");
}

#[test]
fn times_are_never_better_known_than_they_are() {
    let mut db = Database::open_in_memory().unwrap();
    let (partly, none) = (r"C:\jobs\partly.prz", r"C:\jobs\none.prz");
    db.upsert_projects(&[
        project(PATH, "MILL-5X", &["0:10:00", "0:05:30"], 3),
        project(partly, "MILL-5X", &["0:10:00", ""], 3),
        project(none, "MILL-5X", &[], 0),
    ])
    .unwrap();
    let mill = machine(&mut db, "Mill 1");
    let mut add = |path: &str, quantity, part, setup| {
        let job = Job {
            place: Place::Machine(mill),
            project_path: path.into(),
            quantity,
            part_seconds: part,
            setup_seconds: setup,
            ..Job::default()
        };
        db.save_job(&job).unwrap()
    };
    let calculated = add(PATH, Some(10), None, Some(600));
    let typed = add(PATH, Some(2), Some(100), None);
    let one_at_least = add(PATH, None, None, None);
    let incomplete = add(partly, Some(10), None, Some(60));
    let unknown = add(none, Some(10), None, None);
    let gone = add(r"C:\jobs\gone.prz", Some(1), None, None);
    let most = add("", Some(MAX_QUANTITY), Some(MAX_SECONDS), Some(MAX_SECONDS));
    let plan = db.plan().unwrap();
    let job = |id| plan.job(id).unwrap();
    let time = |seconds, complete| PlanTime { seconds, complete };
    assert_eq!(plan.part_time(job(calculated)), Some((930, true)));
    assert_eq!(plan.part_time(job(typed)), Some((100, false)));
    assert_eq!(plan.part_time(job(incomplete)), None);
    assert_eq!(plan.job_time(job(calculated)), time(9900, true));
    assert_eq!(plan.job_time(job(typed)), time(200, true));
    assert_eq!(plan.job_time(job(one_at_least)), time(930, false));
    assert_eq!(plan.job_time(job(incomplete)), time(60, false));
    assert_eq!(plan.job_time(job(unknown)), time(0, false));
    assert_eq!(plan.job_time(job(gone)), time(0, false));
    assert!(plan.job_time(job(most)).complete);
    assert_eq!(
        plan.time_of([job(calculated), job(typed)]),
        time(10100, true)
    );
    assert_eq!(
        plan.time_of([job(calculated), job(unknown)]),
        time(9900, false)
    );
    assert_eq!(plan.time_of([]), time(0, true));

    db.finish_job(calculated, true).unwrap();
    let plan = db.plan().unwrap();
    let jobs = [calculated, typed].map(|id| plan.job(id).unwrap());
    assert_eq!(plan.time_of(jobs), time(200, true), "done takes no time");
}

#[test]
fn doubts_need_something_to_go_by() {
    let mut db = Database::open_in_memory().unwrap();
    db.upsert_projects(&[project(PATH, "MILL-5X", &[], 4)])
        .unwrap();
    let mill = machine(&mut db, "Mill 1");
    let id = db
        .save_job(&Job {
            place: Place::Machine(mill),
            project_path: PATH.into(),
            ..Job::default()
        })
        .unwrap();
    let mut doubts = |pockets, names: &[&str]| {
        db.save_machine(&Machine {
            id: mill,
            name: "Mill 1".into(),
            pockets,
            project_names: names.iter().map(std::string::ToString::to_string).collect(),
            ..Machine::default()
        })
        .unwrap();
        let plan = db.plan().unwrap();
        plan.doubts(plan.job(id).unwrap())
    };
    assert_eq!(doubts(None, &[]), [] as [std::string::String; 0]);
    assert!(doubts(Some(3), &["mill-5x "]).is_empty(), "three are used");
    assert_eq!(doubts(Some(2), &[]), ["3 tools, the magazine holds 2"]);
    assert_eq!(doubts(None, &["LATHE"]), ["Made for MILL-5X"]);
}

#[test]
fn a_job_is_called_by_what_is_known() {
    let mut db = Database::open_in_memory().unwrap();
    let mut job = Job::default();
    let title = |db: &mut Database, job: &Job| {
        let plan = db.plan().unwrap();
        plan.title(job).to_string()
    };
    assert_eq!(title(&mut db, &job), "Untitled job");
    job.program = "O1234".into();
    assert_eq!(title(&mut db, &job), "O1234");
    job.project_path = PATH.into();
    job.project_name = "bracket v1".into();
    db.save_job(&job).unwrap();
    assert_eq!(title(&mut db, &job), "bracket v1");
    db.upsert_projects(&[project(PATH, "MILL-5X", &[], 1)])
        .unwrap();
    assert_eq!(title(&mut db, &job), "bracket", "as it is called now");
    assert_eq!(db.project_facts(PATH).unwrap().unwrap().machine, "MILL-5X");
    assert_eq!(db.project_facts(r"C:\nowhere").unwrap(), None);
}

#[test]
fn late_is_after_the_day() {
    let job = |due: &str, done: &str| Job {
        due: due.into(),
        done_at: done.into(),
        ..Job::default()
    };
    assert!(job("2026-01-30", "").is_late("2026-01-31"));
    assert!(!job("2026-01-31", "").is_late("2026-01-31"));
    assert!(!job("", "").is_late("2026-01-31"));
    assert!(!job("2026-01-30", "2026-01-31T10:00:00").is_late("2026-01-31"));
}

/// A scan writes from another connection for a while: a change of the plan
/// waits for it instead of failing.
#[test]
fn a_change_waits_for_a_scan() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("projects.db");
    let mut db = Database::open(&file).unwrap();
    let mill = machine(&mut db, "Mill 1");
    let writer = rusqlite::Connection::open(&file).unwrap();
    writer
        .execute_batch("BEGIN IMMEDIATE; INSERT INTO scan_history (root_path) VALUES ('x');")
        .unwrap();
    let scan = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        writer.execute_batch("COMMIT").unwrap();
    });
    job(&mut db, Place::Machine(mill), "a");
    scan.join().unwrap();
    assert_eq!(db.plan().unwrap().jobs.len(), 1);
}

#[test]
fn renamed_machines_keep_their_projects() {
    let mut db = Database::open_in_memory().unwrap();
    let rename = |db: &Database, pairs: &[(&str, &str)]| {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect();
        db.set_aliases(keys::MACHINE_ALIASES, &pairs).unwrap();
    };
    let names = |db: &mut Database| db.plan().unwrap().machines[0].project_names.clone();
    let mut mill = Machine {
        name: "Mill 1".into(),
        project_names: vec!["ACME 5X".into(), " acme 5x ".into(), String::new()],
        ..Machine::default()
    };
    mill.id = db.save_machine(&mill).unwrap();
    assert_eq!(names(&mut db), ["ACME 5X"]);

    // Renamed after it was chosen, and saved again with the new name.
    rename(&db, &[("acme 5x", "Mill #2"), ("ACME-5X", "Mill #2")]);
    assert_eq!(names(&mut db), ["Mill #2"]);
    mill.project_names = names(&mut db);
    db.save_machine(&mill).unwrap();
    assert_eq!(names(&mut db), ["Mill #2"]);

    // Named differently once more, and then as in the projects again.
    rename(&db, &[("ACME 5X", "Big mill"), ("ACME-5X", "Small mill")]);
    let machine = db.plan().unwrap().machines[0].clone();
    assert!(machine.takes("big mill") && machine.takes("Small mill"));
    rename(&db, &[]);
    let machine = db.plan().unwrap().machines[0].clone();
    assert!(machine.takes("ACME 5X") && machine.takes("ACME-5X"));
    assert!(!machine.takes("Big mill") && !machine.takes(""));
}

#[test]
fn choices_have_defaults_and_can_be_emptied() {
    let read = |json: &str| serde_json::from_str::<PlanOptions>(json).unwrap();
    assert_eq!(read("{}"), PlanOptions::default());
    let own = read(r#"{"kinds":[],"modes":["Tandem"]}"#);
    assert_eq!(own.kinds, [] as [std::string::String; 0]);
    assert_eq!(own.modes, ["Tandem"]);
    assert_eq!(own.connections, PlanOptions::default().connections);
}
