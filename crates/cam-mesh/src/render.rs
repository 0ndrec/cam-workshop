//! Orthographic z-buffer rendering of a [`Mesh`] into a BGRA image.

#![expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "pixels are floats clamped to the image before they become indexes, and images are far \
              smaller than the 16 million pixels a side that f32 counts exactly"
)]

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, TAU};

use glam::{Mat3, Vec2, Vec3};

use crate::Mesh;

/// Radians of rotation per dragged pixel.
const ORBIT_SPEED: f32 = 0.01;
/// Barycentric tolerance, so pixel centres on a shared edge never fall
/// between its two triangles.
const INSIDE_EPS: f32 = -1e-5;

/// How a model is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Style {
    /// Flat-shaded faces with dark sharp edges and outlines.
    #[default]
    Shaded,
    /// Hidden-line drawing: visible sharp edges and outlines only.
    Wireframe,
}

/// Camera orientation and zoom. The model is always centred and, at zoom 1,
/// its bounding sphere fits the image.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// Turn around the model's Z axis; 0 looks at the front (from −Y).
    pub yaw: f32,
    /// Elevation of the camera; positive looks down on the top.
    pub pitch: f32,
    /// How much larger than at 1 the model is.
    pub zoom: f32,
    /// How it is drawn.
    pub style: Style,
}

impl Default for View {
    fn default() -> Self {
        Self::ISOMETRIC
    }
}

impl View {
    /// Front, right and top faces visible, as in CAD isometric views.
    pub const ISOMETRIC: View = View {
        yaw: -FRAC_PI_4,
        // atan(1/√2): the cube diagonal points at the viewer.
        pitch: 0.615_479_7,
        zoom: 1.0,
        style: Style::Shaded,
    };

    /// Turn by a mouse drag of `dx`, `dy` pixels.
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw = (self.yaw + dx * ORBIT_SPEED).rem_euclid(TAU);
        self.pitch = (self.pitch + dy * ORBIT_SPEED).clamp(-FRAC_PI_2, FRAC_PI_2);
    }

    /// Zoom in (`factor` above 1) or out, within sensible limits.
    pub fn zoom_by(&mut self, factor: f32) {
        self.zoom = (self.zoom * factor).clamp(0.2, 50.0);
    }

    /// Back to the isometric view, keeping the style.
    pub fn reset(&mut self) {
        *self = View {
            style: self.style,
            ..Self::ISOMETRIC
        };
    }

    /// World to view space: x right, y up, z toward the viewer.
    fn rotation(&self) -> Mat3 {
        // At yaw 0 and pitch 0: X right, Z up, looking along +Y.
        let front = Mat3::from_cols(Vec3::X, Vec3::NEG_Z, Vec3::Y);
        Mat3::from_rotation_x(self.pitch) * front * Mat3::from_rotation_z(self.yaw)
    }
}

/// Colours of a rendering (RGB).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    /// Faces that look at the light.
    pub surface: [u8; 3],
    /// Edges drawn over shaded faces.
    pub edge: [u8; 3],
    /// Lines of the wireframe style (drawn over the transparent background).
    pub wire: [u8; 3],
}

impl Default for Palette {
    fn default() -> Self {
        Palette {
            surface: [120, 150, 200],
            edge: [35, 45, 60],
            wire: [60, 70, 85],
        }
    }
}

/// A rendered image: BGRA rows, top to bottom; the background is transparent.
#[derive(Clone, PartialEq, Eq)]
pub struct Frame {
    /// Pixels in a row.
    pub width: u32,
    /// Rows.
    pub height: u32,
    /// Four bytes for every pixel.
    pub bgra: Vec<u8>,
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Frame({}x{})", self.width, self.height)
    }
}

impl Frame {
    /// BGRA of one pixel.
    ///
    /// # Panics
    ///
    /// If the pixel is outside the image.
    #[must_use]
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        std::array::from_fn(|channel| self.bgra[i + channel])
    }

    /// Pixels that are not background.
    #[must_use]
    pub fn drawn_pixels(&self) -> usize {
        self.bgra
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] != 0)
            .count()
    }
}

/// Maps model points to image space: pixel x, pixel y, depth (larger is nearer).
pub(crate) struct Projector {
    rotation: Mat3,
    center: Vec3,
    scale: f32,
    half: Vec2,
}

impl Projector {
    pub(crate) fn new(mesh: &Mesh, view: &View, width: u32, height: u32) -> Self {
        let fit = 0.95 * 0.5 * width.min(height) as f32 / mesh.radius;
        Projector {
            rotation: view.rotation(),
            center: mesh.center,
            scale: view.zoom * fit,
            half: Vec2::new(width as f32, height as f32) * 0.5,
        }
    }

    pub(crate) fn project(&self, p: Vec3) -> Vec3 {
        let v = self.rotation * (p - self.center);
        Vec3::new(
            self.half.x + v.x * self.scale,
            self.half.y - v.y * self.scale,
            v.z,
        )
    }

    /// View-space z of a direction (toward the viewer when positive).
    fn facing(&self, normal: Vec3) -> f32 {
        self.rotation.row(2).dot(normal)
    }

    /// Brightness of a face: a light from the upper left, slightly behind the
    /// viewer, so the three faces of an isometric view differ.
    fn light(&self, normal: Vec3) -> f32 {
        let light = Vec3::new(-0.45, 0.6, 1.0).normalize();
        0.3 + 0.7 * (self.rotation * normal).dot(light).abs()
    }
}

struct Target {
    width: usize,
    height: usize,
    depth: Vec<f32>,
    bgra: Vec<u8>,
}

impl Target {
    #[expect(clippy::many_single_char_names, reason = "the letters of the formulas")]
    fn fill(&mut self, [a, b, c]: [Vec3; 3], color: Option<[u8; 4]>) {
        let area = edge(a, b, c.truncate());
        // Degenerate on screen (edge-on), or not finite.
        if area.is_nan() || area.abs() <= 1e-12 {
            return;
        }
        let inv = 1.0 / area;
        let (lo, hi) = (a.min(b).min(c), a.max(b).max(c));
        let x0 = lo.x.floor().max(0.0) as usize;
        let y0 = lo.y.floor().max(0.0) as usize;
        let x1 = hi.x.ceil().min(self.width as f32 - 1.0);
        let y1 = hi.y.ceil().min(self.height as f32 - 1.0);
        if x1 < x0 as f32 || y1 < y0 as f32 {
            return;
        }
        let (x1, y1) = (x1 as usize, y1 as usize);
        // Barycentric weights step linearly along a row.
        let step = Vec3::new(-(c.y - b.y), -(a.y - c.y), -(b.y - a.y)) * inv;
        let depths = Vec3::new(a.z, b.z, c.z);
        for y in y0..=y1 {
            let p = Vec2::new(x0 as f32 + 0.5, y as f32 + 0.5);
            let mut w = Vec3::new(edge(b, c, p), edge(c, a, p), edge(a, b, p)) * inv;
            let row = y * self.width;
            for x in x0..=x1 {
                if w.min_element() >= INSIDE_EPS {
                    let z = w.dot(depths);
                    let i = row + x;
                    if z > self.depth[i] {
                        self.depth[i] = z;
                        if let Some(color) = color {
                            self.bgra[i * 4..i * 4 + 4].copy_from_slice(&color);
                        }
                    }
                }
                w += step;
            }
        }
    }

    /// Draw a depth-tested line; `bias` lets lines on visible faces through.
    #[expect(clippy::many_single_char_names, reason = "the letters of the formulas")]
    fn line(&mut self, a: Vec3, b: Vec3, bias: f32, color: [u8; 4]) {
        let Some((a, b)) = clip(a, b, self.width as f32, self.height as f32) else {
            return;
        };
        let d = b - a;
        let steps = d.x.abs().max(d.y.abs()).ceil().max(1.0);
        let inc = d / steps;
        let mut p = a;
        for _ in 0..=steps as usize {
            let (x, y) = (p.x.floor(), p.y.floor());
            if x >= 0.0 && y >= 0.0 && (x as usize) < self.width && (y as usize) < self.height {
                let i = y as usize * self.width + x as usize;
                if p.z >= self.depth[i] - bias {
                    self.bgra[i * 4..i * 4 + 4].copy_from_slice(&color);
                }
            }
            p += inc;
        }
    }
}

/// Twice the signed area of (a, b, p) in image space.
fn edge(a: Vec3, b: Vec3, p: Vec2) -> f32 {
    (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)
}

/// Clip a segment to the image rectangle (Liang–Barsky).
fn clip(a: Vec3, b: Vec3, width: f32, height: f32) -> Option<(Vec3, Vec3)> {
    let d = b - a;
    let (mut t0, mut t1) = (0.0_f32, 1.0_f32);
    for (p, q) in [
        (-d.x, a.x),
        (d.x, width - a.x),
        (-d.y, a.y),
        (d.y, height - a.y),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                t0 = t0.max(r);
            } else {
                t1 = t1.min(r);
            }
            if t0 > t1 {
                return None;
            }
        }
    }
    Some((a + d * t0, a + d * t1))
}

fn bgra(rgb: [u8; 3], light: f32) -> [u8; 4] {
    let c = |v: u8| (f32::from(v) * light).round().clamp(0.0, 255.0) as u8;
    [c(rgb[2]), c(rgb[1]), c(rgb[0]), 255]
}

/// Render `mesh` as seen from `view` into a `width` × `height` image.
#[must_use]
pub fn render(mesh: &Mesh, view: &View, palette: &Palette, width: u32, height: u32) -> Frame {
    let (w, h) = (width as usize, height as usize);
    let mut target = Target {
        width: w,
        height: h,
        depth: vec![f32::NEG_INFINITY; w * h],
        bgra: vec![0; w * h * 4],
    };
    if w > 0 && h > 0 {
        let proj = Projector::new(mesh, view, width, height);
        let shaded = view.style == Style::Shaded;
        for (tri, &n) in mesh.triangles.iter().zip(&mesh.normals) {
            // Two-sided: STL winding is not always consistent.
            let color = shaded.then(|| bgra(palette.surface, proj.light(n)));
            target.fill(tri.map(|v| proj.project(v)), color);
        }
        // About three pixels of depth, in model units.
        let bias = 3.0 / proj.scale;
        let color = bgra(if shaded { palette.edge } else { palette.wire }, 1.0);
        for &[a, b] in &mesh.feature_edges {
            target.line(proj.project(a), proj.project(b), bias, color);
        }
        for &([a, b], [n1, n2]) in &mesh.smooth_edges {
            if (proj.facing(n1) > 0.0) != (proj.facing(n2) > 0.0) {
                target.line(proj.project(a), proj.project(b), bias, color);
            }
        }
    }
    Frame {
        width,
        height,
        bgra: target.bgra,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stl::tests::cuboid;

    fn mesh() -> Mesh {
        Mesh::from_triangles(cuboid([-10.0, -6.0, -4.0], [10.0, 6.0, 4.0])).unwrap()
    }

    #[test]
    fn front_view_shows_the_front_face() {
        let mesh = mesh();
        let view = View {
            yaw: 0.0,
            pitch: 0.0,
            ..View::default()
        };
        let frame = render(&mesh, &view, &Palette::default(), 200, 100);
        assert_eq!(frame.bgra.len(), 200 * 100 * 4);
        let center = frame.pixel(100, 50);
        assert_eq!(center[3], 255);
        assert_ne!(center, [60, 45, 35, 255], "a face, not an edge");
        assert_eq!(frame.pixel(2, 2)[3], 0, "corners are background");
        // The 20 x 8 face fills the width proportionally to its diagonal fit.
        let row: Vec<bool> = (0..200).map(|x| frame.pixel(x, 50)[3] != 0).collect();
        let span = row.iter().filter(|d| **d).count();
        assert!((60..=110).contains(&span), "face width {span}px");
        // Outline drawn in the edge colour.
        let first = row.iter().position(|d| *d).unwrap() as u32;
        assert_eq!(frame.pixel(first, 50), [60, 45, 35, 255]);
    }

    #[test]
    fn isometric_view_shades_three_faces_differently() {
        let frame = render(&mesh(), &View::default(), &Palette::default(), 300, 300);
        let mut colors: Vec<[u8; 4]> = frame
            .bgra
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] != 0)
            .copied()
            .collect();
        colors.sort_unstable();
        colors.dedup();
        assert_eq!(
            colors.len(),
            4,
            "three face shades and the edge colour: {colors:?}"
        );
    }

    #[test]
    fn wireframe_hides_back_edges() {
        let mesh = mesh();
        let view = View {
            style: Style::Wireframe,
            ..View::default()
        };
        let frame = render(&mesh, &view, &Palette::default(), 300, 300);
        let proj = Projector::new(&mesh, &view, 300, 300);
        let at = |p: Vec3| {
            let s = proj.project(p);
            frame.pixel(s.x as u32, s.y as u32)
        };
        let wire = [85, 70, 60, 255];
        // Middle of a visible edge (top front) and of a hidden one (bottom back).
        assert_eq!(at(Vec3::new(0.0, -6.0, 4.0)), wire);
        assert_eq!(at(Vec3::new(0.0, 6.0, -4.0))[3], 0);
        // Faces are not filled.
        assert_eq!(at(Vec3::new(0.0, 0.0, 4.0))[3], 0);
    }

    #[test]
    fn view_controls() {
        let mut view = View::default();
        view.orbit(0.0, 1000.0);
        assert_eq!(view.pitch, FRAC_PI_2, "pitch stops at the top view");
        view.zoom_by(1e6);
        assert_eq!(view.zoom, 50.0);
        view.style = Style::Wireframe;
        view.reset();
        assert_eq!(
            view,
            View {
                style: Style::Wireframe,
                ..View::ISOMETRIC
            }
        );

        let mesh = mesh();
        let near = render(
            &mesh,
            &View {
                zoom: 1.0,
                ..View::default()
            },
            &Palette::default(),
            200,
            200,
        );
        let far = render(
            &mesh,
            &View {
                zoom: 0.5,
                ..View::default()
            },
            &Palette::default(),
            200,
            200,
        );
        assert!(far.drawn_pixels() * 3 < near.drawn_pixels());
        // Zoomed far in: lines are clipped, nothing hangs or panics.
        let close = render(
            &mesh,
            &View {
                zoom: 50.0,
                ..View::default()
            },
            &Palette::default(),
            200,
            200,
        );
        assert!(close.drawn_pixels() > 0);
        assert_eq!(
            render(&mesh, &View::default(), &Palette::default(), 0, 10)
                .bgra
                .len(),
            0
        );
    }

    #[test]
    fn clip_segments() {
        let (a, b) = clip(
            Vec3::new(-10.0, 5.0, 1.0),
            Vec3::new(30.0, 5.0, 3.0),
            20.0,
            10.0,
        )
        .unwrap();
        assert_eq!((a.x, b.x), (0.0, 20.0));
        assert_eq!((a.z, b.z), (1.5, 2.5));
        assert!(
            clip(
                Vec3::new(-10.0, -1.0, 0.0),
                Vec3::new(30.0, -1.0, 0.0),
                20.0,
                10.0
            )
            .is_none()
        );
    }
}
