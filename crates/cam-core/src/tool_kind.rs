//! Kinds of cutting tools.
//!
//! They are read from the free-text cutter type of a tool table
//! (`BULL NOSE MILL`, `Spot drill`) or, when that is empty, from the tool name
//! (`D6 SPOT DRILL 90`), as posted programs only have names.

/// The shape class of a cutting tool, for icons and grouping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ToolKind {
    /// End mill with sharp corners.
    EndMill,
    /// End mill with rounded corners.
    BullNose,
    /// Ball mill.
    BallNose,
    /// Face mill.
    FaceMill,
    /// Disc (T-slot) cutter.
    SlotMill,
    /// Dovetail cutter.
    Dovetail,
    /// Conical end mill.
    TaperMill,
    /// Chamfer mill or countersink.
    ChamferMill,
    /// Twist drill.
    Drill,
    /// Spotting drill.
    SpotDrill,
    /// Centre drill.
    CenterDrill,
    /// Reamer.
    Reamer,
    /// Tap.
    Tap,
    /// Thread mill.
    ThreadMill,
    /// Boring bar or head.
    Boring,
    /// Engraving cutter.
    Engraving,
    /// Anything else, and tools that do not tell.
    #[default]
    Other,
}

impl ToolKind {
    /// Every kind.
    pub const ALL: [ToolKind; 17] = [
        ToolKind::EndMill,
        ToolKind::BullNose,
        ToolKind::BallNose,
        ToolKind::FaceMill,
        ToolKind::SlotMill,
        ToolKind::Dovetail,
        ToolKind::TaperMill,
        ToolKind::ChamferMill,
        ToolKind::Drill,
        ToolKind::SpotDrill,
        ToolKind::CenterDrill,
        ToolKind::Reamer,
        ToolKind::Tap,
        ToolKind::ThreadMill,
        ToolKind::Boring,
        ToolKind::Engraving,
        ToolKind::Other,
    ];

    /// The kind from the cutter type, else from the tool name.
    #[must_use]
    pub fn of(tool_type: &str, name: &str) -> ToolKind {
        match ToolKind::parse(tool_type) {
            ToolKind::Other => ToolKind::parse(name),
            kind => kind,
        }
    }

    /// The kind named in `text`, case and spacing aside (`BULLNOSE`,
    /// `Bull nose mill`, `T-SLOT`); [`ToolKind::Other`] when none is.
    #[must_use]
    pub fn parse(text: &str) -> ToolKind {
        let upper = text.to_uppercase();
        let words: Vec<&str> = upper
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        let starts = |prefixes: &[&str]| {
            words
                .iter()
                .any(|w| prefixes.iter().any(|p| w.starts_with(p)))
        };
        let word = |w: &str| words.contains(&w);
        // More specific names first: a spot drill is not a drill, a ball
        // end mill is not an end mill, a taper is not a tap.
        if starts(&["BULL", "TORUS", "TORIC"]) {
            ToolKind::BullNose
        } else if starts(&["BALL", "LOLLIPOP", "SPHER"]) {
            ToolKind::BallNose
        } else if starts(&["SPOT", "NCSPOT"]) {
            ToolKind::SpotDrill
        } else if starts(&["CENTER", "CENTRE"]) {
            ToolKind::CenterDrill
        } else if starts(&["CHAMFER", "COUNTERSINK", "CSINK", "DEBUR"]) || word("COUNTER") {
            ToolKind::ChamferMill
        } else if starts(&["DOVE"]) {
            ToolKind::Dovetail
        } else if word("TAP") || starts(&["TAPPING"]) {
            ToolKind::Tap
        } else if starts(&["THREAD"]) {
            ToolKind::ThreadMill
        } else if starts(&["REAM"]) {
            ToolKind::Reamer
        } else if starts(&["BORING"]) || word("BORE") || word("BAR") {
            ToolKind::Boring
        } else if starts(&["ENGRAV", "VBIT"]) {
            ToolKind::Engraving
        } else if starts(&["FACE", "FACING", "SHELL"]) {
            ToolKind::FaceMill
        } else if starts(&["SLOT", "DISC", "DISK", "TSLOT"]) {
            ToolKind::SlotMill
        } else if starts(&["TAPER", "CONICAL"]) {
            ToolKind::TaperMill
        } else if starts(&["DRILL"]) {
            ToolKind::Drill
        } else if starts(&["END", "MILL", "FLAT"]) {
            ToolKind::EndMill
        } else {
            ToolKind::Other
        }
    }

    /// Its name for people.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            ToolKind::EndMill => "End mill",
            ToolKind::BullNose => "Bull nose mill",
            ToolKind::BallNose => "Ball nose mill",
            ToolKind::FaceMill => "Face mill",
            ToolKind::SlotMill => "Slot (disc) mill",
            ToolKind::Dovetail => "Dovetail mill",
            ToolKind::TaperMill => "Taper mill",
            ToolKind::ChamferMill => "Chamfer mill",
            ToolKind::Drill => "Drill",
            ToolKind::SpotDrill => "Spot drill",
            ToolKind::CenterDrill => "Center drill",
            ToolKind::Reamer => "Reamer",
            ToolKind::Tap => "Tap",
            ToolKind::ThreadMill => "Thread mill",
            ToolKind::Boring => "Boring bar",
            ToolKind::Engraving => "Engraving tool",
            ToolKind::Other => "Other tool",
        }
    }

    /// File-name form, e.g. `bull-nose`.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            ToolKind::EndMill => "end-mill",
            ToolKind::BullNose => "bull-nose",
            ToolKind::BallNose => "ball-nose",
            ToolKind::FaceMill => "face-mill",
            ToolKind::SlotMill => "slot-mill",
            ToolKind::Dovetail => "dovetail",
            ToolKind::TaperMill => "taper-mill",
            ToolKind::ChamferMill => "chamfer-mill",
            ToolKind::Drill => "drill",
            ToolKind::SpotDrill => "spot-drill",
            ToolKind::CenterDrill => "center-drill",
            ToolKind::Reamer => "reamer",
            ToolKind::Tap => "tap",
            ToolKind::ThreadMill => "thread-mill",
            ToolKind::Boring => "boring",
            ToolKind::Engraving => "engraving",
            ToolKind::Other => "other",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ToolKind;

    #[test]
    fn cutter_types_of_the_sample_projects() {
        let cases = [
            ("END MILL", ToolKind::EndMill),
            ("BULL NOSE MILL", ToolKind::BullNose),
            ("DRILL", ToolKind::Drill),
            ("SPOT DRILL", ToolKind::SpotDrill),
            ("SLOT MILL", ToolKind::SlotMill),
            ("BALL NOSE", ToolKind::BallNose),
            ("BALL NOSE MILL", ToolKind::BallNose),
            ("CHAMFER MILL", ToolKind::ChamferMill),
            ("FACE MILL", ToolKind::FaceMill),
            ("DOVE TAIL MILL", ToolKind::Dovetail),
            ("REAMER", ToolKind::Reamer),
            ("THREAD MILL", ToolKind::ThreadMill),
            ("MILL", ToolKind::EndMill),
        ];
        for (text, kind) in cases {
            assert_eq!(ToolKind::parse(text), kind, "{text}");
        }
    }

    #[test]
    fn names_from_programs() {
        let cases = [
            ("Bullnose", ToolKind::BullNose),
            ("D6 NC-SPOT DRILL 90", ToolKind::SpotDrill),
            ("CENTER DRILL A2.5", ToolKind::CenterDrill),
            ("TAP M8", ToolKind::Tap),
            ("TAPER MILL 3DEG", ToolKind::TaperMill),
            ("T-SLOT CUTTER", ToolKind::SlotMill),
            ("COUNTERSINK 90", ToolKind::ChamferMill),
            ("BORING BAR", ToolKind::Boring),
            ("ENGRAVE 30", ToolKind::Engraving),
            ("HSS DRILLING", ToolKind::Drill),
            ("BALL END MILL R3", ToolKind::BallNose),
            ("SURFACE FINISH", ToolKind::Other),
            ("", ToolKind::Other),
        ];
        for (text, kind) in cases {
            assert_eq!(ToolKind::parse(text), kind, "{text}");
        }
    }

    #[test]
    fn type_first_then_name() {
        assert_eq!(ToolKind::of("DRILL", "SPOT"), ToolKind::Drill);
        assert_eq!(ToolKind::of("", "D10 SPOT DRILL"), ToolKind::SpotDrill);
        assert_eq!(ToolKind::of("?", "?"), ToolKind::Other);
    }

    #[test]
    fn labels_and_slugs_are_unique() {
        let mut slugs: Vec<&str> = ToolKind::ALL.iter().map(|k| k.slug()).collect();
        slugs.sort_unstable();
        slugs.dedup();
        assert_eq!(slugs.len(), ToolKind::ALL.len());
        let mut labels: Vec<&str> = ToolKind::ALL.iter().map(|k| k.label()).collect();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), ToolKind::ALL.len());
    }
}
