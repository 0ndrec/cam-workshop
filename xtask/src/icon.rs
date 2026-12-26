//! The application icon: SVG masters → multi-size `.ico`.
//!
//! Follows the Windows guidelines (Microsoft Learn, "Construct your Windows
//! app's icon" and "Icons (Design basics)"):
//!
//! - every size Windows 11 asks for at 100–400 % scale, so it never scales an
//!   image up and rarely scales one down;
//! - small sizes are drawn separately (straight-on, no shadow, fewer
//!   details) instead of shrinking the large drawing;
//! - 32-bit ARGB images; only the 256 px image is compressed (PNG), the others
//!   are uncompressed bitmaps with an AND mask for older readers.

#![expect(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    reason = "sizes of icons: a few thousand pixels at most"
)]

use std::path::Path;

use anyhow::{Context, Result, ensure};
use resvg::tiny_skia::{
    Color, FilterQuality, Pixmap, PixmapPaint, PremultipliedColorU8, Transform,
};
use resvg::usvg;

/// Sizes in the `.ico`: the surfaces and scale factors of Windows 11
/// (title bar and tray 16–64, taskbar and search 24–96, Start pins 32–256).
pub const SIZES: [u32; 14] = [16, 20, 24, 30, 32, 36, 40, 48, 60, 64, 72, 80, 96, 256];

/// Master drawings and the largest size each one is used for.
const MASTERS: [(&str, u32); 4] = [
    ("assets/icon-16.svg", 16),
    ("assets/icon-24.svg", 24),
    ("assets/icon-32.svg", 48),
    ("assets/icon.svg", u32::MAX),
];

fn master_for(size: u32) -> &'static str {
    MASTERS
        .iter()
        .find(|(_, up_to)| size <= *up_to)
        .map(|(path, _)| *path)
        .expect("the last master covers every size")
}

fn render(svg: &[u8], size: u32) -> Result<Pixmap> {
    let tree = usvg::Tree::from_data(svg, &usvg::Options::default())?;
    let mut pixmap = Pixmap::new(size, size).context("empty icon size")?;
    let scale = size as f32 / tree.size().width();
    resvg::render(
        &tree,
        Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Ok(pixmap)
}

/// Non-premultiplied RGBA of every pixel.
fn straight_rgba(pixmap: &Pixmap) -> Vec<[u8; 4]> {
    pixmap
        .pixels()
        .iter()
        .map(|p: &PremultipliedColorU8| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect()
}

/// An uncompressed 32-bit icon image: BITMAPINFOHEADER, bottom-up BGRA rows,
/// then the 1-bit AND mask (set where the pixel is fully transparent).
fn bitmap_entry(pixmap: &Pixmap) -> Vec<u8> {
    let size = pixmap.width() as usize;
    let rgba = straight_rgba(pixmap);
    let mask_stride = size.div_ceil(32) * 4;
    let mut out = Vec::with_capacity(40 + size * size * 4 + mask_stride * size);
    out.extend(40u32.to_le_bytes());
    out.extend((size as i32).to_le_bytes());
    out.extend((2 * size as i32).to_le_bytes()); // image + mask
    out.extend(1u16.to_le_bytes());
    out.extend(32u16.to_le_bytes());
    out.extend(0u32.to_le_bytes()); // BI_RGB
    out.extend(((size * size * 4 + mask_stride * size) as u32).to_le_bytes());
    out.extend([0u8; 16]);
    for row in rgba.chunks(size).rev() {
        for [r, g, b, a] in row {
            out.extend([*b, *g, *r, *a]);
        }
    }
    for row in rgba.chunks(size).rev() {
        let mut bits = vec![0u8; mask_stride];
        for (x, [.., a]) in row.iter().enumerate() {
            if *a == 0 {
                bits[x / 8] |= 0x80 >> (x % 8);
            }
        }
        out.extend(bits);
    }
    out
}

/// Assemble an `.ico` from square images (PNG for 256 px, bitmaps otherwise).
pub fn ico(images: &[Pixmap]) -> Result<Vec<u8>> {
    let entries: Vec<(u32, Vec<u8>)> = images
        .iter()
        .map(|p| {
            let data = if p.width() >= 256 {
                p.encode_png().context("PNG encoding")?
            } else {
                bitmap_entry(p)
            };
            Ok((p.width(), data))
        })
        .collect::<Result<_>>()?;
    let mut out = Vec::new();
    out.extend(0u16.to_le_bytes());
    out.extend(1u16.to_le_bytes()); // icon
    out.extend((entries.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * entries.len();
    for (size, data) in &entries {
        let dim = if *size >= 256 { 0 } else { *size as u8 };
        out.extend([dim, dim, 0, 0]);
        out.extend(1u16.to_le_bytes()); // planes
        out.extend(32u16.to_le_bytes()); // bits per pixel
        out.extend((data.len() as u32).to_le_bytes());
        out.extend((offset as u32).to_le_bytes());
        offset += data.len();
    }
    for (_, data) in entries {
        out.extend(data);
    }
    Ok(out)
}

/// The rendered sizes, each from its master.
pub fn render_all(root: &Path) -> Result<Vec<Pixmap>> {
    SIZES
        .iter()
        .map(|&size| {
            let path = root.join(master_for(size));
            let svg = std::fs::read(&path).with_context(|| format!("{}", path.display()))?;
            render(&svg, size).with_context(|| format!("{} at {size} px", path.display()))
        })
        .collect()
}

/// Every size on a light and a dark background, plus the small sizes
/// enlarged 8× (nearest neighbour) to judge their pixels.
fn preview(images: &[Pixmap]) -> Result<Pixmap> {
    const GAP: u32 = 16;
    let row_width: u32 = images.iter().map(|p| p.width() + GAP).sum::<u32>() + GAP;
    let zoomed: Vec<&Pixmap> = images.iter().filter(|p| p.width() <= 32).collect();
    let zoom_width: u32 = zoomed.iter().map(|p| p.width() * 8 + GAP).sum::<u32>() + GAP;
    let zoom_height = 32 * 8 + 2 * GAP;
    let width = row_width.max(zoom_width);
    let row_height = 256 + 2 * GAP;
    let mut sheet = Pixmap::new(width, 2 * row_height + 2 * zoom_height).context("sheet")?;
    let bands = [
        (0, row_height, Color::from_rgba8(243, 243, 243, 255)),
        (row_height, row_height, Color::from_rgba8(32, 32, 32, 255)),
        (
            2 * row_height,
            zoom_height,
            Color::from_rgba8(243, 243, 243, 255),
        ),
        (
            2 * row_height + zoom_height,
            zoom_height,
            Color::from_rgba8(32, 32, 32, 255),
        ),
    ];
    for (y, h, color) in bands {
        let rect = resvg::tiny_skia::Rect::from_xywh(0.0, y as f32, width as f32, h as f32)
            .context("band")?;
        let mut paint = resvg::tiny_skia::Paint::default();
        paint.set_color(color);
        sheet.fill_rect(rect, &paint, Transform::identity(), None);
    }
    for band in 0..2 {
        let mut x = GAP;
        for image in images {
            let y = band * row_height + GAP + (256 - image.height());
            sheet.draw_pixmap(
                x as i32,
                y as i32,
                image.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                None,
            );
            x += image.width() + GAP;
        }
        let mut x = GAP;
        for image in &zoomed {
            let paint = PixmapPaint {
                quality: FilterQuality::Nearest,
                ..PixmapPaint::default()
            };
            let y = 2 * row_height + band * zoom_height + GAP;
            sheet.draw_pixmap(
                0,
                0,
                image.as_ref(),
                &paint,
                Transform::from_scale(8.0, 8.0).post_translate(x as f32, y as f32),
                None,
            );
            x += image.width() * 8 + GAP;
        }
    }
    Ok(sheet)
}

pub fn build(root: &Path, preview_path: Option<&Path>) -> Result<()> {
    let images = render_all(root)?;
    let ico = ico(&images)?;
    let out = root.join("assets/icon.ico");
    std::fs::write(&out, &ico).with_context(|| format!("{}", out.display()))?;
    println!(
        "wrote {} ({} images, {} bytes)",
        out.display(),
        images.len(),
        ico.len()
    );
    if let Some(path) = preview_path {
        preview(&images)?.save_png(path)?;
        println!("wrote {}", path.display());
    }
    ensure!(images.len() == SIZES.len());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Directory entries of an `.ico`: (size, bytes, is PNG).
    fn entries(ico: &[u8]) -> Vec<(u32, usize, bool)> {
        let u16_at = |i: usize| u16::from_le_bytes([ico[i], ico[i + 1]]);
        let u32_at = |i: usize| u32::from_le_bytes(ico[i..i + 4].try_into().unwrap());
        assert_eq!((u16_at(0), u16_at(2)), (0, 1), "ICONDIR header");
        (0..u16_at(4) as usize)
            .map(|n| {
                let e = 6 + 16 * n;
                let size = if ico[e] == 0 { 256 } else { u32::from(ico[e]) };
                let (len, offset) = (u32_at(e + 8) as usize, u32_at(e + 12) as usize);
                assert!(offset + len <= ico.len());
                (size, len, ico[offset..].starts_with(b"\x89PNG"))
            })
            .collect()
    }

    #[test]
    fn masters_render_into_a_complete_icon() {
        let root = crate::repo_root();
        let images = render_all(&root).unwrap();
        for image in &images {
            let opaque = image.pixels().iter().filter(|p| p.alpha() == 255).count();
            let total = (image.width() * image.height()) as usize;
            assert!(
                opaque * 5 > total,
                "{} px is mostly empty ({opaque}/{total} opaque)",
                image.width()
            );
            assert_eq!(image.pixel(0, 0).unwrap().alpha(), 0, "transparent corner");
        }
        let ico = ico(&images).unwrap();
        let found = entries(&ico);
        assert_eq!(
            found.iter().map(|e| e.0).collect::<Vec<_>>(),
            SIZES,
            "every Windows 11 size"
        );
        for (size, len, png) in found {
            assert_eq!(png, size == 256, "only 256 px is PNG");
            if !png {
                let mask = (size as usize).div_ceil(32) * 4 * size as usize;
                assert_eq!(len, 40 + (size * size * 4) as usize + mask);
            }
        }
    }

    #[test]
    fn committed_icon_matches_the_masters() {
        let root = crate::repo_root();
        let committed = std::fs::read(root.join("assets/icon.ico")).unwrap();
        let fresh = ico(&render_all(&root).unwrap()).unwrap();
        assert!(
            committed == fresh,
            "assets/icon.ico is stale: run `cargo xtask icon`"
        );
    }

    #[test]
    fn small_sizes_use_their_own_drawings() {
        assert_eq!(master_for(16), "assets/icon-16.svg");
        assert_eq!(master_for(20), "assets/icon-24.svg");
        assert_eq!(master_for(24), "assets/icon-24.svg");
        assert_eq!(master_for(30), "assets/icon-32.svg");
        assert_eq!(master_for(48), "assets/icon-32.svg");
        assert_eq!(master_for(60), "assets/icon.svg");
    }
}
