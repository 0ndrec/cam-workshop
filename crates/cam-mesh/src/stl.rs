//! STL reading (binary and ASCII) and edge extraction.

use std::backtrace::Backtrace;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fmt;

use glam::Vec3;

/// Why a file gives no mesh.
#[derive(Debug)]
pub struct StlError {
    reason: Reason,
    backtrace: Backtrace,
}

#[derive(Debug, thiserror::Error)]
enum Reason {
    #[error("not an STL file")]
    NotStl,
    #[error("the STL file is truncated")]
    Truncated,
    #[error("bad number in ASCII STL: {0:?}")]
    BadNumber(String),
    #[error("the STL file has no triangles")]
    Empty,
}

impl StlError {
    /// The file is of another kind.
    #[must_use]
    pub fn is_not_stl(&self) -> bool {
        matches!(self.reason, Reason::NotStl)
    }

    /// The file ends too early or has a number nobody can read.
    #[must_use]
    pub fn is_damaged(&self) -> bool {
        matches!(self.reason, Reason::Truncated | Reason::BadNumber(_))
    }

    /// The file has no triangle with an area.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        matches!(self.reason, Reason::Empty)
    }

    /// Where it happened, with `RUST_BACKTRACE` set. The message leaves it
    /// out, as it is shown to people.
    #[must_use]
    pub fn backtrace(&self) -> &Backtrace {
        &self.backtrace
    }
}

impl fmt::Display for StlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.reason.fmt(f)
    }
}

impl std::error::Error for StlError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.reason.source()
    }
}

impl From<Reason> for StlError {
    fn from(reason: Reason) -> Self {
        Self {
            reason,
            backtrace: Backtrace::capture(),
        }
    }
}

/// Faces meeting at a sharper angle than this get a drawn edge (35°).
const FEATURE_COS: f32 = 0.819;

/// A triangle mesh with the edges a line drawing needs.
#[derive(Debug, Clone)]
pub struct Mesh {
    pub(crate) triangles: Vec<[Vec3; 3]>,
    /// Unit normals computed from the vertices (STL normals are often zero).
    pub(crate) normals: Vec<Vec3>,
    /// Sharp and boundary edges: always drawn.
    pub(crate) feature_edges: Vec<[Vec3; 2]>,
    /// Edges between nearly coplanar faces, with both face normals: drawn
    /// only where they form the outline (one face toward the viewer, one away).
    pub(crate) smooth_edges: Vec<([Vec3; 2], [Vec3; 2])>,
    pub(crate) min: Vec3,
    pub(crate) max: Vec3,
    pub(crate) center: Vec3,
    pub(crate) radius: f32,
}

impl Mesh {
    /// Read a binary or ASCII STL file.
    ///
    /// # Errors
    ///
    /// If the bytes are no STL file, are damaged, or hold no triangle.
    pub fn from_stl(bytes: &[u8]) -> Result<Self, StlError> {
        let declared = declared_triangles(bytes).map(|count| HEADER + TRIANGLE * count);
        // Binary files may start with "solid" too, but text never holds NUL bytes.
        let triangles = if declared == Some(bytes.len()) {
            binary(bytes)
        } else if bytes.trim_ascii_start().starts_with(b"solid") && !bytes.contains(&0) {
            ascii(bytes)?
        } else {
            match declared {
                // Padded after the last triangle.
                Some(d) if d < bytes.len() => binary(bytes),
                Some(_) => return Err(Reason::Truncated.into()),
                None => return Err(Reason::NotStl.into()),
            }
        };
        Self::from_triangles(triangles)
    }

    /// Build a mesh from triangles; non-finite and zero-area ones are dropped.
    ///
    /// # Errors
    ///
    /// If no triangle is left.
    pub fn from_triangles(triangles: Vec<[[f32; 3]; 3]>) -> Result<Self, StlError> {
        let mut tris = Vec::with_capacity(triangles.len());
        let mut normals = Vec::with_capacity(triangles.len());
        for t in triangles {
            let [a, b, c] = t.map(Vec3::from_array);
            let n = (b - a).cross(c - a).normalize_or_zero();
            if n != Vec3::ZERO && a.is_finite() && b.is_finite() && c.is_finite() {
                tris.push([a, b, c]);
                normals.push(n);
            }
        }
        if tris.is_empty() {
            return Err(Reason::Empty.into());
        }
        let (min, max) = tris.iter().flatten().fold(
            (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
            |(lo, hi), v| (lo.min(*v), hi.max(*v)),
        );
        let center = (min + max) * 0.5;
        let radius = tris
            .iter()
            .flatten()
            .map(|v| v.distance_squared(center))
            .fold(0.0_f32, f32::max)
            .sqrt()
            .max(1e-6);
        let (feature_edges, smooth_edges) = edges(&tris, &normals);
        Ok(Mesh {
            triangles: tris,
            normals,
            feature_edges,
            smooth_edges,
            min,
            max,
            center,
            radius,
        })
    }

    /// How many triangles it has.
    #[must_use]
    pub fn triangle_count(&self) -> usize {
        self.triangles.len()
    }

    /// Bounding box size along X, Y and Z.
    #[must_use]
    pub fn size(&self) -> [f32; 3] {
        (self.max - self.min).to_array()
    }

    /// Number of always-drawn (sharp or boundary) edges.
    #[must_use]
    pub fn feature_edge_count(&self) -> usize {
        self.feature_edges.len()
    }
}

/// Bytes before the first triangle of a binary file: a title and the count.
const HEADER: usize = 84;
/// Bytes of a triangle: a normal, three corners and two bytes more.
const TRIANGLE: usize = 50;

/// How many triangles a binary file says it has.
fn declared_triangles(bytes: &[u8]) -> Option<usize> {
    let count = bytes.get(HEADER - 4..)?.first_chunk()?;
    Some(u32::from_le_bytes(*count) as usize)
}

/// The triangles of a binary file, as many as it declares and has.
fn binary(bytes: &[u8]) -> Vec<[[f32; 3]; 3]> {
    let count = declared_triangles(bytes).unwrap_or(0);
    let (triangles, _) = bytes
        .get(HEADER..)
        .unwrap_or_default()
        .as_chunks::<TRIANGLE>();
    triangles
        .iter()
        .take(count)
        .map(|t| {
            let f = |i: usize| f32::from_le_bytes([t[i], t[i + 1], t[i + 2], t[i + 3]]);
            let corner = |i: usize| [f(i), f(i + 4), f(i + 8)];
            // After the normal, which is computed from the corners instead.
            [corner(12), corner(24), corner(36)]
        })
        .collect()
}

fn ascii(bytes: &[u8]) -> Result<Vec<[[f32; 3]; 3]>, StlError> {
    let mut tokens = bytes
        .split(u8::is_ascii_whitespace)
        .filter(|t| !t.is_empty());
    let mut vertices: Vec<[f32; 3]> = Vec::new();
    while let Some(token) = tokens.next() {
        if token != b"vertex" {
            continue;
        }
        let mut v = [0.0; 3];
        for c in &mut v {
            let t = tokens.next().ok_or(Reason::Truncated)?;
            *c = std::str::from_utf8(t)
                .ok()
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| Reason::BadNumber(String::from_utf8_lossy(t).into_owned()))?;
        }
        vertices.push(v);
    }
    if !vertices.len().is_multiple_of(3) {
        return Err(Reason::Truncated.into());
    }
    Ok(vertices.as_chunks::<3>().0.to_vec())
}

/// Exact vertex identity (`-0.0` and `0.0` are the same point).
fn key(v: Vec3) -> [u32; 3] {
    (v + Vec3::ZERO).to_array().map(f32::to_bits)
}

struct EdgeUse {
    ends: [Vec3; 2],
    first: usize,
    second: Option<usize>,
    /// Used by more than two triangles.
    non_manifold: bool,
}

type SmoothEdge = ([Vec3; 2], [Vec3; 2]);

fn edges(tris: &[[Vec3; 3]], normals: &[Vec3]) -> (Vec<[Vec3; 2]>, Vec<SmoothEdge>) {
    let mut map: HashMap<([u32; 3], [u32; 3]), EdgeUse> = HashMap::with_capacity(tris.len() * 2);
    for (i, t) in tris.iter().enumerate() {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (ka, kb) = (key(a), key(b));
            let k = if ka <= kb { (ka, kb) } else { (kb, ka) };
            match map.entry(k) {
                Entry::Vacant(e) => {
                    e.insert(EdgeUse {
                        ends: [a, b],
                        first: i,
                        second: None,
                        non_manifold: false,
                    });
                }
                Entry::Occupied(mut e) => {
                    let e = e.get_mut();
                    if e.second.is_none() {
                        e.second = Some(i);
                    } else {
                        e.non_manifold = true;
                    }
                }
            }
        }
    }
    let mut feature = Vec::new();
    let mut smooth = Vec::new();
    for e in map.into_values() {
        match e.second {
            Some(j) if !e.non_manifold => {
                let (n1, n2) = (normals[e.first], normals[j]);
                if n1.dot(n2) < FEATURE_COS {
                    feature.push(e.ends);
                } else {
                    smooth.push((e.ends, [n1, n2]));
                }
            }
            _ => feature.push(e.ends),
        }
    }
    (feature, smooth)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fmt::Write as _;

    use super::*;

    /// A closed axis-aligned box from `lo` to `hi`, two triangles per side,
    /// wound counter-clockwise seen from outside.
    pub(crate) fn cuboid(lo: [f32; 3], hi: [f32; 3]) -> Vec<[[f32; 3]; 3]> {
        let p = |i: usize| {
            [
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ]
        };
        let quads = [
            [0, 2, 3, 1], // bottom (-Z)
            [4, 5, 7, 6], // top (+Z)
            [0, 1, 5, 4], // front (-Y)
            [2, 6, 7, 3], // back (+Y)
            [0, 4, 6, 2], // left (-X)
            [1, 3, 7, 5], // right (+X)
        ];
        quads
            .iter()
            .flat_map(|q| [[p(q[0]), p(q[1]), p(q[2])], [p(q[0]), p(q[2]), p(q[3])]])
            .collect()
    }

    fn to_binary(tris: &[[[f32; 3]; 3]]) -> Vec<u8> {
        let mut out = b"solid but actually binary".to_vec();
        out.resize(80, 0);
        out.extend(u32::try_from(tris.len()).unwrap().to_le_bytes());
        for t in tris {
            out.extend([0u8; 12]);
            for v in t.iter().flatten() {
                out.extend(v.to_le_bytes());
            }
            out.extend([0u8; 2]);
        }
        out
    }

    fn to_ascii(tris: &[[[f32; 3]; 3]]) -> String {
        let mut out = String::from("solid box\n");
        for t in tris {
            out.push_str("  facet normal 0 0 0\n    outer loop\n");
            for v in t {
                writeln!(out, "      vertex {:e} {} {}", v[0], v[1], v[2]).unwrap();
            }
            out.push_str("    endloop\n  endfacet\n");
        }
        out + "endsolid box\n"
    }

    #[test]
    fn binary_and_ascii_read_the_same_box() {
        let tris = cuboid([-1.0, -2.0, 0.0], [1.0, 2.0, 3.0]);
        for bytes in [to_binary(&tris), to_ascii(&tris).into_bytes()] {
            let mesh = Mesh::from_stl(&bytes).unwrap();
            assert_eq!(mesh.triangle_count(), 12);
            assert_eq!(mesh.size(), [2.0, 4.0, 3.0]);
            assert_eq!(mesh.center, Vec3::new(0.0, 0.0, 1.5));
            assert_eq!(
                mesh.feature_edge_count(),
                12,
                "box edges, not the face diagonals"
            );
            assert_eq!(mesh.smooth_edges.len(), 6);
            // Outward normals.
            assert!(
                mesh.normals
                    .iter()
                    .zip(&mesh.triangles)
                    .all(|(n, t)| n.dot(t[0] - mesh.center) > 0.0)
            );
        }
    }

    #[test]
    fn padded_binary_and_bad_input() {
        let mut bytes = to_binary(&cuboid([0.0; 3], [1.0; 3]));
        bytes.extend([0u8; 7]);
        assert_eq!(Mesh::from_stl(&bytes).unwrap().triangle_count(), 12);
        bytes.truncate(200);
        assert!(Mesh::from_stl(&bytes).unwrap_err().is_damaged());
        assert!(Mesh::from_stl(b"PK\x03\x04").unwrap_err().is_not_stl());
        let number = Mesh::from_stl(b"solid x\n vertex 1 2 abc\n").unwrap_err();
        assert!(number.is_damaged());
        assert_eq!(number.to_string(), "bad number in ASCII STL: \"abc\"");
        let nothing = Mesh::from_stl(b"solid x\nendsolid x\n").unwrap_err();
        assert!(nothing.is_empty());
        let flat = vec![[[0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]]];
        assert!(Mesh::from_triangles(flat).unwrap_err().is_empty());
    }

    #[test]
    fn open_surface_has_boundary_edges() {
        let quad = vec![
            [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
            [[0.0, 0.0, 0.0], [1.0, 1.0, 0.0], [-0.0, 1.0, 0.0]],
        ];
        let mesh = Mesh::from_triangles(quad).unwrap();
        assert_eq!(
            mesh.feature_edge_count(),
            4,
            "-0.0 joins 0.0; the diagonal is smooth"
        );
    }
}
