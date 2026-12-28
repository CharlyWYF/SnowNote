//! Keeps GPUI Component's theme in sync with the note paper colour. The
//! WYSIWYG editor paints its own text, but the rename field, link field,
//! menus and colour picker still use GPUI Component's theme.

use crate::{
    design::{self, Surface},
    storage::PaperColor,
};
use gpui::*;
use gpui_component::{Theme, ThemeMode};

pub fn sync(paper: PaperColor, cx: &mut App) {
    let mode = if paper.is_light() {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    if Theme::global(cx).mode != mode {
        Theme::change(mode, None, cx);
    }

    let foreground: Hsla = rgb(paper.foreground()).into();
    let muted: Hsla = design::placeholder_color(paper);

    let theme = Theme::global_mut(cx);
    Surface::for_paper(paper).apply(theme);
    // The note itself paints the paper behind every widget.
    theme.background = transparent_black();
    theme.foreground = foreground;
    theme.muted_foreground = muted;
    // A note's own paper is painted by the panel, so the scrollbar needs an
    // explicit thumb colour derived from that paper instead of relying on the
    // default theme's opaque background.
    theme.scrollbar = transparent_black();
    theme.scrollbar_thumb = Hsla::from(rgb(paper.muted())).opacity(0.55);
    theme.scrollbar_thumb_hover = Hsla::from(rgb(paper.muted())).opacity(0.8);
}
