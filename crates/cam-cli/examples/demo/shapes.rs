//! The finished parts of the demo projects.

use std::f64::consts::{FRAC_PI_2, TAU};

use crate::mesh::{
    Loop, Mesh, Plate, Pocket, Point2, Port, Side, arch, block, bolt_circle, circle, rounded, slot,
    standing,
};

/// A kind of part, with the sizes that tell its projects apart (mm).
#[derive(Debug, Clone, Copy)]
pub enum Shape {
    /// Outer diameter, bore, bolts.
    Flange(f64, f64, u32),
    /// Bore of the bearing.
    Housing(f64),
    /// Width of the bracket.
    Bracket(f64),
    /// Length of the block.
    Manifold(f64),
    /// Length and width.
    Cover(f64, f64),
    /// Outer diameter, blades.
    Impeller(f64, u32),
    /// Outer diameter, blades.
    Blisk(f64, u32),
    /// Teeth.
    Sprocket(u32),
    /// Width of the fork.
    Clevis(f64),
    /// Length, fins.
    HeatSink(f64, u32),
    /// Outer diameter.
    Ring(f64),
    /// Width of the jaws.
    Jaws(f64),
}

impl Shape {
    pub fn mesh(self) -> Mesh {
        match self {
            Shape::Flange(outer, bore, bolts) => flange(outer, bore, bolts),
            Shape::Housing(bore) => housing(bore),
            Shape::Bracket(width) => bracket(width),
            Shape::Manifold(length) => manifold(length),
            Shape::Cover(x, y) => cover(x, y),
            Shape::Impeller(outer, blades) => impeller(outer, blades),
            Shape::Blisk(outer, blades) => blisk(outer, blades),
            Shape::Sprocket(teeth) => sprocket(teeth),
            Shape::Clevis(width) => clevis(width),
            Shape::HeatSink(length, fins) => heat_sink(length, fins),
            Shape::Ring(outer) => ring(outer),
            Shape::Jaws(width) => jaws(width),
        }
    }
}

/// Four points, each way from the middle.
fn four(x: f64, y: f64) -> [Point2; 4] {
    [[x, y], [-x, y], [-x, -y], [x, -y]]
}

/// A hole through the plate with a counterbore.
fn counterbored(at: Point2, radius: f64, head: f64, depth: f64) -> Pocket {
    Pocket {
        outline: circle(at, head, 32),
        depth,
        holes: vec![circle(at, radius, 24)],
    }
}

fn blind(outline: Loop, depth: f64) -> Pocket {
    Pocket {
        outline,
        depth,
        holes: Vec::new(),
    }
}

fn flange(outer: f64, bore: f64, bolts: u32) -> Mesh {
    let (r, b) = (outer / 2.0, bore / 2.0);
    let hub = b + 9.0;
    let hole = circle([0.0; 2], b, 64);
    let mut holes = bolt_circle(r.midpoint(hub) + 1.0, r * 0.075, bolts);
    holes.push(hole.clone());
    let mut mesh = Plate {
        outline: &|inset| circle([0.0; 2], r - inset, 96),
        bottom: 0.0,
        top: 16.0,
        chamfer: 1.5,
        holes,
        pockets: Vec::new(),
    }
    .mesh();
    mesh.add(
        Plate {
            outline: &|inset| circle([0.0; 2], hub - inset, 64),
            bottom: 16.0,
            top: 40.0,
            chamfer: 2.0,
            holes: vec![hole],
            pockets: Vec::new(),
        }
        .mesh(),
    );
    mesh
}

fn housing(bore: f64) -> Mesh {
    let (r, length) = (bore / 2.0 + 14.0, bore * 2.0 + 74.0);
    let height = r + 14.0;
    let feet = four(length / 2.0 - 15.0, 0.0);
    let mut mesh = Plate {
        outline: &|inset| rounded(length, 52.0, 8.0, inset),
        bottom: 0.0,
        top: 18.0,
        chamfer: 1.5,
        holes: Vec::new(),
        pockets: [feet[0], feet[1]]
            .map(|at| counterbored(at, 5.5, 9.0, 6.0))
            .into(),
    }
    .mesh();
    let mut pockets: Vec<Pocket> = (0..6)
        .map(|i| {
            let (sin, cos) = (TAU * f64::from(i) / 6.0).sin_cos();
            let pitch = bore / 2.0 + 7.0;
            blind(circle([pitch * cos, height + pitch * sin], 2.5, 20), 12.0)
        })
        .collect();
    pockets.push(Pocket {
        outline: circle([0.0, height], bore / 2.0, 72),
        depth: 16.0,
        holes: vec![circle([0.0, height], bore / 2.0 - 5.0, 72)],
    });
    let upright = Plate {
        outline: &|inset| arch(r, height, inset),
        bottom: -20.0,
        top: 20.0,
        chamfer: 1.5,
        holes: Vec::new(),
        pockets,
    };
    mesh.add(upright.mesh().placed(standing));
    mesh
}

fn bracket(width: f64) -> Mesh {
    let hw = width / 2.0;
    let mut mesh = Plate {
        outline: &|inset| rounded(width, 70.0, 6.0, inset),
        bottom: 0.0,
        top: 10.0,
        chamfer: 1.0,
        holes: vec![
            slot([-hw * 0.6, -14.0], width * 0.1, 4.0),
            slot([hw * 0.6, -14.0], width * 0.1, 4.0),
            circle([0.0, -14.0], width * 0.085, 40),
        ],
        pockets: Vec::new(),
    }
    .mesh();
    let [a, b, c, d] = four(hw * 0.62, 19.0).map(|[x, y]| circle([x, y + 40.0], 3.3, 24));
    let upright = Plate {
        outline: &|inset| {
            rounded(width, 70.0, 6.0, inset)
                .into_iter()
                .map(|[x, y]| [x, y + 35.0])
                .collect()
        },
        bottom: -35.0,
        top: -24.0,
        chamfer: 1.0,
        holes: vec![a, b, c, d],
        pockets: vec![Pocket {
            outline: circle([0.0, 40.0], 19.0, 56),
            depth: 5.0,
            holes: vec![circle([0.0, 40.0], 14.0, 56)],
        }],
    };
    mesh.add(upright.mesh().placed(standing));
    // Ribs between the two.
    for x in [-hw + 3.0, hw - 11.0] {
        let mut rib = Mesh::default();
        let outline = [[-26.0, 8.0], [25.0, 8.0], [25.0, 52.0]];
        rib.cap(&outline, &[], 0.0, false);
        rib.cap(&outline, &[], 8.0, true);
        rib.wall((&outline, 0.0), (&outline, 8.0), true);
        mesh.add(rib.placed(|[y, z, n]| [x + n, y, z]));
    }
    mesh
}

fn manifold(length: f64) -> Mesh {
    use Side::{Back, Front, Left, Right, Top};
    let mut ports: Vec<Port> = Vec::new();
    let step = length / 4.0;
    for x in [-1.5, -0.5, 0.5, 1.5].map(|k| k * step) {
        ports.push((Front, [x, 8.0], 8.5, 26.0));
        for [dx, dy] in four(11.0, 11.0) {
            ports.push((Top, [x + dx * 0.9, dy + 10.0], 2.1, 12.0));
        }
        ports.push((Top, [x, 10.0], 6.0, 30.0));
    }
    for side in [Left, Right] {
        ports.push((side, [0.0, -10.0], 11.0, 30.0));
        ports.extend(four(20.0, 18.0).map(|at| (side, at, 2.6, 14.0)));
    }
    ports.extend(four(length / 2.0 - 9.0, 21.0).map(|at| (Back, at, 3.4, 18.0)));
    let mut mesh = block([length, 62.0, 58.0], &ports);
    // The step it is mounted on.
    let foot = Plate {
        outline: &|inset| rounded(length + 28.0, 62.0, 5.0, inset),
        bottom: -41.0,
        top: -29.0,
        chamfer: 1.0,
        holes: four(length / 2.0 + 6.0, 21.0)
            .map(|[x, y]| circle([x.signum() * (x.abs() + 1.0), y], 4.2, 24))
            .into(),
        pockets: Vec::new(),
    };
    mesh.add(foot.mesh());
    mesh
}

fn cover(x: f64, y: f64) -> Mesh {
    let mut pockets: Vec<Pocket> = four(x / 2.0 - 8.0, y / 2.0 - 8.0)
        .into_iter()
        .chain([[0.0, y / 2.0 - 8.0], [0.0, 8.0 - y / 2.0]])
        .map(|at| counterbored(at, 2.7, 5.0, 5.5))
        .collect();
    let bore = circle([x * 0.17, 0.0], y * 0.17, 56);
    pockets.push(Pocket {
        outline: rounded(x - 32.0, y - 32.0, 9.0, 0.0),
        depth: 15.0,
        holes: vec![bore.clone(), slot([-x * 0.2, 0.0], y * 0.2, 5.0)],
    });
    let mut mesh = Plate {
        outline: &|inset| rounded(x, y, 11.0, inset),
        bottom: 0.0,
        top: 22.0,
        chamfer: 1.0,
        holes: Vec::new(),
        pockets,
    }
    .mesh();
    let boss = |at: Point2, radius: f64, top: f64, hole: Loop, depth: f64| {
        Plate {
            outline: &|inset| circle(at, radius - inset, 48),
            bottom: 7.0,
            top,
            chamfer: 0.6,
            holes: Vec::new(),
            pockets: vec![blind(hole, depth)],
        }
        .mesh()
    };
    for at in four(x / 2.0 - 25.0, y / 2.0 - 25.0) {
        mesh.add(boss(at, 5.0, 17.0, circle(at, 1.7, 20), 9.0));
    }
    let rim = Plate {
        outline: &|inset| circle([x * 0.17, 0.0], y * 0.17 + 5.0 - inset, 56),
        bottom: 7.0,
        top: 14.0,
        chamfer: 0.8,
        holes: vec![bore],
        pockets: Vec::new(),
    };
    mesh.add(rim.mesh());
    mesh
}

/// The side view of the channel between the hub and the tips of the blades of
/// an impeller; `along` goes from the inlet to the outlet, `across` from the
/// hub to the tip.
fn channel(outer: f64, along: f64, across: f64) -> Point2 {
    let (sin, cos) = (along * FRAC_PI_2).sin_cos();
    let hub = [
        outer * 0.17 + outer * 0.83 * (1.0 - cos),
        outer * 0.08 + outer * 0.62 * (1.0 - sin),
    ];
    let tip = [
        outer * 0.60 + outer * 0.40 * (1.0 - cos),
        outer * 0.20 + outer * 0.46 * (1.0 - sin),
    ];
    [0, 1].map(|i| hub[i] + (tip[i] - hub[i]) * across)
}

fn impeller(diameter: f64, blades: u32) -> Mesh {
    const STEPS: u32 = 18;
    let outer = diameter / 2.0;
    let bore = outer * 0.09;
    let mut profile = vec![[bore, 0.0], [outer, 0.0]];
    profile.extend(
        (0..=24)
            .rev()
            .map(|i| channel(outer, f64::from(i) / 24.0, 0.0)),
    );
    profile.push([outer * 0.15, outer * 0.74]);
    profile.push([bore, outer * 0.74]);
    let mut mesh = Mesh::turned(&profile, 96);
    for blade in 0..blades * 2 {
        // Every other blade is a splitter: it starts later.
        let start = if blade % 2 == 0 { 0.02 } else { 0.38 };
        let turn = TAU * f64::from(blade) / f64::from(blades * 2);
        let side = |face: f64| -> Vec<Vec<[f64; 3]>> {
            (0..=STEPS)
                .map(|i| {
                    let along = start + (0.995 - start) * f64::from(i) / f64::from(STEPS);
                    (0..=5)
                        .map(|k| {
                            let across = -0.06 + 1.06 * f64::from(k) / 5.0;
                            let [r, z] = channel(outer, along, across);
                            let thick = outer * (0.034 - 0.018 * across) * face;
                            let sweep = -0.95 * along.powf(1.15) - 0.12 * across * (1.0 - along);
                            let (sin, cos) = (turn + sweep + thick / r).sin_cos();
                            [r * cos, r * sin, z]
                        })
                        .collect()
                })
                .collect()
        };
        mesh.add(vane(&side(-0.5), &side(0.5)));
    }
    mesh
}

/// A thin body between two sheets of as many points.
fn vane(right: &[Vec<[f64; 3]>], left: &[Vec<[f64; 3]>]) -> Mesh {
    let mut mesh = Mesh::default();
    let turned = |rows: &[Vec<[f64; 3]>]| -> Vec<Vec<[f64; 3]>> {
        rows.iter()
            .map(|row| row.iter().rev().copied().collect())
            .collect()
    };
    mesh.sheet(right);
    mesh.sheet(&turned(left));
    let last = right.len() - 1;
    let top = right[0].len() - 1;
    let rim = |rows: &[Vec<[f64; 3]>], k: usize| rows.iter().map(|row| row[k]).collect::<Vec<_>>();
    mesh.sheet(&[left[0].clone(), right[0].clone()]);
    mesh.sheet(&[right[last].clone(), left[last].clone()]);
    mesh.sheet(&[rim(left, top), rim(right, top)]);
    mesh.sheet(&[rim(right, 0), rim(left, 0)]);
    mesh
}

fn blisk(diameter: f64, blades: u32) -> Mesh {
    let outer = diameter / 2.0;
    let rim = outer * 0.64;
    let bore = circle([0.0; 2], outer * 0.2, 64);
    let mut mesh = Mesh::turned(
        &[
            [outer * 0.2, 2.0],
            [outer * 0.32, 2.0],
            [outer * 0.34, 7.0],
            [rim - 7.0, 7.0],
            [rim - 5.0, 0.0],
            [rim, 0.0],
            [rim, 26.0],
            [rim - 5.0, 26.0],
            [rim - 7.0, 19.0],
            [outer * 0.34, 19.0],
            [outer * 0.32, 24.0],
            [outer * 0.2, 24.0],
        ],
        96,
    );
    // Balancing collar with its bolts.
    let mut holes = bolt_circle(outer * 0.265, 2.2, 8);
    holes.push(bore);
    mesh.add(
        Plate {
            outline: &|inset| circle([0.0; 2], outer * 0.32 - inset, 64),
            bottom: 24.0,
            top: 27.0,
            chamfer: 0.8,
            holes,
            pockets: Vec::new(),
        }
        .mesh(),
    );
    for blade in 0..blades {
        let (sin, cos) = (TAU * f64::from(blade) / f64::from(blades)).sin_cos();
        // Sections from the root to the tip, more twisted further out.
        let side = |face: f64| -> Vec<Vec<[f64; 3]>> {
            (0..=10)
                .map(|i| {
                    let chord = f64::from(i) / 10.0 - 0.5;
                    (0..=6)
                        .map(|k| {
                            let out = f64::from(k) / 6.0;
                            let r = rim - 1.5 + (outer - rim + 1.5) * out;
                            let twist = 0.35 + 0.55 * out;
                            let bow = 3.0 * (1.0 - 4.0 * chord * chord);
                            let thick = 2.6 * (1.0 - 0.45 * out) * (1.05 - 2.0 * chord.abs());
                            let (along, off) = (chord * 23.0, bow + thick * face);
                            let across = along * twist.sin() + off * twist.cos();
                            let z = 13.0 - along * twist.cos() + off * twist.sin();
                            [r * cos - across * sin, r * sin + across * cos, z]
                        })
                        .collect()
                })
                .collect()
        };
        mesh.add(vane(&side(0.5), &side(-0.5)));
    }
    mesh
}

fn sprocket(teeth: u32) -> Mesh {
    let pitch = f64::from(teeth) * 2.02;
    let outline = |inset: f64| -> Loop {
        (0..teeth)
            .flat_map(|tooth| {
                [
                    (0.00, -3.6),
                    (0.08, -4.1),
                    (0.20, -4.1),
                    (0.30, -3.2),
                    (0.38, -0.8),
                    (0.48, 2.6),
                    (0.56, 3.6),
                    (0.64, 3.6),
                    (0.72, 2.6),
                    (0.84, -0.8),
                    (0.93, -3.0),
                ]
                .map(|(part, height)| {
                    let turn = TAU * (f64::from(tooth) + part) / f64::from(teeth);
                    let r = pitch + height - inset;
                    [r * turn.cos(), r * turn.sin()]
                })
            })
            .collect()
    };
    let bore = circle([0.0; 2], 12.0, 56);
    let mut holes = bolt_circle(pitch * 0.62, pitch * 0.155, 6);
    holes.push(bore.clone());
    let mut mesh = Plate {
        outline: &outline,
        bottom: 0.0,
        top: 9.0,
        chamfer: 0.8,
        holes,
        pockets: Vec::new(),
    }
    .mesh();
    mesh.add(
        Plate {
            outline: &|inset| circle([0.0; 2], 21.0 - inset, 64),
            bottom: 9.0,
            top: 28.0,
            chamfer: 1.5,
            holes: vec![bore],
            pockets: Vec::new(),
        }
        .mesh(),
    );
    mesh
}

fn clevis(width: f64) -> Mesh {
    let hw = width / 2.0;
    let mut mesh = Plate {
        outline: &|inset| rounded(62.0, width + 16.0, 7.0, inset),
        bottom: -18.0,
        top: 4.0,
        chamfer: 1.0,
        holes: Vec::new(),
        pockets: four(22.0, hw - 2.0)
            .map(|at| counterbored(at, 3.3, 5.5, 6.0))
            .into(),
    }
    .mesh();
    for y in [-hw * 0.62, hw * 0.62] {
        let ear = Plate {
            outline: &|inset| arch(15.0, 46.0, inset),
            bottom: -6.0,
            top: 6.0,
            chamfer: 1.0,
            holes: vec![circle([0.0, 46.0], 8.0, 48)],
            pockets: Vec::new(),
        };
        mesh.add(ear.mesh().placed(|p| {
            let [x, q, z] = standing(p);
            [x, q + y, z]
        }));
    }
    mesh.add(Mesh::turned(
        &[
            [6.0, -44.0],
            [15.0, -44.0],
            [16.0, -43.0],
            [16.0, -18.0],
            [6.0, -18.0],
        ],
        56,
    ));
    mesh
}

fn heat_sink(length: f64, fins: u32) -> Mesh {
    let width = f64::from(fins) * 6.0 + 2.0;
    let mut mesh = Plate {
        outline: &|inset| rounded(length, width, 4.0, inset),
        bottom: 0.0,
        top: 8.0,
        chamfer: 0.6,
        holes: four(length / 2.0 - 7.0, width / 2.0 - 7.0)
            .map(|at| circle(at, 2.2, 24))
            .into(),
        pockets: Vec::new(),
    }
    .mesh();
    for fin in 0..fins {
        let y = (f64::from(fin) - f64::from(fins - 1) / 2.0) * 6.0;
        // The outer fins leave room for the screws.
        let short = if y.abs() > width / 2.0 - 15.0 {
            30.0
        } else {
            6.0
        };
        let plate = Plate {
            outline: &|inset| {
                rounded(length - short, 2.2, 0.0, inset)
                    .into_iter()
                    .map(|[x, q]| [x, q + y])
                    .collect()
            },
            bottom: 8.0,
            top: 34.0,
            chamfer: 0.4,
            holes: Vec::new(),
            pockets: Vec::new(),
        };
        mesh.add(plate.mesh());
    }
    mesh
}

fn ring(outer: f64) -> Mesh {
    let r = outer / 2.0;
    let mut mesh = Mesh::turned(
        &[
            [r * 0.60, 9.0],
            [r * 0.82, 9.0],
            [r * 0.82, 20.0],
            [r * 0.80, 21.0],
            [r * 0.66, 21.0],
            [r * 0.66, 13.0],
            [r * 0.60, 13.0],
        ],
        96,
    );
    let mut holes = bolt_circle(r * 0.9, r * 0.04, 12);
    holes.push(circle([0.0; 2], r * 0.60, 96));
    mesh.add(
        Plate {
            outline: &|inset| circle([0.0; 2], r - inset, 96),
            bottom: 0.0,
            top: 9.0,
            chamfer: 1.0,
            holes,
            pockets: Vec::new(),
        }
        .mesh(),
    );
    mesh
}

fn jaws(width: f64) -> Mesh {
    let mut mesh = Mesh::default();
    for side in [1.0, -1.0] {
        // The seat of the part: an arc cut out of the inner edge.
        let outline = |inset: f64| -> Loop {
            let (hw, y0, y1) = (width / 2.0 - inset, 6.0 + inset, 46.0 - inset);
            let (seat, half) = (width * 0.30 + inset, 1.35_f64);
            let mut points: Loop = vec![[hw, y0], [hw, y1], [-hw, y1], [-hw, y0]];
            points.extend((0..=30).map(|i| {
                let turn = FRAC_PI_2 + half - 2.0 * half * f64::from(i) / 30.0;
                let base = 6.0 - width * 0.30 * (FRAC_PI_2 + half).sin();
                [seat * turn.cos(), base + seat * turn.sin()]
            }));
            points
        };
        let jaw = Plate {
            outline: &outline,
            bottom: 0.0,
            top: 32.0,
            chamfer: 1.0,
            holes: Vec::new(),
            pockets: [-width * 0.39, width * 0.39]
                .map(|x| counterbored([x, 28.0], 5.2, 8.5, 12.0))
                .into(),
        };
        mesh.add(jaw.mesh().placed(|[x, y, z]| [x * side, y * side, z]));
    }
    mesh
}
