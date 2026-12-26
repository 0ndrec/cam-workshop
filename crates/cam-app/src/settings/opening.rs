//! Opening projects: the program that opens them, and the project a running
//! CAM system has open.

use cam_adapters::ADAPTERS;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::Input;
use gpui_kit::component::radio::Radio;
use gpui_kit::component::{ActiveTheme, Icon, Sizable, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{AppContext, Context, Div, ParentElement, SharedString, Styled, div, px};

use super::view::{Fold, SettingsView, browse};
use super::{OpenWith, program_command};

pub(super) const CONNECTING: &str = "Connecting…";

impl SettingsView {
    /// Ask the running system of the connection field `ix` for a sign of life.
    pub(super) fn test_connection(&mut self, ix: usize, cx: &mut Context<Self>) {
        let field = &mut self.connections[ix];
        field.status = Some((true, CONNECTING.into()));
        let (name, live) = (field.connection.adapter.name(), field.connection.live);
        let to = field.input.read(cx).value().trim().to_string();
        let task =
            cx.background_spawn(async move { live.is_running(&to).map_err(|e| e.to_string()) });
        cx.spawn(async move |this, cx| {
            let status = task.await;
            let _ = this.update(cx, |this, cx| {
                this.connections[ix].status = Some(match status {
                    Ok(true) => (true, format!("Connected, {name} is running").into()),
                    Ok(false) => (true, format!("Connected ({name} is not running)").into()),
                    Err(e) => (false, e.into()),
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// One way to open projects, with its options below it while it is chosen.
    fn way(
        &self,
        way: OpenWith,
        label: impl Into<SharedString>,
        about: impl Into<SharedString>,
        options: Option<Div>,
        cx: &mut Context<Self>,
    ) -> Div {
        v_flex()
            .gap_1()
            .child(
                Radio::new(way.as_setting())
                    .label(label.into())
                    .checked(self.open_with == way)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_with = way;
                        cx.notify();
                    })),
            )
            .child(Self::note(about, cx).pl_6())
            .children(options.map(|o| o.pl_6().pt_2()))
    }

    fn render_connections(&self, cx: &mut Context<Self>) -> Div {
        let open = self.is_open(Fold::Connection);
        let systems: Vec<Div> = self
            .connections
            .iter()
            .enumerate()
            .map(|(ix, field)| {
                let live = field.connection.live;
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_3()
                            .child(
                                Button::new(("test-connection", ix))
                                    .icon(Icon::new(IconName::Play))
                                    .label(format!("Test {}", field.connection.adapter.name()))
                                    .small()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.test_connection(ix, cx);
                                    })),
                            )
                            .when_some(field.status.clone(), |row, (ok, text)| {
                                row.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_sm()
                                        .text_color(if ok {
                                            cx.theme().foreground
                                        } else {
                                            cx.theme().danger
                                        })
                                        .child(text),
                                )
                            }),
                    )
                    .when(open, |d| {
                        d.child(
                            h_flex()
                                .gap_3()
                                .child(div().w(px(260.)).child(Input::new(&field.input).small()))
                                .child(div().text_sm().child(live.connection_label())),
                        )
                    })
            })
            .collect();
        v_flex().gap_2().children(systems).child(self.fold_button(
            Fold::Connection,
            "Connection",
            cx,
        ))
    }

    fn render_program(&self, cx: &mut Context<Self>) -> Div {
        let example = self
            .indexed_paths()
            .first()
            .cloned()
            .unwrap_or_else(|| r"D:\Jobs\part.prz".into());
        let (program, args) = program_command(
            &self.program.read(cx).value(),
            &self.arguments.read(cx).value(),
            &example,
        );
        let command = std::iter::once(program.clone())
            .chain(args)
            .map(|a| {
                if a.contains(' ') {
                    format!("\"{a}\"")
                } else {
                    a
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.program).small()))
                    .child(
                        Button::new("browse-program")
                            .label("Browse…")
                            .small()
                            .on_click(cx.listener(|this, _, window, cx| {
                                browse(false, this.program.clone(), window, cx);
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(div().w(px(260.)).child(Input::new(&self.arguments).small()))
                    .child(div().text_sm().child("Arguments")),
            )
            .child(Self::note(
                "{path} stands for the project. Without it the path goes last.",
                cx,
            ))
            .when(!program.is_empty(), |d| {
                d.child(Self::note(format!("Runs {command}"), cx))
            })
    }

    pub(super) fn render_opening(&self, cx: &mut Context<Self>) -> Div {
        let names: Vec<&str> = self
            .connections
            .iter()
            .map(|f| f.connection.adapter.name())
            .collect();
        // One system goes by its name, several share a line.
        let system = match names.as_slice() {
            [one] => one.to_string(),
            _ => "The CAM system it was made with".to_string(),
        };
        let connections =
            (self.open_with == OpenWith::CamSystem).then(|| self.render_connections(cx));
        let program = (self.open_with == OpenWith::Program).then(|| self.render_program(cx));
        v_flex()
            .gap_6()
            .child(
                Self::line("Open with").child(
                    v_flex()
                        .gap_4()
                        .child(self.way(
                            OpenWith::System,
                            "Whatever Windows uses",
                            format!(
                                "The program set in Windows for {} files. Project folders open in \
                             Explorer.",
                                ADAPTERS.file_extensions().join(", ")
                            ),
                            None,
                            cx,
                        ))
                        .when(!names.is_empty(), |d| {
                            d.child(self.way(
                            OpenWith::CamSystem,
                            system,
                            "Opens the project in the running program. If it cannot be reached, \
                             Windows opens it.",
                            connections,
                            cx,
                        ))
                        })
                        .child(self.way(
                            OpenWith::Program,
                            "Another program",
                            "For one of several installed versions, or a viewer.",
                            program,
                            cx,
                        ))
                        .child(Self::note(
                            "Used by Open, Enter and a double click in the table. Files of no CAM \
                             system always open in the program Windows uses for them.",
                            cx,
                        )),
                ),
            )
            .when(!names.is_empty(), |d| {
                d.child(Self::line("Open project").child(Self::check(
                    "show-open-project",
                    format!("Show which project is open in {}", names.join(", ")),
                    self.show_open_project,
                    Some(
                        "The status bar names it, a click there selects it, and its row \
                                 is marked in the table.",
                    ),
                    |this, on| this.show_open_project = on,
                    cx,
                )))
            })
    }
}
