use super::*;
impl Panel {
    pub(super) fn paper_color_picker(&self, cx: &Context<Self>) -> impl IntoElement {
        let selected = self.note.paper;
        let id = self.note.id;
        let panel = cx.weak_entity();
        let on_open = panel.clone();
        let on_hover = panel.clone();
        let frame = self
            .icon_hover
            .filter(|(key, _)| *key == "palette")
            .map_or(0, |(_, frame)| frame);
        let color = if frame != 0 {
            selected.accent_color(design::INTERACTION_BLUE)
        } else {
            selected.foreground()
        };
        let trigger = design::icon_button(
            "paper-color-swatch",
            px(design::TOOLBAR_BUTTON),
            px(design::TOOLBAR_ICON),
            format!("palette/{frame}"),
            rgb(color),
        )
        .opacity(self.alpha)
        .on_hover(move |inside, _, cx| {
            let _ = on_hover.update(cx, |panel, cx| {
                panel.hover_icon("palette", "note color", *inside, cx);
            });
        });

        Popover::new("paper-color-picker")
            .anchor(Corner::TopRight)
            .bg(rgb(design::COLOR_PICKER_BACKGROUND))
            .border_color(rgb(design::COLOR_PICKER_BORDER))
            .rounded(px(design::POPUP_RADIUS))
            .open(self.color_picker_open)
            .on_open_change(move |open, _, cx| {
                let _ = on_open.update(cx, |panel, cx| {
                    panel.color_picker_open = *open;
                    platform::hide_tooltip(panel.win);
                    cx.notify();
                });
            })
            .trigger(design::IconPopoverTrigger::new(trigger))
            .content(move |_, window, cx| {
                let popup = cx.weak_entity();
                let palette_row = |colors: &[(PaperColor, &'static str, u32)], surface: Surface| {
                    div()
                        .flex()
                        .gap_1()
                        .children(colors.iter().map(|&(color, name, shade)| {
                            let panel = panel.clone();
                            let popup = popup.clone();
                            div()
                                .id(name)
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(26.))
                                .rounded_full()
                                .border_2()
                                .border_color(rgb(if color == selected {
                                    surface.foreground
                                } else {
                                    surface.border
                                }))
                                .bg(rgb(shade))
                                .cursor_pointer()
                                .hover(move |el| el.border_color(rgb(surface.accent)))
                                .on_hover(move |inside, window, _| {
                                    let owner = platform::window_ref(window);
                                    if *inside {
                                        platform::show_tooltip_above_pointer(owner, name, surface);
                                    } else {
                                        platform::hide_tooltip(owner);
                                    }
                                })
                                .on_click(move |_, window, cx| {
                                    let _ = popup.update(cx, |popup, cx| popup.dismiss(window, cx));
                                    if panel
                                        .update(cx, |panel, cx| {
                                            panel.note.paper = color;
                                            if panel.editing {
                                                panel.sync_editor_colors(cx);
                                                panel.input.update(cx, |input, cx| {
                                                    input.focus(window, cx)
                                                });
                                            }
                                            cx.notify();
                                        })
                                        .is_ok()
                                    {
                                        send(Command::Changed(id));
                                    }
                                })
                        }))
                };
                let group =
                    |title, colors: &[(PaperColor, &'static str, u32)], surface: Surface| {
                        div()
                            .flex()
                            .flex_col()
                            .flex_shrink_0()
                            .gap_1()
                            .p_2()
                            .rounded(px(design::CONTROL_RADIUS))
                            .border_1()
                            .border_color(rgb(surface.border))
                            .bg(rgb(surface.background))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(surface.foreground))
                                    .child(title),
                            )
                            .children(colors.chunks(5).map(|colors| palette_row(colors, surface)))
                    };
                let (dark, light) = PaperColor::PALETTE.split_at(PaperColor::DARK_COUNT);
                let opacity = panel
                    .upgrade()
                    .map_or(100, |panel| panel.read(cx).note.opacity_percent());
                div()
                    .id("paper-color-options")
                    .flex()
                    .flex_col()
                    .gap_2()
                    .max_h((window.viewport_size().height - px(64.)).max(px(64.)))
                    .overflow_y_scroll()
                    .child(group(
                        "深色",
                        dark,
                        Surface::for_paper(PaperColor::Charcoal),
                    ))
                    .child(group("浅色", light, Surface::for_paper(PaperColor::White)))
                    .child(Self::opacity_control(panel.clone(), opacity))
            })
    }

    pub(super) fn opacity_control(panel: WeakEntity<Self>, opacity: u8) -> impl IntoElement {
        let surface = Surface::for_paper(PaperColor::White);
        let min = Note::MIN_OPACITY_PERCENT;
        let fill = f32::from(opacity - min) / f32::from(100 - min);
        let bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let track_bounds = bounds.clone();
        let pointer_value = move |x: Pixels| {
            let track = bounds.get();
            let ratio = (x - track.left()) / track.size.width.max(px(1.));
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
            .gap_1()
            .flex_shrink_0()
            .p_2()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(px(12.))
                    .text_color(rgb(surface.foreground))
                    .child("不透明度")
                    .child(format!("{opacity}%")),
            )
            .child(
                div()
                    .id("note-opacity")
                    .relative()
                    .h(px(23.))
                    .w_full()
                    .rounded_full()
                    .overflow_hidden()
                    .cursor_pointer()
                    .bg(rgb(surface.border))
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left_0()
                            .w(relative(fill))
                            .rounded_full()
                            .bg(rgb(surface.accent)),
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
                                panel.opacity_dragging = true;
                                panel.set_opacity(pointer_value(event.position.x), cx);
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
