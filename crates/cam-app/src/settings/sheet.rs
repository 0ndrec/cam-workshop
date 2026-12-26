//! Tool sheet: what it holds, with a drawing of the page that follows the
//! ticks, where it is saved, and its template.

use cam_sheet::{Sections, SheetOptions, ToolColumn};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme, Icon, Sizable, WindowExt, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, Context, Div, Entity, FontWeight, ParentElement, Rgba, Styled, Window, div, px, rgb, white,
};

use super::view::{Fold, MakeToolSheet, SettingsView, browse};
use crate::ui::Line;

/// Where the options hold the tick of a part.
type Flag = fn(&mut SheetOptions) -> &mut bool;

/// The top of the page in small: the facts, and the picture beside them.
fn page_facts(parts: Sections, ink: Rgba, faint: Rgba) -> Div {
    let bar = |width: f32, color: Rgba| div().w(px(width)).h(px(3.)).rounded_sm().bg(color);
    h_flex()
        .gap(px(8.))
        .items_start()
        .when(parts.summary || parts.setups, |d| {
            let facts: &[f32] = if parts.summary {
                &[46., 60., 38., 54., 42.]
            } else {
                &[]
            };
            let setups = parts.setups.then_some(50.);
            d.child(v_flex().flex_1().gap(px(4.)).children(
                facts.iter().copied().chain(setups).map(|w| {
                    h_flex()
                        .gap(px(4.))
                        .child(bar(18., ink))
                        .child(bar(w - 14., faint))
                }),
            ))
        })
        .when(parts.picture, |d| {
            d.child(
                h_flex()
                    .flex_1()
                    .h(px(34.))
                    .justify_center()
                    .rounded_sm()
                    .bg(rgb(0xf4_f4_f5))
                    .child(Icon::new(IconName::Layers).small().text_color(ink)),
            )
        })
}

impl SettingsView {
    /// The tool sheet options as edited.
    pub(super) fn sheet_options(&self, cx: &App) -> SheetOptions {
        let text = |input: &Entity<InputState>| input.read(cx).value().trim().to_string();
        SheetOptions {
            shop: text(&self.sheet_shop),
            title: text(&self.sheet_title),
            signers: self.signers(cx),
            template: text(&self.sheet_template).trim_matches('"').to_string(),
            folder: text(&self.sheet_folder).trim_matches('"').to_string(),
            ..self.sheet.clone()
        }
    }

    /// What the boxes to sign are for.
    fn signers(&self, cx: &App) -> Vec<String> {
        let text = self.sheet_signers.read(cx).value();
        text.split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect()
    }

    /// Copy the built-in template next to the sheets (unless a copy is there
    /// already), use it, and open it in Notepad.
    fn edit_template_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let path = cam_sheet::default_folder().parent().map_or_else(
            || std::env::temp_dir().join("tool-sheet-template.html"),
            |p| p.join("tool-sheet-template.html"),
        );
        let written = match path.parent() {
            Some(dir) if !path.exists() => std::fs::create_dir_all(dir)
                .and_then(|()| std::fs::write(&path, cam_sheet::BUILTIN_TEMPLATE)),
            _ => Ok(()),
        };
        if let Err(e) = written {
            window.push_notification(
                Notification::error(format!("Cannot write {}: {e}", path.display())),
                cx,
            );
            return;
        }
        let text = path.display().to_string();
        self.sheet_template
            .update(cx, |i, cx| i.set_value(text, window, cx));
        if let Err(e) = std::process::Command::new("notepad.exe").arg(&path).spawn() {
            tracing::warn!(name: "sheet.template.editor_failed", { error = %e }, "Notepad did not start");
            cx.open_with_system(&path);
        }
        cx.notify();
    }

    /// The page in small: its parts appear and go with their ticks.
    fn render_page(&self, cx: &App) -> Div {
        // Paper is white and print is dark in either theme.
        let (ink, faint) = (rgb(0x52_52_5b), rgb(0xd4_d4_d8));
        let parts = &self.sheet.sections;
        let shop = self.sheet_shop.read(cx).value().trim().to_string();
        let signers = self.signers(cx).len();
        let title = |text: &'static str| {
            div()
                .text_size(px(8.))
                .line_height(px(10.))
                .font_weight(FontWeight::BOLD)
                .child(text)
        };
        // As many cells as the sheet has columns.
        let cells = self
            .sheet
            .tool_columns
            .len()
            .clamp(1, ToolColumn::ALL.len());
        let row = move |cells: usize, icon: bool| {
            h_flex()
                .gap(px(3.))
                .when(icon, |d| {
                    d.child(div().size(px(5.)).flex_none().rounded_sm().bg(ink))
                })
                .children((0..cells).map(move |_| div().flex_1().h(px(3.)).rounded_sm().bg(faint)))
        };
        v_flex()
            .w(px(190.))
            .h(px(269.))
            .flex_none()
            .p(px(12.))
            .gap(px(7.))
            .rounded_sm()
            .border_1()
            .border_color(cx.theme().border)
            .bg(white())
            .text_color(ink)
            .child(
                v_flex()
                    .gap(px(2.))
                    .when(!shop.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(8.))
                                .line_height(px(10.))
                                .truncate()
                                .child(shop),
                        )
                    })
                    .child(div().w(px(90.)).h(px(5.)).rounded_sm().bg(ink)),
            )
            .when(parts.summary || parts.setups || parts.picture, |d| {
                d.child(page_facts(*parts, ink, faint))
            })
            .when(parts.tools, |d| {
                d.child(
                    v_flex()
                        .gap(px(4.))
                        .child(title("Tools"))
                        .children((0..4).map(|_| row(cells, parts.icons))),
                )
            })
            .when(parts.operations, |d| {
                d.child(
                    v_flex()
                        .gap(px(4.))
                        .child(title("Operations"))
                        .children((0..5).map(|_| row(4, parts.icons))),
                )
            })
            .when(parts.notes, |d| {
                d.child(
                    v_flex()
                        .gap(px(7.))
                        .child(title("Notes"))
                        .children((0..2).map(|_| div().w_full().h(px(1.)).bg(faint))),
                )
            })
            .when(parts.signatures, |d| {
                d.child(
                    h_flex()
                        .mt_auto()
                        .gap(px(4.))
                        .children((0..signers).map(|_| {
                            div()
                                .flex_1()
                                .h(px(14.))
                                .rounded_sm()
                                .border_1()
                                .border_color(faint)
                        })),
                )
            })
    }

    pub(super) fn render_sheet(&self, cx: &mut Context<Self>) -> Div {
        v_flex()
            .gap_6()
            .child(
                Self::line("Heading").child(
                    h_flex()
                        .gap_2()
                        .child(
                            div()
                                .w(px(260.))
                                .child(Input::new(&self.sheet_shop).small()),
                        )
                        .child(
                            div()
                                .w(px(200.))
                                .child(Input::new(&self.sheet_title).small()),
                        ),
                ),
            )
            .child(self.render_contents(cx))
            .child(self.render_columns(cx))
            .child(self.render_target(cx))
            .child(
                Self::line("Try it")
                    .child(
                        h_flex().child(
                            Button::new("sheet-make")
                                .icon(Icon::new(IconName::ClipboardList))
                                .label("Make a sheet of the selected project")
                                .small()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let options = this.sheet_options(cx);
                                    cx.emit(MakeToolSheet(options));
                                })),
                        ),
                    )
                    .child(Self::note(
                        "Later: Ctrl+P, or a right click on a project. Ctrl+Shift+P leaves the \
                         operations out.",
                        cx,
                    )),
            )
            .child(self.render_template(cx))
    }

    /// The parts of the sheet, and the page they make.
    fn render_contents(&self, cx: &mut Context<Self>) -> Line {
        let s = &self.sheet;
        let parts: [(&str, &str, bool, Flag); 8] = [
            (
                "summary",
                "Machine, material, sizes, cycle time",
                s.sections.summary,
                |o| &mut o.sections.summary,
            ),
            ("setups", "Names of the setups", s.sections.setups, |o| {
                &mut o.sections.setups
            }),
            ("picture", "Picture of the part", s.sections.picture, |o| {
                &mut o.sections.picture
            }),
            ("tools", "Tools", s.sections.tools, |o| {
                &mut o.sections.tools
            }),
            (
                "operations",
                "Operations, by setup",
                s.sections.operations,
                |o| &mut o.sections.operations,
            ),
            (
                "icons",
                "Small drawings of the tools",
                s.sections.icons,
                |o| &mut o.sections.icons,
            ),
            ("notes", "Lines for notes", s.sections.notes, |o| {
                &mut o.sections.notes
            }),
            ("signatures", "Boxes to sign", s.sections.signatures, |o| {
                &mut o.sections.signatures
            }),
        ];
        let parts: Vec<Div> = parts
            .into_iter()
            .map(|(key, label, on, flag)| {
                Self::check(
                    format!("sheet-{key}"),
                    label,
                    on,
                    None,
                    move |this, on| *flag(&mut this.sheet) = on,
                    cx,
                )
            })
            .collect();
        Self::line("Contents").child(
            h_flex()
                .items_start()
                .gap_6()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .children(parts)
                        .when(s.sections.signatures, |d| {
                            d.child(div().pl_6().child(Input::new(&self.sheet_signers).small()))
                        }),
                )
                .child(self.render_page(cx)),
        )
    }

    /// What the table of tools shows.
    fn render_columns(&self, cx: &mut Context<Self>) -> Line {
        let s = &self.sheet;
        let columns: Vec<Div> = ToolColumn::ALL
            .iter()
            .map(|&column| {
                div().w(px(220.)).child(Self::check(
                    format!("sheet-col-{}", column.key()),
                    column.description(),
                    s.tool_columns.contains(&column),
                    None,
                    move |this, on| {
                        this.sheet.set_column(column, on);
                    },
                    cx,
                ))
            })
            .collect();
        Self::line("Tool columns")
            .child(h_flex().flex_wrap().gap_y_2().children(columns))
            .child(Self::note(
                "A column that is empty for every tool is left out of the sheet.",
                cx,
            ))
            .child(Self::check(
                "sheet-used-only",
                "Only tools the operations use",
                s.used_tools_only,
                None,
                |this, on| this.sheet.used_tools_only = on,
                cx,
            ))
    }

    /// Where sheets go, and as what.
    fn render_target(&self, cx: &mut Context<Self>) -> Line {
        let browser = self
            .sheet_browser
            .as_ref()
            .and_then(|b| b.file_stem())
            .map(|b| b.to_string_lossy().to_lowercase());
        let how = match browser.as_deref() {
            Some("msedge") => "PDF, A4 portrait. Microsoft Edge prints it in the background.",
            Some(_) => "PDF, A4 portrait. Google Chrome prints it in the background.",
            None => {
                "Neither Microsoft Edge nor Chrome is installed, so sheets are saved as HTML \
                 pages, which any browser prints."
            }
        };
        Self::line("Save in")
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.sheet_folder).small()))
                    .child(
                        Button::new("sheet-folder-browse")
                            .label("Browse…")
                            .small()
                            .on_click(cx.listener(|this, _, window, cx| {
                                browse(true, this.sheet_folder.clone(), window, cx);
                            })),
                    ),
            )
            .child(Self::note(how, cx))
            .child(Self::check(
                "sheet-open-after",
                "Open the sheet once it is made",
                self.sheet.open_after,
                None,
                |this, on| this.sheet.open_after = on,
                cx,
            ))
    }

    /// A template of the shop's own.
    fn render_template(&self, cx: &mut Context<Self>) -> Line {
        Self::line("")
            .child(self.fold_button(Fold::Template, "Your own template", cx))
            .when(self.is_open(Fold::Template), |d| {
                d.child(Self::note(
                    "To change the layout, the wording or add a logo, edit a copy of the \
                     built-in template: an HTML page. docs/tool-sheet-template.md lists \
                     what it can show.",
                    cx,
                ))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .child(Input::new(&self.sheet_template).small()),
                        )
                        .child(
                            Button::new("sheet-template-browse")
                                .label("Browse…")
                                .small()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let input = this.sheet_template.clone();
                                    browse(false, input, window, cx);
                                })),
                        ),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("sheet-template-copy")
                                .label("Edit a copy…")
                                .small()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.edit_template_copy(window, cx);
                                })),
                        )
                        .child(
                            Button::new("sheet-template-builtin")
                                .label("Back to the built-in one")
                                .small()
                                .ghost()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.sheet_template
                                        .update(cx, |i, cx| i.set_value("", window, cx));
                                    cx.notify();
                                })),
                        ),
                )
            })
    }
}
