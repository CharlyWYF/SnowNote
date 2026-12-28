use super::*;
impl Panel {
    pub fn blur(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.folded {
            return;
        }
        platform::hide_tooltip(self.win);
        if platform::pointer_is_outside(self.win) {
            self.fade_to(false, cx);
        }
        self.commit_rename(true, cx);
        if self.color_picker_open || self.text_menu.is_some() {
            self.color_picker_open = false;
            self.text_menu = None;
            cx.notify();
        }
        if self.editing {
            self.finish_editing(window, cx);
        }
    }

    pub(super) fn edit_at(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.input.read(cx).value();
        let offset = text.floor_char_boundary(
            self.reading
                .source_at(position)
                .unwrap_or(0)
                .min(text.len()),
        );
        let prefix = &text[..offset];
        let line = prefix.bytes().filter(|byte| *byte == b'\n').count();
        let column = prefix
            .rsplit('\n')
            .next()
            .unwrap_or_default()
            .chars()
            .count();
        self.editing = true;
        #[cfg(windows)]
        {
            self.editor_entry = Some(position);
        }
        self.editor_scroll_anchor = None;
        self.reading = ReadingSelection::default();
        self.sync_editor_colors(cx);
        self.input.update(cx, |input, cx| {
            input.set_cursor_position(Position::new(line as u32, column as u32), window, cx);
        });
        cx.notify();
    }

    pub(super) fn editor_line_metrics(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(Pixels, Pixels, Pixels)> {
        self.input.update(cx, |input, cx| {
            let text = input.value();
            let cursor = text[..input.cursor()].encode_utf16().count();
            let caret = input.bounds_for_range(cursor..cursor, Bounds::default(), window, cx)?;
            // GPUI Component clamps offsets before its rendered range to the
            // beginning of the first laid-out line, in document coordinates.
            let first = input.bounds_for_range(0..0, Bounds::default(), window, cx)?;
            (caret.top() >= first.top()).then_some((caret.top(), first.top(), caret.size.height))
        })
    }

    pub(super) fn finish_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let height = self.reading_scroll.bounds().size.height;
        let relative_y = self.editor_line_metrics(window, cx).map_or(
            height / 3.,
            |(caret, first, line_height)| {
                let scroll = self.editor_scroll_anchor.map_or_else(
                    || {
                        if first > px(0.) {
                            first + line_height
                        } else {
                            first
                        }
                    },
                    |(initial_first, initial_scroll)| {
                        (initial_scroll + first - initial_first).max(px(0.))
                    },
                );
                // Wrapped source and Markdown blocks may have different heights.
                // Use the same vertical anchor wherever the preview has room.
                (caret - scroll).clamp(px(0.), (height - line_height).max(px(0.)))
            },
        );
        self.reading_anchor = Some((self.input.read(cx).cursor(), relative_y));
        self.restoring_reading = !self.folded;
        self.editing = false;
        cx.notify();
    }

    pub(super) fn editor_element(input: &Entity<InputState>) -> Input {
        Input::new(input)
            .appearance(false)
            .bordered(false)
            .focus_bordered(false)
            .h_full()
    }

    pub(super) fn open_text_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editing = self.editing;
        Surface::for_paper(self.note.paper).apply(Theme::global_mut(cx));
        let selected = if editing {
            self.input
                .update(cx, |input, cx| input.selected_text_range(false, window, cx))
                .is_some_and(|selection| !selection.range.is_empty())
        } else {
            self.reading.has_selection()
        };
        let focus = if editing {
            self.input.read(cx).focus_handle(cx)
        } else {
            self.reading_focus.clone()
        };
        let clipboard = cx.read_from_clipboard();
        let has_image = clipboard.as_ref().is_some_and(|data| {
            data.entries()
                .iter()
                .any(|entry| matches!(entry, ClipboardEntry::Image(_)))
        }) || platform::clipboard_has_image()
            || !platform::clipboard_image_files().is_empty();
        let paste = if editing {
            clipboard.is_some() || has_image
        } else {
            has_image
        };
        let menu = PopupMenu::build(window, cx, |menu, _, _| {
            let mut menu = menu.action_context(focus);
            if editing {
                menu = menu.menu_with_enable("Cut", Box::new(Cut), selected);
            }
            menu = menu.menu_with_enable("Copy", Box::new(Copy), selected);
            if editing || paste {
                menu = menu.menu_with_enable("Paste", Box::new(Paste), paste);
            }
            menu.separator().menu("Select All", Box::new(SelectAll))
        });
        self.show_content_menu(menu, position, window, cx);
    }

    pub(super) fn open_image_menu(
        &mut self,
        path: &std::path::Path,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        Surface::for_paper(self.note.paper).apply(Theme::global_mut(cx));
        let open = path.to_owned();
        let copy = path.to_owned();
        let save = path.to_owned();
        let owner = self.win;
        let menu = PopupMenu::build(window, cx, |menu, _, _| {
            menu.action_context(self.reading_focus.clone())
                .item(PopupMenuItem::new("打开图片").on_click(move |_, _, _| {
                    send(Command::OpenImage(open.clone()));
                }))
                .item(PopupMenuItem::new("复制图片").on_click(move |_, _, cx| {
                    let path = copy.clone();
                    cx.spawn(async move |_| {
                        if let Err(err) = platform::copy_image_to_clipboard(owner, &path) {
                            platform::error(format!("无法复制图片。\n{err}"));
                        }
                    })
                    .detach();
                }))
                .item(PopupMenuItem::new("图片另存为…").on_click(move |_, _, _| {
                    send(Command::SaveImage(save.clone()));
                }))
        });
        self.show_content_menu(menu, position, window, cx);
    }

    pub(super) fn show_content_menu(
        &mut self,
        menu: Entity<PopupMenu>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        menu.focus_handle(cx).focus(window);
        let dismiss = cx.subscribe_in(&menu, window, |panel, menu, _: &DismissEvent, _, cx| {
            if panel
                .text_menu
                .as_ref()
                .is_some_and(|current| current.view == *menu)
            {
                panel.text_menu = None;
                cx.notify();
            }
        });
        self.text_menu = Some(TextMenu {
            view: menu,
            position,
            _dismiss: dismiss,
        });
        cx.notify();
    }
}
