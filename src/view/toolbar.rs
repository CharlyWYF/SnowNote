use super::*;
use crate::theme;
use snownote::richtext::BlockKind;

impl Panel {
    #[allow(clippy::too_many_arguments)]
    fn toolbar_icon_button(
        &self,
        cx: &mut Context<Self>,
        key: &'static str,
        icon: &'static str,
        label: &'static str,
        active: bool,
        size: Pixels,
        on_click: impl Fn(&mut Panel, &ClickEvent, &mut Window, &mut Context<Panel>) + 'static,
    ) -> Stateful<Div> {
        let paper = self.note.paper;
        let hovered = self.icon_hover.is_some_and(|(hover, _)| hover == key);
        let color = if hovered || active {
            rgb(paper.accent_color(design::INTERACTION_BLUE))
        } else {
            rgb(paper.foreground())
        };
        design::icon_button(key, size, px(15.), icon, color)
            .bg(if active {
                let active_bg: Hsla = rgba(if paper.is_light() {
                    0x579dff26
                } else {
                    0xa7c7ff26
                })
                .into();
                active_bg
            } else {
                transparent_black()
            })
            .on_hover(cx.listener(move |panel, inside: &bool, _, cx| {
                if *inside {
                    panel.icon_motion = None;
                    panel.icon_hover = Some((key, 1));
                    platform::show_tooltip_above_pointer(
                        panel.win,
                        label,
                        Surface::for_paper(panel.note.paper),
                    );
                    cx.notify();
                } else if panel.icon_hover.is_some_and(|(hover, _)| hover == key) {
                    panel.icon_hover = None;
                    platform::hide_tooltip(panel.win);
                    cx.notify();
                }
            }))
            .on_click(cx.listener(on_click))
    }

    fn toolbar_heading_button(
        &self,
        cx: &mut Context<Self>,
        level: u8,
        active: bool,
        size: Pixels,
    ) -> Stateful<Div> {
        let paper = self.note.paper;
        let key = match level {
            1 => "h1",
            2 => "h2",
            _ => "h3",
        };
        let hovered = self.icon_hover.is_some_and(|(hover, _)| hover == key);
        let color = if hovered || active {
            rgb(paper.accent_color(design::INTERACTION_BLUE))
        } else {
            rgb(paper.foreground())
        };
        div()
            .id(("toolbar-heading", level as usize))
            .flex()
            .items_center()
            .justify_center()
            .size(size)
            .rounded(px(design::CONTROL_RADIUS))
            .cursor_pointer()
            .text_size(px(if level == 1 { 13. } else { 12. }))
            .font_weight(FontWeight::BOLD)
            .text_color(color)
            .bg(if active {
                let active_bg: Hsla = rgba(if paper.is_light() {
                    0x579dff26
                } else {
                    0xa7c7ff26
                })
                .into();
                active_bg
            } else {
                transparent_black()
            })
            .child(format!("H{level}"))
            .on_hover(cx.listener(move |panel, inside: &bool, _, cx| {
                if *inside {
                    panel.icon_motion = None;
                    panel.icon_hover = Some((key, 1));
                    platform::show_tooltip_above_pointer(
                        panel.win,
                        match level {
                            1 => "标题 1",
                            2 => "标题 2",
                            _ => "标题 3",
                        },
                        Surface::for_paper(panel.note.paper),
                    );
                    cx.notify();
                } else if panel.icon_hover.is_some_and(|(hover, _)| hover == key) {
                    panel.icon_hover = None;
                    platform::hide_tooltip(panel.win);
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |panel, _, window, cx| {
                platform::hide_tooltip(panel.win);
                panel
                    .editor
                    .update(cx, |editor, cx| editor.toggle_heading(level, window, cx));
                panel.focus_editor(window, cx);
            }))
    }

    pub(super) fn editor_toolbar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let state = self.editor.read(cx).toolbar_state();
        let button_size = ((self.content_width(window) - px(12.)) / 10.).clamp(px(18.), px(24.));
        div()
            .flex()
            .h(px(design::TOOLBAR_BUTTON + 2.))
            .flex_shrink_0()
            .justify_center()
            .items_center()
            .gap_1()
            .px_1()
            .border_t_1()
            .border_color(rgba(if self.note.paper.is_light() {
                0x25283125
            } else {
                0xffffff20
            }))
            .child(self.toolbar_heading_button(cx, 1, state.heading == Some(1), button_size))
            .child(self.toolbar_heading_button(cx, 2, state.heading == Some(2), button_size))
            .child(self.toolbar_heading_button(cx, 3, state.heading == Some(3), button_size))
            .child(self.toolbar_icon_button(
                cx,
                "md-bold",
                "md-bold",
                "加粗",
                state.bold,
                button_size,
                |panel, _, window, cx| {
                    panel
                        .editor
                        .update(cx, |editor, cx| editor.toggle_bold(window, cx));
                    panel.focus_editor(window, cx);
                },
            ))
            .child(self.toolbar_icon_button(
                cx,
                "md-list",
                "md-list",
                "无序列表",
                state.bullet,
                button_size,
                |panel, _, window, cx| {
                    panel.editor.update(cx, |editor, cx| {
                        editor.toggle_list(BlockKind::Bullet, window, cx)
                    });
                    panel.focus_editor(window, cx);
                },
            ))
            .child(self.toolbar_icon_button(
                cx,
                "md-ordered",
                "md-ordered",
                "有序列表",
                state.ordered,
                button_size,
                |panel, _, window, cx| {
                    panel.editor.update(cx, |editor, cx| {
                        editor.toggle_list(BlockKind::Ordered, window, cx)
                    });
                    panel.focus_editor(window, cx);
                },
            ))
            .child(self.toolbar_icon_button(
                cx,
                "md-todo",
                "md-checked",
                "待办列表",
                state.todo,
                button_size,
                |panel, _, window, cx| {
                    panel.editor.update(cx, |editor, cx| {
                        editor.toggle_list(BlockKind::Todo(false), window, cx)
                    });
                    panel.focus_editor(window, cx);
                },
            ))
            .child(self.toolbar_icon_button(
                cx,
                "md-image",
                "md-image",
                "插入图片",
                false,
                button_size,
                |panel, _, _, _| {
                    send(Command::PickImages(panel.note.id));
                },
            ))
            .child(self.toolbar_icon_button(
                cx,
                "link",
                "link",
                "链接",
                state.link || self.link_input.is_some(),
                button_size,
                |panel, _, window, cx| panel.open_link_dialog(window, cx),
            ))
    }

    pub(super) fn open_link_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.folded {
            return;
        }
        if let Some(link) = self.link_input.as_ref() {
            link.input.update(cx, |input, cx| input.focus(window, cx));
            return;
        }
        platform::hide_tooltip(self.win);
        theme::sync(self.note.paper, cx);
        let state = self.editor.read(cx).link_dialog_state();
        let initial = state.url.clone().unwrap_or_default();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("https://example.com")
                .default_value(initial)
        });
        cx.subscribe_in(
            &input,
            window,
            |panel, input, event: &InputEvent, window, cx| {
                if !panel
                    .link_input
                    .as_ref()
                    .is_some_and(|link| link.input == *input)
                {
                    return;
                }
                match event {
                    InputEvent::PressEnter { .. } => panel.confirm_link(window, cx),
                    InputEvent::Blur => {
                        panel.link_input = None;
                        panel.link_error = None;
                        cx.notify();
                    }
                    InputEvent::Change => {
                        panel.link_error = None;
                        cx.notify();
                    }
                    InputEvent::Focus => {}
                }
            },
        )
        .detach();
        input.update(cx, |input, cx| input.focus(window, cx));
        self.link_input = Some(LinkEditor {
            input,
            can_remove: state.can_remove,
        });
        self.link_error = None;
        cx.notify();
    }

    fn confirm_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link_input.as_ref() else {
            return;
        };
        let value = link.input.read(cx).value().trim().to_owned();
        let can_remove = link.can_remove;
        if value.is_empty() {
            if can_remove {
                self.remove_link(window, cx);
            } else {
                self.link_error = Some("请输入链接地址".into());
                cx.notify();
            }
            return;
        }
        let ok = self
            .editor
            .update(cx, |editor, cx| editor.confirm_link(&value, window, cx));
        if !ok {
            self.link_error = Some("请输入 http、https 或 mailto 链接".into());
            if let Some(link) = self.link_input.as_ref() {
                link.input.update(cx, |input, cx| input.focus(window, cx));
            }
            cx.notify();
            return;
        }
        self.link_input = None;
        self.link_error = None;
        self.focus_editor(window, cx);
        cx.notify();
    }

    fn remove_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let removed = self
            .editor
            .update(cx, |editor, cx| editor.remove_link(window, cx));
        if removed {
            self.link_input = None;
            self.link_error = None;
            self.focus_editor(window, cx);
            cx.notify();
        }
    }

    pub(super) fn link_strip(&self, _window: &Window, cx: &mut Context<Self>) -> Div {
        let Some(link) = self.link_input.as_ref() else {
            return div();
        };
        let paper = self.note.paper;
        let foreground = rgb(paper.foreground());
        let hover = rgb(paper.accent_color(design::INTERACTION_BLUE));
        let danger = rgb(paper.accent_color(design::DANGER));
        let input = Input::new(&link.input)
            .appearance(false)
            .bordered(true)
            .focus_bordered(true)
            .rounded(px(design::CONTROL_RADIUS))
            .h(px(26.))
            .text_size(px(12.))
            .bg(rgba(if paper.is_light() {
                0x0000000c
            } else {
                0xffffff12
            }))
            .w_full();
        let small_button = |id: &'static str, label: &'static str, color: Rgba| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .h(px(24.))
                .px(px(6.))
                .flex_shrink_0()
                .rounded(px(design::CONTROL_RADIUS))
                .cursor_pointer()
                .text_size(px(11.))
                .text_color(color)
                .hover(move |style| style.bg(rgba(0x579dff26)))
                .child(label)
        };
        let mut row = div()
            .flex()
            .items_center()
            .gap_1()
            .px(px(10.))
            .h(px(36.))
            .w_full()
            .child(div().flex_1().min_w_0().child(input));
        if link.can_remove {
            row = row.child(
                small_button("link-remove", "移除", danger)
                    .on_click(cx.listener(|panel, _, window, cx| panel.remove_link(window, cx))),
            );
        }
        row = row
            .child(
                small_button("link-cancel", "取消", foreground).on_click(cx.listener(
                    |panel, _, window, cx| {
                        panel.link_input = None;
                        panel.link_error = None;
                        panel.focus_editor(window, cx);
                        cx.notify();
                    },
                )),
            )
            .child(
                small_button("link-confirm", "确定", hover)
                    .on_click(cx.listener(|panel, _, window, cx| panel.confirm_link(window, cx))),
            );

        let mut strip = div()
            .flex()
            .flex_col()
            .w_full()
            .flex_shrink_0()
            .capture_key_down(cx.listener(|panel, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key.eq_ignore_ascii_case("escape") {
                    panel.link_input = None;
                    panel.link_error = None;
                    panel.focus_editor(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(row);
        if let Some(error) = &self.link_error {
            strip = strip.child(
                div()
                    .px(px(12.))
                    .pb(px(4.))
                    .text_size(px(11.))
                    .text_color(danger)
                    .child(error.clone()),
            );
        }
        strip
    }
}
