mod editor_body;
mod files;
mod motion;
mod palette;
mod rich;
mod toolbar;

use crate::{
    APP_NAME, Command,
    attachments::{self, ImageInput},
    design::{self, Surface},
    icons,
    platform::{self, send},
    richtext::Document,
    storage::{self, Accent, Format, Note, PaperColor},
};
use gpui::*;
use gpui_component::{
    Theme,
    input::{Input, InputEvent, InputState},
    menu::{PopupMenu, PopupMenuItem},
    scroll::{Scrollbar, ScrollbarShow},
};
use rich::{RichEditor, RichEditorEvent};
use std::{
    io,
    path::PathBuf,
    time::{Duration, Instant},
};

pub const DEFAULT_NOTE_SIDE: f32 = 350.;
/// Reflowing every block on every intermediate resize frame makes dragging the
/// window feel stalled. Keep the previous wrap width while the window is being
/// resized and reflow once the size has been quiet for a moment.
const WIDTH_SETTLE_MS: u64 = 90;

const TITLE_BAR_HEIGHT: f32 = 34.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum FileMenu {
    Closed,
    Hovered,
    Clicked,
}

struct RenameEditor {
    input: Entity<InputState>,
    original: String,
}

struct LinkEditor {
    input: Entity<InputState>,
    can_remove: bool,
}

struct TextMenu {
    view: Entity<PopupMenu>,
    position: Point<Pixels>,
    _dismiss: Subscription,
}

pub fn title(text: &str) -> String {
    Document::parse(text).title(26)
}

pub struct Panel {
    pub note: Note,
    pub win: platform::WindowRef,
    pub folded: bool,
    dock_surface: Option<Bounds<Pixels>>,
    dock_settled: bool,
    pub dirty: bool,
    pub focus_after_layout: bool,
    editor: Entity<RichEditor>,
    link_input: Option<LinkEditor>,
    link_error: Option<String>,
    text_menu: Option<TextMenu>,
    rename_input: Option<RenameEditor>,
    rename_error: Option<String>,
    format: Format,
    hover: bool,
    alpha: f32,
    fade: Option<Task<()>>,
    icon_hover: Option<(&'static str, usize)>,
    icon_motion: Option<Task<()>>,
    file_menu: FileMenu,
    file_menu_trigger_hovered: bool,
    file_menu_actions_hovered: bool,
    file_menu_dismiss: Option<Task<()>>,
    file_menu_progress: f32,
    file_menu_animation: Option<Task<()>>,
    pub(crate) color_picker_open: bool,
    palette_focus: FocusHandle,
    palette_transition: Option<palette::PaletteTransition>,
    opacity_dragging: bool,
    layout_pending: bool,
    animate_layout: bool,
    hover_expansion: bool,
    layout_generation: u64,
    save: Option<Task<()>>,
    since: Instant,
    editor_layout_width: Option<Pixels>,
    requested_editor_width: Option<Pixels>,
    width_debounce_generation: u64,
    _width_debounce_task: Option<Task<()>>,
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
        let win = platform::window_ref(w);
        let id = note.id;
        platform::bind(win, id);
        // AppKit works in logical points. Only Win32 expects physical pixels.
        #[cfg(windows)]
        let side = (DEFAULT_NOTE_SIDE * w.scale_factor()).round() as i32;
        #[cfg(target_os = "macos")]
        let side = DEFAULT_NOTE_SIDE as i32;
        if let Some(saved) = note.rect.as_mut() {
            // Older builds could persist the collapsed bounds after a move.
            // Recover the default size when the original bounds were lost.
            if note.edge != 0 && (saved[2] <= 32 || saved[3] <= 100) {
                saved[2] = if saved[2] < 200 { side } else { saved[2] };
                saved[3] = if saved[3] < 150 { side } else { saved[3] };
            }
        } else {
            let [left, top, width, height] = platform::work_area(win);
            let d = ((id - 1) % 7) as i32 * 22;
            note.rect = Some([
                left + (width - side) / 2 + d,
                top + (height - side) / 2 + d,
                side,
                side,
            ]);
        }

        // Components that still use GPUI Component (scrollbars, rename/link
        // fields, menus) take their colours from the global theme.
        crate::theme::sync(note.paper, cx);
        let editor = cx.new(|cx| RichEditor::new(note.path.clone(), note.paper, &text, w, cx));
        cx.subscribe_in(
            &editor,
            w,
            |panel, _, event: &RichEditorEvent, window, cx| match event {
                RichEditorEvent::Changed { composing } => {
                    if *composing {
                        panel.save = None;
                        return;
                    }
                    if !panel.dirty {
                        panel.since = Instant::now();
                    }
                    panel.dirty = true;
                    cx.notify();
                    let delay = Duration::from_millis(500)
                        .min(Duration::from_secs(3).saturating_sub(panel.since.elapsed()));
                    panel.save = Some(cx.spawn(async move |weak, cx| {
                        Timer::after(delay).await;
                        let _ = weak.update(cx, |panel, cx| {
                            if panel.dirty && panel.flush(cx) {
                                send(Command::Changed(panel.note.id));
                            }
                        });
                    }));
                }
                RichEditorEvent::LinkRequested => {
                    let panel = cx.entity();
                    window.defer(cx, move |window, cx| {
                        panel.update(cx, |panel, cx| panel.open_link_dialog(window, cx));
                    });
                }
            },
        )
        .detach();
        // Selection changes and images affect the toolbar and the layout owned
        // by the panel, so redraw the panel whenever the editor changes.
        cx.observe(&editor, |_, _, cx| cx.notify()).detach();

        cx.observe_window_activation(w, |panel, w, cx| {
            if w.is_window_active() {
                crate::theme::sync(panel.note.paper, cx);
                if !panel.folded && !platform::pointer_is_outside(panel.win) {
                    panel.reveal_toolbar(cx);
                }
                if !panel.folded
                    && panel.rename_input.is_none()
                    && panel.link_input.is_none()
                    && !panel.color_picker_open
                    && panel.text_menu.is_none()
                {
                    panel.focus_editor(w, cx);
                }
            } else {
                panel.blur(w, cx);
            }
        })
        .detach();
        w.on_window_should_close(cx, move |_, _| {
            send(Command::Close(id));
            false
        });

        let folded = note.edge != 0 && (!restoring || cfg!(target_os = "macos"));
        Self {
            note,
            win,
            editor,
            folded,
            dock_surface: None,
            dock_settled: false,
            dirty: false,
            focus_after_layout: false,
            link_input: None,
            link_error: None,
            text_menu: None,
            rename_input: None,
            rename_error: None,
            format,
            hover: false,
            alpha: 0.,
            fade: None,
            icon_hover: None,
            icon_motion: None,
            file_menu: FileMenu::Closed,
            file_menu_trigger_hovered: false,
            file_menu_actions_hovered: false,
            file_menu_dismiss: None,
            file_menu_progress: 0.,
            file_menu_animation: None,
            color_picker_open: false,
            palette_focus: cx.focus_handle(),
            palette_transition: None,
            opacity_dragging: false,
            layout_pending: false,
            animate_layout: false,
            hover_expansion: false,
            layout_generation: 0,
            save: None,
            since: Instant::now(),
            editor_layout_width: None,
            requested_editor_width: None,
            width_debounce_generation: 0,
            _width_debounce_task: None,
        }
    }

    pub(super) fn focus_editor(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| editor.focus_editor(window, cx));
    }

    pub(crate) fn refresh_theme(&mut self, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| editor.refresh_style(cx));
        cx.notify();
    }

    pub fn blur(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.folded {
            return;
        }
        platform::hide_tooltip(self.win);
        if platform::pointer_is_outside(self.win) {
            self.fade_to(false, cx);
        }
        self.close_file_menu(cx);
        self.commit_rename(true, cx);
        if self.color_picker_open || self.text_menu.is_some() {
            self.set_color_picker_open(false, cx);
            self.text_menu = None;
            cx.notify();
        }
        // The window is no longer key (or another control took focus): stop the
        // caret timer while inactive. Activation/focus starts it again.
        self.editor.update(cx, |editor, cx| editor.pause_blink(cx));
    }

    fn content_width(&self, window: &Window) -> Pixels {
        #[cfg(target_os = "macos")]
        if let (Some(_), Some([_, _, width, _])) = (self.dock_surface, self.note.rect) {
            return px(width as f32);
        }
        window.viewport_size().width
    }
}

impl Render for Panel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paper = self.note.paper;
        let opacity = f32::from(self.note.opacity_percent()) / 100.;
        let background = design::paper_surface(paper, opacity).absolute();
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
                    .opacity(opacity)
                    .flex()
                    .justify_center()
                    .capture_key_down(cx.listener(|panel, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape" {
                            panel.cancel_rename(cx);
                            panel.focus_editor(window, cx);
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
                                #[cfg(windows)]
                                platform::begin_note_drag(panel.win);
                                #[cfg(target_os = "macos")]
                                platform::drag(panel.win, platform::Drag::Move, cx);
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
                            .opacity(self.alpha * opacity)
                            .child(filename),
                    )
                    .into_any_element()
            };
        let bar = div()
            .flex()
            .items_center()
            .h(px(TITLE_BAR_HEIGHT))
            .flex_shrink_0()
            .px_1()
            .child(self.file_menu_button(cx))
            .child(
                div()
                    .w(px(design::TOOLBAR_BUTTON))
                    .flex_shrink_0()
                    .child(self.paper_color_picker(w, cx)),
            )
            .child(title_field)
            .child(self.button(
                "pin",
                if self.note.pin { "pin-fill" } else { "pin-off" },
                self.note.pin,
                cx,
            ))
            .child(self.button("close", "circle-x", false, cx));

        let actual_editor_width = self.content_width(w);
        let editor_width = match self.editor_layout_width {
            Some(settled) if settled != actual_editor_width => {
                if self.requested_editor_width != Some(actual_editor_width) {
                    self.requested_editor_width = Some(actual_editor_width);
                    self.width_debounce_generation = self.width_debounce_generation.wrapping_add(1);
                    let generation = self.width_debounce_generation;
                    self._width_debounce_task = Some(cx.spawn(async move |weak, cx| {
                        Timer::after(Duration::from_millis(WIDTH_SETTLE_MS)).await;
                        let _ = weak.update(cx, |panel, cx| {
                            if panel.width_debounce_generation == generation
                                && let Some(width) = panel.requested_editor_width.take()
                            {
                                panel.editor_layout_width = Some(width);
                                cx.notify();
                            }
                        });
                    }));
                }
                settled
            }
            Some(settled) => {
                self.requested_editor_width = None;
                settled
            }
            None => {
                self.editor_layout_width = Some(actual_editor_width);
                actual_editor_width
            }
        };
        self.editor
            .update(cx, |editor, cx| editor.ensure_layout(editor_width, w, cx));
        let layout = self.editor.read(cx).layout();
        let content_height = layout.as_ref().map_or(px(0.), |layout| layout.height);
        let scroll_handle = self.editor.read(cx).scroll_handle();

        let editor_area = div()
            .id("note-text-area")
            .opacity(opacity)
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|panel, event: &MouseDownEvent, window, cx| {
                    if !panel.folded {
                        cx.stop_propagation();
                        panel.open_text_menu(event.position, window, cx);
                    }
                }),
            )
            .capture_key_down(cx.listener(|panel, event: &KeyDownEvent, window, cx| {
                let keystroke = &event.keystroke;
                if !panel.folded
                    && keystroke.key.eq_ignore_ascii_case("v")
                    && keystroke.modifiers.secondary()
                    && panel.paste_images(window, cx)
                {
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
                    panel.insert_images(images, window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .id("editor-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&scroll_handle)
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .min_h_full()
                            .h(content_height)
                            .child(self.editor_body(layout, cx)),
                    ),
            )
            // Keep the overlay outside the scroll container so it stays fixed
            // at the editor edge and fades with the top bar.
            .children((!self.folded && self.alpha > 0.).then(|| {
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .opacity(self.alpha)
                    .child(
                        Scrollbar::vertical(&scroll_handle)
                            .id("editor-scrollbar")
                            .scrollbar_show(ScrollbarShow::Always),
                    )
            }));

        let link_strip = self
            .link_input
            .as_ref()
            .map(|_| self.link_strip(w, cx).opacity(opacity));
        let show_toolbar = !self.folded
            && w.is_window_active()
            && self.editor.read(cx).focus_handle().is_focused(w)
            && self.rename_input.is_none()
            && self.link_input.is_none()
            && !self.color_picker_open
            && self.text_menu.is_none()
            && self.alpha > 0.;
        let toolbar =
            show_toolbar.then(|| self.editor_toolbar(w, cx).opacity(self.alpha * opacity));

        let content = div()
            .id("paper")
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .text_color(rgb(paper.foreground()))
            .text_size(px(15.))
            .line_height(px(24.))
            .on_hover(cx.listener(|v, inside: &bool, window, cx| {
                if !v.folded {
                    if *inside {
                        v.fade_to(true, cx);
                    } else if (v.file_menu == FileMenu::Closed
                        || !Bounds::new(Point::default(), window.viewport_size())
                            .contains(&window.mouse_position()))
                        && platform::pointer_is_outside(v.win)
                    {
                        v.fade_to(false, cx);
                        if v.note.edge != 0 {
                            send(Command::PointerLeft(v.note.id));
                        }
                    }
                }
            }))
            .capture_key_down(cx.listener(|panel, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    if panel.color_picker_open {
                        panel.set_color_picker_open(false, cx);
                        panel.focus_editor(window, cx);
                        cx.stop_propagation();
                    } else if panel.file_menu != FileMenu::Closed {
                        panel.close_file_menu(cx);
                        cx.stop_propagation();
                    }
                }
            }))
            .child(bar)
            .children(self.rename_error.clone().map(|message| {
                div()
                    .mx_2()
                    .truncate()
                    .text_size(px(11.))
                    .opacity(opacity)
                    .text_color(rgb(paper.accent_color(design::DANGER_HOVER)))
                    .child(message)
            }))
            .child(editor_area)
            .children(link_strip)
            .child(
                div()
                    .h(px(design::TOOLBAR_BUTTON + 2.))
                    .flex_shrink_0()
                    .children(toolbar),
            )
            .child(
                div()
                    .h(px(3.))
                    .w_full()
                    .cursor(CursorStyle::ResizeUpDown)
                    .on_mouse_down(MouseButton::Left, |_, w, _cx| {
                        #[cfg(windows)]
                        platform::resize(platform::window_ref(w));
                        #[cfg(target_os = "macos")]
                        platform::drag(platform::window_ref(w), platform::Drag::Bottom, _cx);
                    }),
            )
            .children(
                (!self.folded && self.file_menu_progress > 0.)
                    .then(|| self.file_menu_overlay(cx).opacity(opacity)),
            )
            .children(self.text_menu.as_ref().map(|menu| {
                deferred(
                    anchored().child(
                        div()
                            .w(w.viewport_size().width)
                            .h(w.viewport_size().height)
                            .opacity(opacity)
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
        // AppKit resizes the hit area while the paper slides. Keep the text
        // at its expanded width so the toolbar never reflows into a tab.
        #[cfg(target_os = "macos")]
        let content = if let (Some(paper), Some([_, _, width, height])) =
            (self.dock_surface, self.note.rect)
        {
            let full_width = px(width as f32);
            let full_height = px(height as f32);
            let x = if self.note.edge == crate::docking::Edge::Top as i32 {
                (paper.size.width - full_width) / 2.
            } else {
                paper.left()
            };
            let visible = if self.note.edge == crate::docking::Edge::Top as i32 {
                w.viewport_size().height / full_height
            } else {
                w.viewport_size().width / full_width
            };
            content
                .absolute()
                .left(x)
                .top(paper.top())
                .w(full_width)
                .h(full_height)
                .opacity(((visible - 0.2) / 0.65).clamp(0., 1.))
        } else {
            content
        };
        let surface = surface.child(content);
        #[cfg(target_os = "macos")]
        let surface = if !self.folded && self.dock_surface.is_none() {
            use platform::Drag;
            let handle = |mode, cursor| {
                div().absolute().occlude().cursor(cursor).on_mouse_down(
                    MouseButton::Left,
                    move |_, w, cx| {
                        cx.stop_propagation();
                        platform::drag(platform::window_ref(w), mode, cx);
                    },
                )
            };
            surface
                .child(
                    handle(Drag::Left, CursorStyle::ResizeLeftRight)
                        .left_0()
                        .top_0()
                        .bottom(px(10.))
                        .w(px(5.)),
                )
                .child(
                    handle(Drag::Right, CursorStyle::ResizeLeftRight)
                        .right_0()
                        .top_0()
                        .bottom(px(10.))
                        .w(px(5.)),
                )
                .child(
                    handle(Drag::BottomLeft, CursorStyle::ResizeUpRightDownLeft)
                        .left_0()
                        .bottom_0()
                        .size(px(10.)),
                )
                .child(
                    handle(Drag::BottomRight, CursorStyle::ResizeUpLeftDownRight)
                        .right_0()
                        .bottom_0()
                        .size(px(10.)),
                )
        } else {
            surface
        };
        surface.into_any_element()
    }
}

#[cfg(target_os = "macos")]
impl Panel {
    pub(crate) fn smoke_edit(&mut self, text: &str, w: &mut Window, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| editor.smoke_set_text(text, w, cx));
    }

    pub(crate) fn smoke_text(&self, cx: &App) -> String {
        self.editor.read(cx).smoke_text()
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn smoke_file_menu_open(&self) -> bool {
        self.file_menu != FileMenu::Closed
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn smoke_icon_hovered(&self, key: &str) -> bool {
        self.icon_hover
            .is_some_and(|(hovered, frame)| hovered == key && frame > 0)
    }

    pub(crate) fn smoke_type(&mut self, text: &str, w: &mut Window, cx: &mut Context<Self>) {
        self.editor
            .update(cx, |editor, cx| editor.smoke_type(text, w, cx));
    }

    pub(crate) fn smoke_key(
        &mut self,
        key: &str,
        shift: bool,
        secondary: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor.update(cx, |editor, cx| {
            editor.smoke_key(key, shift, secondary, w, cx)
        });
    }
}
