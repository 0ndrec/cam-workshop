//! What a tool sheet shows, as set in Settings › Tool sheet (stored as JSON
//! under the `tool_sheet` setting).

use serde::{Deserialize, Deserializer, Serialize};

/// A column of the tool table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolColumn {
    /// Tool number.
    Number,
    /// Cutter type.
    Type,
    /// Diameter.
    Diameter,
    /// Corner radius.
    Radius,
    /// Name.
    Name,
    /// Cutting length.
    CutLength,
    /// Outside holder length.
    StickOut,
    /// How many operations use it.
    Uses,
    /// Number of flutes.
    Flutes,
    /// Holder.
    Holder,
    /// An empty box the setter ticks.
    Check,
}

impl ToolColumn {
    /// Every column, in the order the sheet shows them.
    pub const ALL: [ToolColumn; 11] = [
        ToolColumn::Number,
        ToolColumn::Type,
        ToolColumn::Diameter,
        ToolColumn::Radius,
        ToolColumn::Name,
        ToolColumn::CutLength,
        ToolColumn::StickOut,
        ToolColumn::Uses,
        ToolColumn::Flutes,
        ToolColumn::Holder,
        ToolColumn::Check,
    ];

    /// Its heading on the sheet.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            ToolColumn::Number => "T#",
            ToolColumn::Type => "Type",
            ToolColumn::Diameter => "Ø",
            ToolColumn::Radius => "R",
            ToolColumn::Name => "Name",
            ToolColumn::CutLength => "CL",
            ToolColumn::StickOut => "OHL",
            ToolColumn::Uses => "Ops",
            ToolColumn::Flutes => "Flutes",
            ToolColumn::Holder => "Holder",
            ToolColumn::Check => "✓",
        }
    }

    /// What the settings call it.
    #[must_use]
    pub fn description(self) -> &'static str {
        match self {
            ToolColumn::Number => "Tool number (T#)",
            ToolColumn::Type => "Type",
            ToolColumn::Diameter => "Diameter",
            ToolColumn::Radius => "Corner radius",
            ToolColumn::Name => "Name",
            ToolColumn::CutLength => "Cutting length (CL)",
            ToolColumn::StickOut => "Outside holder length (OHL)",
            ToolColumn::Uses => "Operations using it",
            ToolColumn::Flutes => "Flutes",
            ToolColumn::Holder => "Holder",
            ToolColumn::Check => "Check box for the setter",
        }
    }

    /// Its name in the settings and in templates.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            ToolColumn::Number => "number",
            ToolColumn::Type => "type",
            ToolColumn::Diameter => "diameter",
            ToolColumn::Radius => "radius",
            ToolColumn::Name => "name",
            ToolColumn::CutLength => "cut_length",
            ToolColumn::StickOut => "stick_out",
            ToolColumn::Uses => "uses",
            ToolColumn::Flutes => "flutes",
            ToolColumn::Holder => "holder",
            ToolColumn::Check => "check",
        }
    }

    /// Right-aligned numbers.
    #[must_use]
    pub fn numeric(self) -> bool {
        matches!(
            self,
            ToolColumn::Diameter
                | ToolColumn::Radius
                | ToolColumn::CutLength
                | ToolColumn::StickOut
                | ToolColumn::Uses
                | ToolColumn::Flutes
        )
    }
}

/// The parts of a sheet that can be left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[expect(clippy::struct_excessive_bools, reason = "a switch for every section")]
pub struct Sections {
    /// Machine, material, stock, part size, cycle time…
    pub summary: bool,
    /// A picture of the finished part.
    pub picture: bool,
    /// The operations, by setup.
    pub operations: bool,
    /// The table of tools.
    pub tools: bool,
    /// Lines for handwritten notes.
    pub notes: bool,
    /// Programmer / checked / date boxes.
    pub signatures: bool,
    /// Drawings of the tool kinds next to the tool types (and the tools of
    /// the operations).
    pub icons: bool,
    /// The setups by name, instead of how many there are.
    pub setups: bool,
}

impl Default for Sections {
    fn default() -> Self {
        Sections {
            summary: true,
            picture: true,
            operations: true,
            tools: true,
            notes: true,
            signatures: true,
            icons: true,
            setups: false,
        }
    }
}

/// What a sheet holds, and where it goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SheetOptions {
    /// Shop name in the heading.
    pub shop: String,
    /// What the sheet calls itself, under the project's name.
    pub title: String,
    /// What it holds.
    pub sections: Sections,
    /// What the boxes to sign are for.
    pub signers: Vec<String>,
    /// Tool table columns, in [`ToolColumn::ALL`] order.
    #[serde(deserialize_with = "known_columns")]
    pub tool_columns: Vec<ToolColumn>,
    /// Leave out tools that no posted operation uses (when that is known).
    pub used_tools_only: bool,
    /// A template file of one's own; empty: the built-in one.
    pub template: String,
    /// Where sheets are saved; empty: `Documents\CAM-Workshop\Tool sheets`.
    pub folder: String,
    /// Open the sheet once it is made.
    pub open_after: bool,
}

/// The saved columns there still are: one that is gone (`min_z`) must not cost
/// the other settings.
fn known_columns<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<ToolColumn>, D::Error> {
    let keys = Vec::<String>::deserialize(from)?;
    Ok(keys
        .iter()
        .filter_map(|key| ToolColumn::ALL.into_iter().find(|c| c.key() == key))
        .collect())
}

impl Default for SheetOptions {
    fn default() -> Self {
        SheetOptions {
            shop: String::new(),
            title: "Tool sheet".to_string(),
            sections: Sections::default(),
            signers: ["Programmer", "Checked", "Set up by", "Date"]
                .map(String::from)
                .to_vec(),
            tool_columns: vec![
                ToolColumn::Number,
                ToolColumn::Type,
                ToolColumn::Diameter,
                ToolColumn::Radius,
                ToolColumn::Name,
                ToolColumn::CutLength,
                ToolColumn::StickOut,
                ToolColumn::Holder,
                ToolColumn::Check,
            ],
            used_tools_only: true,
            template: String::new(),
            folder: String::new(),
            open_after: true,
        }
    }
}

impl SheetOptions {
    /// Show or hide a tool column, keeping [`ToolColumn::ALL`] order.
    pub fn set_column(&mut self, column: ToolColumn, shown: bool) {
        self.tool_columns.retain(|c| *c != column);
        if shown {
            self.tool_columns.push(column);
        }
        self.tool_columns
            .sort_by_key(|c| ToolColumn::ALL.iter().position(|a| a == c));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_as_json_with_defaults_for_missing_fields() {
        let options = SheetOptions::default();
        let json = serde_json::to_string(&options).unwrap();
        assert!(json.contains("\"cut_length\""), "{json}");
        let back: SheetOptions = serde_json::from_str(&json).unwrap();
        assert_eq!(back, options);
        let old: SheetOptions = serde_json::from_str(r#"{"shop":"ACME"}"#).unwrap();
        assert_eq!(old.shop, "ACME");
        assert_eq!(old.tool_columns, SheetOptions::default().tool_columns);
    }

    #[test]
    fn every_column_is_read_back_and_unknown_ones_are_left_out() {
        let all = SheetOptions {
            tool_columns: ToolColumn::ALL.to_vec(),
            ..SheetOptions::default()
        };
        let json = serde_json::to_string(&all).unwrap();
        assert_eq!(serde_json::from_str::<SheetOptions>(&json).unwrap(), all);
        let old: SheetOptions =
            serde_json::from_str(r#"{"shop":"ACME","tool_columns":["number","min_z","name"]}"#)
                .unwrap();
        assert_eq!(old.shop, "ACME");
        assert_eq!(old.tool_columns, [ToolColumn::Number, ToolColumn::Name]);
    }

    #[test]
    fn columns_keep_their_order() {
        let mut options = SheetOptions::default();
        options.set_column(ToolColumn::Uses, true);
        options.set_column(ToolColumn::Number, false);
        let keys: Vec<&str> = options.tool_columns.iter().map(|c| c.key()).collect();
        assert_eq!(keys[..3], ["type", "diameter", "radius"]);
        assert!(keys.contains(&"uses"));
        assert_eq!(keys.iter().filter(|k| **k == "uses").count(), 1);
    }
}
