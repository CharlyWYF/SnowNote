mod editor;
mod files;
mod formatting;
mod motion;
mod palette;
use crate::{
    APP_NAME, Command,
    attachments::{self, ImageInput},
    design::{self, Surface},
    icons,
    markdown::{self, FormatAction},
    markdown_preview::{Preview, ReadingSelection},
    platform::{self, send},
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
    pub win: platform::WindowRef,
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
    #[cfg(windows)]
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
            // A newly created hidden HWND can still report Windows' default
            // rectangle. Store the intended bounds before the first layout.
            let [left, top, width, height] = platform::work_area(win);
            let d = ((id - 1) % 7) as i32 * 22;
            note.rect = Some([
                left + (width - side) / 2 + d,
                top + (height - side) / 2 + d,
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
        let folded = note.edge != 0 && (!restoring || cfg!(target_os = "macos"));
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
            #[cfg(windows)]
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
            #[cfg(windows)]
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
                    platform::scroll_editor(
                        platform::window_ref(w),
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
                    } else if platform::pointer_is_outside(v.win) {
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
                    .on_mouse_down(MouseButton::Left, |_, w, _cx| {
                        #[cfg(windows)]
                        platform::resize(platform::window_ref(w));
                        #[cfg(target_os = "macos")]
                        platform::drag(platform::window_ref(w), platform::Drag::Bottom, _cx);
                    }),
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
        // AppKit resizes the hit area while the paper slides. Keep the text
        // at its expanded width so Markdown and toolbars never reflow into a tab.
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
        self.edit_at(point(px(20.), px(60.)), w, cx);
        self.input
            .update(cx, |input, cx| input.set_value(text.to_owned(), w, cx));
    }

    pub(crate) fn smoke_preview(&self, text: &str, cx: &App) -> bool {
        !self.editing && self.preview.is_some() && self.input.read(cx).value().as_ref() == text
    }
}
