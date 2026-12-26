//! Folders: where the projects are, and when they are looked for.

use cam_adapters::ADAPTERS;
use cam_core::scan::is_excluded;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme, Icon, Sizable, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, Context, Div, Entity, ParentElement, PathPromptOptions, SharedString, Styled, Window, div,
    px,
};

use super::view::{Fold, SettingsView};
use crate::ui::{Line, chip};

const EXCLUDE_SUGGESTIONS: [&str; 5] = ["*backup*", "*old*", "~*", "*archive*", "_*"];

fn add_root_folders(window: &mut Window, cx: &mut Context<SettingsView>) {
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: true,
        prompt: Some("Add".into()),
    });
    cx.spawn_in(window, async move |this, cx| {
        let Ok(Ok(Some(paths))) = picked.await else {
            return;
        };
        let _ = this.update(cx, |this, cx| {
            for path in paths {
                let path = path.display().to_string();
                if !this.roots.contains(&path) {
                    this.roots.push(path);
                }
            }
            cx.notify();
        });
    })
    .detach();
}

impl SettingsView {
    pub fn add_exclusion(&mut self, pattern: &str, cx: &mut Context<Self>) {
        let pattern = pattern.trim();
        if !pattern.is_empty() && !self.exclude.iter().any(|p| p.eq_ignore_ascii_case(pattern)) {
            self.exclude.push(pattern.to_string());
            cx.notify();
        }
    }

    pub(super) fn add_typed_exclusion(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.exclude_input.read(cx).value().to_string();
        self.add_exclusion(&text, cx);
        self.exclude_input
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    fn render_roots(&self, cx: &mut Context<Self>) -> Div {
        let muted = cx.theme().muted_foreground;
        v_flex()
            .gap_1()
            .children(self.roots.iter().enumerate().map(|(ix, root)| {
                h_flex()
                    .gap_2()
                    .pl_2()
                    .pr_1()
                    .py_1()
                    .rounded_md()
                    .bg(cx.theme().secondary)
                    .child(Icon::new(IconName::Folder).small().text_color(muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .child(root.clone()),
                    )
                    .child(
                        Button::new(("remove-root", ix))
                            .icon(Icon::new(IconName::X))
                            .ghost()
                            .xsmall()
                            .tooltip("Stop searching here (projects already found stay)")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.roots.remove(ix);
                                cx.notify();
                            })),
                    )
            }))
    }

    fn render_exclusions(&self, cx: &mut Context<Self>) -> Div {
        let chips = self.exclude.iter().enumerate().map(|(ix, pattern)| {
            let remove = Button::new(("remove-exclude", ix))
                .icon(Icon::new(IconName::X))
                .ghost()
                .xsmall()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.exclude.remove(ix);
                    cx.notify();
                }));
            chip(pattern.clone(), remove, cx)
        });
        let chips: Vec<Div> = chips.collect();
        let suggestions: Vec<Button> = EXCLUDE_SUGGESTIONS
            .iter()
            .copied()
            .filter(|s| !self.exclude.iter().any(|e| e.eq_ignore_ascii_case(s)))
            .map(|s| {
                Button::new(SharedString::from(format!("suggest-{s}")))
                    .label(s)
                    .ghost()
                    .xsmall()
                    .on_click(cx.listener(move |this, _, _, cx| this.add_exclusion(s, cx)))
            })
            .collect();
        let paths = self.indexed_paths();
        let skipped = paths
            .iter()
            .filter(|p| is_excluded(p, &self.exclude))
            .count();
        v_flex()
            .gap_2()
            .when(!chips.is_empty(), |d| {
                d.child(h_flex().flex_wrap().gap_2().children(chips))
            })
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .w(px(220.))
                            .child(Input::new(&self.exclude_input).small()),
                    )
                    .child(Button::new("add-exclude").label("Add").small().on_click(
                        cx.listener(|this, _, window, cx| this.add_typed_exclusion(window, cx)),
                    ))
                    .children(suggestions),
            )
            .child(Self::note(
                "Folders and files with these names. * stands for any text, ? for one character.",
                cx,
            ))
            .when(!self.exclude.is_empty() && !paths.is_empty(), |d| {
                d.child(Self::note(
                    format!("Skips {skipped} of the {} projects found.", paths.len()),
                    cx,
                ))
            })
    }

    /// Which files and folders are projects.
    fn render_kinds(&self, cx: &mut Context<Self>) -> Line {
        Self::line("Look for")
            .child(Self::check(
                "scan-archives",
                format!(
                    "Compressed projects ({})",
                    ADAPTERS.file_extensions().join(", ")
                ),
                self.archives,
                None,
                |this, on| this.archives = on,
                cx,
            ))
            .child(Self::check(
                "scan-folders",
                "Project folders",
                self.folders,
                None,
                |this, on| this.folders = on,
                cx,
            ))
            .child(
                h_flex()
                    .gap_3()
                    .child(div().text_sm().child("Other files"))
                    .child(div().w(px(260.)).child(Input::new(&self.files).small())),
            )
            .child(Self::note(
                "Extensions. Every such file is a project: an NC program, a drawing, a \
                 model, whatever your jobs are. Files in the folder of a CAM project \
                 stay part of it.",
                cx,
            ))
    }

    /// When to look for changes.
    fn render_updates(&self, cx: &mut Context<Self>) -> Line {
        Self::line("Keep up to date")
            .child(Self::check(
                "scan-startup",
                "Scan when CAM-workshop starts",
                self.on_startup,
                None,
                |this, on| this.on_startup = on,
                cx,
            ))
            .child(Self::check(
                "scan-watch",
                "Scan when files change",
                self.watch,
                Some("A few seconds after a project is saved, copied, renamed or deleted."),
                |this, on| this.watch = on,
                cx,
            ))
            .child(Self::check(
                "scan-prune",
                "Remove projects that are gone or skipped",
                self.prune,
                Some(
                    "After a complete scan. Projects on a drive that cannot be reached \
                     stay.",
                ),
                |this, on| this.prune = on,
                cx,
            ))
    }

    /// How far and how fast to search.
    fn render_limits(&self, cx: &mut Context<Self>) -> Line {
        let number = |input: &Entity<InputState>, label: &'static str, note: String, cx: &App| {
            v_flex()
                .gap_1()
                .child(
                    h_flex()
                        .gap_3()
                        .child(div().w(px(110.)).child(Input::new(input).small()))
                        .child(div().text_sm().child(label)),
                )
                .child(Self::note(note, cx))
        };
        let cores = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
        Self::line("")
            .child(self.fold_button(Fold::Scanning, "Large archives and slow drives", cx))
            .when(self.is_open(Fold::Scanning), |d| {
                d.child(number(
                    &self.max_depth,
                    "Levels to search",
                    "How deep below a folder projects are looked for. Empty: all the way \
                     down."
                        .into(),
                    cx,
                ))
                .child(number(
                    &self.threads,
                    "Projects read at once",
                    format!(
                        "Empty: {cores}, one per processor core. On a slow network drive \
                         try 2 to 4."
                    ),
                    cx,
                ))
            })
    }

    pub(super) fn render_folders(&self, cx: &mut Context<Self>) -> Div {
        v_flex()
            .gap_6()
            .child(
                Self::line("Search in")
                    .child(self.render_roots(cx))
                    .when(self.roots.is_empty(), |d| {
                        d.child(Self::note(
                            "Add the folders that hold your jobs. Everything below them is \
                             searched.",
                            cx,
                        ))
                    })
                    .child(
                        h_flex().child(
                            Button::new("add-root")
                                .icon(Icon::new(IconName::FolderPlus))
                                .label("Add folder…")
                                .small()
                                .map(|b| {
                                    if self.roots.is_empty() {
                                        b.primary()
                                    } else {
                                        b
                                    }
                                })
                                .on_click(cx.listener(|_, _, window, cx| {
                                    add_root_folders(window, cx);
                                })),
                        ),
                    ),
            )
            .child(self.render_kinds(cx))
            .child(Self::line("Skip").child(self.render_exclusions(cx)))
            .child(self.render_updates(cx))
            .child(self.render_limits(cx))
    }
}
