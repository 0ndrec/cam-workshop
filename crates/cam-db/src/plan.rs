//! The plan: the machines of the shop, the setups on them, and the jobs.
//!
//! A machine is a real one, not the post-processor's name that projects give:
//! several names can belong to it, and one name to several machines. On it are
//! any number of setups (a vise, a pallet…), each with any number of jobs;
//! jobs can also wait on the machine without a setup, or without a machine.
//! What is on the machine now are the pinned jobs, however many.
//!
//! Unlike the index, the plan cannot be read from the projects again. It names
//! a project by its path and keeps its name, so it outlives a cleared index,
//! and every change is one transaction.

use std::collections::HashMap;

use cam_core::extract::Aliases;
use cam_core::fmt::parse_hms;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};

use crate::address::Address;
use crate::db::Database;
use crate::error::{DbError, Result};
use crate::projects::now_iso;
use crate::settings::keys;

/// The highest quantity and number of seconds of a job: far above any real
/// one, and low enough that sums cannot overflow.
pub const MAX_QUANTITY: u32 = 10_000_000;
/// The longest time of a job, in seconds: far above any real one, and low
/// enough that sums cannot overflow.
pub const MAX_SECONDS: u32 = 10_000 * 3600;

/// What the plan offers to choose from, as set in the settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanOptions {
    /// What machines are for, or how they move.
    pub kinds: Vec<String>,
    /// How the jobs of a setup, or several setups, take turns.
    pub modes: Vec<String>,
    /// How a machine is reached at an address.
    pub connections: Vec<String>,
}

impl Default for PlanOptions {
    fn default() -> Self {
        let list = |items: &[&str]| items.iter().map(std::string::ToString::to_string).collect();
        PlanOptions {
            kinds: list(&[
                "3-axis mill",
                "4-axis mill",
                "5-axis mill",
                "Lathe",
                "Mill-turn",
            ]),
            modes: list(&["Parallel", "Alternating"]),
            connections: list(&["FTP", "Shared folder", "FOCAS", "MTConnect", "OPC UA"]),
        }
    }
}

/// Where a machine is on the network, and how to connect to it there.
///
/// It is kept for the people of the shop: nothing connects to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Endpoint {
    /// `FTP`, `FOCAS`, or whatever the shop calls it; may be empty.
    pub kind: String,
    /// The IP address, with a port when it was entered with one.
    pub address: Address,
}

/// A machine of the shop. Only the name is needed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Machine {
    /// 0: not saved yet.
    pub id: i64,
    /// What the shop calls it.
    pub name: String,
    /// What it is for, or how it moves.
    pub kind: String,
    /// The machine names of the projects made for it.
    pub project_names: Vec<String>,
    /// Pockets of the tool magazine.
    pub pockets: Option<u32>,
    /// Its addresses, in the order they were entered.
    pub endpoints: Vec<Endpoint>,
    /// Anything else.
    pub note: String,
}

/// Whether two names are one: case and surrounding spaces do not matter.
fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// The names, trimmed, each once and none empty.
fn distinct<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for name in names {
        let name = name.trim();
        if !name.is_empty() && !all.iter().any(|n| same_name(n, name)) {
            all.push(name.to_string());
        }
    }
    all
}

impl Machine {
    /// Whether projects for the machine `name` are for this one.
    #[must_use]
    pub fn takes(&self, name: &str) -> bool {
        !name.trim().is_empty() && self.project_names.iter().any(|n| same_name(n, name))
    }
}

/// A setup on a machine. Nothing but the machine is needed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MachineSetup {
    /// 0: not saved yet.
    pub id: i64,
    /// The machine it is on.
    pub machine_id: i64,
    /// What the shop calls it; may be empty.
    pub name: String,
    /// `Parallel`, `Alternating`, or whatever the shop calls it.
    pub mode: String,
    /// Anything else.
    pub note: String,
}

/// Where a job is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Place {
    /// On no machine yet.
    #[default]
    Unassigned,
    /// On the machine, in none of its setups.
    Machine(i64),
    /// In a setup of a machine.
    Setup(i64),
}

/// Something to make. Nothing is needed, not even a project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Job {
    /// 0: not saved yet.
    pub id: i64,
    /// Where it is.
    pub place: Place,
    /// The project's path; empty for a job without one.
    pub project_path: String,
    /// The project's name when the job was saved.
    pub project_name: String,
    /// The name or number of the NC program, as typed.
    pub program: String,
    /// How many parts.
    pub quantity: Option<u32>,
    /// Seconds per part, as typed.
    pub part_seconds: Option<u32>,
    /// Seconds to set up, once.
    pub setup_seconds: Option<u32>,
    /// `2026-01-31`, or empty.
    pub due: String,
    /// Anything else.
    pub note: String,
    /// On the machine now.
    pub pinned: bool,
    /// When it was done; empty while it is not.
    pub done_at: String,
}

impl Job {
    /// Whether it was done.
    #[must_use]
    pub fn is_done(&self) -> bool {
        !self.done_at.is_empty()
    }

    /// Not done by the end of its day; `today` as `2026-01-31`.
    #[must_use]
    pub fn is_late(&self, today: &str) -> bool {
        !self.is_done() && !self.due.is_empty() && self.due.as_str() < today
    }
}

/// What the index knows about a job's project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectFacts {
    /// Its number in the index.
    pub id: i64,
    /// Its name.
    pub name: String,
    /// The machine as the project names it.
    pub machine: String,
    /// Seconds of all operations, only when each has a time.
    pub cycle: Option<u64>,
    /// Tools the operations use (all of the project when that is unknown);
    /// `None` when its tools are not read.
    pub tools: Option<usize>,
}

/// A time that may miss parts nobody knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanTime {
    /// The parts that are known.
    pub seconds: u64,
    /// Nothing is missing; otherwise it takes at least `seconds`.
    pub complete: bool,
}

impl PlanTime {
    const NONE: PlanTime = PlanTime {
        seconds: 0,
        complete: true,
    };

    fn and(self, other: PlanTime) -> PlanTime {
        PlanTime {
            seconds: self.seconds.saturating_add(other.seconds),
            complete: self.complete && other.complete,
        }
    }
}

/// The whole plan, as read at one moment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// The machines, in order.
    pub machines: Vec<Machine>,
    /// Those of a machine are in order.
    pub setups: Vec<MachineSetup>,
    /// Those of a place are in order, and those of a machine go by its setups.
    pub jobs: Vec<Job>,
    /// By project path, for the projects in the index.
    pub projects: HashMap<String, ProjectFacts>,
}

impl Plan {
    /// The machine with this `id`.
    #[must_use]
    pub fn machine(&self, id: i64) -> Option<&Machine> {
        self.machines.iter().find(|m| m.id == id)
    }

    /// The setup with this `id`.
    #[must_use]
    pub fn setup(&self, id: i64) -> Option<&MachineSetup> {
        self.setups.iter().find(|s| s.id == id)
    }

    /// The job with this `id`.
    #[must_use]
    pub fn job(&self, id: i64) -> Option<&Job> {
        self.jobs.iter().find(|j| j.id == id)
    }

    /// The setups on a machine, in order.
    pub fn setups_of(&self, machine: i64) -> impl Iterator<Item = &MachineSetup> {
        self.setups.iter().filter(move |s| s.machine_id == machine)
    }

    /// The machine a place is on; `None` also when it is gone.
    #[must_use]
    pub fn machine_of(&self, place: Place) -> Option<&Machine> {
        match place {
            Place::Unassigned => None,
            Place::Machine(id) => self.machine(id),
            Place::Setup(id) => self.machine(self.setup(id)?.machine_id),
        }
    }

    /// The jobs at exactly `place`.
    pub fn jobs_at(&self, place: Place) -> impl Iterator<Item = &Job> {
        self.jobs.iter().filter(move |j| j.place == place)
    }

    /// The jobs on a machine, in its setups or not (`None`: on no machine).
    pub fn jobs_on(&self, machine: Option<i64>) -> impl Iterator<Item = &Job> {
        self.jobs
            .iter()
            .filter(move |j| self.machine_of(j.place).map(|m| m.id) == machine)
    }

    /// The other machines with the very address `address`, port included: one
    /// of them may be a slip, or they share a device that connects them.
    pub fn others_at(&self, address: Address, machine: i64) -> impl Iterator<Item = &Machine> {
        self.machines
            .iter()
            .filter(move |m| m.id != machine && m.endpoints.iter().any(|e| e.address == address))
    }

    /// What the index knows about the project of `job`.
    #[must_use]
    pub fn project(&self, job: &Job) -> Option<&ProjectFacts> {
        self.projects.get(&job.project_path)
    }

    /// What to call a job: its project (by its name of now, when it is
    /// indexed), else its program.
    #[must_use]
    pub fn title<'a>(&'a self, job: &'a Job) -> &'a str {
        let project = self.project(job).map(|p| p.name.as_str());
        [project.unwrap_or_default(), &job.project_name, &job.program]
            .into_iter()
            .find(|name| !name.is_empty())
            .unwrap_or("Untitled job")
    }

    /// Seconds per part: as typed, else the project's own time, which counts
    /// only when every operation has one. The flag tells the latter.
    #[must_use]
    pub fn part_time(&self, job: &Job) -> Option<(u64, bool)> {
        match job.part_seconds {
            Some(typed) => Some((u64::from(typed), false)),
            None => self.project(job)?.cycle.map(|cycle| (cycle, true)),
        }
    }

    /// What the job takes: the setup and every part. Without a quantity it is
    /// one part at least; without a setup time none is counted.
    #[must_use]
    pub fn job_time(&self, job: &Job) -> PlanTime {
        let part = self.part_time(job);
        let parts = u64::from(job.quantity.unwrap_or(1));
        PlanTime {
            seconds: part
                .map_or(0, |(seconds, _)| seconds.saturating_mul(parts))
                .saturating_add(u64::from(job.setup_seconds.unwrap_or(0))),
            complete: part.is_some() && job.quantity.is_some(),
        }
    }

    /// What `jobs` take that are not done.
    pub fn time_of<'a>(&self, jobs: impl IntoIterator<Item = &'a Job>) -> PlanTime {
        jobs.into_iter()
            .filter(|j| !j.is_done())
            .map(|j| self.job_time(j))
            .fold(PlanTime::NONE, PlanTime::and)
    }

    /// Why a job may not fit its machine.
    #[must_use]
    pub fn doubts(&self, job: &Job) -> Vec<String> {
        let mut doubts = Vec::new();
        let (Some(machine), Some(project)) = (self.machine_of(job.place), self.project(job)) else {
            return doubts;
        };
        if let Some(pockets) = machine.pockets
            && let Some(tools) = project.tools
            && tools > pockets as usize
        {
            doubts.push(format!("{tools} tools, the magazine holds {pockets}"));
        }
        if !machine.project_names.is_empty()
            && !project.machine.is_empty()
            && !machine.takes(&project.machine)
        {
            doubts.push(format!("Made for {}", project.machine));
        }
        doubts
    }
}

/// The endpoints with their kinds trimmed, each once.
fn checked(endpoints: &[Endpoint]) -> Result<Vec<Endpoint>> {
    let mut all: Vec<Endpoint> = Vec::with_capacity(endpoints.len());
    for Endpoint { kind, address } in endpoints {
        let kind = kind.trim();
        if all
            .iter()
            .any(|e| e.address == *address && same_name(&e.kind, kind))
        {
            let what = format!("{kind} {address}");
            return Err(DbError::refused(format!("{} is there twice", what.trim())));
        }
        all.push(Endpoint {
            kind: kind.to_string(),
            address: *address,
        });
    }
    Ok(all)
}

/// The machine and the setup columns of `place`, which must still be there.
fn columns(tx: &Transaction, place: Place) -> Result<(Option<i64>, Option<i64>)> {
    let found = |sql: &str, id: i64| tx.query_row(sql, [id], |r| r.get::<_, i64>(0)).optional();
    match place {
        Place::Unassigned => Ok((None, None)),
        Place::Machine(id) => found("SELECT id FROM machines WHERE id = ?1", id)?
            .map(|machine| (Some(machine), None))
            .ok_or_else(|| DbError::refused("the machine is no longer there")),
        Place::Setup(id) => found("SELECT machine_id FROM machine_setups WHERE id = ?1", id)?
            .map(|machine| (Some(machine), Some(id)))
            .ok_or_else(|| DbError::refused("the setup is no longer there")),
    }
}

/// The jobs of a place in their order, without `except`.
fn job_ids(
    tx: &Transaction,
    (machine, setup): (Option<i64>, Option<i64>),
    except: i64,
) -> Result<Vec<i64>> {
    let ids = tx
        .prepare_cached(
            "SELECT id FROM jobs WHERE machine_id IS ?1 AND setup_id IS ?2 AND id != ?3
             ORDER BY position, id",
        )?
        .query_map((machine, setup, except), |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(ids)
}

/// Give the rows `ids` of `table` the positions 0, 1, 2…
fn number(tx: &Transaction, table: &str, ids: &[i64]) -> Result<()> {
    let mut update =
        tx.prepare_cached(&format!("UPDATE {table} SET position = ?1 WHERE id = ?2"))?;
    for (position, id) in ids.iter().enumerate() {
        update.execute((position, id))?;
    }
    Ok(())
}

/// `id` before `before` in `ids`, or at the end.
fn insert_before(ids: &mut Vec<i64>, id: i64, before: Option<i64>) {
    let at = before.and_then(|b| ids.iter().position(|i| *i == b));
    ids.insert(at.unwrap_or(ids.len()), id);
}

/// One row changed; otherwise it was deleted, in another window maybe.
fn changed(rows: usize, what: &str) -> Result<()> {
    match rows {
        0 => Err(DbError::refused(format!("the {what} is no longer there"))),
        _ => Ok(()),
    }
}

impl Database {
    /// A transaction that may write: it waits for a scan that is writing,
    /// where one that starts by reading would fail.
    fn plan_transaction(&mut self) -> Result<Transaction<'_>> {
        Ok(self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?)
    }

    /// Everything in the plan, with what the index knows about its projects.
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub fn plan(&mut self) -> Result<Plan> {
        let renamed = Aliases::new(self.aliases(keys::MACHINE_ALIASES)?);
        let tx = self.conn.transaction()?;
        let machines: Vec<(Machine, String, String)> = tx
            .prepare_cached(
                "SELECT id, name, kind, pockets, note, project_names, endpoints FROM machines
                 ORDER BY position, id",
            )?
            .query_map([], |r| {
                Ok((
                    Machine {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        kind: r.get(2)?,
                        pockets: r.get(3)?,
                        note: r.get(4)?,
                        project_names: Vec::new(),
                        endpoints: Vec::new(),
                    },
                    r.get(5)?,
                    r.get(6)?,
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let machines = machines
            .into_iter()
            .map(|(machine, names, endpoints)| {
                let stored: Vec<String> = serde_json::from_str(&names)?;
                Ok(Machine {
                    project_names: distinct(stored.iter().map(|n| renamed.apply(n))),
                    endpoints: serde_json::from_str(&endpoints)?,
                    ..machine
                })
            })
            .collect::<Result<_>>()?;
        let setups = tx
            .prepare_cached(
                "SELECT id, machine_id, name, mode, note FROM machine_setups
                 ORDER BY machine_id, position, id",
            )?
            .query_map([], |r| {
                Ok(MachineSetup {
                    id: r.get(0)?,
                    machine_id: r.get(1)?,
                    name: r.get(2)?,
                    mode: r.get(3)?,
                    note: r.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let jobs: Vec<Job> = tx
            .prepare_cached(
                "SELECT j.id, j.machine_id, j.setup_id, j.project_path, j.project_name, j.program,
                        j.quantity, j.part_seconds, j.setup_seconds, j.due, j.note, j.pinned,
                        j.done_at
                 FROM jobs j LEFT JOIN machine_setups s ON s.id = j.setup_id
                 ORDER BY s.id IS NULL, s.position, s.id, j.position, j.id",
            )?
            .query_map([], |r| {
                let place = match (r.get(1)?, r.get(2)?) {
                    (_, Some(setup)) => Place::Setup(setup),
                    (Some(machine), None) => Place::Machine(machine),
                    (None, None) => Place::Unassigned,
                };
                Ok(Job {
                    id: r.get(0)?,
                    place,
                    project_path: r.get(3)?,
                    project_name: r.get(4)?,
                    program: r.get(5)?,
                    quantity: r.get(6)?,
                    part_seconds: r.get(7)?,
                    setup_seconds: r.get(8)?,
                    due: r.get(9)?,
                    note: r.get(10)?,
                    pinned: r.get(11)?,
                    done_at: r.get(12)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut projects = HashMap::new();
        for job in jobs.iter().filter(|j| !j.project_path.is_empty()) {
            if !projects.contains_key(&job.project_path)
                && let Some(facts) = project_facts(&tx, &job.project_path)?
            {
                projects.insert(job.project_path.clone(), facts);
            }
        }
        Ok(Plan {
            machines,
            setups,
            jobs,
            projects,
        })
    }

    /// What the index knows about the project at `path`, if it is indexed.
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub fn project_facts(&self, path: &str) -> Result<Option<ProjectFacts>> {
        project_facts(&self.conn, path)
    }

    /// Add `machine` (id 0) or change it; returns its id.
    ///
    /// # Errors
    ///
    /// If the machine has no name, another one has it, an address is there twice, the machine is no
    /// longer there, or the database cannot be written.
    pub fn save_machine(&mut self, machine: &Machine) -> Result<i64> {
        let name = machine.name.trim();
        if name.is_empty() {
            return Err(DbError::refused("a machine needs a name"));
        }
        // The projects give their machines as the settings rename them. Kept
        // are the names before that too, so that renaming one again, or no
        // more, does not part the machine from its projects.
        let renamed = self.aliases(keys::MACHINE_ALIASES)?;
        let names = distinct(machine.project_names.iter().flat_map(|name| {
            let before = renamed.iter().filter(|(_, to)| same_name(to, name));
            before.map(|(from, _)| from.as_str()).chain([name.as_str()])
        }));
        let names = serde_json::to_string(&names)?;
        let endpoints = serde_json::to_string(&checked(&machine.endpoints)?)?;
        let tx = self.plan_transaction()?;
        let others: Vec<String> = tx
            .prepare_cached("SELECT name FROM machines WHERE id != ?1")?
            .query_map([machine.id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        if others
            .iter()
            .any(|n| n.to_lowercase() == name.to_lowercase())
        {
            return Err(DbError::refused(format!(
                "there is already a machine named {name}"
            )));
        }
        let id = if machine.id == 0 {
            tx.execute(
                "INSERT INTO machines (name, kind, project_names, pockets, note, endpoints, position)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6,
                         (SELECT COALESCE(MAX(position), -1) + 1 FROM machines))",
                (
                    name,
                    machine.kind.trim(),
                    names,
                    machine.pockets,
                    machine.note.trim(),
                    endpoints,
                ),
            )?;
            tx.last_insert_rowid()
        } else {
            let rows = tx.execute(
                "UPDATE machines SET name = ?1, kind = ?2, project_names = ?3, pockets = ?4,
                                     note = ?5, endpoints = ?6
                 WHERE id = ?7",
                (
                    name,
                    machine.kind.trim(),
                    names,
                    machine.pockets,
                    machine.note.trim(),
                    endpoints,
                    machine.id,
                ),
            )?;
            changed(rows, "machine")?;
            machine.id
        };
        tx.commit()?;
        Ok(id)
    }

    /// Move a machine before another in the list, or to its end.
    ///
    /// # Errors
    ///
    /// If the machine is no longer there, or the database cannot be written.
    pub fn move_machine(&mut self, id: i64, before: Option<i64>) -> Result<()> {
        let tx = self.plan_transaction()?;
        let mut ids: Vec<i64> = tx
            .prepare_cached("SELECT id FROM machines ORDER BY position, id")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let count = ids.len();
        ids.retain(|i| *i != id);
        changed(count - ids.len(), "machine")?;
        if before != Some(id) {
            insert_before(&mut ids, id, before);
            number(&tx, "machines", &ids)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Delete a machine and its setups. Its jobs stay, on no machine.
    ///
    /// # Errors
    ///
    /// If the machine is no longer there, or the database cannot be written.
    pub fn delete_machine(&mut self, id: i64) -> Result<()> {
        let tx = self.plan_transaction()?;
        let mut waiting = job_ids(&tx, (None, None), 0)?;
        let on_it: Vec<i64> = tx
            .prepare_cached(
                "SELECT j.id FROM jobs j LEFT JOIN machine_setups s ON s.id = j.setup_id
                 WHERE j.machine_id = ?1
                 ORDER BY s.id IS NULL, s.position, s.id, j.position, j.id",
            )?
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        waiting.extend(on_it);
        tx.execute(
            "UPDATE jobs SET machine_id = NULL, setup_id = NULL, pinned = 0 WHERE machine_id = ?1",
            [id],
        )?;
        number(&tx, "jobs", &waiting)?;
        tx.execute("DELETE FROM machine_setups WHERE machine_id = ?1", [id])?;
        changed(
            tx.execute("DELETE FROM machines WHERE id = ?1", [id])?,
            "machine",
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Add `setup` (id 0) to its machine or change its texts; returns its id.
    /// [`move_setup`](Self::move_setup) takes it to another machine.
    ///
    /// # Errors
    ///
    /// If the setup or its machine is no longer there, or the database cannot be written.
    pub fn save_setup(&mut self, setup: &MachineSetup) -> Result<i64> {
        let tx = self.plan_transaction()?;
        let texts = (setup.name.trim(), setup.mode.trim(), setup.note.trim());
        let id = if setup.id == 0 {
            columns(&tx, Place::Machine(setup.machine_id))?;
            tx.execute(
                "INSERT INTO machine_setups (machine_id, name, mode, note, position)
                 VALUES (?1, ?2, ?3, ?4,
                         (SELECT COALESCE(MAX(position), -1) + 1 FROM machine_setups
                          WHERE machine_id = ?1))",
                (setup.machine_id, texts.0, texts.1, texts.2),
            )?;
            tx.last_insert_rowid()
        } else {
            let rows = tx.execute(
                "UPDATE machine_setups SET name = ?1, mode = ?2, note = ?3 WHERE id = ?4",
                (texts.0, texts.1, texts.2, setup.id),
            )?;
            changed(rows, "setup")?;
            setup.id
        };
        tx.commit()?;
        Ok(id)
    }

    /// Move a setup with its jobs to `machine` (its own, to reorder), before
    /// another setup there or to the end. On another machine its jobs are
    /// pinned no more.
    ///
    /// # Errors
    ///
    /// If the setup or the machine is no longer there, or the database cannot be written.
    pub fn move_setup(&mut self, id: i64, machine: i64, before: Option<i64>) -> Result<()> {
        let tx = self.plan_transaction()?;
        columns(&tx, Place::Setup(id))?;
        columns(&tx, Place::Machine(machine))?;
        if before != Some(id) {
            let mut ids: Vec<i64> = tx
                .prepare_cached(
                    "SELECT id FROM machine_setups WHERE machine_id = ?1 AND id != ?2
                     ORDER BY position, id",
                )?
                .query_map([machine, id], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            insert_before(&mut ids, id, before);
            tx.execute(
                "UPDATE machine_setups SET machine_id = ?1 WHERE id = ?2",
                [machine, id],
            )?;
            tx.execute(
                "UPDATE jobs SET pinned = pinned AND machine_id = ?1, machine_id = ?1
                 WHERE setup_id = ?2",
                [machine, id],
            )?;
            number(&tx, "machine_setups", &ids)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Delete a setup. Its jobs stay on the machine, after the others.
    ///
    /// # Errors
    ///
    /// If the setup is no longer there, or the database cannot be written.
    pub fn delete_setup(&mut self, id: i64) -> Result<()> {
        let tx = self.plan_transaction()?;
        let place = columns(&tx, Place::Setup(id))?;
        let mut ids = job_ids(&tx, (place.0, None), 0)?;
        ids.extend(job_ids(&tx, place, 0)?);
        tx.execute("UPDATE jobs SET setup_id = NULL WHERE setup_id = ?1", [id])?;
        number(&tx, "jobs", &ids)?;
        tx.execute("DELETE FROM machine_setups WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    /// Add `job` (id 0) at the end of its place, or change it; returns its id.
    /// A changed job keeps its turn unless its place changes. Whether it is
    /// pinned or done is not touched ([`pin_jobs`](Self::pin_jobs),
    /// [`finish_job`](Self::finish_job)).
    ///
    /// # Errors
    ///
    /// If the quantity, a time or the date is out of range, the job or its place is no longer
    /// there, or the database cannot be written.
    pub fn save_job(&mut self, job: &Job) -> Result<i64> {
        if job.quantity.is_some_and(|n| n == 0 || n > MAX_QUANTITY) {
            return Err(DbError::refused(format!(
                "the quantity must be from 1 to {MAX_QUANTITY}"
            )));
        }
        let long = |s: Option<u32>| s.is_some_and(|s| s > MAX_SECONDS);
        if long(job.part_seconds) || long(job.setup_seconds) {
            return Err(DbError::refused(format!(
                "a time must not be over {} hours",
                MAX_SECONDS / 3600
            )));
        }
        let due = job.due.trim();
        if !due.is_empty() && !is_date(due) {
            return Err(DbError::refused(format!("{due} is not a date")));
        }
        let tx = self.plan_transaction()?;
        let place = columns(&tx, job.place)?;
        let id = if job.id == 0 {
            tx.execute(
                "INSERT INTO jobs (created_at, position) VALUES (?1, 0)",
                [now_iso()],
            )?;
            tx.last_insert_rowid()
        } else {
            job.id
        };
        let before: Option<(Option<i64>, Option<i64>)> = tx
            .query_row(
                "SELECT machine_id, setup_id FROM jobs WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let before = before.ok_or_else(|| DbError::refused("the job is no longer there"))?;
        tx.execute(
            "UPDATE jobs SET project_path = ?1, project_name = ?2, program = ?3, quantity = ?4,
                             part_seconds = ?5, setup_seconds = ?6, due = ?7, note = ?8
             WHERE id = ?9",
            (
                &job.project_path,
                job.project_name.trim(),
                job.program.trim(),
                job.quantity,
                job.part_seconds,
                job.setup_seconds,
                due,
                job.note.trim(),
                id,
            ),
        )?;
        if job.id == 0 || place != before {
            put_job(&tx, id, place, None)?;
        }
        tx.commit()?;
        Ok(id)
    }

    /// Move a job to `place`, before another job there or to its end.
    ///
    /// # Errors
    ///
    /// If the job or the place is no longer there, or the database cannot be written.
    pub fn move_job(&mut self, id: i64, place: Place, before: Option<i64>) -> Result<()> {
        let tx = self.plan_transaction()?;
        let place = columns(&tx, place)?;
        if before != Some(id) {
            put_job(&tx, id, place, before)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Mark jobs as being on their machine now, or not any more. Those that
    /// are done or on no machine are left alone; returns how many changed.
    ///
    /// # Errors
    ///
    /// If the database cannot be written.
    pub fn pin_jobs(&mut self, ids: &[i64], pinned: bool) -> Result<usize> {
        let tx = self.plan_transaction()?;
        let mut count = 0;
        for id in ids {
            count += tx.execute(
                "UPDATE jobs SET pinned = ?1
                 WHERE id = ?2 AND pinned != ?1
                   AND (?1 = 0 OR (done_at = '' AND machine_id IS NOT NULL))",
                (pinned, id),
            )?;
        }
        tx.commit()?;
        Ok(count)
    }

    /// Mark a job as done, which takes it off the machine, or as not done.
    ///
    /// # Errors
    ///
    /// If the job is no longer there, or the database cannot be written.
    pub fn finish_job(&mut self, id: i64, done: bool) -> Result<()> {
        let at = if done { now_iso() } else { String::new() };
        let rows = self.conn.execute(
            "UPDATE jobs SET done_at = ?1, pinned = 0 WHERE id = ?2",
            (at, id),
        )?;
        changed(rows, "job")
    }

    /// Delete a job for good.
    ///
    /// # Errors
    ///
    /// If the job is no longer there, or the database cannot be written.
    pub fn delete_job(&mut self, id: i64) -> Result<()> {
        changed(
            self.conn.execute("DELETE FROM jobs WHERE id = ?1", [id])?,
            "job",
        )
    }
}

/// Put the job at `place`, before `before` or at the end. On another machine
/// it is not running yet, so it is pinned no more.
fn put_job(
    tx: &Transaction,
    id: i64,
    place: (Option<i64>, Option<i64>),
    before: Option<i64>,
) -> Result<()> {
    let mut ids = job_ids(tx, place, id)?;
    insert_before(&mut ids, id, before);
    let rows = tx.execute(
        "UPDATE jobs SET pinned = pinned AND machine_id IS ?1 AND ?1 IS NOT NULL,
                         machine_id = ?1, setup_id = ?2
         WHERE id = ?3",
        (place.0, place.1, id),
    )?;
    changed(rows, "job")?;
    number(tx, "jobs", &ids)
}

fn is_date(text: &str) -> bool {
    text.len() == 10 && chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d").is_ok()
}

fn project_facts(conn: &Connection, path: &str) -> Result<Option<ProjectFacts>> {
    let found = conn
        .prepare_cached(
            "SELECT id, project_name, machine, total_operations FROM projects WHERE file_path = ?1",
        )?
        .query_row([path], |r| {
            let facts = ProjectFacts {
                id: r.get(0)?,
                name: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                machine: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                ..ProjectFacts::default()
            };
            Ok((facts, r.get::<_, Option<i64>>(3)?.is_some()))
        })
        .optional()?;
    let Some((mut facts, read)) = found else {
        return Ok(None);
    };
    if !read {
        return Ok(Some(facts));
    }
    let times: Vec<Option<String>> = conn
        .prepare_cached("SELECT time_total FROM operations WHERE project_id = ?1")?
        .query_map([facts.id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    if !times.is_empty() {
        facts.cycle = times
            .iter()
            .map(|t| parse_hms(t.as_deref().unwrap_or_default()))
            .sum();
    }
    let (all, known, used): (i64, i64, i64) = conn
        .prepare_cached(
            "SELECT COUNT(*), COUNT(uses), COALESCE(SUM(uses > 0), 0) FROM tools
             WHERE project_id = ?1",
        )?
        .query_row([facts.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    facts.tools = usize::try_from(if known > 0 { used } else { all }).ok();
    Ok(Some(facts))
}
