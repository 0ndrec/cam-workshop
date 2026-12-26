//! Sizes of the stock and of the finished part.
//!
//! `stock.FST`, `target.FST` and `target.FCT` (SolidCAM's faceted solids)
//! open with the solid's bounding box, in the setup's coordinates, as six
//! little-endian `f64`s: `x0 y0 z0 x1 y1 z1`. Without them the part's size
//! comes from the target STL.

/// Largest plausible size of a part, in millimetres (or inches).
const MAX_SIZE: f64 = 100_000.0;

/// Size (X, Y, Z) of a bounding box, if it is a plausible one; to a
/// thousandth (the files store sizes such as `45.999999104`).
fn size(min: [f64; 3], max: [f64; 3]) -> Option<[f64; 3]> {
    let size = [0, 1, 2].map(|i| ((max[i] - min[i]) * 1000.0).round() / 1000.0);
    size.iter()
        .all(|s| s.is_finite() && (0.0..MAX_SIZE).contains(s))
        .then_some(size)
        .filter(|s| s.iter().any(|v| *v > 0.0))
}

/// Size of the solid in a `*.FST` file.
pub(crate) fn fst_size(bytes: &[u8]) -> Option<[f64; 3]> {
    let value = |i: usize| -> Option<f64> {
        Some(f64::from_le_bytes(
            bytes.get(i * 8..i * 8 + 8)?.try_into().ok()?,
        ))
    };
    size(
        [value(0)?, value(1)?, value(2)?],
        [value(3)?, value(4)?, value(5)?],
    )
}

/// Size of the mesh in a binary or ASCII STL file.
pub(crate) fn stl_size(bytes: &[u8]) -> Option<[f64; 3]> {
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    let mut add = |p: [f64; 3]| {
        for i in 0..3 {
            min[i] = min[i].min(p[i]);
            max[i] = max[i].max(p[i]);
        }
    };
    let count = bytes
        .get(80..)
        .and_then(<[u8]>::first_chunk)
        .map(|count| u32::from_le_bytes(*count) as usize);
    if count.is_some_and(|n| 84 + n * 50 == bytes.len()) {
        let (triangles, _) = bytes[84..].as_chunks::<50>();
        for triangle in triangles {
            for vertex in 0..3 {
                let at = 12 + vertex * 12;
                let f = |i: usize| {
                    let o = at + i * 4;
                    let number: [u8; 4] = std::array::from_fn(|byte| triangle[o + byte]);
                    f64::from(f32::from_le_bytes(number))
                };
                add([f(0), f(1), f(2)]);
            }
        }
    } else if bytes.starts_with(b"solid") {
        let text = String::from_utf8_lossy(bytes);
        for line in text.lines() {
            let mut words = line.split_whitespace();
            if words.next() != Some("vertex") {
                continue;
            }
            let v: Vec<f64> = words.filter_map(|w| w.parse().ok()).collect();
            if let [x, y, z] = v[..] {
                add([x, y, z]);
            }
        }
    } else {
        return None;
    }
    min[0].is_finite().then(|| size(min, max)).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fst_bounding_box() {
        let mut b: Vec<u8> = [-25.0f64, -20.0, -30.0, 25.0, 20.0, 0.5]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        b.extend([1, 0, 0, 0]);
        assert_eq!(fst_size(&b), Some([50.0, 40.0, 30.5]));
        assert_eq!(fst_size(&b[..40]), None, "too short");
        let bogus: Vec<u8> = [0.0f64, 0.0, 0.0, f64::NAN, 1.0, 1.0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        assert_eq!(fst_size(&bogus), None);
        assert_eq!(fst_size(&[0; 48]), None, "an empty box is no size");
    }

    #[test]
    fn stl_bounding_box() {
        let mut b = vec![0u8; 80];
        b.extend(1u32.to_le_bytes());
        b.extend([0u8; 12]);
        for v in [[0.0f32, 0.0, -5.0], [10.0, 0.0, 0.0], [0.0, 4.0, 0.0]] {
            b.extend(v.iter().flat_map(|c| c.to_le_bytes()));
        }
        b.extend([0, 0]);
        assert_eq!(stl_size(&b), Some([10.0, 4.0, 5.0]));
        let ascii = b"solid t\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 2 0 0\nvertex 0 3 1\nendloop\nendfacet\nendsolid t\n";
        assert_eq!(stl_size(ascii), Some([2.0, 3.0, 1.0]));
        assert_eq!(stl_size(b"not a mesh"), None);
    }
}
