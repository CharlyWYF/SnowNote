use super::*;
use gpui::prelude::FluentBuilder;
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy)]
struct PaletteStyle {
    background: u32,
    panel: u32,
    control: u32,
    border: u32,
    fill: u32,
    selected: u32,
    text: u32,
    muted: u32,
    thumb_border: u32,
}

impl PaletteStyle {
    fn for_paper(paper: PaperColor) -> Self {
        if paper.is_light() {
            Self {
                background: 0xf8f8f9,
                panel: 0xececef,
                control: 0xe2e2e6,
                border: 0xc8c8cf,
                fill: 0xa0a0aa,
                selected: 0xffffff,
                text: 0x242429,
                muted: 0x5e5e68,
                thumb_border: 0x8e8e98,
            }
        } else {
            Self {
                background: 0x18181a,
                panel: 0x242426,
                control: 0x2d2d2f,
                border: 0x424245,
                fill: 0x49494c,
                selected: 0x49494c,
                text: 0xf3f3f4,
                muted: 0xa4a4a8,
                thumb_border: 0x151517,
            }
        }
    }
}

pub(super) struct PaletteTransition {
    from: f32,
    started: Instant,
}

impl Panel {
    pub(super) fn paper_color_picker(&self, window: &Window, cx: &Context<Self>) -> Div {
        let selected = self.note.paper;
        let panel = cx.weak_entity();
        let open = self.color_picker_open;
        let on_hover = panel.clone();
        let frame = self
            .icon_hover
            .filter(|(key, _)| *key == "palette")
            .map_or(0, |(_, frame)| frame);
        let color = if frame != 0 || self.color_picker_open {
            selected.accent_color(design::INTERACTION_BLUE)
        } else {
            design::toolbar_icon_color(selected)
        };
        let trigger = design::icon_button(
            "paper-color-swatch",
            px(design::TOOLBAR_BUTTON),
            px(design::TOOLBAR_ICON),
            format!("palette/{frame}"),
            rgb(color),
        )
        .opacity(if open { 1. } else { self.alpha })
        .on_hover(move |inside, _, cx| {
            let _ = on_hover.update(cx, |panel, cx| {
                panel.hover_icon("palette", "note color", *inside, cx);
            });
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |panel, _, window, cx| {
                if panel.folded {
                    return;
                }
                panel.set_color_picker_open(!open, cx);
                if !open {
                    panel.palette_focus.focus(window);
                } else {
                    panel.focus_editor(window, cx);
                }
            }),
        );

        let (progress, animating) = self.palette_progress();
        if animating && !self.folded {
            window.request_animation_frame();
        }
        div()
            .relative()
            .child(trigger)
            .children((!self.folded && (open || progress > 0.)).then(|| {
                div()
                    .absolute()
                    .left_0()
                    .top(px(design::TOOLBAR_BUTTON + 4.))
                    .child(
                        deferred(
                            anchored()
                                .offset(point(px(0.), px(-5. * (1. - progress))))
                                .snap_to_window_with_margin(px(8.))
                                .child(self.palette_contents(window, cx, progress)),
                        )
                        .with_priority(1),
                    )
            }))
    }

    fn palette_contents(
        &self,
        window: &Window,
        cx: &Context<Self>,
        progress: f32,
    ) -> impl IntoElement {
        let panel = cx.weak_entity();
        let open = self.color_picker_open;
        let paper = self.note.paper;
        let opacity = self.note.opacity_percent();
        let tooltip_surface = Surface::for_paper(paper);
        let style = PaletteStyle::for_paper(paper);
        let (dark, light) = PaperColor::PALETTE.split_at(PaperColor::DARK_COUNT);
        let colors = if paper.is_light() { light } else { dark };
        div()
            .id("paper-color-options")
            .flex()
            .flex_col()
            .gap_2()
            .w(px(160.))
            .p(px(8.))
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(style.border))
            .bg(rgb(style.background))
            .shadow_md()
            .max_h((window.viewport_size().height - px(64.)).max(px(64.)))
            .opacity(progress)
            .overflow_y_scroll()
            .when(open, |popover| {
                popover
                    .track_focus(&self.palette_focus)
                    .occlude()
                    .on_mouse_down_out(cx.listener(|panel, _, _, cx| {
                        panel.set_color_picker_open(false, cx);
                    }))
            })
            .child(Self::paper_theme_switch(panel.clone(), paper, style))
            .children(colors.chunks(5).map(|row| {
                div()
                    .flex()
                    .justify_between()
                    .px_0p5()
                    .children(row.iter().map(|&(color, name, shade)| {
                        let panel = panel.clone();
                        div()
                            .id(name)
                            .size(px(24.))
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(if color == paper {
                                style.text
                            } else {
                                style.border
                            }))
                            .bg(rgb(shade))
                            .cursor_pointer()
                            .hover(move |el| el.border_color(rgb(style.muted)))
                            .on_hover(move |inside, window, _| {
                                let owner = platform::window_ref(window);
                                if open && *inside {
                                    platform::show_tooltip_above_pointer(
                                        owner,
                                        name,
                                        tooltip_surface,
                                    );
                                } else {
                                    platform::hide_tooltip(owner);
                                }
                            })
                            .on_click(move |_, _, cx| {
                                let _ =
                                    panel.update(cx, |panel, cx| panel.set_paper_color(color, cx));
                            })
                    }))
            }))
            .child(Self::opacity_control(panel.clone(), opacity, style))
    }

    fn palette_progress(&self) -> (f32, bool) {
        let target = if self.color_picker_open { 1. } else { 0. };
        let Some(transition) = &self.palette_transition else {
            return (target, false);
        };
        let duration = if self.color_picker_open { 180. } else { 140. };
        let time = transition.started.elapsed().as_secs_f32() * 1000. / duration;
        if time >= 1. {
            return (target, false);
        }
        let eased = if self.color_picker_open {
            1. - (1. - time).powi(3)
        } else {
            time * time * (3. - 2. * time)
        };
        (transition.from + (target - transition.from) * eased, true)
    }

    pub(super) fn set_color_picker_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.color_picker_open == open {
            return;
        }
        let (from, _) = self.palette_progress();
        self.color_picker_open = open;
        self.palette_transition = platform::animations_enabled().then(|| PaletteTransition {
            from,
            started: Instant::now(),
        });
        if open {
            self.close_file_menu(cx);
        } else if std::mem::take(&mut self.opacity_dragging) {
            send(Command::Changed(self.note.id));
        }
        platform::hide_tooltip(self.win);
        cx.notify();
    }

    fn paper_theme_switch(panel: WeakEntity<Self>, paper: PaperColor, style: PaletteStyle) -> Div {
        div()
            .relative()
            .flex()
            .p_0p5()
            .h(px(32.))
            .rounded(px(8.))
            .bg(rgb(style.panel))
            .child(
                div().absolute().inset(px(2.)).child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left(relative(if paper.is_light() { 0. } else { 0.5 }))
                        .w(relative(0.5))
                        .rounded(px(5.))
                        .bg(rgb(style.selected)),
                ),
            )
            .children([(true, "浅色"), (false, "深色")].map(|(light, label)| {
                let panel = panel.clone();
                div()
                    .id(label)
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.))
                    .font_weight(if light == paper.is_light() {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(rgb(if light == paper.is_light() {
                        style.text
                    } else {
                        style.muted
                    }))
                    .cursor_pointer()
                    .child(label)
                    .on_click(move |_, _, cx| {
                        let _ = panel.update(cx, |panel, cx| {
                            let current = panel.note.paper;
                            if current.is_light() != light {
                                panel.set_paper_color(paired_paper(current), cx);
                            }
                        });
                    })
            }))
    }

    fn set_paper_color(&mut self, color: PaperColor, cx: &mut Context<Self>) {
        if self.color_picker_open && self.note.paper != color {
            self.note.paper = color;
            crate::theme::sync(color, cx);
            self.editor
                .update(cx, |editor, cx| editor.set_paper(color, cx));
            cx.notify();
            send(Command::Changed(self.note.id));
        }
    }

    fn opacity_control(
        panel: WeakEntity<Self>,
        opacity: u8,
        style: PaletteStyle,
    ) -> impl IntoElement {
        let thumb_width = px(12.);
        let thumb_inset = thumb_width / 2. + px(1.);
        let min = Note::MIN_OPACITY_PERCENT;
        let fill = f32::from(opacity - min) / f32::from(100 - min);
        let bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let track_bounds = bounds.clone();
        let pointer_value = move |x: Pixels| {
            let track = bounds.get();
            let ratio = (x - track.left() - thumb_inset)
                / (track.size.width - thumb_inset * 2.).max(px(1.));
            min + (ratio.clamp(0., 1.) * f32::from(100 - min)).round() as u8
        };
        let press = panel.clone();
        let drag = panel.clone();
        let finish = move |_: &MouseUpEvent, _: &mut Window, cx: &mut App| {
            let _ = panel.update(cx, |panel, _| {
                if std::mem::take(&mut panel.opacity_dragging) {
                    send(Command::Changed(panel.note.id));
                }
            });
        };
        div()
            .flex()
            .flex_col()
            .gap(px(3.))
            .p(px(6.))
            .rounded(px(8.))
            .bg(rgb(style.panel))
            .flex_shrink_0()
            .text_size(px(11.))
            .text_color(rgb(style.text))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child("透明度")
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_px()
                            .w(px(34.))
                            .h(px(18.))
                            .rounded(px(7.))
                            .border_1()
                            .border_color(rgb(style.border))
                            .bg(rgb(style.control))
                            .child(opacity.to_string())
                            .child(
                                div()
                                    .text_size(px(9.))
                                    .text_color(rgb(style.muted))
                                    .child("%"),
                            ),
                    ),
            )
            .child(
                div()
                    .id("note-opacity")
                    .relative()
                    .w_full()
                    .h(px(28.))
                    .cursor_pointer()
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .top(px(5.))
                            .bottom(px(5.))
                            .rounded(px(5.))
                            .border_1()
                            .border_color(rgb(style.border))
                            .overflow_hidden()
                            .bg(rgb(style.control))
                            .child(div().h_full().w(relative(fill)).bg(rgb(style.fill))),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(thumb_inset)
                            .right(thumb_inset)
                            .top(px(2.))
                            .child(
                                div()
                                    .absolute()
                                    .left(relative(fill))
                                    .ml(-thumb_width / 2.)
                                    .w(thumb_width)
                                    .h(px(24.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(rgb(style.thumb_border))
                                    .bg(linear_gradient(
                                        180.,
                                        linear_color_stop(rgb(0xf5f5f6), 0.),
                                        linear_color_stop(rgb(0xc7c7cb), 1.),
                                    ))
                                    .shadow_sm(),
                            ),
                    )
                    .child(
                        canvas(
                            move |bounds, _, _| track_bounds.set(bounds),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .on_mouse_down(MouseButton::Left, {
                        let pointer_value = pointer_value.clone();
                        move |event, _, cx| {
                            let _ = press.update(cx, |panel, cx| {
                                if panel.color_picker_open {
                                    panel.opacity_dragging = true;
                                    panel.set_opacity(pointer_value(event.position.x), cx);
                                }
                            });
                        }
                    })
                    .on_mouse_move(move |event, _, cx| {
                        if event.dragging() {
                            let _ = drag.update(cx, |panel, cx| {
                                if panel.opacity_dragging {
                                    panel.set_opacity(pointer_value(event.position.x), cx);
                                }
                            });
                        }
                    })
                    .on_mouse_up(MouseButton::Left, finish.clone())
                    .on_mouse_up_out(MouseButton::Left, finish),
            )
    }

    pub(super) fn set_opacity(&mut self, value: u8, cx: &mut Context<Self>) {
        if self.note.opacity_percent() != value {
            self.note.opacity_percent = (value != 100).then_some(value);
            cx.notify();
        }
    }
}

fn paired_paper(paper: PaperColor) -> PaperColor {
    use PaperColor::*;
    match paper {
        Charcoal => White,
        White => Charcoal,
        Slate => LightGray,
        LightGray => Slate,
        Denim => MistBlue,
        MistBlue => Denim,
        Teal => MistTeal,
        MistTeal => Teal,
        Moss => PaleGreen,
        PaleGreen => Moss,
        Olive => PaleYellow,
        PaleYellow => Olive,
        Sand => Ivory,
        Ivory => Sand,
        Terracotta => PalePeach,
        PalePeach => Terracotta,
        Rose => DustyPink,
        DustyPink => Rose,
        Plum => Lavender,
        Lavender => Plum,
    }
}
