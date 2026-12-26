//! Preview sheet of the tool-type icons in `assets/tools/` (the drawings
//! the application shows in tool lists, tinted with the text colour).

#![expect(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    reason = "sizes of icons: a few thousand pixels at most"
)]

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use resvg::tiny_skia::{Color, FilterQuality, Pixmap, PixmapPaint, Transform};
use resvg::usvg;

/// The drawings, sorted by file name.
pub fn files(root: &Path) -> Result<Vec<PathBuf>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(root.join("assets/tools"))?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<_>>()?;
    files.retain(|p| p.extension().is_some_and(|e| e == "svg"));
    files.sort();
    ensure!(!files.is_empty(), "no drawings in assets/tools");
    Ok(files)
}

/// `svg` drawn at `size` px in `color` (the application tints `currentColor`).
fn render(svg: &str, size: u32, color: &str) -> Result<Pixmap> {
    let svg = svg.replace("currentColor", color);
    let tree = usvg::Tree::from_data(svg.as_bytes(), &usvg::Options::default())?;
    let mut pixmap = Pixmap::new(size, size).context("empty size")?;
    let scale = size as f32 / tree.size().width();
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Ok(pixmap)
}

/// Fraction of the pixels with any ink at `size` px.
#[cfg(test)]
pub fn coverage(svg: &str, size: u32) -> Result<f32> {
    let pixmap = render(svg, size, "#000")?;
    let inked = pixmap.pixels().iter().filter(|p| p.alpha() > 0).count();
    Ok(inked as f32 / pixmap.pixels().len() as f32)
}

/// One column per drawing (in file-name order); on a light and a dark
/// background a row at 16 px magnified four times, then a row at 48 px.
pub fn preview(root: &Path, out: &Path) -> Result<()> {
    const CELL: u32 = 72;
    let files = files(root)?;
    let width = CELL * files.len() as u32;
    let mut sheet = Pixmap::new(width, 4 * CELL).context("sheet")?;
    for (band, (background, ink)) in [
        (Color::from_rgba8(255, 255, 255, 255), "#18181b"),
        (Color::from_rgba8(24, 24, 27, 255), "#e4e4e7"),
    ]
    .into_iter()
    .enumerate()
    {
        let top = band as u32 * 2 * CELL;
        let mut fill = Pixmap::new(width, 2 * CELL).context("band")?;
        fill.fill(background);
        sheet.draw_pixmap(
            0,
            top as i32,
            fill.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
        for (ix, file) in files.iter().enumerate() {
            let svg = std::fs::read_to_string(file)?;
            let x = ix as u32 * CELL;
            let small = render(&svg, 16, ink)?;
            let zoomed = PixmapPaint {
                quality: FilterQuality::Nearest,
                ..PixmapPaint::default()
            };
            sheet.draw_pixmap(
                0,
                0,
                small.as_ref(),
                &zoomed,
                Transform::from_scale(4.0, 4.0).post_translate((x + 4) as f32, (top + 4) as f32),
                None,
            );
            let large = render(&svg, 48, ink)?;
            sheet.draw_pixmap(
                (x + 12) as i32,
                (top + CELL + 12) as i32,
                large.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
        }
    }
    sheet.save_png(out)?;
    let names: Vec<String> = files
        .iter()
        .filter_map(|f| f.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .collect();
    println!("{} ({})", out.display(), names.join(", "));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{coverage, files};

    /// Every drawing parses and stays a light line drawing at 16 px.
    #[test]
    fn drawings_render_at_16_px() {
        let root = crate::repo_root();
        for file in files(&root).unwrap() {
            let svg = std::fs::read_to_string(&file).unwrap();
            assert!(
                svg.contains("currentColor"),
                "{} is not tinted",
                file.display()
            );
            let ink = coverage(&svg, 16).unwrap();
            assert!(
                (0.08..0.6).contains(&ink),
                "{}: {:.0} % ink",
                file.display(),
                ink * 100.0
            );
        }
    }
}
