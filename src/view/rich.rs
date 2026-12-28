//! A small WYSIWYG editor drawn by GPUI.
//!
//! The document model lives in `snownote::richtext`; this module owns layout,
//! painting, keyboard/mouse handling, the platform IME bridge and undo history.
//! Formatting markers never appear on screen.

use crate::{
    design,
    richtext::{
        self, Block, BlockKind, Document, Position as DocPos, Selection, SpanStyle,
        normalize_link_url, utf16_to_byte_in,
    },
    storage::{Accent, PaperColor},
};
use gpui::*;
use gpui_component::Theme;
use std::{
    collections::{HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant, UNIX_EPOCH},
};

pub(super) const NOTE_PLACEHOLDER: &str = "❆试试把我拖到屏幕边缘吧❆";

// Leave room for the editor's overlay scrollbar so text never sits underneath
// its draggable track, and keep the opposite margin the same width.
const PAD_HORIZONTAL: f32 = 20.;
const GUTTER: f32 = 22.;
const PAD_TOP: f32 = 8.;
const PAD_BOTTOM: f32 = 24.;
const BASE_FONT: f32 = 15.;
const BASE_LINE: f32 = 24.;
const H1_FONT: f32 = 25.;
const H1_LINE: f32 = 34.;
const H2_FONT: f32 = 22.;
const H2_LINE: f32 = 31.;
const H3_FONT: f32 = 19.;
const H3_LINE: f32 = 28.;
const CHECKBOX: f32 = 16.;
const UNDO_LIMIT: usize = 200;
const COALESCE_WINDOW: Duration = Duration::from_millis(700);
const CURSOR_BLINK_INTERVAL: Duration = Duration::from_millis(530);

#[derive(Clone, Copy, Debug)]
pub(super) enum RichEditorEvent {
    Changed { composing: bool },
    LinkRequested,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ToolbarState {
    pub heading: Option<u8>,
    pub bold: bool,
    pub bullet: bool,
    pub ordered: bool,
    pub todo: bool,
    pub link: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct LinkDialogState {
    pub url: Option<String>,
    pub can_remove: bool,
}

#[derive(Clone)]
struct Snapshot {
    document: Document,
    selection: Selection,
    pending_bold: Option<bool>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChangeKind {
    Insert,
    Delete,
    Other,
}

enum Marker {
    None,
    Bullet,
    Ordered(ShapedLine),
    Todo(bool),
}

enum BlockKindLayout {
    Text {
        text_x: Pixels,
        wrapped: Box<WrappedLine>,
        line_height: Pixels,
        font_size: Pixels,
        line_ranges: Vec<Range<usize>>,
        marker: Marker,
        checkbox: Option<Bounds<Pixels>>,
    },
    Image,
}

struct BlockLayout {
    top: Pixels,
    height: Pixels,
    kind: BlockKindLayout,
}

pub(super) struct ImageLayout {
    pub block: usize,
    pub src: String,
    pub path: Option<PathBuf>,
    pub x: Pixels,
    pub top: Pixels,
    pub width: Pixels,
    pub height: Pixels,
}

#[derive(Clone)]
struct CachedTextBlock {
    wrapped: WrappedLine,
    line_ranges: Vec<Range<usize>>,
    font_size: Pixels,
    line_height: Pixels,
}

struct BlockCache {
    width: Pixels,
    paper: PaperColor,
    family: SharedString,
    entries: HashMap<u64, CachedTextBlock>,
}

pub(super) struct EditorLayout {
    pub(super) height: Pixels,
    blocks: Vec<BlockLayout>,
    images: Vec<ImageLayout>,
    placeholder: Option<ShapedLine>,
}

impl EditorLayout {
    pub(super) fn images(&self) -> &[ImageLayout] {
        &self.images
    }
}

pub(super) struct RichEditor {
    document: Document,
    selection: Selection,
    note_path: PathBuf,
    paper: PaperColor,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    last_edit: Option<(Instant, ChangeKind)>,
    pending_bold: Option<bool>,
    marked: Option<Range<usize>>,
    focus_handle: FocusHandle,
    scroll: ScrollHandle,
    revision: u64,
    layout: Option<Rc<EditorLayout>>,
    layout_revision: u64,
    layout_width: Pixels,
    last_bounds: Option<Bounds<Pixels>>,
    dragging: bool,
    preferred_x: Option<Pixels>,
    image_ratios: HashMap<PathBuf, Option<(u128, f32)>>,
    block_cache: Option<BlockCache>,
    focused: bool,
    cursor_visible: bool,
    blink_activity: u64,
    blink_epoch: u64,
    blink_task: Option<Task<()>>,
    hovered_checkbox: Option<usize>,
}

fn text_metrics(kind: BlockKind) -> (Pixels, Pixels) {
    match kind.heading_level() {
        Some(1) => (px(H1_FONT), px(H1_LINE)),
        Some(2) => (px(H2_FONT), px(H2_LINE)),
        Some(3) => (px(H3_FONT), px(H3_LINE)),
        _ => (px(BASE_FONT), px(BASE_LINE)),
    }
}

fn wrapped_line_ranges(wrapped: &WrappedLine, len: usize) -> Vec<Range<usize>> {
    let mut starts = vec![0usize];
    for boundary in wrapped.wrap_boundaries() {
        if let Some(run) = wrapped.runs().get(boundary.run_ix)
            && let Some(glyph) = run.glyphs.get(boundary.glyph_ix)
        {
            let index = glyph.index.min(len);
            if starts.last().is_none_or(|start| index > *start) {
                starts.push(index);
            }
        }
    }
    let mut ranges = Vec::with_capacity(starts.len());
    for (index, start) in starts.iter().enumerate() {
        let end = starts.get(index + 1).copied().unwrap_or(len).max(*start);
        ranges.push(*start..end);
    }
    ranges
}

fn build_runs(
    spans: &[richtext::Span],
    kind: BlockKind,
    composing: Option<&Range<usize>>,
    family: &SharedString,
    accent: Hsla,
    foreground: Hsla,
) -> Vec<TextRun> {
    let heading = kind.heading_level().is_some();
    // A completed task reads as "done": the whole row is drawn with reduced
    // opacity and a strike-through, while its checkbox keeps the accent colour.
    let completed = matches!(kind, BlockKind::Todo(true));
    let text_opacity = if completed { 0.55 } else { 1.0 };
    let mut runs = Vec::new();
    let mut offset = 0usize;
    for span in spans {
        let start = offset;
        let end = offset + span.text.len();
        let mut points = vec![start];
        if let Some(composing) = composing {
            if composing.start > start && composing.start < end {
                points.push(composing.start);
            }
            if composing.end > start && composing.end < end {
                points.push(composing.end);
            }
        }
        points.push(end);
        points.sort_unstable();
        points.dedup();
        for pair in points.windows(2) {
            let (from, to) = (pair[0], pair[1]);
            if from >= to {
                continue;
            }
            let composing_part =
                composing.is_some_and(|range| from >= range.start && to <= range.end);
            let link = span.link.is_some();
            let mut run_font = font(family.clone());
            run_font.weight = if span.bold {
                FontWeight::BOLD
            } else if heading {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            };
            let base_color = if link || heading { accent } else { foreground };
            let color = if completed {
                base_color.opacity(text_opacity)
            } else {
                base_color
            };
            let underline = (link || composing_part).then(|| UnderlineStyle {
                thickness: px(if composing_part { 1.5 } else { 1. }),
                color: Some(if completed {
                    accent.opacity(text_opacity)
                } else {
                    accent
                }),
                wavy: false,
            });
            let strikethrough = completed.then(|| StrikethroughStyle {
                thickness: px(1.),
                color: Some(color),
            });
            runs.push(TextRun {
                len: to - from,
                font: run_font,
                color,
                background_color: None,
                underline,
                strikethrough,
            });
        }
        offset = end;
    }
    runs
}

#[derive(Clone, Copy)]
struct CaretGeometry {
    x: Pixels,
    top: Pixels,
    height: Pixels,
}

#[derive(Clone, Copy)]
struct Hit {
    position: DocPos,
    checkbox: Option<usize>,
}

fn caret_geometry(layout: &EditorLayout, position: DocPos) -> Option<CaretGeometry> {
    let block = layout.blocks.get(position.block)?;
    let BlockKindLayout::Text {
        wrapped,
        line_height,
        font_size,
        text_x,
        ..
    } = &block.kind
    else {
        return None;
    };
    let point = wrapped
        .position_for_index(position.offset.min(wrapped.len()), *line_height)
        .unwrap_or_else(|| gpui::point(px(0.), px(0.)));
    let height = (*font_size * 1.25).min(*line_height - px(2.));
    Some(CaretGeometry {
        x: *text_x + point.x,
        top: block.top + point.y + (*line_height - height) / 2.,
        height,
    })
}

fn hit_test(layout: &EditorLayout, point: Point<Pixels>) -> Hit {
    // Checkbox hit areas are checked before the text so clicking a task tick
    // never just places the caret.
    for (index, block) in layout.blocks.iter().enumerate() {
        if let BlockKindLayout::Text {
            checkbox: Some(bounds),
            ..
        } = &block.kind
        {
            let expanded = Bounds::new(
                gpui::point(bounds.origin.x - px(4.), bounds.origin.y - px(4.)),
                size(bounds.size.width + px(8.), bounds.size.height + px(8.)),
            );
            if expanded.contains(&point) {
                return Hit {
                    position: DocPos::new(index, 0),
                    checkbox: Some(index),
                };
            }
        }
    }

    let mut fallback = None;
    for (index, block) in layout.blocks.iter().enumerate() {
        let bottom = block.top + block.height;
        if point.y < block.top || point.y >= bottom {
            if point.y < block.top && fallback.is_none() {
                fallback = Some(index);
            }
            continue;
        }
        match &block.kind {
            BlockKindLayout::Image => {
                return image_hit(layout, index);
            }
            BlockKindLayout::Text {
                wrapped,
                line_height,
                line_ranges,
                text_x,
                ..
            } => {
                let text_len = wrapped.len();
                let line_count = line_ranges.len().max(1);
                let local_y = (point.y - block.top).max(px(0.));
                let line_index = ((local_y / *line_height) as usize).min(line_count - 1);
                let local_x = point.x - *text_x;
                let byte = wrapped
                    .closest_index_for_position(
                        gpui::point(local_x, *line_height * line_index as f32),
                        *line_height,
                    )
                    .unwrap_or_else(|byte| byte)
                    .min(text_len);
                return Hit {
                    position: DocPos::new(index, byte),
                    checkbox: None,
                };
            }
        }
    }

    if let Some(index) = fallback {
        return nearest_text_position(layout, index, false);
    }
    if let Some(last) = layout.blocks.len().checked_sub(1) {
        return nearest_text_position(layout, last, true);
    }
    Hit {
        position: DocPos::default(),
        checkbox: None,
    }
}

fn nearest_text_position(layout: &EditorLayout, from: usize, backward: bool) -> Hit {
    let position = if backward {
        (0..=from.min(layout.blocks.len().saturating_sub(1)))
            .rev()
            .find_map(|index| match &layout.blocks[index].kind {
                BlockKindLayout::Text { wrapped, .. } => Some(DocPos::new(index, wrapped.len())),
                BlockKindLayout::Image => None,
            })
    } else {
        (from..layout.blocks.len()).find_map(|index| match &layout.blocks[index].kind {
            BlockKindLayout::Text { .. } => Some(DocPos::new(index, 0)),
            BlockKindLayout::Image => None,
        })
    };
    Hit {
        position: position.unwrap_or_default(),
        checkbox: None,
    }
}

fn image_hit(layout: &EditorLayout, image: usize) -> Hit {
    nearest_text_position(layout, image, false)
}

fn word_class(ch: char) -> u8 {
    if ch.is_alphanumeric() || ch == '_' {
        1
    } else if ch.is_whitespace() {
        0
    } else {
        2
    }
}

fn word_range(document: &Document, position: DocPos) -> (DocPos, DocPos) {
    let Some(block) = document.blocks.get(position.block) else {
        return (position, position);
    };
    let text = block.text();
    if text.is_empty() {
        return (position, position);
    }
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let offset = position.offset.min(text.len());
    let mut char_index = chars
        .iter()
        .position(|(index, _)| *index >= offset)
        .unwrap_or(chars.len());
    if char_index >= chars.len() {
        char_index = chars.len() - 1;
    }
    let class = word_class(chars[char_index].1);
    let mut start = char_index;
    while start > 0 && word_class(chars[start - 1].1) == class {
        start -= 1;
    }
    let mut end = char_index + 1;
    while end < chars.len() && word_class(chars[end].1) == class {
        end += 1;
    }
    let start_byte = chars[start].0;
    let end_byte = chars.get(end).map_or(text.len(), |(index, _)| *index);
    (
        DocPos::new(position.block, start_byte),
        DocPos::new(position.block, end_byte),
    )
}

fn prev_char_boundary(text: &str, offset: usize) -> usize {
    text[..offset]
        .char_indices()
        .next_back()
        .map_or(0, |(index, _)| index)
}

fn next_char_boundary(text: &str, offset: usize) -> usize {
    text[offset..]
        .chars()
        .next()
        .map_or(offset, |ch| offset + ch.len_utf8())
}

/// Return the vertical scroll offset that brings the caret into the visible
/// viewport. GPUI scroll offsets are zero at the top and negative when scrolled
/// down, so revealing a caret below the viewport must make the offset *more*
/// negative. Adding the overflow here (the previous bug) moved the text the
/// wrong way and then clamped back to the top, so the window never followed the
/// caret.
fn reveal_offset(
    current: Pixels,
    caret_top: Pixels,
    caret_bottom: Pixels,
    viewport_top: Pixels,
    viewport_bottom: Pixels,
    max_scroll: Pixels,
) -> Pixels {
    let margin = px(8.);
    let mut offset = current;
    if caret_top < viewport_top + margin {
        offset -= caret_top - (viewport_top + margin);
    } else if caret_bottom > viewport_bottom - margin {
        offset -= caret_bottom - (viewport_bottom - margin);
    }
    offset.clamp(-max_scroll, px(0.))
}

impl RichEditor {
    pub(super) fn new(
        note_path: PathBuf,
        paper: PaperColor,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let document = Document::parse(text);
        let selection = Selection::caret(DocPos::default());
        let editor = Self {
            document,
            selection,
            note_path,
            paper,
            undo: Vec::new(),
            redo: Vec::new(),
            last_edit: None,
            pending_bold: None,
            marked: None,
            focus_handle: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            revision: 0,
            layout: None,
            layout_revision: 0,
            layout_width: px(0.),
            last_bounds: None,
            dragging: false,
            preferred_x: None,
            image_ratios: HashMap::new(),
            block_cache: None,
            focused: false,
            cursor_visible: true,
            blink_activity: 0,
            blink_epoch: 0,
            blink_task: None,
            hovered_checkbox: None,
        };
        cx.on_focus(&editor.focus_handle, window, |editor, _window, cx| {
            editor.focused = true;
            editor.resume_blink(cx);
        })
        .detach();
        cx.on_blur(&editor.focus_handle, window, |editor, _window, cx| {
            editor.focused = false;
            editor.pause_blink(cx);
        })
        .detach();
        editor
    }

    pub(super) fn focus_handle(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    pub(super) fn scroll_handle(&self) -> ScrollHandle {
        self.scroll.clone()
    }

    pub(super) fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window);
        self.focused = self.focus_handle.is_focused(window);
        self.resume_blink(cx);
    }

    pub(super) fn resume_blink(&mut self, cx: &mut Context<Self>) {
        if !self.focused {
            return;
        }
        self.touch_blink();
        if self.blink_task.is_none() {
            self.start_blink(cx);
        }
        cx.notify();
    }

    pub(super) fn pause_blink(&mut self, cx: &mut Context<Self>) {
        self.blink_epoch = self.blink_epoch.wrapping_add(1);
        self.blink_task = None;
        self.cursor_visible = false;
        cx.notify();
    }

    fn touch_blink(&mut self) {
        self.cursor_visible = true;
        self.blink_activity = self.blink_activity.wrapping_add(1);
    }

    fn start_blink(&mut self, cx: &mut Context<Self>) {
        self.cursor_visible = true;
        self.blink_activity = self.blink_activity.wrapping_add(1);
        self.blink_epoch = self.blink_epoch.wrapping_add(1);
        let epoch = self.blink_epoch;
        let mut seen_activity = self.blink_activity;
        self.blink_task = Some(cx.spawn(async move |weak, cx| {
            loop {
                Timer::after(CURSOR_BLINK_INTERVAL).await;
                let keep_going = weak
                    .update(cx, |editor, cx| {
                        if editor.blink_epoch != epoch {
                            return false;
                        }
                        if editor.blink_activity != seen_activity {
                            // The user just typed/moved the caret: keep it
                            // solid for this beat instead of toggling.
                            seen_activity = editor.blink_activity;
                            editor.cursor_visible = true;
                        } else {
                            editor.cursor_visible = !editor.cursor_visible;
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }

    pub(super) fn clear_checkbox_hover(&mut self, cx: &mut Context<Self>) {
        if self.hovered_checkbox.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn serialize(&self) -> String {
        self.document.serialize()
    }

    pub(super) fn title(&self, limit: usize) -> String {
        self.document.title(limit)
    }

    pub(super) fn first_text(&self, limit: usize) -> String {
        self.document.first_text(limit)
    }

    pub(super) fn selection(&self) -> Selection {
        self.selection
    }

    pub(super) fn is_composing(&self) -> bool {
        self.marked.is_some()
    }

    pub(super) fn set_note_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.note_path != path {
            self.note_path = path;
            self.image_ratios.clear();
            self.invalidate();
            cx.notify();
        }
    }

    pub(super) fn set_paper(&mut self, paper: PaperColor, cx: &mut Context<Self>) {
        if self.paper != paper {
            self.paper = paper;
            self.invalidate();
            cx.notify();
        }
    }

    pub(super) fn refresh_style(&mut self, cx: &mut Context<Self>) {
        // Accent colours are baked into shaped runs, so changing the accent must
        // discard the per-block cache even though the paper and text are the same.
        self.block_cache = None;
        self.invalidate();
        cx.notify();
    }

    fn invalidate(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        self.layout = None;
    }

    pub(super) fn ensure_layout(
        &mut self,
        width: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let width = width.max(px(120.));
        if self.layout_revision == self.revision
            && self.layout_width == width
            && self.layout.is_some()
        {
            return;
        }
        let layout = self.build_layout(width, window, cx);
        self.layout = Some(Rc::new(layout));
        self.layout_revision = self.revision;
        self.layout_width = width;
    }

    pub(super) fn layout(&self) -> Option<Rc<EditorLayout>> {
        self.layout.clone()
    }

    fn ensure_current_layout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.layout_width > px(0.) {
            let width = self.layout_width;
            self.ensure_layout(width, window, cx);
        }
    }

    fn build_layout(
        &mut self,
        width: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> EditorLayout {
        let width = width.max(px(120.));
        let content_width = (width - px(PAD_HORIZONTAL) - px(PAD_HORIZONTAL)).max(px(48.));
        let family = Theme::global(cx).font_family.clone();
        let accent: Hsla = rgb(self.paper.accent_color(cx.global::<Accent>().rgb())).into();
        let foreground: Hsla = rgb(self.paper.foreground()).into();
        let blocks = self.document.blocks.clone();
        let composition = self.marked.as_ref().map(|flat| {
            (
                self.document.position_from_flat(flat.start),
                self.document.position_from_flat(flat.end),
            )
        });
        let mut cache = self
            .block_cache
            .take()
            .filter(|cache| {
                cache.width == width && cache.paper == self.paper && cache.family == family
            })
            .unwrap_or_else(|| BlockCache {
                width,
                paper: self.paper,
                family: family.clone(),
                entries: HashMap::new(),
            });
        let mut next_cache = HashMap::with_capacity(cache.entries.len());
        let mut layouts = Vec::with_capacity(blocks.len());
        let mut images = Vec::new();
        let mut ordered_number = 0usize;
        let mut previous_was_list = false;
        let mut y = px(PAD_TOP);

        for (index, block) in blocks.iter().enumerate() {
            let block_kind = block.kind();
            let is_list = block_kind.is_some_and(BlockKind::is_list);
            let gap = if index == 0 {
                px(0.)
            } else if is_list && previous_was_list {
                px(2.)
            } else {
                px(8.)
            };
            y += gap;
            previous_was_list = is_list;

            match block {
                Block::Text { kind, spans } => {
                    let kind = *kind;
                    if kind == BlockKind::Ordered {
                        ordered_number += 1;
                    } else {
                        ordered_number = 0;
                    }
                    let marker = match kind {
                        BlockKind::Bullet => Marker::Bullet,
                        BlockKind::Ordered => {
                            let number = SharedString::from(format!("{ordered_number}."));
                            let run = TextRun {
                                len: number.len(),
                                font: font(Theme::global(cx).mono_font_family.clone()),
                                color: accent,
                                background_color: None,
                                underline: None,
                                strikethrough: None,
                            };
                            Marker::Ordered(window.text_system().shape_line(
                                number,
                                px(13.),
                                &[run],
                                None,
                            ))
                        }
                        BlockKind::Todo(checked) => Marker::Todo(checked),
                        _ => Marker::None,
                    };
                    let indent = match &marker {
                        Marker::None => px(0.),
                        Marker::Ordered(number) => px(GUTTER).max(number.width + px(4.)),
                        Marker::Bullet | Marker::Todo(_) => px(GUTTER),
                    };
                    let text_x = px(PAD_HORIZONTAL) + indent;
                    let text_width = (content_width - indent).max(px(48.));
                    let (font_size, line_height) = text_metrics(kind);
                    let composing = composition.as_ref().and_then(|(start, end)| {
                        (start.block == index && end.block == index && end.offset > start.offset)
                            .then_some(start.offset..end.offset)
                    });
                    let mut hasher = DefaultHasher::new();
                    kind.hash(&mut hasher);
                    text_width.hash(&mut hasher);
                    for span in spans {
                        span.text.hash(&mut hasher);
                        span.bold.hash(&mut hasher);
                        span.link.hash(&mut hasher);
                    }
                    composing.hash(&mut hasher);
                    let key = hasher.finish();
                    let cached = cache.entries.get(&key).cloned().unwrap_or_else(|| {
                        let text = block.text();
                        let runs = build_runs(
                            spans,
                            kind,
                            composing.as_ref(),
                            &family,
                            accent,
                            foreground,
                        );
                        let wrapped = window
                            .text_system()
                            .shape_text(
                                SharedString::from(text.clone()),
                                font_size,
                                &runs,
                                Some(text_width),
                                None,
                            )
                            .ok()
                            .and_then(|mut lines| lines.drain(..).next())
                            .unwrap_or_default();
                        let line_ranges = wrapped_line_ranges(&wrapped, text.len());
                        CachedTextBlock {
                            wrapped,
                            line_ranges,
                            font_size,
                            line_height,
                        }
                    });
                    next_cache.insert(key, cached.clone());
                    let CachedTextBlock {
                        wrapped,
                        line_ranges,
                        font_size,
                        line_height,
                    } = cached;
                    let line_count = line_ranges.len().max(1);
                    let height = line_height * line_count as f32;
                    let checkbox = kind.is_todo().then(|| {
                        Bounds::new(
                            gpui::point(px(PAD_HORIZONTAL), y + (line_height - px(CHECKBOX)) / 2.),
                            size(px(CHECKBOX), px(CHECKBOX)),
                        )
                    });
                    layouts.push(BlockLayout {
                        top: y,
                        height,
                        kind: BlockKindLayout::Text {
                            text_x,
                            wrapped: Box::new(wrapped),
                            line_height,
                            font_size,
                            line_ranges,
                            marker,
                            checkbox,
                        },
                    });
                    y += height;
                }
                Block::Image { src, .. } => {
                    ordered_number = 0;
                    let (path, x, image_width, image_height) = match self.resolve_image(src) {
                        Some((path, ratio)) => {
                            // Images always span the full content width; height
                            // follows the original aspect ratio without a cap.
                            let width = content_width;
                            let height = width / ratio;
                            let x = px(PAD_HORIZONTAL);
                            (Some(path), x, width, height)
                        }
                        None => (None, px(PAD_HORIZONTAL), content_width, px(36.)),
                    };
                    images.push(ImageLayout {
                        block: index,
                        src: src.clone(),
                        path,
                        x,
                        top: y,
                        width: image_width,
                        height: image_height,
                    });
                    layouts.push(BlockLayout {
                        top: y,
                        height: image_height,
                        kind: BlockKindLayout::Image,
                    });
                    y += image_height;
                }
            }
        }

        let height = y + px(PAD_BOTTOM);
        let placeholder = blocks
            .iter()
            .all(|block| !block.is_image() && block.text_len() == 0)
            .then(|| {
                let run = TextRun {
                    len: NOTE_PLACEHOLDER.len(),
                    font: font(family.clone()),
                    color: design::placeholder_color(self.paper),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                window.text_system().shape_line(
                    SharedString::from(NOTE_PLACEHOLDER),
                    px(BASE_FONT),
                    &[run],
                    None,
                )
            });

        cache.entries = next_cache;
        self.block_cache = Some(cache);
        EditorLayout {
            height,
            blocks: layouts,
            images,
            placeholder,
        }
    }

    fn resolve_image(&mut self, src: &str) -> Option<(PathBuf, f32)> {
        let base = self
            .note_path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let path = base.join(src.replace("%20", " "));
        let metadata = std::fs::metadata(&path).ok()?;
        if !metadata.is_file() {
            return None;
        }
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |duration| duration.as_nanos());
        if let Some(Some((stamp, ratio))) = self.image_ratios.get(&path)
            && *stamp == modified
        {
            return Some((path, *ratio));
        }
        let (width, height) = image::image_dimensions(&path).ok()?;
        if width == 0 || height == 0 {
            return None;
        }
        let ratio = width as f32 / height as f32;
        self.image_ratios
            .insert(path.clone(), Some((modified, ratio)));
        Some((path, ratio))
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            document: self.document.clone(),
            selection: self.selection,
            pending_bold: self.pending_bold,
        }
    }

    fn restore(&mut self, snapshot: Snapshot) {
        self.document = snapshot.document;
        self.selection = self.document.clamp_selection(snapshot.selection);
        self.pending_bold = snapshot.pending_bold;
        self.marked = None;
    }

    fn begin_change(&mut self, kind: ChangeKind) {
        let now = Instant::now();
        let coalesce = matches!(kind, ChangeKind::Insert | ChangeKind::Delete)
            && self.last_edit.is_some_and(|(time, previous)| {
                previous == kind && now.duration_since(time) < COALESCE_WINDOW
            });
        if !coalesce {
            self.undo.push(self.snapshot());
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.last_edit = Some((now, kind));
    }

    fn after_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.invalidate();
        self.dragging = false;
        self.preferred_x = None;
        self.touch_blink();
        let width = self.layout_width;
        if width > px(0.) {
            self.ensure_layout(width, window, cx);
        }
        self.scroll_caret_into_view();
        cx.emit(RichEditorEvent::Changed { composing: false });
        cx.notify();
    }

    fn scroll_caret_into_view(&mut self) {
        let (Some(layout), Some(bounds)) = (self.layout.clone(), self.last_bounds) else {
            return;
        };
        let Some(caret) = caret_geometry(&layout, self.selection.focus) else {
            return;
        };
        let viewport = self.scroll.bounds();
        if viewport.size.height <= px(0.) {
            return;
        }
        let caret_top = bounds.top() + caret.top;
        let caret_bottom = caret_top + caret.height;
        // The handle's max_offset is from the previous frame. After typing
        // added lines it is stale, which would clamp the scroll to the old
        // bottom and leave the newly created line just below the viewport.
        // The freshly laid out content height is the authoritative limit.
        let max_scroll = (layout.height - viewport.size.height).max(px(0.));
        let mut offset = self.scroll.offset();
        offset.y = reveal_offset(
            offset.y,
            caret_top,
            caret_bottom,
            viewport.top(),
            viewport.bottom(),
            max_scroll,
        );
        if offset != self.scroll.offset() {
            self.scroll.set_offset(offset);
        }
    }

    fn set_caret(
        &mut self,
        position: DocPos,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let position = self.document.clamp_position(position);
        if extend {
            self.selection.focus = position;
        } else {
            self.selection = Selection::caret(position);
        }
        self.pending_bold = None;
        self.preferred_x = None;
        self.last_edit = None;
        self.dragging = false;
        self.touch_blink();
        self.ensure_current_layout(window, cx);
        self.scroll_caret_into_view();
        cx.notify();
    }

    fn apply_edit(
        &mut self,
        kind: ChangeKind,
        edit: impl FnOnce(&mut Document, Selection, Option<bool>) -> DocPos,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_change(kind);
        let pending = self.pending_bold;
        let caret = edit(&mut self.document, self.selection, pending);
        self.selection = Selection::caret(caret);
        self.pending_bold = None;
        self.after_edit(window, cx);
    }

    fn finish_ime_change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.invalidate();
        let width = self.layout_width;
        if width > px(0.) {
            self.ensure_layout(width, window, cx);
        }
        self.scroll_caret_into_view();
        self.touch_blink();
        cx.emit(RichEditorEvent::Changed {
            composing: self.marked.is_some(),
        });
        cx.notify();
    }

    fn replace_flat_range(
        &mut self,
        range: Range<usize>,
        text: &str,
        composing: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let flat = self.document.flat_text();
        let flat_len = flat.encode_utf16().count();
        let start_flat = range.start.min(flat_len);
        let end_flat = range.end.clamp(start_flat, flat_len);
        let start = self.document.position_from_flat(start_flat);
        let end = self.document.position_from_flat(end_flat);
        let replacing_selection = start != end && self.marked.is_none();
        let mut style = self
            .document
            .blocks
            .get(start.block)
            .map(|block| block.style_for_typing(start.offset, self.pending_bold))
            .unwrap_or_default();
        if replacing_selection {
            style.link = None;
        }
        let caret = self
            .document
            .replace(start, end, text, Some(style), self.pending_bold);
        if composing {
            let inserted = text.encode_utf16().count();
            self.marked = (!text.is_empty()).then_some(start_flat..start_flat + inserted);
            self.selection = Selection::caret(caret);
            self.last_edit = Some((Instant::now(), ChangeKind::Insert));
        } else {
            let caret = if self.document.convert_prefix(caret) {
                DocPos::new(caret.block, 0)
            } else {
                caret
            };
            self.marked = None;
            self.selection = Selection::caret(caret);
        }
        // IME updates set their real selection in `replace_and_mark_text_in_range`;
        // let that caller relayout once instead of doing it twice per keystroke.
        if !composing {
            self.finish_ime_change(window, cx);
        }
    }

    pub(super) fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.marked.is_some() {
            return;
        }
        let keystroke = &event.keystroke;
        let key = keystroke.key.to_ascii_lowercase();
        let secondary = keystroke.modifiers.secondary();
        let shift = keystroke.modifiers.shift;
        let alt = keystroke.modifiers.alt;
        let mut handled = true;

        if secondary && !alt {
            match key.as_str() {
                "a" => self.select_all(cx),
                "b" => self.toggle_bold(window, cx),
                "c" => self.copy(cx),
                "x" => self.cut(window, cx),
                "v" => self.paste(window, cx),
                "z" if shift => self.redo(window, cx),
                "z" => self.undo(window, cx),
                "y" => self.redo(window, cx),
                "k" => {
                    cx.emit(RichEditorEvent::LinkRequested);
                    cx.stop_propagation();
                    return;
                }
                "1" | "2" | "3" => {
                    let level = key.as_bytes()[0] - b'0';
                    self.toggle_heading(level, window, cx);
                }
                "left" => self.move_to_block_edge(false, shift, window, cx),
                "right" => self.move_to_block_edge(true, shift, window, cx),
                "up" => self.move_to_document_edge(false, shift, window, cx),
                "down" => self.move_to_document_edge(true, shift, window, cx),
                _ => handled = false,
            }
        } else if alt && !secondary {
            match key.as_str() {
                "left" => self.move_word(false, shift, window, cx),
                "right" => self.move_word(true, shift, window, cx),
                "backspace" => self.delete_word(false, window, cx),
                "delete" => self.delete_word(true, window, cx),
                _ => handled = false,
            }
        } else if !secondary && !alt {
            match key.as_str() {
                "left" => self.move_char(false, shift, window, cx),
                "right" => self.move_char(true, shift, window, cx),
                "up" => self.move_vertical(false, shift, window, cx),
                "down" => self.move_vertical(true, shift, window, cx),
                "home" => self.move_line_edge(false, shift, window, cx),
                "end" => self.move_line_edge(true, shift, window, cx),
                "backspace" => self.apply_edit(
                    ChangeKind::Delete,
                    |doc, sel, _| doc.backspace(sel),
                    window,
                    cx,
                ),
                "delete" => self.apply_edit(
                    ChangeKind::Delete,
                    |doc, sel, _| doc.delete_forward(sel),
                    window,
                    cx,
                ),
                "enter" | "return" => {
                    self.apply_edit(ChangeKind::Other, |doc, sel, _| doc.enter(sel), window, cx)
                }
                "escape" => self.escape(cx),
                "tab" => {}
                _ => handled = false,
            }
        } else {
            handled = false;
        }

        if handled {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn escape(&mut self, cx: &mut Context<Self>) {
        if self.pending_bold.take().is_some() | !self.selection.is_empty() {
            self.selection = Selection::caret(self.selection.focus);
            self.last_edit = None;
            self.touch_blink();
            cx.notify();
        }
    }

    pub(super) fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window);
        self.focused = self.focus_handle.is_focused(window);
        if self.marked.is_some() {
            return;
        }
        self.resume_blink(cx);
        let (Some(layout), Some(bounds)) = (self.layout.clone(), self.last_bounds) else {
            return;
        };
        let Some(local) = bounds.localize(&event.position) else {
            return;
        };
        let hit = hit_test(&layout, local);
        if let Some(block) = hit.checkbox {
            self.hovered_checkbox = Some(block);
            self.begin_change(ChangeKind::Other);
            self.document.toggle_task(block);
            self.pending_bold = None;
            self.after_edit(window, cx);
            return;
        }
        self.hovered_checkbox = None;
        let position = self.document.clamp_position(hit.position);
        if event.modifiers.secondary()
            && let Some(block) = self.document.blocks.get(position.block)
            && let Some((range, url)) = block.link_at(position.offset)
            && range.start <= position.offset
            && position.offset < range.end
        {
            cx.open_url(url.as_str());
            return;
        }
        if event.click_count >= 2 {
            self.dragging = false;
            let (start, end) = if event.click_count >= 3 {
                (
                    DocPos::new(position.block, 0),
                    DocPos::new(
                        position.block,
                        self.document.blocks[position.block].text_len(),
                    ),
                )
            } else {
                word_range(&self.document, position)
            };
            self.selection = Selection {
                anchor: start,
                focus: end,
            };
        } else if event.modifiers.shift {
            self.selection.focus = position;
            self.dragging = false;
        } else {
            self.selection = Selection::caret(position);
            self.dragging = true;
        }
        self.pending_bold = None;
        self.preferred_x = None;
        self.last_edit = None;
        self.touch_blink();
        self.ensure_current_layout(window, cx);
        self.scroll_caret_into_view();
        cx.notify();
    }

    pub(super) fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(layout), Some(bounds)) = (self.layout.clone(), self.last_bounds) else {
            return;
        };
        let Some(local) = bounds.localize(&event.position) else {
            self.clear_checkbox_hover(cx);
            return;
        };
        if !self.dragging {
            let hovered = hit_test(&layout, local).checkbox;
            if hovered != self.hovered_checkbox {
                self.hovered_checkbox = hovered;
                cx.notify();
            }
            return;
        }
        let hit = hit_test(&layout, local);
        let position = self.document.clamp_position(hit.position);
        if position != self.selection.focus {
            self.selection.focus = position;
            self.pending_bold = None;
            self.preferred_x = None;
            self.touch_blink();
            cx.notify();
        }
    }

    pub(super) fn on_mouse_up(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.dragging {
            self.dragging = false;
            cx.notify();
        }
    }

    fn line_range_at(&self, layout: &EditorLayout, position: DocPos) -> Option<Range<usize>> {
        let block = layout.blocks.get(position.block)?;
        let BlockKindLayout::Text { line_ranges, .. } = &block.kind else {
            return None;
        };
        line_ranges
            .iter()
            .find(|range| position.offset <= range.end)
            .cloned()
            .or_else(|| line_ranges.last().cloned())
    }

    fn move_char(
        &mut self,
        forward: bool,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (start, end) = self.selection.ordered();
        if !extend && start != end {
            self.set_caret(if forward { end } else { start }, false, window, cx);
            return;
        }
        let focus = self.selection.focus;
        let Some(block) = self.document.blocks.get(focus.block) else {
            return;
        };
        let text = block.text();
        let target = if forward {
            if focus.offset < text.len() {
                DocPos::new(focus.block, next_char_boundary(&text, focus.offset))
            } else {
                let next = self
                    .document
                    .blocks
                    .iter()
                    .enumerate()
                    .skip(focus.block + 1)
                    .find_map(|(index, block)| {
                        (!block.is_image()).then_some(DocPos::new(index, 0))
                    });
                if let Some(next) = next {
                    next
                } else {
                    return;
                }
            }
        } else if focus.offset > 0 {
            DocPos::new(focus.block, prev_char_boundary(&text, focus.offset))
        } else {
            let mut previous = None;
            for index in (0..focus.block).rev() {
                if self.document.blocks[index].is_image() {
                    continue;
                }
                previous = Some(DocPos::new(index, self.document.blocks[index].text_len()));
                break;
            }
            if let Some(previous) = previous {
                previous
            } else {
                return;
            }
        };
        self.set_caret(target, extend, window, cx);
    }

    fn move_to_block_edge(
        &mut self,
        end: bool,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = self.selection.focus;
        let target = DocPos::new(
            focus.block,
            if end {
                self.document.blocks[focus.block].text_len()
            } else {
                0
            },
        );
        self.set_caret(target, extend, window, cx);
    }

    fn move_to_document_edge(
        &mut self,
        end: bool,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = if end {
            self.document
                .text_blocks()
                .last()
                .map(|index| DocPos::new(index, self.document.blocks[index].text_len()))
        } else {
            self.document
                .text_blocks()
                .next()
                .map(|index| DocPos::new(index, 0))
        };
        if let Some(target) = target {
            self.set_caret(target, extend, window, cx);
        }
    }

    fn move_line_edge(
        &mut self,
        end: bool,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_current_layout(window, cx);
        let Some(layout) = self.layout.clone() else {
            return;
        };
        let focus = self.selection.focus;
        let target = self
            .line_range_at(&layout, focus)
            .map(|range| DocPos::new(focus.block, if end { range.end } else { range.start }))
            .unwrap_or_else(|| {
                DocPos::new(
                    focus.block,
                    if end {
                        self.document.blocks[focus.block].text_len()
                    } else {
                        0
                    },
                )
            });
        self.set_caret(target, extend, window, cx);
    }

    fn move_vertical(
        &mut self,
        down: bool,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_current_layout(window, cx);
        let Some(layout) = self.layout.clone() else {
            return;
        };
        let focus = self.selection.focus;
        let Some(caret) = caret_geometry(&layout, focus) else {
            return;
        };
        let preferred_x = self.preferred_x.unwrap_or(caret.x);
        let target = self.vertical_target(&layout, focus, preferred_x, down);
        if let Some((position, x)) = target {
            let position = self.document.clamp_position(position);
            if extend {
                self.selection.focus = position;
            } else {
                self.selection = Selection::caret(position);
            }
            self.pending_bold = None;
            self.preferred_x = Some(x);
            self.last_edit = None;
            self.touch_blink();
            self.scroll_caret_into_view();
            cx.notify();
        }
    }

    fn vertical_target(
        &self,
        layout: &EditorLayout,
        focus: DocPos,
        x: Pixels,
        down: bool,
    ) -> Option<(DocPos, Pixels)> {
        let block = layout.blocks.get(focus.block)?;
        let BlockKindLayout::Text {
            wrapped,
            line_height,
            text_x,
            ..
        } = &block.kind
        else {
            return None;
        };
        let current = wrapped.position_for_index(focus.offset, *line_height)?;
        let line = (current.y / *line_height) as i32;
        let line_count = wrapped.wrap_boundaries().len() as i32 + 1;
        let next_line = line + i32::from(down) - i32::from(!down);
        if (0..line_count).contains(&next_line) {
            let index = wrapped
                .closest_index_for_position(
                    point(x - *text_x, *line_height * next_line as f32),
                    *line_height,
                )
                .unwrap_or_else(|index| index);
            return Some((DocPos::new(focus.block, index), x));
        }

        let target_block = if down {
            (focus.block + 1..layout.blocks.len())
                .find(|&index| matches!(layout.blocks[index].kind, BlockKindLayout::Text { .. }))
        } else {
            (0..focus.block)
                .rev()
                .find(|&index| matches!(layout.blocks[index].kind, BlockKindLayout::Text { .. }))
        }?;
        let target = &layout.blocks[target_block];
        let BlockKindLayout::Text {
            wrapped,
            line_height,
            text_x,
            ..
        } = &target.kind
        else {
            return None;
        };
        let target_line = if down {
            0
        } else {
            wrapped.wrap_boundaries().len()
        };
        let index = wrapped
            .closest_index_for_position(
                point(x - *text_x, *line_height * target_line as f32),
                *line_height,
            )
            .unwrap_or_else(|index| index);
        Some((DocPos::new(target_block, index), x))
    }

    fn move_word(
        &mut self,
        forward: bool,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = self.selection.focus;
        let Some(block) = self.document.blocks.get(focus.block) else {
            return;
        };
        let text = block.text();
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let mut index = chars
            .iter()
            .position(|(byte, _)| *byte >= focus.offset)
            .unwrap_or(chars.len());
        let target = if forward {
            while index < chars.len() && word_class(chars[index].1) == 0 {
                index += 1;
            }
            while index < chars.len() && word_class(chars[index].1) != 0 {
                index += 1;
            }
            if index >= chars.len() {
                self.move_char(true, extend, window, cx);
                return;
            }
            DocPos::new(focus.block, chars[index].0)
        } else {
            while index > 0 && word_class(chars[index - 1].1) == 0 {
                index -= 1;
            }
            while index > 0 && word_class(chars[index - 1].1) != 0 {
                index -= 1;
            }
            if index == 0 && focus.offset == 0 {
                self.move_char(false, extend, window, cx);
                return;
            }
            DocPos::new(
                focus.block,
                chars.get(index).map_or(text.len(), |(byte, _)| *byte),
            )
        };
        self.set_caret(target, extend, window, cx);
    }

    fn delete_word(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let selection = self.selection;
        if !selection.is_empty() {
            self.apply_edit(
                ChangeKind::Delete,
                |doc, sel, _| doc.backspace(sel),
                window,
                cx,
            );
            return;
        }
        let focus = selection.focus;
        let Some(block) = self.document.blocks.get(focus.block) else {
            return;
        };
        let text = block.text();
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let mut index = chars
            .iter()
            .position(|(byte, _)| *byte >= focus.offset)
            .unwrap_or(chars.len());
        let target = if forward {
            while index < chars.len() && word_class(chars[index].1) == 0 {
                index += 1;
            }
            while index < chars.len() && word_class(chars[index].1) != 0 {
                index += 1;
            }
            DocPos::new(
                focus.block,
                chars.get(index).map_or(text.len(), |(byte, _)| *byte),
            )
        } else {
            while index > 0 && word_class(chars[index - 1].1) == 0 {
                index -= 1;
            }
            while index > 0 && word_class(chars[index - 1].1) != 0 {
                index -= 1;
            }
            DocPos::new(focus.block, chars.get(index).map_or(0, |(byte, _)| *byte))
        };
        let (start, end) = if forward {
            (focus, target)
        } else {
            (target, focus)
        };
        if start == end {
            let edit = if forward {
                Document::delete_forward as fn(&mut Document, Selection) -> DocPos
            } else {
                Document::backspace
            };
            self.apply_edit(ChangeKind::Delete, |doc, sel, _| edit(doc, sel), window, cx);
        } else {
            let selection = Selection {
                anchor: start,
                focus: end,
            };
            self.apply_edit(
                ChangeKind::Delete,
                |doc, _, _| doc.backspace(selection),
                window,
                cx,
            );
        }
    }

    pub(super) fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selection = self.document.select_all();
        self.pending_bold = None;
        self.preferred_x = None;
        self.last_edit = None;
        self.dragging = false;
        self.touch_blink();
        cx.notify();
    }

    pub(super) fn copy(&mut self, cx: &mut Context<Self>) {
        let text = self.document.copy_text(self.selection);
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub(super) fn cut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection.is_empty() {
            return;
        }
        self.copy(cx);
        self.apply_edit(
            ChangeKind::Other,
            |doc, sel, _| doc.backspace(sel),
            window,
            cx,
        );
    }

    pub(super) fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked.is_some() {
            return;
        }
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        self.apply_edit(
            ChangeKind::Other,
            |doc, sel, _| {
                let (start, end) = sel.ordered();
                doc.replace(start, end, &text, Some(SpanStyle::default()), None)
            },
            window,
            cx,
        );
    }

    pub(super) fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked.is_some() {
            return;
        }
        let Some(previous) = self.undo.pop() else {
            return;
        };
        self.redo.push(self.snapshot());
        self.restore(previous);
        self.last_edit = None;
        self.preferred_x = None;
        self.dragging = false;
        self.invalidate();
        let width = self.layout_width;
        if width > px(0.) {
            self.ensure_layout(width, window, cx);
        }
        self.scroll_caret_into_view();
        self.touch_blink();
        cx.emit(RichEditorEvent::Changed { composing: false });
        cx.notify();
    }

    pub(super) fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked.is_some() {
            return;
        }
        let Some(next) = self.redo.pop() else {
            return;
        };
        self.undo.push(self.snapshot());
        self.restore(next);
        self.last_edit = None;
        self.preferred_x = None;
        self.dragging = false;
        self.invalidate();
        let width = self.layout_width;
        if width > px(0.) {
            self.ensure_layout(width, window, cx);
        }
        self.scroll_caret_into_view();
        self.touch_blink();
        cx.emit(RichEditorEvent::Changed { composing: false });
        cx.notify();
    }

    pub(super) fn toggle_bold(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked.is_some() {
            return;
        }
        if self.selection.is_empty() {
            let current = self
                .pending_bold
                .unwrap_or_else(|| self.document.active_bold(self.selection, None));
            self.pending_bold = Some(!current);
            self.preferred_x = None;
            self.last_edit = None;
            cx.notify();
            return;
        }
        self.pending_bold = None;
        self.apply_edit(
            ChangeKind::Other,
            |doc, sel, _| {
                doc.toggle_bold(sel);
                sel.focus
            },
            window,
            cx,
        );
    }

    pub(super) fn toggle_heading(
        &mut self,
        level: u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.marked.is_some() {
            return;
        }
        self.pending_bold = None;
        self.apply_edit(
            ChangeKind::Other,
            |doc, sel, _| {
                doc.toggle_heading(sel, level);
                sel.focus
            },
            window,
            cx,
        );
    }

    pub(super) fn toggle_list(
        &mut self,
        kind: BlockKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.marked.is_some() {
            return;
        }
        self.pending_bold = None;
        self.apply_edit(
            ChangeKind::Other,
            |doc, sel, _| {
                doc.toggle_list(sel, kind);
                sel.focus
            },
            window,
            cx,
        );
    }

    pub(super) fn toolbar_state(&self) -> ToolbarState {
        let selection = self.selection;
        let list = self.document.active_list(selection);
        let link = self.document.link_selection_state(selection).1;
        ToolbarState {
            heading: self.document.active_heading(selection),
            bold: self.document.active_bold(selection, self.pending_bold),
            bullet: list == Some(BlockKind::Bullet),
            ordered: list == Some(BlockKind::Ordered),
            todo: list.is_some_and(BlockKind::is_todo),
            link,
        }
    }

    pub(super) fn link_dialog_state(&self) -> LinkDialogState {
        let (url, any) = self.document.link_selection_state(self.selection);
        LinkDialogState {
            url,
            can_remove: any,
        }
    }

    pub(super) fn confirm_link(
        &mut self,
        input: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.marked.is_some() {
            return false;
        }
        let Some(url) = normalize_link_url(input) else {
            return false;
        };
        self.begin_change(ChangeKind::Other);
        let selection = self.document.clamp_selection(self.selection);
        let (start, end) = selection.ordered();
        let caret = if start == end
            && self
                .document
                .blocks
                .get(start.block)
                .and_then(|block| block.link_at(start.offset))
                .is_none()
        {
            self.document.insert_link_text(selection, &url, &url)
        } else {
            self.document.apply_link(selection, Some(&url));
            self.selection.focus
        };
        self.selection = Selection::caret(caret);
        self.pending_bold = None;
        self.after_edit(window, cx);
        true
    }

    pub(super) fn remove_link(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.marked.is_some() {
            return false;
        }
        self.begin_change(ChangeKind::Other);
        let selection = self.document.clamp_selection(self.selection);
        if !self.document.apply_link(selection, None) {
            self.undo.pop();
            self.last_edit = None;
            return false;
        }
        self.pending_bold = None;
        self.after_edit(window, cx);
        true
    }

    pub(super) fn insert_images(
        &mut self,
        sources: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if sources.is_empty() || self.marked.is_some() {
            return;
        }
        let images: Vec<(String, String)> = sources
            .into_iter()
            .map(|source| ("图片".to_owned(), source))
            .collect();
        self.begin_change(ChangeKind::Other);
        let selection = self.document.clamp_selection(self.selection);
        let caret = self.document.insert_images(selection, &images);
        self.selection = Selection::caret(caret);
        self.pending_bold = None;
        self.after_edit(window, cx);
    }

    /// Used by the graphical smoke test to replace the whole note.
    #[cfg(target_os = "macos")]
    pub(crate) fn smoke_set_text(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.document = Document::parse(text);
        let last = self
            .document
            .blocks
            .iter()
            .rposition(|block| !block.is_image())
            .unwrap_or(0);
        self.selection = Selection::caret(DocPos::new(last, self.document.blocks[last].text_len()));
        self.undo.clear();
        self.redo.clear();
        self.last_edit = None;
        self.pending_bold = None;
        self.marked = None;
        self.invalidate();
        let width = self.layout_width;
        if width > px(0.) {
            self.ensure_layout(width, window, cx);
        }
        self.scroll_caret_into_view();
        cx.emit(RichEditorEvent::Changed { composing: false });
        cx.notify();
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn smoke_text(&self) -> String {
        self.serialize()
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn smoke_type(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        for ch in text.chars() {
            let mut buffer = [0u8; 4];
            let encoded = ch.encode_utf8(&mut buffer);
            EntityInputHandler::replace_text_in_range(self, None, encoded, window, cx);
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn smoke_key(
        &mut self,
        key: &str,
        shift: bool,
        secondary: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let event = KeyDownEvent {
            keystroke: Keystroke {
                modifiers: Modifiers {
                    control: false,
                    alt: false,
                    shift,
                    platform: secondary,
                    function: false,
                },
                key: key.to_owned(),
                key_char: None,
            },
            is_held: false,
        };
        self.on_key_down(&event, window, cx);
    }
}

impl EventEmitter<RichEditorEvent> for RichEditor {}

impl EntityInputHandler for RichEditor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let flat = self.document.flat_text();
        let len = flat.encode_utf16().count();
        let start = range_utf16.start.min(len);
        let end = range_utf16.end.clamp(start, len);
        *adjusted_range = Some(start..end);
        let start_byte = utf16_to_byte_in(&flat, start);
        let end_byte = utf16_to_byte_in(&flat, end);
        Some(
            flat.get(start_byte..end_byte)
                .unwrap_or_default()
                .to_owned(),
        )
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.document.flat_selection(self.selection),
            reversed: self.selection.anchor > self.selection.focus,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked.clone()
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked.take().is_some() {
            self.last_edit = Some((Instant::now(), ChangeKind::Insert));
            self.finish_ime_change(window, cx);
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let marked = self.marked.clone();
        let was_composing = marked.is_some();
        if !was_composing {
            self.begin_change(ChangeKind::Insert);
        }
        let range = range_utf16
            .or(marked)
            .unwrap_or_else(|| self.document.flat_selection(self.selection));
        self.replace_flat_range(range, text, false, window, cx);
        self.last_edit = Some((Instant::now(), ChangeKind::Insert));
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let marked = self.marked.clone();
        if marked.is_none() {
            self.begin_change(ChangeKind::Insert);
        }
        let range = range_utf16
            .or(marked)
            .unwrap_or_else(|| self.document.flat_selection(self.selection));
        let start_flat = range.start;
        let composing = !new_text.is_empty();
        self.replace_flat_range(range, new_text, composing, window, cx);
        if composing {
            let inserted = new_text.encode_utf16().count();
            let marked = start_flat..start_flat + inserted;
            self.marked = Some(marked.clone());
            let selection = new_selected_range.unwrap_or(inserted..inserted);
            let anchor = self
                .document
                .position_from_flat(start_flat + selection.start.min(inserted));
            let focus = self
                .document
                .position_from_flat(start_flat + selection.end.min(inserted));
            self.selection = Selection { anchor, focus };
            // Layout and repaint once, with the composition underline and the
            // real caret position both in place.
            self.finish_ime_change(window, cx);
        }
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.clone()?;
        let start = self.document.position_from_flat(range_utf16.start);
        let caret = caret_geometry(&layout, start)?;
        let width = if range_utf16.is_empty() {
            px(1.)
        } else {
            px(2.)
        };
        Some(Bounds::new(
            gpui::point(
                element_bounds.origin.x + caret.x,
                element_bounds.origin.y + caret.top,
            ),
            size(width, caret.height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let layout = self.layout.clone()?;
        let local = self.last_bounds?.localize(&point)?;
        let hit = hit_test(&layout, local);
        let position = self.document.clamp_position(hit.position);
        Some(
            self.document
                .flat_selection(Selection::caret(position))
                .start,
        )
    }
}

fn paint_editor(
    origin: Point<Pixels>,
    prepared: &PreparedEditor,
    window: &mut Window,
    cx: &mut App,
) {
    let layout = &prepared.layout;
    let selection = prepared.selection;
    let empty_document = prepared.empty_document;
    let focused = prepared.focused;
    let cursor_visible = prepared.cursor_visible;
    let hovered_checkbox = prepared.hovered_checkbox;
    let paper = prepared.paper;
    let accent: Hsla = rgb(paper.accent_color(cx.global::<Accent>().rgb())).into();
    let foreground: Hsla = rgb(paper.foreground()).into();
    let selection_color: Hsla = rgba(0x579dff64).into();
    let (start, end) = selection.ordered();
    // The canvas fills the scrollable content, which can be much taller than the
    // window. Skip blocks that are outside the visible viewport instead of
    // submitting all their glyphs every frame (this matters for long notes and
    // during window resizes and scrolling).
    let viewport_top = prepared.viewport.top();
    let viewport_bottom = prepared.viewport.bottom();
    let visible = |block: &BlockLayout| {
        let top = origin.y + block.top;
        top + block.height >= viewport_top && top <= viewport_bottom
    };

    if start != end {
        let last = end.block.min(layout.blocks.len().saturating_sub(1));
        for (index, block) in layout
            .blocks
            .iter()
            .enumerate()
            .take(last + 1)
            .skip(start.block)
        {
            if !visible(block) {
                continue;
            }
            let BlockKindLayout::Text {
                wrapped,
                line_height,
                line_ranges,
                text_x,
                ..
            } = &block.kind
            else {
                continue;
            };
            let text_len = wrapped.len();
            let from = if index == start.block {
                start.offset
            } else {
                0
            };
            let to = if index == end.block {
                end.offset
            } else {
                text_len
            };
            for (line_index, range) in line_ranges.iter().enumerate() {
                let top = origin.y + block.top + *line_height * line_index as f32 + px(3.);
                let quad = if range.start == range.end && from <= range.start && range.end <= to {
                    Some(Bounds::new(
                        gpui::point(origin.x + *text_x, top),
                        size(px(4.), *line_height - px(6.)),
                    ))
                } else {
                    let line_from = from.max(range.start);
                    let line_to = to.min(range.end);
                    if line_from < line_to {
                        let line_start_x = wrapped.unwrapped_layout.x_for_index(range.start);
                        let x0 = wrapped.unwrapped_layout.x_for_index(line_from) - line_start_x;
                        let x1 = wrapped.unwrapped_layout.x_for_index(line_to) - line_start_x;
                        Some(Bounds::new(
                            gpui::point(origin.x + *text_x + x0, top),
                            size((x1 - x0).max(px(0.)), *line_height - px(6.)),
                        ))
                    } else {
                        None
                    }
                };
                if let Some(quad) = quad {
                    window.paint_quad(fill(quad, selection_color).corner_radii(px(3.)));
                }
            }
        }
    }

    for (index, block) in layout.blocks.iter().enumerate() {
        if !visible(block) {
            continue;
        }
        let BlockKindLayout::Text {
            wrapped,
            line_height,
            marker,
            checkbox,
            text_x,
            ..
        } = &block.kind
        else {
            continue;
        };
        let hovered = hovered_checkbox == Some(index);
        let text_origin = gpui::point(origin.x + *text_x, origin.y + block.top);
        let _ = wrapped.paint(text_origin, *line_height, TextAlign::Left, None, window, cx);
        match marker {
            Marker::None => {}
            Marker::Bullet => {
                let radius = px(2.5);
                let center = gpui::point(
                    origin.x + px(PAD_HORIZONTAL + 2.5),
                    origin.y + block.top + *line_height / 2.,
                );
                let bounds = Bounds::new(
                    gpui::point(center.x - radius, center.y - radius),
                    size(px(5.), px(5.)),
                );
                window.paint_quad(fill(bounds, accent).corner_radii(radius));
            }
            Marker::Ordered(number) => {
                let _ = number.paint(
                    gpui::point(
                        origin.x + px(PAD_HORIZONTAL),
                        origin.y + block.top + (*line_height - px(BASE_LINE)) / 2.,
                    ),
                    px(BASE_LINE),
                    window,
                    cx,
                );
            }
            Marker::Todo(checked) => {
                if let Some(bounds) = checkbox {
                    let positioned = Bounds::new(
                        gpui::point(origin.x + bounds.origin.x, origin.y + bounds.origin.y),
                        bounds.size,
                    );
                    if hovered {
                        // Soft accent halo behind the box; the SVG itself stays
                        // crisp and clickable.
                        let halo = Bounds::new(
                            gpui::point(positioned.origin.x - px(3.), positioned.origin.y - px(3.)),
                            size(px(CHECKBOX + 6.), px(CHECKBOX + 6.)),
                        );
                        window.paint_quad(fill(halo, accent.opacity(0.16)).corner_radii(px(5.)));
                    }
                    let path = if *checked {
                        "md-checked"
                    } else {
                        "md-unchecked"
                    };
                    let color = if hovered {
                        accent
                    } else {
                        accent.opacity(0.85)
                    };
                    let _ = window.paint_svg(
                        positioned,
                        path.into(),
                        TransformationMatrix::default(),
                        color,
                        cx,
                    );
                }
            }
        }
    }

    if empty_document
        && let Some(placeholder) = &layout.placeholder
        && let Some(first) = layout.blocks.first()
        && visible(first)
        && let BlockKindLayout::Text { text_x, .. } = &first.kind
    {
        let _ = placeholder.paint(
            gpui::point(origin.x + *text_x, origin.y + first.top),
            px(BASE_LINE),
            window,
            cx,
        );
    }

    if focused
        && cursor_visible
        && let Some(caret) = caret_geometry(layout, selection.focus)
        && origin.y + caret.top + caret.height >= viewport_top
        && origin.y + caret.top <= viewport_bottom
    {
        window.paint_quad(fill(
            Bounds::new(
                gpui::point(origin.x + caret.x, origin.y + caret.top),
                size(px(1.5), caret.height),
            ),
            foreground,
        ));
    }
}

/// Build the canvas-like editor element. The returned element is focusable via
/// the wrapper that `Panel` renders around it.
pub(super) fn editor_canvas(editor: Entity<RichEditor>) -> impl IntoElement {
    let prepaint_editor = editor.clone();
    let paint_editor_entity = editor.clone();
    canvas(
        move |bounds, window, cx| {
            prepaint_editor.update(cx, |editor, _cx| {
                editor.last_bounds = Some(bounds);
                // Layout is owned by the panel so resize gestures can keep the
                // previous wrap width until they settle. Do not rebuild here
                // with the raw canvas width: that would defeat the debounce and
                // make every intermediate resize frame reshape the whole note.
                let selection = editor.selection;
                let empty_document = editor
                    .document
                    .blocks
                    .iter()
                    .all(|block| !block.is_image() && block.text_len() == 0);
                let focused = editor.focus_handle.is_focused(window);
                let paper = editor.paper;
                let scroll_viewport = editor.scroll.bounds();
                let viewport = if scroll_viewport.size.height > px(0.) {
                    scroll_viewport
                } else {
                    bounds
                };
                let layout = editor.layout.clone();
                let hovered_checkbox = if editor.dragging {
                    None
                } else {
                    layout.as_ref().and_then(|layout| {
                        let local = bounds.localize(&window.mouse_position())?;
                        hit_test(layout, local).checkbox
                    })
                };
                let cursor_visible = editor.cursor_visible;
                layout.map(|layout| PreparedEditor {
                    layout,
                    selection,
                    empty_document,
                    focused,
                    paper,
                    viewport,
                    hovered_checkbox,
                    cursor_visible,
                })
            })
        },
        move |bounds, prepared, window, cx| {
            let focus = paint_editor_entity.read(cx).focus_handle.clone();
            window.handle_input(
                &focus,
                ElementInputHandler::new(bounds, paint_editor_entity.clone()),
                cx,
            );
            if let Some(prepared) = prepared {
                // Cursor styles must be requested during paint in GPUI 0.2.2
                // (`set_window_cursor_style` asserts the paint phase). Setting
                // this from prepaint crashed the debug build when the pointer
                // entered a task checkbox.
                if prepared.hovered_checkbox.is_some() {
                    window.set_window_cursor_style(CursorStyle::PointingHand);
                }
                paint_editor(bounds.origin, &prepared, window, cx);
            }
        },
    )
    .absolute()
    .inset_0()
}

struct PreparedEditor {
    layout: Rc<EditorLayout>,
    selection: Selection,
    empty_document: bool,
    focused: bool,
    paper: PaperColor,
    viewport: Bounds<Pixels>,
    hovered_checkbox: Option<usize>,
    cursor_visible: bool,
}

#[cfg(test)]
mod tests {
    use super::{build_runs, reveal_offset};
    use crate::richtext::{BlockKind, Span};
    use gpui::{Hsla, SharedString, px, rgb};

    #[test]
    fn reveal_offset_scrolls_down_for_a_caret_below_the_viewport() {
        let offset = reveal_offset(px(0.), px(500.), px(524.), px(0.), px(240.), px(1000.));
        assert_eq!(offset, px(-292.));
        // The caret ends up exactly at the bottom margin after the scroll.
        assert_eq!(px(524.) + offset, px(240.) - px(8.));
    }

    #[test]
    fn reveal_offset_scrolls_up_for_a_caret_above_the_viewport() {
        // The content is scrolled down by 300px, so the caret's content y=290
        // is currently at window y=-10, above the viewport.
        let offset = reveal_offset(px(-300.), px(-10.), px(14.), px(0.), px(240.), px(1000.));
        assert_eq!(offset, px(-282.));
        assert_eq!(px(-10.) + (offset - px(-300.)), px(8.));
    }

    #[test]
    fn reveal_offset_keeps_a_visible_caret_still_and_clamps() {
        let still = reveal_offset(px(-100.), px(100.), px(124.), px(0.), px(240.), px(1000.));
        assert_eq!(still, px(-100.));
        let top = reveal_offset(px(-5.), px(0.), px(24.), px(0.), px(240.), px(1000.));
        assert_eq!(top, px(0.));
        let bottom = reveal_offset(px(0.), px(900.), px(924.), px(0.), px(240.), px(500.));
        assert_eq!(bottom, px(-500.));
    }

    #[test]
    fn completed_todo_text_is_dimmed_and_struck_through() {
        let family: SharedString = "Menlo".into();
        let accent: Hsla = rgb(0x78b7ff).into();
        let foreground: Hsla = rgb(0xf0f2f7).into();
        let spans = [Span {
            text: "done".into(),
            bold: false,
            link: None,
        }];
        let done = build_runs(
            &spans,
            BlockKind::Todo(true),
            None,
            &family,
            accent,
            foreground,
        );
        assert_eq!(done.len(), 1);
        assert!(done[0].strikethrough.is_some());
        assert_ne!(done[0].color, foreground);
        let open = build_runs(
            &spans,
            BlockKind::Todo(false),
            None,
            &family,
            accent,
            foreground,
        );
        assert!(open[0].strikethrough.is_none());
        assert_eq!(open[0].color, foreground);
    }
}
