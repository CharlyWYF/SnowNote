use crate::storage::PaperColor;
use gpui::*;
use gpui_component::{Selectable, Theme};
use std::time::Duration;

pub const PAPER_RADIUS: f32 = 15.;
pub const POPUP_RADIUS: f32 = 11.;
pub const CONTROL_RADIUS: f32 = 7.;
#[cfg(windows)]
pub const TOOLTIP_RADIUS: f32 = 7.;
#[cfg(windows)]
pub const TOOLTIP_WINDOW_GAP: f32 = 18.;
#[cfg(windows)]
pub const TOOLTIP_POINTER_GAP: f32 = 30.;
pub const TOOLBAR_BUTTON: f32 = 27.;
pub const TOOLBAR_ICON: f32 = 16.;
pub const INTERACTION_BLUE: u32 = 0x78b7ff;
pub const DANGER: u32 = 0xf37575;
pub const DANGER_HOVER: u32 = 0xff8e8e;
pub const COLOR_PICKER_BACKGROUND: u32 = 0xe1e4e9;
pub const COLOR_PICKER_BORDER: u32 = 0xc8ced7;

pub const DOCK_FRAME_INTERVAL: Duration = Duration::from_millis(8);
pub const DOCK_OPEN_DURATION: Duration = Duration::from_millis(331);
pub const DOCK_CLOSE_DURATION: Duration = Duration::from_millis(291);
#[cfg(windows)]
pub const DOCK_REBOUND_DISTANCE: f32 = 55.;
#[cfg(windows)]
pub const DOCK_EDGE_REBOUND_DISTANCE: f32 = 27.;

pub fn placeholder_color(paper: PaperColor) -> Hsla {
    Hsla::from(rgb(paper.muted())).opacity(0.72)
}

pub fn paper_surface(paper: PaperColor, opacity: f32) -> Div {
    div()
        .opacity(opacity)
        .bg(rgb(paper.rgb()))
        .rounded(px(PAPER_RADIUS))
        .border_1()
        .border_color(rgba(if paper.is_light() {
            0x25283138
        } else {
            0xffffff21
        }))
}

#[cfg(windows)]
pub fn dock_easing(progress: f32) -> f32 {
    let sample = |t: f32, first: f32, second: f32| {
        let rest = 1. - t;
        3. * rest * rest * t * first + 3. * rest * t * t * second + t * t * t
    };
    let (mut low, mut high) = (0., 1.);
    for _ in 0..12 {
        let mid = (low + high) / 2.;
        if sample(mid, 0.34, 0.64) < progress {
            low = mid;
        } else {
            high = mid;
        }
    }
    sample((low + high) / 2., 1.72, 1.)
}

#[derive(Clone, Copy)]
pub struct Surface {
    pub background: u32,
    pub foreground: u32,
    #[cfg(windows)]
    pub muted: u32,
    pub border: u32,
    pub hover: u32,
    pub accent: u32,
}

impl Surface {
    pub fn for_paper(paper: PaperColor) -> Self {
        Self::for_light(paper.is_light())
    }

    #[cfg(windows)]
    pub fn for_appearance(appearance: WindowAppearance) -> Self {
        Self::for_light(matches!(
            appearance,
            WindowAppearance::Light | WindowAppearance::VibrantLight
        ))
    }

    fn for_light(light: bool) -> Self {
        if light {
            Self {
                background: 0xfaf9f6,
                foreground: 0x272c35,
                #[cfg(windows)]
                muted: 0x535e6c,
                border: 0xd6d9de,
                hover: 0xe9edf4,
                accent: 0x315e99,
            }
        } else {
            Self {
                background: 0x242831,
                foreground: 0xf0f2f7,
                #[cfg(windows)]
                muted: 0xb4bfd0,
                border: 0x414955,
                hover: 0x353d4a,
                accent: 0xa7c7ff,
            }
        }
    }

    pub fn apply(self, theme: &mut Theme) {
        theme.popover = rgb(self.background).into();
        theme.popover_foreground = rgb(self.foreground).into();
        theme.border = rgb(self.border).into();
        theme.accent = rgb(self.hover).into();
        theme.accent_foreground = rgb(self.foreground).into();
        theme.radius = px(POPUP_RADIUS);
        theme.radius_lg = px(PAPER_RADIUS);
    }
}

pub fn icon_button(
    id: &'static str,
    target: Pixels,
    glyph: Pixels,
    icon: impl Into<SharedString>,
    color: Rgba,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(target)
        .rounded(px(CONTROL_RADIUS))
        .cursor_pointer()
        .child(svg().path(icon).size(glyph).text_color(color))
}

pub struct IconPopoverTrigger {
    button: Stateful<Div>,
    selected: bool,
}

impl IconPopoverTrigger {
    pub fn new(button: Stateful<Div>) -> Self {
        Self {
            button,
            selected: false,
        }
    }
}

impl Selectable for IconPopoverTrigger {
    fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.selected
    }
}

impl IntoElement for IconPopoverTrigger {
    type Element = Stateful<Div>;

    fn into_element(self) -> Self::Element {
        if self.selected {
            self.button.opacity(1.)
        } else {
            self.button
        }
    }
}
