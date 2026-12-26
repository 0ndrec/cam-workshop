//! Triangle meshes of simple machined parts, without a CAD kernel: plates with
//! holes and pockets, turned bodies, and what is put together from them.

use std::f64::consts::{PI, TAU};

pub type Point2 = [f64; 2];
pub type Point3 = [f64; 3];
/// A closed outline, counter-clockwise.
pub type Loop = Vec<Point2>;

/// A surface of triangles, counter-clockwise seen from outside.
#[derive(Debug, Default, Clone)]
pub struct Mesh {
    triangles: Vec<[Point3; 3]>,
}

impl Mesh {
    fn quad(&mut self, [a, b, c, d]: [Point3; 4]) {
        self.triangles.extend([[a, b, c], [a, c, d]]);
    }

    /// A flat face at the height `z`, with `holes`.
    pub fn cap(&mut self, outline: &[Point2], holes: &[Loop], z: f64, up: bool) {
        for [a, b, c] in triangulate(outline, holes) {
            let [a, b, c] = [a, b, c].map(|[x, y]| [x, y, z]);
            self.triangles.push(if up { [a, b, c] } else { [a, c, b] });
        }
    }

    /// The wall between two outlines of as many points; it looks away from
    /// the material inside them, or into a hole.
    pub fn wall(
        &mut self,
        (lower, z0): (&[Point2], f64),
        (upper, z1): (&[Point2], f64),
        out: bool,
    ) {
        assert_eq!(lower.len(), upper.len(), "outlines of a wall match");
        let at = |[x, y]: Point2, z| [x, y, z];
        for i in 0..lower.len() {
            let next = (i + 1) % lower.len();
            let (here, there) = (at(lower[i], z0), at(lower[next], z0));
            let (above, beyond) = (at(upper[i], z1), at(upper[next], z1));
            self.quad(if out {
                [here, there, beyond, above]
            } else {
                [there, here, above, beyond]
            });
        }
    }

    pub fn add(&mut self, other: Mesh) {
        self.triangles.extend(other.triangles);
    }

    /// Every point moved by `place`, which must not mirror.
    pub fn placed(mut self, place: impl Fn(Point3) -> Point3) -> Mesh {
        for triangle in &mut self.triangles {
            *triangle = triangle.map(&place);
        }
        self
    }

    /// A turned body: `profile` holds radius and height, counter-clockwise.
    pub fn turned(profile: &[Point2], segments: u32) -> Mesh {
        let mut mesh = Mesh::default();
        let at = |[r, z]: Point2, i: u32| {
            let (sin, cos) = (TAU * f64::from(i % segments) / f64::from(segments)).sin_cos();
            [r * cos, r * sin, z]
        };
        for i in 0..segments {
            for (k, p) in profile.iter().enumerate() {
                let q = profile[(k + 1) % profile.len()];
                mesh.quad([at(*p, i), at(*p, i + 1), at(q, i + 1), at(q, i)]);
            }
        }
        mesh
    }

    /// The surface through a grid of points, one row after the other.
    pub fn sheet(&mut self, rows: &[Vec<Point3>]) {
        for pair in rows.windows(2) {
            for i in 1..pair[0].len() {
                self.quad([pair[0][i - 1], pair[0][i], pair[1][i], pair[1][i - 1]]);
            }
        }
    }

    /// Lowest and highest corner.
    pub fn bounds(&self) -> [Point3; 2] {
        let mut bounds = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
        for point in self.triangles.iter().flatten() {
            for axis in 0..3 {
                bounds[0][axis] = bounds[0][axis].min(point[axis]);
                bounds[1][axis] = bounds[1][axis].max(point[axis]);
            }
        }
        bounds
    }

    /// The mesh as a binary STL file.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "STL files hold single precision"
    )]
    pub fn to_stl(&self) -> Vec<u8> {
        let mut stl = vec![0; 80];
        let count = u32::try_from(self.triangles.len()).expect("a few thousand triangles");
        stl.extend(count.to_le_bytes());
        for triangle in &self.triangles {
            // The normal: readers work it out from the points.
            stl.extend([0; 12]);
            for value in triangle.iter().flatten() {
                stl.extend((*value as f32).to_le_bytes());
            }
            stl.extend([0; 2]);
        }
        stl
    }
}

/// A recess of a [`Plate`]: a pocket, a blind hole, a counterbore.
#[derive(Debug, Clone)]
pub struct Pocket {
    pub outline: Loop,
    pub depth: f64,
    /// Holes from its floor through the plate.
    pub holes: Vec<Loop>,
}

/// A plate with a chamfer along its upper edge.
pub struct Plate<'a> {
    /// Its outline, so much smaller.
    pub outline: &'a dyn Fn(f64) -> Loop,
    pub bottom: f64,
    pub top: f64,
    pub chamfer: f64,
    pub holes: Vec<Loop>,
    pub pockets: Vec<Pocket>,
}

impl Plate<'_> {
    pub fn mesh(&self) -> Mesh {
        let mut mesh = Mesh::default();
        let (full, small) = ((self.outline)(0.0), (self.outline)(self.chamfer));
        let edge = self.top - self.chamfer;
        mesh.wall((&full, self.bottom), (&full, edge), true);
        if self.chamfer > 0.0 {
            mesh.wall((&full, edge), (&small, self.top), true);
        }
        let mut below = self.holes.clone();
        let mut above = self.holes.clone();
        for hole in &self.holes {
            mesh.wall((hole, self.bottom), (hole, self.top), false);
        }
        for pocket in &self.pockets {
            let floor = self.top - pocket.depth;
            mesh.wall((&pocket.outline, floor), (&pocket.outline, self.top), false);
            mesh.cap(&pocket.outline, &pocket.holes, floor, true);
            for hole in &pocket.holes {
                mesh.wall((hole, self.bottom), (hole, floor), false);
            }
            above.push(pocket.outline.clone());
            below.extend(pocket.holes.iter().cloned());
        }
        mesh.cap(&full, &below, self.bottom, false);
        mesh.cap(&small, &above, self.top, true);
        mesh
    }
}

/// A side of a [`block`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Top,
    Bottom,
    Front,
    Back,
    Left,
    Right,
}

/// A blind hole in a side: its centre from the middle of the side, its radius
/// and its depth.
pub type Port = (Side, Point2, f64, f64);

/// A block around the origin with holes in its sides.
pub fn block([length, width, height]: Point3, ports: &[Port]) -> Mesh {
    use Side::{Back, Bottom, Front, Left, Right, Top};
    let mut mesh = Mesh::default();
    for side in [Top, Bottom, Front, Back, Left, Right] {
        let (across, up) = match side {
            Top | Bottom => (length, width),
            Front | Back => (length, height),
            Left | Right => (width, height),
        };
        let holes: Vec<(Loop, f64)> = ports
            .iter()
            .filter(|port| port.0 == side)
            .map(|&(_, centre, radius, depth)| (circle(centre, radius, 32), depth))
            .collect();
        let mut face = Mesh::default();
        let outlines: Vec<Loop> = holes.iter().map(|(hole, _)| hole.clone()).collect();
        face.cap(&rounded(across, up, 0.0, 0.0), &outlines, 0.0, true);
        for (hole, depth) in &holes {
            face.wall((hole, -depth), (hole, 0.0), false);
            face.cap(hole, &[], -depth, true);
        }
        mesh.add(face.placed(|[a, b, n]| match side {
            Top => [a, b, height / 2.0 + n],
            Bottom => [a, -b, -height / 2.0 - n],
            Front => [a, -width / 2.0 - n, b],
            Back => [-a, width / 2.0 + n, b],
            Left => [-length / 2.0 - n, -a, b],
            Right => [length / 2.0 + n, a, b],
        }));
    }
    mesh
}

pub fn circle([x, y]: Point2, radius: f64, segments: u32) -> Loop {
    (0..segments)
        .map(|i| {
            let (sin, cos) = (TAU * f64::from(i) / f64::from(segments)).sin_cos();
            [x + radius * cos, y + radius * sin]
        })
        .collect()
}

/// `count` circles on a pitch circle around the origin.
pub fn bolt_circle(pitch: f64, radius: f64, count: u32) -> Vec<Loop> {
    (0..count)
        .map(|i| {
            let (sin, cos) = (TAU * (f64::from(i) + 0.5) / f64::from(count)).sin_cos();
            circle([pitch * cos, pitch * sin], radius, 24)
        })
        .collect()
}

/// A rectangle around the origin with rounded corners, `inset` smaller on
/// every side.
pub fn rounded(x: f64, y: f64, radius: f64, inset: f64) -> Loop {
    let (hx, hy, r) = (x / 2.0 - inset, y / 2.0 - inset, (radius - inset).max(0.0));
    if radius <= 0.0 {
        return vec![[-hx, -hy], [hx, -hy], [hx, hy], [-hx, hy]];
    }
    corners(
        [
            [hx - r, r - hy],
            [hx - r, hy - r],
            [r - hx, hy - r],
            [r - hx, r - hy],
        ],
        r,
    )
}

/// Quarter circles around four centres, starting at the lower right one.
fn corners(centres: [Point2; 4], r: f64) -> Loop {
    const STEPS: u32 = 8;
    let mut outline = Loop::new();
    for (k, [x, y]) in (0..).zip(centres) {
        for i in 0..=STEPS {
            let angle = (f64::from(k) - 1.0 + f64::from(i) / f64::from(STEPS)) * PI / 2.0;
            outline.push([x + r * angle.cos(), y + r * angle.sin()]);
        }
    }
    outline
}

/// A slot along X.
pub fn slot([x, y]: Point2, length: f64, radius: f64) -> Loop {
    let h = length / 2.0;
    corners([[x + h, y], [x + h, y], [x - h, y], [x - h, y]], radius)
        .into_iter()
        .enumerate()
        // Two quarters share the point between them.
        .filter_map(|(i, p)| (i != 9 && i != 27).then_some(p))
        .collect()
}

/// A plate standing on its foot, as wide as `2 * radius`, round around the
/// bore at the height `height`.
pub fn arch(radius: f64, height: f64, inset: f64) -> Loop {
    let r = radius - inset;
    let mut outline = vec![[-r, inset], [r, inset]];
    outline.extend((0..=32).map(|i| {
        let (sin, cos) = (PI * f64::from(i) / 32.0).sin_cos();
        [r * cos, height + r * sin]
    }));
    outline
}

/// `at` turned so that what was up looks to the front.
pub fn standing([x, y, z]: Point3) -> Point3 {
    [x, -z, y]
}

fn cross(a: Point2, b: Point2, c: Point2) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn area(outline: &[Point2]) -> f64 {
    (0..outline.len())
        .map(|i| {
            let (a, b) = (outline[i], outline[(i + 1) % outline.len()]);
            (a[0] * b[1] - b[0] * a[1]) / 2.0
        })
        .sum()
}

fn same(a: Point2, b: Point2) -> bool {
    (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9
}

/// Whether two segments cross; touching ends do not count.
fn cross_over(a: Point2, b: Point2, c: Point2, d: Point2) -> bool {
    if same(a, c) || same(a, d) || same(b, c) || same(b, d) {
        return false;
    }
    cross(a, b, c) * cross(a, b, d) <= 0.0 && cross(c, d, a) * cross(c, d, b) <= 0.0
}

/// Triangles that fill `outline` without `holes`, by cutting off ears.
fn triangulate(outline: &[Point2], holes: &[Loop]) -> Vec<[Point2; 3]> {
    let mut ring = joined(outline, holes);
    let mut triangles = Vec::with_capacity(ring.len());
    while ring.len() > 3 {
        let n = ring.len();
        let corner = |i: usize| [ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]];
        let ear = (0..n).find(|&i| {
            let [a, b, c] = corner(i);
            cross(a, b, c) > 1e-9
                && !ring.iter().any(|&p| {
                    !(same(p, a) || same(p, b) || same(p, c))
                        && cross(a, b, p) >= 0.0
                        && cross(b, c, p) >= 0.0
                        && cross(c, a, p) >= 0.0
                })
        });
        // Without an ear, only points on one line are left to drop.
        let i = ear.unwrap_or_else(|| {
            let flat = |i: &usize| {
                let [a, b, c] = corner(*i);
                cross(a, b, c).abs()
            };
            (0..n)
                .min_by(|i, j| flat(i).total_cmp(&flat(j)))
                .expect("the ring has points")
        });
        triangles.push(corner(i));
        ring.remove(i);
    }
    triangles.push([ring[0], ring[1], ring[2]]);
    let filled: f64 = triangles.iter().map(|t| area(t)).sum();
    let wanted = area(outline) - holes.iter().map(|h| area(h)).sum::<f64>();
    assert!(
        (filled - wanted).abs() < 1e-3 * wanted.abs().max(1.0),
        "a face is filled whole: {filled} of {wanted}"
    );
    triangles
}

/// One ring around `outline` and `holes`: each hole is joined to what is
/// around it by a line there and back.
fn joined(outline: &[Point2], holes: &[Loop]) -> Loop {
    let mut ring = outline.to_vec();
    let mut left: Vec<Loop> = holes
        .iter()
        .map(|hole| hole.iter().rev().copied().collect())
        .collect();
    let right = |hole: &Loop| hole.iter().fold(f64::NEG_INFINITY, |x, p| x.max(p[0]));
    left.sort_by(|a, b| right(a).total_cmp(&right(b)));
    while let Some(hole) = left.pop() {
        let start = (0..hole.len())
            .max_by(|&i, &j| hole[i][0].total_cmp(&hole[j][0]))
            .expect("a hole has points");
        let from = hole[start];
        let mut order: Vec<usize> = (0..ring.len()).collect();
        let distance = |i: usize| (ring[i][0] - from[0]).hypot(ring[i][1] - from[1]);
        order.sort_by(|&i, &j| distance(i).total_cmp(&distance(j)));
        let free = |to: Point2| {
            [&ring, &hole].into_iter().chain(&left).all(|others| {
                (0..others.len())
                    .all(|i| !cross_over(from, to, others[i], others[(i + 1) % others.len()]))
            })
        };
        // Of a point the ring passes twice, the corner that opens to the hole.
        let opens = |i: usize| {
            let n = ring.len();
            let [a, b, c] = [ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]];
            if cross(a, b, c) >= 0.0 {
                cross(a, b, from) >= 0.0 && cross(b, c, from) >= 0.0
            } else {
                cross(a, b, from) >= 0.0 || cross(b, c, from) >= 0.0
            }
        };
        let to = order
            .into_iter()
            .find(|&i| opens(i) && free(ring[i]))
            .expect("a hole sees the ring around it");
        let around = (0..=hole.len()).map(|i| hole[(start + i) % hole.len()]);
        let bridge: Loop = around.chain([ring[to]]).collect();
        ring.splice(to + 1..=to, bridge);
    }
    ring
}
