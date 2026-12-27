use crate::{
    APP_NAME, Command,
    attachments::{self, ImageInput},
    design::{self, Surface},
    icons,
    markdown::{self, FormatAction},
    markdown_preview::{Preview, ReadingSelection},
    native::{self, send},
    storage::{self, Accent, Format, Note, PaperColor},
};
use gpui::*;
use gpui_component::{
    Theme,
    input::{Copy, Cut, Input, InputEvent, InputState, Paste, Position, SelectAll},
    menu::{PopupMenu, PopupMenuItem},
    popover::Popover,
};
use std::{
    cell::Cell,
    io,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

pub const DEFAULT_NOTE_SIDE: f32 = 350.;
const NOTE_PLACEHOLDER: &str = "❆试试把我拖到屏幕边缘吧❆";

struct RenameEditor {
    input: Entity<InputState>,
    original: String,
}

struct TextMenu {
    view: Entity<PopupMenu>,
    position: Point<Pixels>,
    _dismiss: Subscription,
}

pub fn title(text: &str) -> String {
    text.lines()
        .map(|s| s.trim().trim_start_matches('#').trim())
        .find(|s| !s.is_empty())
        .unwrap_or("")
        .chars()
        .take(26)
        .collect()
}
pub struct Panel {
    pub note: Note,
    pub win: isize,
    pub folded: bool,
    dock_surface: Option<Bounds<Pixels>>,
    dock_settled: bool,
    pub editing: bool,
    pub dirty: bool,
    pub focus_after_layout: bool,
    input: Entity<InputState>,
    preview: Option<Preview>,
    reading: ReadingSelection,
    reading_focus: FocusHandle,
    reading_scroll: ScrollHandle,
    reading_anchor: Option<(usize, Pixels)>,
    restoring_reading: bool,
    editor_entry: Option<Point<Pixels>>,
    editor_scroll_anchor: Option<(Pixels, Pixels)>,
    text_menu: Option<TextMenu>,
    rename_input: Option<RenameEditor>,
    rename_error: Option<String>,
    format: Format,
    hover: bool,
    alpha: f32,
    fade: Option<Task<()>>,
    icon_hover: Option<(&'static str, usize)>,
    icon_motion: Option<Task<()>>,
    pub(crate) color_picker_open: bool,
    opacity_dragging: bool,
    layout_pending: bool,
    animate_layout: bool,
    hover_expansion: bool,
    layout_generation: u64,
    save: Option<Task<()>>,
    since: Instant,
}
impl Panel {
    pub fn new(
        mut note: Note,
        text: String,
        format: Format,
        restoring: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        w.set_window_title(APP_NAME);
        let win = native::hwnd(w);
        let id = note.id;
        native::bind(win, id);
        if let Some(saved) = note.rect.as_mut() {
            // Older builds could persist the collapsed bounds after a move.
            // Recover the default size when the original bounds were lost.
            if note.edge != 0 && (saved[2] <= 32 || saved[3] <= 100) {
                let side = (DEFAULT_NOTE_SIDE * w.scale_factor()).round() as i32;
                saved[2] = if saved[2] < 200 { side } else { saved[2] };
                saved[3] = if saved[3] < 150 { side } else { saved[3] };
            }
        } else {
            // A newly created hidden HWND can still report Windows' default
            // rectangle. Store the intended bounds before the first layout.
            let side = (DEFAULT_NOTE_SIDE * w.scale_factor()).round() as i32;
            let area = native::work(native::rect(win));
            let d = ((id - 1) % 7) as i32 * 22;
            note.rect = Some([
                area.left + (area.right - area.left - side) / 2 + d,
                area.top + (area.bottom - area.top - side) / 2 + d,
                side,
                side,
            ]);
        }
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder(NOTE_PLACEHOLDER)
                .code_editor("snownote")
                .line_number(false)
                .searchable(false)
                .soft_wrap(true)
                .default_value(text)
        });
        cx.subscribe_in(&input, w, |v, input, evt: &InputEvent, window, cx| {
            if matches!(evt, InputEvent::Change) {
                v.preview = None;
                if input.update(cx, |state, cx| {
                    state.marked_text_range(window, cx).is_some()
                }) {
                    v.save = None;
                    return;
                }
                if !v.dirty {
                    v.since = Instant::now()
                }
                v.dirty = true;
                cx.notify();
                let delay = Duration::from_millis(500)
                    .min(Duration::from_secs(3).saturating_sub(v.since.elapsed()));
                v.save = Some(cx.spawn(async move |weak, cx| {
                    Timer::after(delay).await;
                    let _ = weak.update(cx, |v, cx| {
                        if v.dirty && v.flush(cx) {
                            send(Command::Changed(v.note.id))
                        }
                    });
                }));
            }
        })
        .detach();
        cx.observe_window_activation(w, |v, w, cx| {
            if w.is_window_active() {
                if !v.folded {
                    v.reveal_toolbar(cx);
                }
                if v.editing {
                    v.sync_editor_colors(cx);
                } else if !v.folded
                    && v.rename_input.is_none()
                    && !v.color_picker_open
                    && v.text_menu.is_none()
                {
                    v.reading_focus.focus(w);
                }
            } else {
                v.blur(w, cx);
            }
        })
        .detach();
        w.on_window_should_close(cx, move |_, _| {
            send(Command::Close(id));
            false
        });
        let folded = note.edge != 0 && !restoring;
        Self {
            note,
            win,
            input,
            preview: None,
            reading: ReadingSelection::default(),
            reading_focus: cx.focus_handle(),
            reading_scroll: ScrollHandle::new(),
            reading_anchor: None,
            restoring_reading: false,
            editor_entry: None,
            editor_scroll_anchor: None,
            text_menu: None,
            rename_input: None,
            rename_error: None,
            format,
            folded,
            dock_surface: None,
            dock_settled: false,
            editing: false,
            dirty: false,
            focus_after_layout: false,
            hover: false,
            alpha: 0.,
            fade: None,
            icon_hover: None,
            icon_motion: None,
            color_picker_open: false,
            opacity_dragging: false,
            layout_pending: false,
            animate_layout: false,
            hover_expansion: false,
            layout_generation: 0,
            save: None,
            since: Instant::now(),
        }
    }

    pub fn blur(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.folded {
            return;
        }
        native::hide_tooltip(self.win);
        if native::pointer_is_outside(self.win) {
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

    fn edit_at(&mut self, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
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
        self.editor_entry = Some(position);
        self.editor_scroll_anchor = None;
        self.reading = ReadingSelection::default();
        self.sync_editor_colors(cx);
        self.input.update(cx, |input, cx| {
            input.set_cursor_position(Position::new(line as u32, column as u32), window, cx);
        });
        cx.notify();
    }

    fn editor_line_metrics(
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

    fn finish_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn editor_element(input: &Entity<InputState>) -> Input {
        Input::new(input)
            .appearance(false)
            .bordered(false)
            .focus_bordered(false)
            .h_full()
    }

    fn open_text_menu(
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
        }) || native::clipboard_has_image()
            || !native::clipboard_image_files().is_empty();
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

    fn open_image_menu(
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
                        if let Err(err) = native::copy_image_to_clipboard(owner, &path) {
                            native::error(format!("无法复制图片。\n{err}"));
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

    fn show_content_menu(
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
    pub fn flush(&mut self, cx: &mut Context<Self>) -> bool {
        if let Err(e) = self.save_current(cx) {
            native::error(format!("保存失败，请重试或另存为。\n{e}"));
            return false;
        }
        true
    }

    fn save_current(&mut self, cx: &mut Context<Self>) -> io::Result<()> {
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

    fn paste_images(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let files = native::clipboard_image_files();
        if !files.is_empty() {
            self.insert_images(
                files.into_iter().map(ImageInput::File).collect(),
                None,
                window,
                cx,
            );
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
        match native::clipboard_bitmap() {
            Ok(Some(bytes)) => {
                self.insert_images(vec![ImageInput::Bytes(bytes)], None, window, cx);
                true
            }
            Ok(None) => false,
            Err(err) => {
                native::error(err);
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
                native::error(format!("无法插入图片。\n{error}"));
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

    fn begin_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        native::hide_tooltip(self.win);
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

    fn rename_file(&mut self, value: &str, cx: &mut Context<Self>) -> io::Result<()> {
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

    fn cancel_rename(&mut self, cx: &mut Context<Self>) {
        if self.rename_input.take().is_some() {
            self.rename_error = None;
            cx.notify();
        }
    }

    fn display_filename(&self, cx: &App) -> String {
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
    pub fn layout(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        self.layout_generation = self.layout_generation.wrapping_add(1);
        if self.layout_pending {
            return;
        }
        self.layout_pending = true;
        cx.spawn(async move |weak, cx| {
            let Ok((note, hwnd, folded, animated, hover_expansion, generation)) =
                weak.update(cx, |panel, _| {
                    panel.layout_pending = false;
                    (
                        panel.note.clone(),
                        panel.win,
                        panel.folded,
                        std::mem::take(&mut panel.animate_layout),
                        std::mem::take(&mut panel.hover_expansion),
                        panel.layout_generation,
                    )
                })
            else {
                return;
            };
            // SetWindowPos delivers WM_SIZE immediately. Let GPUI handle it
            // with the app and window available for its resize callback.
            let placement = native::placement(&note, hwnd, folded);
            let start = native::rect(hwnd);
            if animated && native::animations_enabled() {
                let duration = if folded {
                    design::DOCK_CLOSE_DURATION
                } else {
                    design::DOCK_OPEN_DURATION
                };
                let start_time = Instant::now();
                loop {
                    let elapsed =
                        (start_time.elapsed().as_secs_f32() / duration.as_secs_f32()).min(1.);
                    if elapsed >= 1. {
                        break;
                    }
                    let surface = placement.apply(&note, hwnd, folded, start, elapsed);
                    if !weak
                        .update(cx, |panel, cx| {
                            if panel.layout_generation != generation {
                                return false;
                            }
                            panel.set_dock_surface(surface, false, cx);
                            true
                        })
                        .unwrap_or(false)
                    {
                        return;
                    }
                    Timer::after(design::DOCK_FRAME_INTERVAL).await;
                    if !weak
                        .update(cx, |panel, _| panel.layout_generation == generation)
                        .unwrap_or(false)
                    {
                        return;
                    }
                }
            }
            let surface = placement.apply(&note, hwnd, folded, start, 1.);
            if weak
                .update(cx, |panel, cx| {
                    if panel.layout_generation != generation {
                        return false;
                    }
                    panel.set_dock_surface(surface, folded, cx);
                    std::mem::take(&mut panel.focus_after_layout)
                })
                .unwrap_or(false)
            {
                send(Command::Focus(note.id));
            }
            if hover_expansion && native::pointer_is_outside(hwnd) {
                send(Command::PointerLeft(note.id));
            }
        })
        .detach();
    }
    fn set_dock_surface(
        &mut self,
        surface: Option<Bounds<Pixels>>,
        settled: bool,
        cx: &mut Context<Self>,
    ) {
        if self.dock_surface != surface || self.dock_settled != settled {
            self.dock_surface = surface;
            self.dock_settled = settled;
            cx.notify();
        }
    }

    pub fn fold(&mut self, cx: &mut Context<Self>) {
        if self.note.edge != 0 && !self.folded {
            native::hide_tooltip(self.win);
            self.animate_layout = !self.folded;
            self.hover = false;
            self.alpha = 0.;
            self.fade = None;
            self.icon_hover = None;
            self.icon_motion = None;
            self.color_picker_open = false;
            self.commit_rename(true, cx);
            self.folded = true;
            self.text_menu = None;
            if self.editing {
                self.reading_anchor = Some((
                    self.input.read(cx).cursor(),
                    self.reading_scroll.bounds().size.height / 3.,
                ));
                self.editing = false;
            }
            self.layout(cx)
        }
    }
    pub fn unfold(&mut self, from_hover: bool, cx: &mut Context<Self>) {
        self.animate_layout = self.folded;
        self.hover_expansion = self.folded && from_hover;
        self.folded = false;
        if from_hover {
            self.reveal_toolbar(cx);
        }
        self.layout(cx)
    }
    fn reveal_toolbar(&mut self, cx: &mut Context<Self>) {
        self.fade = None;
        self.hover = true;
        self.alpha = 1.;
        cx.notify();
    }
    pub fn fade_to(&mut self, hover: bool, cx: &mut Context<Self>) {
        if self.hover == hover {
            return;
        }
        self.hover = hover;
        let from = self.alpha;
        let target = if hover { 1. } else { 0. };
        self.fade = Some(cx.spawn(async move |weak, cx| {
            for step in 1..=7 {
                Timer::after(Duration::from_millis(16)).await;
                if weak
                    .update(cx, |v, cx| {
                        v.alpha = from + (target - from) * (step as f32 / 7.);
                        cx.notify()
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }
    fn hover_icon(
        &mut self,
        key: &'static str,
        label: &'static str,
        inside: bool,
        cx: &mut Context<Self>,
    ) {
        if !inside {
            if self.icon_hover.is_some_and(|(hovered, _)| hovered == key) {
                self.icon_hover = None;
                self.icon_motion = None;
                native::hide_tooltip(self.win);
                cx.notify();
            }
            return;
        }
        if self.icon_hover.is_some_and(|(hovered, _)| hovered == key) {
            return;
        }
        native::show_tooltip(self.win, label, Surface::for_paper(self.note.paper));
        self.icon_motion = None;
        if !native::animations_enabled() {
            self.icon_hover = Some((key, icons::LAST_HOVER_FRAME));
        } else {
            self.icon_hover = Some((key, 1));
            self.icon_motion = Some(cx.spawn(async move |weak, cx| {
                let started = Instant::now();
                let duration = if key == "open" { 300. } else { 250. };
                loop {
                    Timer::after(Duration::from_millis(16)).await;
                    let elapsed = started.elapsed().as_secs_f32() * 1000.;
                    let frame = 1
                        + ((icons::LAST_HOVER_FRAME - 1) as f32 * (elapsed / duration).min(1.))
                            .round() as usize;
                    if weak
                        .update(cx, |panel, cx| {
                            panel.icon_hover = Some((key, frame));
                            cx.notify();
                        })
                        .is_err()
                        || frame >= icons::LAST_HOVER_FRAME
                    {
                        break;
                    }
                }
            }));
        }
        cx.notify();
    }
    fn button(
        &self,
        key: &'static str,
        icon: &'static str,
        active: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = self.note.id;
        let frame = self
            .icon_hover
            .filter(|(hovered, _)| *hovered == key)
            .map_or(0, |(_, index)| index);
        let hovered = frame != 0;
        let label = match key {
            "new" => "new",
            "open" => "open",
            "save" => "export",
            "pin" => "pin",
            _ => "close",
        };
        let paper = self.note.paper;
        let color = rgb(match (key, hovered, active) {
            ("close", false, _) => paper.accent_color(design::DANGER),
            ("close", true, _) => paper.accent_color(design::DANGER_HOVER),
            (_, true, _) => paper.accent_color(design::INTERACTION_BLUE),
            (_, false, true) => paper.accent_color(Accent::Yellow.rgb()),
            _ => paper.foreground(),
        });
        design::icon_button(
            key,
            px(design::TOOLBAR_BUTTON),
            px(design::TOOLBAR_ICON),
            format!("{icon}/{frame}"),
            color,
        )
        .opacity(self.alpha)
        .on_hover(cx.listener(move |panel, inside: &bool, _, cx| {
            panel.hover_icon(key, label, *inside, cx);
        }))
        .on_click(cx.listener(move |v, _, _, _| {
            native::hide_tooltip(v.win);
            match key {
                "new" => send(Command::New),
                "open" => send(Command::Open),
                "save" => send(Command::SaveAs(id)),
                "pin" => {
                    v.note.pin = !v.note.pin;
                    send(Command::Layout(id))
                }
                _ => send(Command::Close(id)),
            }
        }))
    }

    fn sync_editor_colors(&self, cx: &mut App) {
        markdown::sync_editor_colors(self.note.paper, cx);
    }

    fn toggle_markdown_task(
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

    fn apply_markdown_format(
        &mut self,
        action: FormatAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.editing {
            return;
        }
        native::hide_tooltip(self.win);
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

    fn markdown_toolbar(&self, window: &Window, cx: &mut Context<Self>) -> Div {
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
                                native::show_tooltip_above_pointer(
                                    panel.win,
                                    label,
                                    Surface::for_paper(panel.note.paper),
                                );
                                cx.notify();
                            } else if panel.icon_hover.is_some_and(|(key, _)| key == icon) {
                                panel.icon_hover = None;
                                native::hide_tooltip(panel.win);
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(
                            move |panel, _, window, cx| {
                                if let Some(action) = action {
                                    panel.apply_markdown_format(action, window, cx);
                                } else {
                                    native::hide_tooltip(panel.win);
                                    send(Command::PickImages(panel.note.id));
                                }
                            },
                        ))
                    }),
            )
    }

    fn paper_color_picker(&self, cx: &Context<Self>) -> impl IntoElement {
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
                    native::hide_tooltip(panel.win);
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
                                    let owner = native::hwnd(window);
                                    if *inside {
                                        native::show_tooltip_above_pointer(owner, name, surface);
                                    } else {
                                        native::hide_tooltip(owner);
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

    fn opacity_control(panel: WeakEntity<Self>, opacity: u8) -> impl IntoElement {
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

    fn set_opacity(&mut self, value: u8, cx: &mut Context<Self>) {
        if self.note.opacity_percent() != value {
            self.note.opacity_percent = (value != 100).then_some(value);
            cx.notify();
        }
    }
}
impl Render for Panel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paper = self.note.paper;
        let opacity = f32::from(self.note.opacity_percent()) / 100.;
        let background = design::paper_surface(paper, 1.).absolute();
        let background = if let Some(surface) = self.dock_surface {
            background
                .left(surface.left())
                .top(surface.top())
                .w(surface.size.width)
                .h(surface.size.height)
        } else {
            background.inset_0()
        };
        let surface = div()
            .id("paper-surface")
            .relative()
            .size_full()
            .opacity(opacity)
            .on_drag_move(
                cx.listener(|panel, event: &DragMoveEvent<ExternalPaths>, _, cx| {
                    if panel.folded
                        && event.bounds.contains(&event.event.position)
                        && event
                            .drag(cx)
                            .paths()
                            .iter()
                            .any(|path| attachments::is_image_file(path))
                    {
                        panel.unfold(true, cx);
                    }
                }),
            )
            .child(background);
        if self.folded && self.dock_settled && self.dock_surface.is_some() {
            return surface.into_any_element();
        }
        let accent: Hsla = rgb(paper.accent_color(cx.global::<Accent>().rgb())).into();
        let title_field =
            if let Some(rename) = self.rename_input.as_ref().map(|editor| &editor.input) {
                let family = gpui_component::Theme::global(cx).font_family.clone();
                let value = rename.read(cx).value();
                let mut title_font = font(family.clone());
                title_font.weight = FontWeight::BOLD;
                let run = TextRun {
                    len: value.len(),
                    font: title_font,
                    color: rgb(paper.foreground()).into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let text_width = w
                    .text_system()
                    .shape_line(value, px(12.), &[run], None)
                    .width;
                // Input places a single line at its left edge. Center a fitted
                // field around the text, leaving room for the editor's cursor margin.
                let field_width = (text_width + px(22.)).max(px(34.));
                div()
                    .id("rename-file")
                    .flex_1()
                    .min_w_0()
                    .px_1()
                    .flex()
                    .justify_center()
                    .capture_key_down(cx.listener(|panel, event: &KeyDownEvent, _, cx| {
                        if event.keystroke.key == "escape" {
                            panel.cancel_rename(cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(
                        div()
                            .id("rename-field")
                            .w(field_width)
                            .max_w_full()
                            .on_mouse_down_out(cx.listener(|panel, _, _, cx| {
                                panel.commit_rename(true, cx);
                            }))
                            .child(
                                Input::new(rename)
                                    .appearance(false)
                                    .bordered(false)
                                    .focus_bordered(false)
                                    .border_b_1()
                                    .border_color(rgb(paper.muted()))
                                    .font_family(family)
                                    .font_weight(FontWeight::BOLD)
                                    .text_size(px(12.))
                                    .pl(px(11.))
                                    .pr_0()
                                    .w_full(),
                            ),
                    )
                    .into_any_element()
            } else {
                let filename = self.display_filename(cx);
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .px_1()
                    .cursor(CursorStyle::OpenHand)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|panel, event: &MouseDownEvent, window, cx| {
                            if event.click_count == 2 && !panel.folded {
                                panel.begin_rename(window, cx);
                            } else if event.click_count == 1 {
                                native::begin_note_drag(panel.win);
                            }
                        }),
                    )
                    .child(
                        div()
                            .w_full()
                            .truncate()
                            .text_center()
                            .text_size(px(12.))
                            .font_weight(FontWeight::BOLD)
                            .opacity(self.alpha)
                            .child(filename),
                    )
                    .into_any_element()
            };
        let mut bar = div()
            .flex()
            .items_center()
            .h(px(34.))
            .flex_shrink_0()
            .px_1()
            .child(self.button("new", "badge-plus", false, cx))
            .child(self.button("open", "file-input", false, cx))
            .child(self.button("save", "file-down", false, cx))
            .child(title_field);
        bar = bar
            .child(
                div()
                    .w(px(27.))
                    .flex_shrink_0()
                    .child(self.paper_color_picker(cx)),
            )
            .child(self.button(
                "pin",
                if self.note.pin { "pin-fill" } else { "pin-off" },
                self.note.pin,
                cx,
            ))
            .child(self.button("close", "circle-x", false, cx));
        let content = if self.editing {
            if let Some(position) = self.editor_entry.take() {
                let panel = cx.weak_entity();
                w.on_next_frame(move |w, cx| {
                    let Ok(Some((caret, first, line_height, viewport))) =
                        panel.update(cx, |v, cx| {
                            if !v.editing || v.folded {
                                return None;
                            }
                            let (caret, first, line_height) = v.editor_line_metrics(w, cx)?;
                            Some((caret, first, line_height, v.reading_scroll.bounds()))
                        })
                    else {
                        return;
                    };
                    let scroll = (caret - viewport.size.height * 0.32).max(px(0.));
                    let position = point(position.x, position.y.min(viewport.bottom() - px(42.)));
                    // Use the first laid-out row to estimate the current scroll.
                    // One wheel message shifts the caret without changing the selection.
                    let current = if first > px(0.) {
                        first + line_height
                    } else {
                        first
                    };
                    native::scroll_editor(
                        native::hwnd(w),
                        position,
                        (current - scroll) / line_height,
                    );
                    w.refresh();
                    w.on_next_frame(move |w, cx| {
                        let _ = panel.update(cx, |v, cx| {
                            if v.editing
                                && let Some((_, first, line_height)) = v.editor_line_metrics(w, cx)
                            {
                                let actual = scroll.clamp(first, first + 2. * line_height);
                                v.editor_scroll_anchor = Some((first, actual));
                            }
                        });
                    });
                });
            }
            Self::editor_element(&self.input).into_any_element()
        } else {
            let mut body = div()
                .id("reading")
                .size_full()
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.reading_scroll)
                .track_focus(&self.reading_focus)
                .key_context("Input")
                .px(px(12.))
                .pb_3()
                .cursor_text();
            if self.input.read(cx).text().len() == 0 {
                body = body.child(
                    div()
                        .text_color(design::placeholder_color(paper))
                        .child(NOTE_PLACEHOLDER),
                )
            } else {
                let panel = cx.weak_entity();
                let image_panel = panel.clone();
                let preview = self
                    .preview
                    .get_or_insert_with(|| Preview::new(self.input.read(cx).value()));
                body = body.child(preview.render(
                    &self.note.path,
                    paper,
                    accent,
                    Rc::new(move |offset, checked, window, cx| {
                        let _ = panel.update(cx, |panel, cx| {
                            panel.toggle_markdown_task(offset, checked, window, cx)
                        });
                    }),
                    Rc::new(move |path, position, window, cx| {
                        if let Some(position) = position {
                            let _ = image_panel.update(cx, |panel, cx| {
                                panel.open_image_menu(path, position, window, cx);
                            });
                        } else {
                            send(Command::OpenImage(path.to_owned()));
                        }
                    }),
                    &self.reading,
                ));
            }
            if !self.folded
                && let Some((offset, relative_y)) = self.reading_anchor.take()
            {
                self.reading_scroll.set_offset(point(px(0.), px(0.)));
                let content_top = Rc::new(Cell::new(None));
                let measured_top = content_top.clone();
                body = body.child(
                    canvas(
                        move |bounds, _, _| measured_top.set(Some(bounds.bottom())),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .h(px(0.))
                    .w(px(0.)),
                );
                let panel = cx.weak_entity();
                w.on_next_frame(move |w, cx| {
                    let _ = panel.update(cx, |v, cx| {
                        if v.editing || v.folded {
                            v.reading_anchor = Some((offset, relative_y));
                            v.restoring_reading = false;
                            return;
                        }
                        if let (Some(y), Some(top)) =
                            (v.reading.y_for_source(offset), content_top.get())
                        {
                            let scroll = &v.reading_scroll;
                            let viewport = scroll.bounds();
                            let top_inset = px(8.).min(viewport.size.height / 4.);
                            let bottom_inset = px(48.).min(viewport.size.height / 2.);
                            let anchor_y =
                                relative_y.clamp(top_inset, viewport.size.height - bottom_inset);
                            let target = anchor_y - (y - top);
                            scroll.set_offset(point(
                                px(0.),
                                target.clamp(-scroll.max_offset().height, px(0.)),
                            ));
                        }
                        v.restoring_reading = false;
                        cx.notify();
                        w.refresh();
                    });
                });
            }
            let body = body
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|v, event: &MouseDownEvent, w, cx| {
                        v.reading.begin(event.position);
                        v.reading_focus.focus(w);
                        cx.notify();
                    }),
                )
                .on_mouse_move(cx.listener(|v, event: &MouseMoveEvent, _, cx| {
                    if event.dragging() && v.reading.extend(event.position) {
                        cx.notify();
                    }
                }))
                .on_action(cx.listener(|v, _: &Copy, _, cx| {
                    if let Some(text) = v.reading.copied_text() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        cx.stop_propagation();
                    }
                }))
                .on_action(cx.listener(|v, _: &SelectAll, _, cx| {
                    v.reading.select_all();
                    cx.stop_propagation();
                    cx.notify();
                }))
                .on_click(cx.listener(|v, event: &ClickEvent, w, cx| {
                    if event.standard_click() && !v.reading.has_selection() {
                        v.edit_at(event.position(), w, cx);
                    }
                }));
            if self.restoring_reading {
                // Keep the editor visible while the preview lays out its anchor.
                div()
                    .relative()
                    .size_full()
                    .child(body.opacity(0.))
                    .child(
                        div()
                            .absolute()
                            .inset_0()
                            .child(Self::editor_element(&self.input)),
                    )
                    .into_any_element()
            } else {
                body.into_any_element()
            }
        };
        let show_markdown_toolbar = self.editing
            && self.rename_input.is_none()
            && !self.color_picker_open
            && self.input.read(cx).focus_handle(cx).is_focused(w);
        let content = div()
            .id("paper")
            .relative()
            .border_1()
            .border_color(transparent_black())
            .flex()
            .flex_col()
            .size_full()
            .text_color(rgb(paper.foreground()))
            .text_size(px(15.))
            .line_height(px(24.))
            .on_hover(cx.listener(|v, inside: &bool, _, cx| {
                if !v.folded {
                    if *inside {
                        v.fade_to(true, cx);
                    } else if native::pointer_is_outside(v.win) {
                        v.fade_to(false, cx);
                        if v.note.edge != 0 {
                            send(Command::PointerLeft(v.note.id));
                        }
                    }
                }
            }))
            .child(bar)
            .children(self.rename_error.clone().map(|message| {
                div()
                    .mx_2()
                    .truncate()
                    .text_size(px(11.))
                    .text_color(rgb(paper.accent_color(design::DANGER_HOVER)))
                    .child(message)
            }))
            .child(
                div()
                    .id("note-text-area")
                    .flex_1()
                    .min_h_0()
                    .px_1()
                    .capture_action(cx.listener(|panel, _: &Paste, window, cx| {
                        if !panel.folded && panel.paste_images(window, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .on_drop(cx.listener(|panel, files: &ExternalPaths, window, cx| {
                        if panel.folded {
                            return;
                        }
                        let images: Vec<_> = files
                            .paths()
                            .iter()
                            .filter(|path| attachments::is_image_file(path))
                            .cloned()
                            .map(ImageInput::File)
                            .collect();
                        if !images.is_empty() {
                            panel.insert_images(images, Some(window.mouse_position()), window, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .capture_any_mouse_down(cx.listener(|v, event: &MouseDownEvent, window, cx| {
                        if event.button == MouseButton::Right && v.editing && !v.folded {
                            cx.stop_propagation();
                            v.open_text_menu(event.position, window, cx);
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|v, event: &MouseDownEvent, window, cx| {
                            if !v.editing && !v.folded && !v.restoring_reading {
                                cx.stop_propagation();
                                v.open_text_menu(event.position, window, cx);
                            }
                        }),
                    )
                    .child(content),
            )
            .children(show_markdown_toolbar.then(|| self.markdown_toolbar(w, cx)))
            .child(
                div()
                    .h(px(if show_markdown_toolbar { 3. } else { 6. }))
                    .w_full()
                    .cursor(CursorStyle::ResizeUpDown)
                    .on_mouse_down(MouseButton::Left, |_, w, _| native::resize(native::hwnd(w))),
            )
            .children(self.text_menu.as_ref().map(|menu| {
                deferred(
                    anchored().child(
                        div()
                            .w(w.viewport_size().width)
                            .h(w.viewport_size().height)
                            .occlude()
                            .child(
                                anchored()
                                    .position(menu.position)
                                    .snap_to_window_with_margin(px(8.))
                                    .child(menu.view.clone()),
                            ),
                    ),
                )
                .with_priority(1)
            }));
        surface.child(content).into_any_element()
    }
}
