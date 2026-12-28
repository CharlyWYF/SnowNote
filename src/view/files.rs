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
        let s = self.input.read(cx).value();
        self.note.save_text(&s, self.format.encode(&s).as_bytes())?;
        self.note.title = title(&s);
        self.dirty = false;
        cx.notify();
        Ok(())
    }

    pub fn export_to(&mut self, path: PathBuf, cx: &mut Context<Self>) -> io::Result<()> {
        let text = self.input.read(cx).value();
        attachments::copy_for_export(&self.note.path, &path, &text)?;
        storage::write(&path, self.format.encode(&text).as_bytes())?;
        self.note.path = path;
        self.note.pending_file = false;
        self.note.auto_name = false;
        self.note.title = title(&text);
        self.dirty = false;
        cx.notify();
        Ok(())
    }

    pub(super) fn paste_images(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let files = platform::clipboard_image_files();
        if !files.is_empty() {
            self.insert_images(
                files.into_iter().map(ImageInput::File).collect(),
                None,
                window,
                cx,
            );
            return true;
        }
        #[cfg(target_os = "macos")]
        if let Some(bytes) = platform::clipboard_tiff_as_png() {
            self.insert_images(vec![ImageInput::Bytes(bytes)], None, window, cx);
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
                self.insert_images(images, None, window, cx);
                return true;
            }
        }
        match platform::clipboard_bitmap() {
            Ok(Some(bytes)) => {
                self.insert_images(vec![ImageInput::Bytes(bytes)], None, window, cx);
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
        position: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.input.read(cx).text().len() > 0
            && self.input.update(cx, |input, cx| {
                input.marked_text_range(window, cx).is_some()
            })
        {
            return;
        }
        let links = match attachments::insert(&self.note.path, images) {
            Ok(links) if !links.is_empty() => links,
            Ok(_) => return,
            Err(error) => {
                platform::error(format!("无法插入图片。\n{error}"));
                return;
            }
        };
        if self.folded {
            self.unfold(false, cx);
        }
        if !self.editing
            && let Some(position) = position
        {
            self.edit_at(position, window, cx);
        }
        self.editing = true;
        self.reading_anchor = None;
        self.restoring_reading = false;
        self.sync_editor_colors(cx);
        self.input.update(cx, |input, cx| {
            let source = input.value();
            let selection = input
                .selected_text_range(false, window, cx)
                .map(|selection| selection.range);
            let text_at = |utf16: usize| {
                let mut remaining = utf16;
                source
                    .chars()
                    .take_while(|ch| {
                        if remaining < ch.len_utf16() {
                            return false;
                        }
                        remaining -= ch.len_utf16();
                        true
                    })
                    .map(char::len_utf8)
                    .sum::<usize>()
            };
            let (start, end) = selection
                .as_ref()
                .map_or((input.cursor(), input.cursor()), |range| {
                    (text_at(range.start), text_at(range.end))
                });
            let (before, after) = (&source[..start], &source[end..]);
            let leading = if before.is_empty() || before.ends_with("\n\n") {
                ""
            } else if before.ends_with('\n') {
                "\n"
            } else {
                "\n\n"
            };
            let trailing = if after.starts_with("\n\n") {
                ""
            } else if after.is_empty() || after.starts_with('\n') {
                "\n"
            } else {
                "\n\n"
            };
            input.replace_text_in_range(
                selection,
                &format!("{leading}{links}{trailing}"),
                window,
                cx,
            );
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn begin_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        platform::hide_tooltip(self.win);
        self.sync_editor_colors(cx);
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
                        if panel.commit_rename(false, cx) && panel.editing {
                            panel.input.update(cx, |input, cx| input.focus(window, cx));
                        }
                    }
                    InputEvent::Blur => {
                        panel.commit_rename(true, cx);
                    }
                    InputEvent::Change => {
                        panel.rename_error = None;
                        cx.notify();
                    }
                    _ => {}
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
            let line: String = self
                .input
                .read(cx)
                .text()
                .chars()
                .take_while(|&ch| ch != '\n')
                .take(128)
                .collect();
            if self.note.pending_file || !line.trim().is_empty() {
                return storage::first_line_stem(&line);
            }
        }
        self.note.file_stem()
    }
}
