//! Machines: what the forms of the Machines screen offer to choose from.

use cam_db::plan::PlanOptions;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Sizable, v_flex};
use gpui_kit::{App, Context, Div, Entity, ParentElement, Styled};

use super::view::SettingsView;

/// The texts in `input`, which are separated by commas; each once.
fn list(input: &Entity<InputState>, cx: &App) -> Vec<String> {
    let mut list: Vec<String> = Vec::new();
    for text in input.read(cx).value().split(',').map(str::trim) {
        if !text.is_empty() && !list.iter().any(|t| t == text) {
            list.push(text.to_string());
        }
    }
    list
}

impl SettingsView {
    pub(super) fn plan_options(&self, cx: &App) -> PlanOptions {
        PlanOptions {
            kinds: list(&self.machine_kinds, cx),
            modes: list(&self.setup_modes, cx),
            connections: list(&self.machine_connections, cx),
        }
    }

    pub(super) fn render_machines(&self, cx: &mut Context<Self>) -> Div {
        v_flex()
            .gap_6()
            .child(
                Self::line("Purpose or kinematics")
                    .child(Input::new(&self.machine_kinds).small())
                    .child(Self::note("Offered for a machine, separated by commas.", cx)),
            )
            .child(
                Self::line("Modes of setups")
                    .child(Input::new(&self.setup_modes).small())
                    .child(Self::note(
                        "Offered for a setup: how its jobs, or the setups of a machine, take turns.",
                        cx,
                    )),
            )
            .child(
                Self::line("Connections")
                    .child(Input::new(&self.machine_connections).small())
                    .child(Self::note(
                        "Offered for the network addresses of a machine: what is at the address.",
                        cx,
                    )),
            )
            .child(Self::note(
                "Any other text can be typed in the forms too. Machines and setups keep what \
                 they have when it is taken off these lists.",
                cx,
            ))
    }
}
