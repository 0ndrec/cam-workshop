//! The machines of the demo shop and the work planned on them.

use anyhow::{Context, Result};
use cam_db::Database;
use cam_db::plan::{Endpoint, Job, Machine, MachineSetup, Place};
use cam_db::search::SearchQuery;
use chrono::{Days, NaiveDate};

use crate::parts::PARTS;

/// Fill the plan of an index that has the projects; `today` is what the due
/// dates are counted from.
pub fn fill(db: &mut Database, today: NaiveDate) -> Result<()> {
    let mut plan = Planner { db, today };
    let vf2 = plan.machine("Haas VF-2", "3-axis mill", 24, &[("FTP", "192.168.1.21")])?;
    let brother = plan.machine(
        "Brother S700",
        "3-axis mill",
        21,
        &[("FTP", "192.168.1.22"), ("MTConnect", "192.168.1.22:5000")],
    )?;
    let makino = plan.machine(
        "Makino a51",
        "4-axis mill",
        60,
        &[
            ("FOCAS", "192.168.1.31:8193"),
            ("Shared folder", "192.168.1.30"),
        ],
    )?;
    let hermle = plan.machine(
        "Hermle C32",
        "5-axis mill",
        38,
        &[("OPC UA", "192.168.1.40:4840")],
    )?;
    let lathe = plan.machine("Lathe", "Lathe", 12, &[("Shared folder", "192.168.1.51")])?;

    let vises = plan.setup(vf2, "Two vises", "Parallel", "Left: soft jaws FX-01")?;
    plan.job(vises, "AP-1042", 12, 2, true, "Castings from pallet 7")?;
    plan.job(vises, "IR-310", 40, 5, true, "")?;
    let chuck = plan.setup(vf2, "3-jaw chuck", "", "")?;
    plan.job(chuck, "AP-1055", 25, 9, false, "")?;
    plan.job(chuck, "IR-322", 60, 13, false, "Teeth hardened outside")?;

    let plate = plan.setup(brother, "Vacuum plate", "", "")?;
    plan.job(plate, "IR-330", 80, 3, true, "")?;
    plan.job(plate, "AP-1070", 30, 7, false, "")?;
    plan.job(
        Place::Machine(brother),
        "PO-512",
        150,
        12,
        false,
        "Anodised black",
    )?;

    let first = plan.setup(makino, "Pallet A", "Alternating", "Tombstone, 4 sides")?;
    plan.job(first, "LM-081", 18, -1, true, "Deburr the cross holes")?;
    plan.job(first, "AP-1068", 24, 10, false, "")?;
    let second = plan.setup(makino, "Pallet B", "Alternating", "Angle plate")?;
    plan.job(second, "GX-2214", 6, 4, true, "Ask for the new drawing")?;
    plan.job(second, "LM-090", 12, 16, false, "")?;
    plan.job(
        Place::Machine(makino),
        "IR-323",
        40,
        19,
        false,
        "If the VF-2 is busy",
    )?;

    let zero = plan.setup(
        hermle,
        "Zero-point plate",
        "",
        "Preset the taper ball first",
    )?;
    plan.job(zero, "AP-1061", 4, 1, true, "")?;
    plan.job(
        zero,
        "GX-2201",
        2,
        14,
        false,
        "First article: measure 5 blades",
    )?;
    plan.job(zero, "GX-2207", 10, 20, false, "")?;

    plan.job(Place::Machine(lathe), "BUSHING", 200, 6, true, "")?;

    plan.job(
        Place::Unassigned,
        "LM-084",
        8,
        18,
        false,
        "Material arrives on Monday",
    )?;
    plan.job(Place::Unassigned, "PO-519", 3, 24, false, "")?;
    Ok(())
}

struct Planner<'a> {
    db: &'a mut Database,
    today: NaiveDate,
}

impl Planner<'_> {
    fn machine(
        &mut self,
        name: &str,
        kind: &str,
        pockets: u32,
        endpoints: &[(&str, &str)],
    ) -> Result<i64> {
        let endpoints = endpoints
            .iter()
            .map(|(kind, address)| {
                Ok(Endpoint {
                    kind: (*kind).into(),
                    address: address.parse()?,
                })
            })
            .collect::<Result<_>>()?;
        Ok(self.db.save_machine(&Machine {
            name: name.into(),
            kind: kind.into(),
            // The projects call it by the name the shop gave it.
            project_names: vec![name.into()],
            pockets: Some(pockets),
            endpoints,
            ..Machine::default()
        })?)
    }

    fn setup(&mut self, machine_id: i64, name: &str, mode: &str, note: &str) -> Result<Place> {
        let id = self.db.save_setup(&MachineSetup {
            machine_id,
            name: name.into(),
            mode: mode.into(),
            note: note.into(),
            ..MachineSetup::default()
        })?;
        Ok(Place::Setup(id))
    }

    /// The project whose name starts with `project`, due in `days`.
    fn job(
        &mut self,
        place: Place,
        project: &str,
        quantity: u32,
        days: i64,
        pinned: bool,
        note: &str,
    ) -> Result<()> {
        let rows = self.db.search(&SearchQuery::default())?;
        let row = rows
            .iter()
            .find(|row| row.project_name.starts_with(project))
            .with_context(|| format!("no project {project} in the index"))?;
        let by = Days::new(days.unsigned_abs());
        let due = if days < 0 {
            self.today.checked_sub_days(by)
        } else {
            self.today.checked_add_days(by)
        };
        let part = PARTS.iter().find(|part| part.name == row.project_name);
        let program = part.map_or_default(|part| format!("O{}", part.number()));
        let id = self.db.save_job(&Job {
            place,
            project_path: row.file_path.clone(),
            project_name: row.project_name.clone(),
            program,
            quantity: Some(quantity),
            setup_seconds: Some(45 * 60),
            due: due.context("a due date in the calendar")?.to_string(),
            note: note.into(),
            ..Job::default()
        })?;
        if pinned {
            self.db.pin_jobs(&[id], true)?;
        }
        Ok(())
    }
}
