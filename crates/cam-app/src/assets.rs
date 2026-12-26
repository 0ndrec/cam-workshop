//! Application assets: the GPUI Kit component icons plus the few extra
//! Lucide icons this application uses (only those are embedded), the
//! application icon and the tool-type icons (`assets/tools/`).

use std::borrow::Cow;

use cam_core::tool_kind::ToolKind;
use gpui_kit::component::Icon;
use gpui_kit::{AssetSource, Result, SharedString};

gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        ArrowLeftRight,
        CircleCheck,
        ClipboardList,
        Columns2,
        Ellipsis,
        Eraser,
        Factory,
        FileDown,
        FolderPlus,
        FolderSearch,
        Layers,
        ListFilter,
        LocateFixed,
        MoveRight,
        Pencil,
        Pin,
        PinOff,
        Plus,
        RotateCcw,
        Tags,
        TextSearch,
        Trash,
        TriangleAlert,
        Undo2,
        Wrench,
        X
    ]
);

/// The application icon in colour, for the title bar: the drawing made for
/// 16–24 px (`assets/icon-16.svg`, also in `icon.ico`).
pub const APP_ICON: &str = "brand/icon-16.svg";
const APP_ICON_SVG: &[u8] = include_bytes!("../../../assets/icon-16.svg");

macro_rules! tool_icons {
    ($($slug:literal),* $(,)?) => {
        /// `(asset path, SVG)` of every tool kind, by [`ToolKind::slug`].
        const TOOL_ICONS: &[(&str, &[u8])] = &[
            $((
                concat!("tools/", $slug, ".svg"),
                include_bytes!(concat!("../../../assets/tools/", $slug, ".svg")),
            ),)*
        ];
    };
}

tool_icons!(
    "end-mill",
    "bull-nose",
    "ball-nose",
    "face-mill",
    "slot-mill",
    "dovetail",
    "taper-mill",
    "chamfer-mill",
    "drill",
    "spot-drill",
    "center-drill",
    "reamer",
    "tap",
    "thread-mill",
    "boring",
    "engraving",
    "other",
);

/// The side-view drawing of a tool kind, tinted with the text colour.
pub fn tool_icon(kind: ToolKind) -> Icon {
    Icon::empty().path(format!("tools/{}.svg", kind.slug()))
}

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == APP_ICON {
            return Ok(Some(Cow::Borrowed(APP_ICON_SVG)));
        }
        if let Some((_, svg)) = TOOL_ICONS.iter().find(|(p, _)| *p == path) {
            return Ok(Some(Cow::Borrowed(svg)));
        }
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        if APP_ICON.starts_with(path) {
            paths.push(APP_ICON.into());
        }
        paths.extend(
            TOOL_ICONS
                .iter()
                .filter(|(p, _)| p.starts_with(path))
                .map(|(p, _)| SharedString::from(*p)),
        );
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use cam_core::tool_kind::ToolKind;
    use gpui_kit::AssetSource;
    use gpui_kit::assets::IconName;

    use super::{APP_ICON, AppAssets, TOOL_ICONS};

    #[test]
    fn every_tool_kind_has_a_drawing() {
        for kind in ToolKind::ALL {
            let path = format!("tools/{}.svg", kind.slug());
            let svg = AppAssets.load(&path).unwrap();
            assert!(
                svg.is_some_and(|s| s.starts_with(b"<svg")),
                "{path} is not embedded"
            );
        }
        assert_eq!(TOOL_ICONS.len(), ToolKind::ALL.len(), "no stray drawings");
        assert_eq!(AppAssets.list("tools/").unwrap().len(), ToolKind::ALL.len());
    }

    #[test]
    fn app_icon_is_served() {
        let svg = AppAssets.load(APP_ICON).unwrap().unwrap();
        assert!(svg.starts_with(b"<svg"));
        assert!(
            AppAssets
                .list("brand/")
                .unwrap()
                .iter()
                .any(|p| p == APP_ICON)
        );
    }

    /// Every icon the application names resolves to an SVG.
    #[test]
    fn used_icons_are_embedded() {
        let used = [
            IconName::ArrowLeft,
            IconName::ArrowLeftRight,
            IconName::ClipboardList,
            IconName::LocateFixed,
            IconName::CircleX,
            IconName::ArrowDown,
            IconName::ArrowRight,
            IconName::ArrowUp,
            IconName::Building2,
            IconName::FolderPlus,
            IconName::FolderSearch,
            IconName::Plus,
            IconName::Tags,
            IconName::TextSearch,
            IconName::Columns2,
            IconName::Copy,
            IconName::Eraser,
            IconName::ExternalLink,
            IconName::FileDown,
            IconName::Folder,
            IconName::FolderOpen,
            IconName::ListFilter,
            IconName::Moon,
            IconName::Play,
            IconName::RefreshCw,
            IconName::RotateCcw,
            IconName::Search,
            IconName::Settings,
            IconName::Sun,
            IconName::X,
        ];
        for icon in used {
            let path = icon.path();
            let bytes = AppAssets.load(&path).unwrap();
            assert!(
                bytes.is_some_and(|b| b.starts_with(b"<svg")),
                "{path} is not embedded"
            );
        }
    }
}
