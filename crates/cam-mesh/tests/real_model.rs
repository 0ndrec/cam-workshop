//! Rendering the target STL of a sample project from `test_data/` (customer
//! data, not in git; skipped when missing). The images are written to the
//! test temp dir for a visual check.

use std::path::{Path, PathBuf};
use std::time::Instant;

use cam_core::adapter::Adapters;
use cam_core::extract::ExtractOptions;
use cam_core::scan::{self, DiscoverOptions};
use cam_mesh::{Mesh, Palette, Style, View, render};

fn sample_target() -> Option<Vec<u8>> {
    let test_data = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../test_data");
    if !test_data.is_dir() {
        eprintln!("skipped: test_data/ missing");
        return None;
    }
    let adapters = Adapters(&[&cam_solidcam::SolidCam]);
    let mut found = scan::discover(adapters, &[&test_data], &DiscoverOptions::default());
    found.sort_by(|a, b| a.path.cmp(&b.path));
    scan::extract_all(&found, &ExtractOptions::default())
        .into_iter()
        .find_map(|p| {
            let rel = p.target_stl.as_ref()?;
            adapters.read_file(Path::new(&p.source_path), rel).ok()
        })
}

#[test]
fn renders_sample_target_quickly() {
    let Some(bytes) = sample_target() else {
        return;
    };
    let started = Instant::now();
    let mesh = Mesh::from_stl(&bytes).unwrap();
    let load = started.elapsed();
    assert!(mesh.triangle_count() > 1000);
    assert!(mesh.size().iter().all(|s| *s > 0.0));

    let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    for (name, style) in [("shaded", Style::Shaded), ("wireframe", Style::Wireframe)] {
        let view = View {
            style,
            ..View::default()
        };
        let started = Instant::now();
        let frame = render(&mesh, &view, &Palette::default(), 800, 600);
        let took = started.elapsed();
        eprintln!(
            "{name}: {} triangles, {} sharp edges, load {load:?}, render {took:?}",
            mesh.triangle_count(),
            mesh.feature_edge_count()
        );
        // Lines only in the wireframe.
        let pixels = u32::try_from(frame.drawn_pixels()).unwrap();
        let drawn = f64::from(pixels) / (800.0 * 600.0);
        let least = if style == Style::Shaded { 0.05 } else { 0.004 };
        assert!(drawn > least, "{name}: only {:.1}% drawn", drawn * 100.0);
        // Generous bound: one frame per drag event must stay interactive.
        assert!(took.as_millis() < 250, "{name} took {took:?}");

        let mut rgba = frame.bgra.clone();
        rgba.as_chunks_mut::<4>()
            .0
            .iter_mut()
            .for_each(|p| p.swap(0, 2));
        let path = out.join(format!("target-{name}.png"));
        image::RgbaImage::from_raw(800, 600, rgba)
            .unwrap()
            .save(&path)
            .unwrap();
        eprintln!("wrote {}", path.display());
    }
}
