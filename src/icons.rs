use gpui::{AssetSource, Result, SharedString};
use std::borrow::Cow;

// Kubai Icons 0.33.1 line geometry with the solid-tint variant (MIT).
// Each file contains the resting SVG, then 17 hover samples.
const ICONS: &[(&str, &str)] = &[
    (
        "badge-plus",
        include_str!("../assets/kubai/solid-tint/badge-plus.frames"),
    ),
    (
        "file-input",
        include_str!("../assets/kubai/solid-tint/file-input.frames"),
    ),
    (
        "file-down",
        include_str!("../assets/kubai/solid-tint/file-down.frames"),
    ),
    (
        "palette",
        include_str!("../assets/kubai/solid-tint/palette.frames"),
    ),
    (
        "pin-off",
        include_str!("../assets/kubai/solid-tint/pin-off.frames"),
    ),
    (
        "pin-fill",
        include_str!("../assets/kubai/solid-tint/pin-fill.frames"),
    ),
    (
        "circle-x",
        include_str!("../assets/kubai/solid-tint/circle-x.frames"),
    ),
    (
        "circle-plus",
        include_str!("../assets/kubai/solid-tint/circle-plus.frames"),
    ),
];

pub const LAST_HOVER_FRAME: usize = 17;

pub fn frame(name: &str, index: usize) -> Option<&'static [u8]> {
    ICONS
        .iter()
        .find(|(key, _)| *key == name)?
        .1
        .lines()
        .nth(index)
        .map(str::as_bytes)
}

pub struct ToolbarIcons;

impl AssetSource for ToolbarIcons {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let tray: Option<&'static [u8]> = match path {
            "tray-new" => Some(include_bytes!("../assets/kubai/outline/circle-plus.svg")),
            "tray-open" => Some(include_bytes!("../assets/kubai/outline/file-input.svg")),
            "tray-note" => Some(include_bytes!("../assets/kubai/outline/sticky-note.svg")),
            "tray-quit" => Some(include_bytes!("../assets/kubai/outline/log-out.svg")),
            "md-bold" => Some(include_bytes!("../assets/kubai/markdown/bold.svg")),
            "md-italic" => Some(include_bytes!("../assets/kubai/markdown/italic.svg")),
            "md-strike" => Some(include_bytes!("../assets/kubai/markdown/strikethrough.svg")),
            "md-heading" => Some(include_bytes!("../assets/kubai/markdown/heading.svg")),
            "md-list" => Some(include_bytes!("../assets/kubai/markdown/list.svg")),
            "md-ordered" => Some(include_bytes!("../assets/kubai/markdown/list-ordered.svg")),
            "md-todo" => Some(include_bytes!("../assets/kubai/markdown/list-todo.svg")),
            "md-quote" => Some(include_bytes!("../assets/kubai/markdown/quote.svg")),
            "md-code" => Some(include_bytes!("../assets/kubai/markdown/code.svg")),
            "md-rule" => Some(include_bytes!("../assets/kubai/markdown/rule.svg")),
            "md-image" => Some(include_bytes!("../assets/md-image.svg")),
            "md-checked" => Some(include_bytes!("../assets/kubai/markdown/checkbox.svg")),
            "md-unchecked" => Some(include_bytes!(
                "../assets/kubai/markdown/checkbox-empty.svg"
            )),
            "link" => Some(include_bytes!("../assets/link.svg")),
            _ => None,
        };
        if let Some(bytes) = tray {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        let Some((name, index)) = path.split_once('/') else {
            return Ok(None);
        };
        Ok(index
            .parse()
            .ok()
            .and_then(|index| frame(name, index))
            .map(Cow::Borrowed))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .flat_map(|(name, _)| {
                (0..=LAST_HOVER_FRAME).map(move |index| format!("{name}/{index}"))
            })
            .filter(|name| name.starts_with(path))
            .map(Into::into)
            .collect())
    }
}
