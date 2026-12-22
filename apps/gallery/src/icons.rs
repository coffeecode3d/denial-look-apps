//! The app's assets: Denial's icon set plus the glyphs Gallery draws that it
//! does not carry.

use std::borrow::Cow;

use gpui::{AssetSource, Hsla, Pixels, Result, SharedString, Svg, prelude::*, svg};

/// Glyphs Denial's own set lacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppIcon {
    ChevronLeft,
    HeartFilled,
    External,
    Edit,
}

const ALL: [AppIcon; 4] = [
    AppIcon::ChevronLeft,
    AppIcon::HeartFilled,
    AppIcon::External,
    AppIcon::Edit,
];

impl AppIcon {
    fn name(self) -> &'static str {
        match self {
            AppIcon::ChevronLeft => "chevron-left",
            AppIcon::HeartFilled => "heart-filled",
            AppIcon::External => "external",
            AppIcon::Edit => "edit",
        }
    }

    fn shapes(self) -> &'static str {
        match self {
            AppIcon::ChevronLeft => r#"<path d="M15 5l-7 7 7 7"/>"#,
            AppIcon::HeartFilled => {
                r#"<path fill="black" stroke="none" d="M12 20.2S3.8 15.2 3.8 9.5A4.7 4.7 0 0112 6.4a4.7 4.7 0 018.2 3.1c0 5.7-8.2 10.7-8.2 10.7z"/>"#
            }
            AppIcon::External => {
                r#"<path d="M13.5 4.5H19.5V10.5M19.5 4.5L11.5 12.5M17.5 14v4.5a1.5 1.5 0 01-1.5 1.5H5.5A1.5 1.5 0 014 18.5V8a1.5 1.5 0 011.5-1.5H10"/>"#
            }
            AppIcon::Edit => {
                r#"<path d="M4 20h16"/><path d="M5.5 16.5l9.8-9.8 3 3-9.8 9.8H5.5z"/><path d="M13.8 8.2l3 3"/>"#
            }
        }
    }

    fn path(self) -> String {
        format!("icons/{}.svg", self.name())
    }
}

/// `icon`, `size` lp square, in `color`.
pub fn icon(icon: AppIcon, size: Pixels, color: Hsla) -> Svg {
    svg()
        .path(icon.path())
        .flex_none()
        .size(size)
        .text_color(color)
}

fn document(icon: AppIcon) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{}</svg>"#,
        icon.shapes()
    )
}

/// Denial's icons, and this app's on top.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(icon) = ALL.iter().find(|icon| icon.path() == path) {
            return Ok(Some(Cow::Owned(document(*icon).into_bytes())));
        }
        denial_look_gpui::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = denial_look_gpui::Assets.list(path)?;
        paths.extend(
            ALL.iter()
                .map(|icon| SharedString::from(icon.path()))
                .filter(|icon| icon.starts_with(path)),
        );
        Ok(paths)
    }
}
