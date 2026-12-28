use super::*;
impl Panel {
    pub(super) fn sync_editor_colors(&self, cx: &mut App) {
        markdown::sync_editor_colors(self.note.paper, cx);
    }

    pub(super) fn toggle_markdown_task(
        &mut self,
        offset: usize,
        checked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source = self.input.read(cx).value();
        let Some(marker) = source.as_bytes().get(offset..offset.saturating_add(3)) else {
            return;
        };
        if !match marker {
            b"[ ]" => !checked,
            b"[x]" | b"[X]" => checked,
            _ => false,
        } {
            return;
        }
        let Some(prefix) = source.get(..offset + 1) else {
            return;
        };
        let index = prefix.encode_utf16().count();
        self.input.update(cx, |input, cx| {
            input.replace_text_in_range(
                Some(index..index + 1),
                if checked { " " } else { "x" },
                window,
                cx,
            );
        });
    }

    pub(super) fn apply_markdown_format(
        &mut self,
        action: FormatAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editing {
            return;
        }
        platform::hide_tooltip(self.win);
        self.input.update(cx, |input, cx| {
            if input.marked_text_range(window, cx).is_some() {
                return;
            }
            if action.is_inline()
                && let Some(selection) = input.selected_text_range(false, window, cx)
                && !selection.range.is_empty()
            {
                let mut adjusted = None;
                if let Some(text) =
                    input.text_for_range(selection.range.clone(), &mut adjusted, window, cx)
                {
                    let replacement = action.apply_to_selection(&text);
                    if replacement != text {
                        input.replace_text_in_range(
                            Some(adjusted.unwrap_or(selection.range)),
                            &replacement,
                            window,
                            cx,
                        );
                    }
                }
                input.focus(window, cx);
                return;
            }

            let source = input.value();
            let mut position = input.cursor_position();
            let Some((start, line)) = source
                .split('\n')
                .scan(0, |offset, line| {
                    let start = *offset;
                    *offset += line.len() + 1;
                    Some((start, line))
                })
                .nth(position.line as usize)
            else {
                return;
            };
            let index = source[..start].encode_utf16().count();
            let old_len = line.encode_utf16().count() as u32;
            let replacement = if action == FormatAction::Rule {
                let previous_has_text = source[..start]
                    .strip_suffix('\n')
                    .and_then(|before| before.rsplit('\n').next())
                    .is_some_and(|previous| !previous.trim().is_empty());
                let (replacement, line_advance) =
                    FormatAction::insert_rule(line, previous_has_text);
                position.line += line_advance;
                position.character = 0;
                replacement
            } else {
                let replacement = action.apply(line);
                if replacement == line {
                    return;
                }
                let new_len = replacement.encode_utf16().count() as u32;
                let delta = i64::from(new_len) - i64::from(old_len);
                let shift = if action.is_inline() { delta / 2 } else { delta };
                position.character =
                    (i64::from(position.character) + shift).clamp(0, i64::from(new_len)) as u32;
                replacement
            };
            input.replace_text_in_range(
                Some(index..index + old_len as usize),
                &replacement,
                window,
                cx,
            );
            input.set_cursor_position(position, window, cx);
            input.focus(window, cx);
        });
    }

    pub(super) fn markdown_toolbar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let button_size = ((window.viewport_size().width - px(12.))
            / (FormatAction::TOOLBAR.len() + 1) as f32)
            .min(px(22.))
            .max(px(16.));
        let color = rgb(self.note.paper.foreground());
        let hover = rgb(self.note.paper.accent_color(design::INTERACTION_BLUE));
        let border = rgba(if self.note.paper.is_light() {
            0x25283125
        } else {
            0xffffff20
        });
        div()
            .flex()
            .h(px(design::TOOLBAR_BUTTON))
            .flex_shrink_0()
            .justify_center()
            .items_end()
            .pb(px(1.))
            .px_1()
            .border_t_1()
            .border_color(border)
            .children(
                FormatAction::TOOLBAR
                    .into_iter()
                    .map(|(action, icon, label)| (Some(action), icon, label))
                    .chain(std::iter::once((None, "md-image", "insert image")))
                    .map(|(action, icon, label)| {
                        design::icon_button(
                            icon,
                            button_size,
                            px(15.),
                            icon,
                            if self.icon_hover.is_some_and(|(key, _)| key == icon) {
                                hover
                            } else {
                                color
                            },
                        )
                        .on_hover(cx.listener(move |panel, inside: &bool, _, cx| {
                            if *inside {
                                panel.icon_motion = None;
                                panel.icon_hover = Some((icon, 1));
                                platform::show_tooltip_above_pointer(
                                    panel.win,
                                    label,
                                    Surface::for_paper(panel.note.paper),
                                );
                                cx.notify();
                            } else if panel.icon_hover.is_some_and(|(key, _)| key == icon) {
                                panel.icon_hover = None;
                                platform::hide_tooltip(panel.win);
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(
                            move |panel, _, window, cx| {
                                if let Some(action) = action {
                                    panel.apply_markdown_format(action, window, cx);
                                } else {
                                    platform::hide_tooltip(panel.win);
                                    send(Command::PickImages(panel.note.id));
                                }
                            },
                        ))
                    }),
            )
    }
}
