//! 3D preview of a project's target STL.
//!
//! The mesh is read and parsed in the background; frames are rendered on the
//! CPU by `cam-mesh` during prepaint, cached by view and size, and painted as
//! an image. While dragging, frames are rendered at one pixel per logical
//! pixel to keep rotation fluid; the sharp frame follows on release.
//!
//! Everything about the model sits on the view itself: how it is drawn and
//! the reset in the top corners, its size along the bottom.

use std::path::PathBuf;
use std::sync::Arc;

use cam_adapters::ADAPTERS;
use cam_mesh::{Mesh, Palette, Style, View};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonGroup, ButtonVariants};
use gpui_kit::component::{ActiveTheme, Icon, Sizable, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, AppContext, Context, Corners, Div, EventEmitter, FontWeight, Hsla, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels,
    Point, Render, RenderImage, ScrollEvent, SharedString, Size, Stateful, Styled, Task, Window,
    canvas, div, px,
};

use crate::ui::Segment;

/// The user asked to hide the 3D view.
pub struct HidePreview;

enum State {
    Empty,
    Loading,
    Ready(Arc<Mesh>),
    Failed(SharedString),
}

/// What a cached frame was rendered for.
#[derive(Clone, Copy, PartialEq)]
struct FrameKey {
    view: View,
    width: u32,
    height: u32,
    dark: bool,
}

pub struct Preview {
    state: State,
    /// Of the model: `mm` or `inch`; empty when not known (an STL has none).
    units: String,
    view: View,
    frame: Option<(FrameKey, Arc<RenderImage>)>,
    /// Images replaced since the last paint, removed from the sprite atlas there.
    retired: Vec<Arc<RenderImage>>,
    drag: Option<Point<Pixels>>,
    /// Ignores loads that finish after another project was selected.
    generation: u64,
    loading: Option<Task<()>>,
}

impl Preview {
    pub fn new() -> Self {
        Preview {
            state: State::Empty,
            units: String::new(),
            view: View::default(),
            frame: None,
            retired: Vec::new(),
            drag: None,
            generation: 0,
            loading: None,
        }
    }

    /// Show the STL `rel` of the project at `project`, which is in `units`, or
    /// nothing.
    pub fn load(
        &mut self,
        source: Option<(PathBuf, String)>,
        units: String,
        cx: &mut Context<Self>,
    ) {
        self.generation += 1;
        self.units = units;
        let generation = self.generation;
        self.retired
            .extend(self.frame.take().map(|(_, image)| image));
        self.view.reset();
        let Some((project, rel)) = source else {
            self.state = State::Empty;
            self.loading = None;
            cx.notify();
            return;
        };
        self.state = State::Loading;
        let parse = cx.background_spawn(async move {
            let bytes = ADAPTERS
                .read_file(&project, &rel)
                .map_err(|e| e.to_string())?;
            Mesh::from_stl(&bytes).map_err(|e| e.to_string())
        });
        self.loading = Some(cx.spawn(async move |this, cx| {
            let result = parse.await;
            let _ = this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.state = match result {
                        Ok(mesh) => State::Ready(Arc::new(mesh)),
                        Err(e) => State::Failed(e.into()),
                    };
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    #[cfg(debug_assertions)]
    pub fn is_ready(&self) -> bool {
        matches!(self.state, State::Ready(_))
    }

    #[cfg(debug_assertions)]
    pub fn view_mut(&mut self) -> &mut View {
        &mut self.view
    }

    /// The image for the current view at `size`, rendering it when needed.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the pixels of a screen and the 256 steps of a colour"
    )]
    fn frame(
        &mut self,
        size: Size<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Arc<RenderImage>> {
        for image in self.retired.drain(..) {
            let _ = window.drop_image(image);
        }
        let State::Ready(mesh) = &self.state else {
            return None;
        };
        let scale = if self.drag.is_some() {
            1.0
        } else {
            window.scale_factor()
        };
        let width = (size.width.as_f32() * scale).round() as u32;
        let height = (size.height.as_f32() * scale).round() as u32;
        if width < 8 || height < 8 {
            return None;
        }
        let theme = cx.theme();
        let key = FrameKey {
            view: self.view,
            width,
            height,
            dark: theme.is_dark(),
        };
        if let Some((cached, image)) = &self.frame
            && *cached == key
        {
            return Some(Arc::clone(image));
        }
        let rgb = |c: Hsla| {
            let c = c.to_rgb();
            [c.r, c.g, c.b].map(|v| (v * 255.0).round() as u8)
        };
        let palette = Palette {
            wire: rgb(theme.foreground),
            ..Palette::default()
        };
        let frame = cam_mesh::render(mesh, &self.view, &palette, width, height);
        // GPUI images hold BGRA pixels in an `RgbaImage` container.
        let buffer = image::RgbaImage::from_raw(width, height, frame.bgra)?;
        let image = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
        if let Some((_, old)) = self.frame.replace((key, Arc::clone(&image))) {
            let _ = window.drop_image(old);
        }
        Some(image)
    }

    fn set_style(&mut self, style: Style, cx: &mut Context<Self>) {
        self.view.style = style;
        cx.notify();
    }

    /// A group of controls laid over the view: presses on it do not turn
    /// the model.
    fn overlay(id: &'static str, cx: &App) -> Stateful<Div> {
        h_flex()
            .id(id)
            .absolute()
            .gap_1()
            .p_0p5()
            .rounded_md()
            .bg(cx.theme().background.opacity(0.85))
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
    }

    /// The controls and facts laid over the view.
    fn render_overlays(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let ready = matches!(self.state, State::Ready(_));
        let wireframe = self.view.style == Style::Wireframe;
        let muted = cx.theme().muted_foreground;
        let size = match &self.state {
            State::Ready(mesh) => {
                let [x, y, z] = mesh.size();
                Some((
                    format!("{x:.1} × {y:.1} × {z:.1} {}", self.units)
                        .trim_end()
                        .to_string(),
                    format!("{} triangles", mesh.triangle_count()),
                ))
            }
            _ => None,
        };
        div()
            .absolute()
            .inset_0()
            .when(ready, |d| {
                d.child(
                    Self::overlay("preview-style-bar", cx)
                        .top_2()
                        .left_2()
                        .child(
                            ButtonGroup::new("preview-style")
                                .xsmall()
                                .child(Button::new("shaded").label("Shaded").segment(!wireframe))
                                .child(
                                    Button::new("wireframe")
                                        .label("Wireframe")
                                        .segment(wireframe),
                                )
                                .on_click(cx.listener(|this, clicked: &Vec<usize>, _, cx| {
                                    let style = if clicked.contains(&1) {
                                        Style::Wireframe
                                    } else {
                                        Style::Shaded
                                    };
                                    this.set_style(style, cx);
                                })),
                        ),
                )
            })
            .child(
                Self::overlay("preview-view-bar", cx)
                    .top_2()
                    .right_2()
                    .when(ready, |bar| {
                        bar.child(
                            Button::new("reset-view")
                                .icon(Icon::new(IconName::RotateCcw))
                                .ghost()
                                .xsmall()
                                .tooltip("Reset view")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.view.reset();
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        Button::new("hide-preview")
                            .icon(Icon::new(IconName::EyeOff))
                            .ghost()
                            .xsmall()
                            .tooltip("Hide the 3D view (the tables get its room)")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(HidePreview))),
                    ),
            )
            .when_some(size, |d, (size, triangles)| {
                d.child(
                    Self::overlay("preview-size", cx)
                        .bottom_2()
                        .left_2()
                        .px_1p5()
                        .gap_2()
                        .text_xs()
                        .child(div().font_weight(FontWeight::MEDIUM).child(size))
                        .child(div().text_color(muted).child(triangles)),
                )
                .child(
                    div()
                        .absolute()
                        .bottom_2()
                        .right_2()
                        .text_xs()
                        .text_color(muted)
                        .child("Drag to turn · wheel to zoom"),
                )
            })
    }
}

impl EventEmitter<HidePreview> for Preview {}

impl Render for Preview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let message: Option<SharedString> = match &self.state {
            State::Empty => Some("No target STL in this project".into()),
            State::Loading => Some("Loading model…".into()),
            State::Failed(e) => Some(format!("Cannot show the model: {e}").into()),
            State::Ready(_) => None,
        };
        let entity = cx.entity();
        let surface = div()
            .id("preview-surface")
            .relative()
            .flex_1()
            .min_h(px(120.))
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().secondary)
            .overflow_hidden()
            .map(|d| {
                if self.drag.is_some() {
                    d.cursor_grabbing()
                } else {
                    d.cursor_grab()
                }
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    this.drag = Some(e.position);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if let Some(from) = this.drag
                    && e.pressed_button == Some(MouseButton::Left)
                {
                    let d = e.position - from;
                    this.view.orbit(d.x.as_f32(), d.y.as_f32());
                    this.drag = Some(e.position);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.drag = None;
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.drag = None;
                    cx.notify();
                }),
            )
            .on_scroll(cx.listener(|this, e: &ScrollEvent, window, cx| {
                let dy = e.delta.pixel_delta(window.line_height()).y.as_f32();
                this.view.zoom_by((dy * 0.002).exp());
                cx.notify();
            }))
            .child(
                canvas(
                    move |bounds, window, cx| {
                        entity.update(cx, |this, cx| this.frame(bounds.size, window, cx))
                    },
                    |bounds, image, window, _| {
                        if let Some(image) = image {
                            let _ = window.paint_image(
                                bounds,
                                bounds,
                                Corners::default(),
                                image,
                                0,
                                false,
                            );
                        }
                    },
                )
                .size_full(),
            )
            .when_some(message, |d, message| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .p_4()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(message),
                )
            })
            .child(self.render_overlays(cx));
        v_flex().size_full().child(surface)
    }
}
