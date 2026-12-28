use super::*;

impl Panel {
    pub fn flush(&mut self, cx: &mut Context<Self>) -> bool {
        if let Err(e) = self.save_current(cx) {
            platform::error(format!("保存失败，请重试或另存为。\n{e}"));
            return false;
        }
        true
    }

    pub(super) fn save_current(&mut self, cx: &mut Context<Self>) -> io::Result<()> {
        if !self.dirty {
            return Ok(());
        }
        let text = self.editor.read(cx).serialize();
        let hint = self.editor.read(cx).first_text(128);
        let title = self.editor.read(cx).title(26);
        self.note
            .save_text_with_name(&text, &hint, self.format.encode(&text).as_bytes())?;
        self.note.title = title;
        self.dirty = false;
        cx.notify();
        Ok(())
    }

    pub fn export_to(&mut self, path: PathBuf, cx: &mut Context<Self>) -> io::Result<()> {
        let text = self.editor.read(cx).serialize();
        attachments::copy_for_export(&self.note.path, &path, &text)?;
        storage::write(&path, self.format.encode(&text).as_bytes())?;
        let title = self.editor.read(cx).title(26);
        self.note.path = path.clone();
        self.note.pending_file = false;
        self.note.auto_name = false;
        self.note.title = title;
        self.dirty = false;
        self.editor
            .update(cx, |editor, cx| editor.set_note_path(path, cx));
        cx.notify();
        Ok(())
    }

    pub(super) fn paste_images(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.editor.read(cx).is_composing() {
            return false;
        }
        let files = platform::clipboard_image_files();
        if !files.is_empty() {
            self.insert_images(
                files.into_iter().map(ImageInput::File).collect(),
                window,
                cx,
            );
            return true;
        }
        #[cfg(target_os = "macos")]
        if let Some(bytes) = platform::clipboard_tiff_as_png() {
            self.insert_images(vec![ImageInput::Bytes(bytes)], window, cx);
            return true;
        }
        if let Some(clipboard) = cx.read_from_clipboard() {
            let images: Vec<_> = clipboard
                .into_entries()
                .filter_map(|entry| match entry {
                    ClipboardEntry::Image(image) => Some(ImageInput::Bytes(image.bytes)),
                    _ => None,
                })
                .collect();
            if !images.is_empty() {
                self.insert_images(images, window, cx);
                return true;
            }
        }
        match platform::clipboard_bitmap() {
            Ok(Some(bytes)) => {
                self.insert_images(vec![ImageInput::Bytes(bytes)], window, cx);
                true
            }
            Ok(None) => false,
            Err(err) => {
                platform::error(err);
                true
            }
        }
    }

    pub fn insert_images(
        &mut self,
        images: Vec<ImageInput>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editor.read(cx).is_composing() {
            return;
        }
        if self.folded {
            self.unfold(false, cx);
        }
        let sources = match attachments::insert(&self.note.path, images) {
            Ok(sources) if !sources.is_empty() => sources,
            Ok(_) => return,
            Err(error) => {
                platform::error(format!("无法插入图片。\n{error}"));
                return;
            }
        };
        self.editor
            .update(cx, |editor, cx| editor.insert_images(sources, window, cx));
        self.focus_editor(window, cx);
        cx.notify();
    }

    pub(super) fn begin_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        platform::hide_tooltip(self.win);
        crate::theme::sync(self.note.paper, cx);
        self.reveal_toolbar(cx);
        let name = self.display_filename(cx);
        let input = cx.new(|cx| InputState::new(window, cx).default_value(name.clone()));
        cx.subscribe_in(
            &input,
            window,
            |panel, input, event: &InputEvent, window, cx| {
                if !panel
                    .rename_input
                    .as_ref()
                    .is_some_and(|editor| editor.input == *input)
                {
                    return;
                }
                match event {
                    InputEvent::PressEnter { .. } => {
                        if panel.commit_rename(false, cx) && panel.rename_input.is_none() {
                            panel.focus_editor(window, cx);
                        }
                    }
                    InputEvent::Blur => {
                        panel.commit_rename(true, cx);
                    }
                    InputEvent::Change => {
                        panel.rename_error = None;
                        cx.notify();
                    }
                    InputEvent::Focus => {}
                }
            },
        )
        .detach();
        input.update(cx, |input, cx| input.focus(window, cx));
        self.rename_input = Some(RenameEditor {
            input,
            original: name,
        });
        self.rename_error = None;
        cx.notify();
    }

    pub fn commit_rename(&mut self, on_blur: bool, cx: &mut Context<Self>) -> bool {
        let Some(editor) = self.rename_input.as_ref() else {
            return true;
        };
        let value = editor.input.read(cx).value();
        if value.as_str() == editor.original {
            self.cancel_rename(cx);
            return true;
        }

        match self.rename_file(&value, cx) {
            Ok(()) => {
                self.cancel_rename(cx);
                send(Command::Changed(self.note.id));
                true
            }
            Err(err) => {
                if on_blur {
                    // Leave focus where the user moved it. The original file
                    // stays in place and the title can be edited again.
                    self.rename_input = None;
                }
                self.rename_error = Some(if err.kind() == io::ErrorKind::AlreadyExists {
                    "已存在同名 TXT".into()
                } else {
                    format!("重命名失败 · {err}")
                });
                cx.notify();
                false
            }
        }
    }

    pub(super) fn rename_file(&mut self, value: &str, cx: &mut Context<Self>) -> io::Result<()> {
        let target = self.note.rename_target(value)?;
        let old = self.note.clone();
        let result = if self.note.pending_file {
            self.note.rename(target).and_then(|_| self.save_current(cx))
        } else {
            self.note.auto_name = false;
            self.save_current(cx).and_then(|_| self.note.rename(target))
        };
        if result.is_err() {
            self.note.path = old.path;
            self.note.auto_name = old.auto_name;
        } else {
            let path = self.note.path.clone();
            self.editor
                .update(cx, |editor, cx| editor.set_note_path(path, cx));
        }
        result
    }

    pub(super) fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        if self.rename_input.take().is_some() {
            self.rename_error = None;
            cx.notify();
        }
    }

    pub(super) fn display_filename(&self, cx: &App) -> String {
        if self.note.auto_name && (self.note.pending_file || self.dirty) {
            let line = self.editor.read(cx).first_text(128);
            if self.note.pending_file || !line.trim().is_empty() {
                return storage::first_line_stem(&line);
            }
        }
        self.note.file_stem()
    }

    fn clipboard_has_paste(cx: &App) -> bool {
        cx.read_from_clipboard().is_some()
            || platform::clipboard_has_image()
            || !platform::clipboard_image_files().is_empty()
    }

    pub(super) fn open_text_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.folded {
            return;
        }
        Surface::for_paper(self.note.paper).apply(Theme::global_mut(cx));
        crate::theme::sync(self.note.paper, cx);
        let editor = self.editor.clone();
        let selection = editor.read(cx).selection();
        let has_selection = !selection.is_empty();
        let has_paste = Self::clipboard_has_paste(cx);
        let panel_handle = cx.entity();
        let cut_editor = editor.clone();
        let copy_editor = editor.clone();
        let paste_editor = editor.clone();
        let select_editor = editor.clone();
        let cut = PopupMenuItem::new("剪切")
            .disabled(!has_selection)
            .on_click(move |_, window, cx| {
                cut_editor.update(cx, |editor, cx| editor.cut(window, cx));
                cut_editor.update(cx, |editor, cx| editor.focus_editor(window, cx));
            });
        let copy = PopupMenuItem::new("复制")
            .disabled(!has_selection)
            .on_click(move |_, window, cx| {
                copy_editor.update(cx, |editor, cx| editor.copy(cx));
                copy_editor.update(cx, |editor, cx| editor.focus_editor(window, cx));
            });
        let paste =
            PopupMenuItem::new("粘贴")
                .disabled(!has_paste)
                .on_click(move |_, window, cx| {
                    let handled =
                        panel_handle.update(cx, |panel, cx| panel.paste_images(window, cx));
                    if !handled {
                        paste_editor.update(cx, |editor, cx| editor.paste(window, cx));
                    }
                    paste_editor.update(cx, |editor, cx| editor.focus_editor(window, cx));
                });
        let select_all = PopupMenuItem::new("全选").on_click(move |_, window, cx| {
            select_editor.update(cx, |editor, cx| editor.select_all(cx));
            select_editor.update(cx, |editor, cx| editor.focus_editor(window, cx));
        });
        let menu = PopupMenu::build(window, cx, |menu, _, _| {
            menu.item(cut)
                .item(copy)
                .item(paste)
                .separator()
                .item(select_all)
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
        crate::theme::sync(self.note.paper, cx);
        let open = path.to_owned();
        let copy = path.to_owned();
        let save = path.to_owned();
        let owner = self.win;
        let menu = PopupMenu::build(window, cx, |menu, _, _| {
            menu.item(PopupMenuItem::new("打开图片").on_click(move |_, _, _| {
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
