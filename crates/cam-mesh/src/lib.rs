//! STL meshes and a small CPU renderer for the project preview.
//!
//! The preview needs one picture per view change while the user drags, so it
//! is a plain z-buffer rasteriser: no GPU context or shaders, a few
//! milliseconds for the ~10k-triangle models SolidCAM projects carry.
//!
//! ```no_run
//! let mesh = cam_mesh::Mesh::from_stl(&std::fs::read("target.stl")?)?;
//! let frame = cam_mesh::render(&mesh, &cam_mesh::View::default(), &Default::default(), 640, 480);
//! assert_eq!(frame.bgra.len(), 640 * 480 * 4);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod render;
mod stl;

pub use render::{Frame, Palette, Style, View, render};
pub use stl::{Mesh, StlError};
