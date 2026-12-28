//! The plain-text document model behind SnowNote's WYSIWYG editor.
//!
//! A note is still a UTF-8 `.txt` file. Only a small subset of Markdown-like
//! markers is understood, and those markers are never shown in the editor:
//!
//! * `#`, `##`, `###` — headings; any other `#` line is plain text
//! * `- `, `1. `, `- [ ] `, `- [x] ` — flat lists
//! * `**bold**`, `[text](https://…)` — inline runs
//! * `![alt](SnowNote-images/…)` on its own line — local image block
//!
//! Everything else (italic, code, quotes, tables, nested lists …) stays
//! literal text. Positions are UTF-8 byte offsets within one block.

use std::{ops::Range, path::Path};

pub const IMAGE_EXTENSIONS: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "bmp"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlockKind {
    Paragraph,
    Heading1,
    Heading2,
    Heading3,
    Bullet,
    Ordered,
    Todo(bool),
}

impl BlockKind {
    pub fn heading(level: u8) -> Option<Self> {
        match level {
            1 => Some(Self::Heading1),
            2 => Some(Self::Heading2),
            3 => Some(Self::Heading3),
            _ => None,
        }
    }

    pub fn heading_level(self) -> Option<u8> {
        match self {
            Self::Heading1 => Some(1),
            Self::Heading2 => Some(2),
            Self::Heading3 => Some(3),
            _ => None,
        }
    }

    pub fn is_list(self) -> bool {
        matches!(self, Self::Bullet | Self::Ordered | Self::Todo(_))
    }

    pub fn is_todo(self) -> bool {
        matches!(self, Self::Todo(_))
    }

    pub fn todo_checked(self) -> Option<bool> {
        match self {
            Self::Todo(checked) => Some(checked),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct SpanStyle {
    pub bold: bool,
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Text { kind: BlockKind, spans: Vec<Span> },
    Image { alt: String, src: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Position {
    pub block: usize,
    pub offset: usize,
}

impl Position {
    pub fn new(block: usize, offset: usize) -> Self {
        Self { block, offset }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Selection {
    pub anchor: Position,
    pub focus: Position,
}

impl Selection {
    pub fn caret(position: Position) -> Self {
        Self {
            anchor: position,
            focus: position,
        }
    }

    pub fn is_empty(self) -> bool {
        self.anchor == self.focus
    }

    /// Selection bounds without caring about the direction of the drag.
    pub fn ordered(self) -> (Position, Position) {
        if self.anchor <= self.focus {
            (self.anchor, self.focus)
        } else {
            (self.focus, self.anchor)
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Document {
    pub blocks: Vec<Block>,
}

fn normalize_spans(spans: Vec<Span>) -> Vec<Span> {
    let mut merged: Vec<Span> = Vec::with_capacity(spans.len());
    for mut span in spans {
        if span.link.as_deref() == Some("") {
            span.link = None;
        }
        if span.text.is_empty() {
            continue;
        }
        if let Some(last) = merged.last_mut()
            && last.bold == span.bold
            && last.link == span.link
        {
            last.text.push_str(&span.text);
        } else {
            merged.push(span);
        }
    }
    if merged.is_empty() {
        merged.push(Span {
            text: String::new(),
            bold: false,
            link: None,
        });
    }
    merged
}

fn supported_link_url(url: &str) -> bool {
    if url.is_empty() || url.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return false;
    }
    let Some((scheme, rest)) = url.split_once(':') else {
        return false;
    };
    !rest.is_empty()
        && ["http", "https", "mailto"]
            .iter()
            .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
}

/// Turn what the user typed into the link dialog into a URL we are willing to
/// store. Bare domains get an `https://` prefix; anything containing spaces or
/// control characters is rejected.
pub fn normalize_link_url(input: &str) -> Option<String> {
    let input = input.trim();
    if input.is_empty()
        || input
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return None;
    }
    if supported_link_url(input) {
        return Some(input.to_owned());
    }
    if input.contains(':') && !input.starts_with("//") {
        return None;
    }
    let candidate = if let Some(rest) = input.strip_prefix("//") {
        format!("https://{rest}")
    } else {
        format!("https://{input}")
    };
    supported_link_url(&candidate).then_some(candidate)
}

/// Link bodies are parsed by finding the first unescaped `](` and matching
/// parentheses in the destination. This keeps ordinary URLs such as Wikipedia
/// pages with parentheses working without a full Markdown parser.
fn parse_link_body(body: &str) -> Option<(&str, String, usize)> {
    let mut label_end = None;
    let mut index = 0;
    while index < body.len() {
        let rest = &body[index..];
        let ch = rest.chars().next().expect("non-empty rest");
        if ch == '\\' {
            index += 1;
            if let Some(next) = body[index..].chars().next() {
                index += next.len_utf8();
            }
            continue;
        }
        if ch == ']' && rest[1..].starts_with('(') {
            label_end = Some(index);
            break;
        }
        index += ch.len_utf8();
    }
    let label_end = label_end?;
    let url_start = label_end + 2;
    let mut depth = 1usize;
    for (offset, ch) in body[url_start..].char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    let end = url_start + offset;
                    return Some((&body[..label_end], body[url_start..end].to_owned(), end + 1));
                }
            }
            _ => {}
        }
    }
    None
}

/// True when a `**` pair exists in `text` that is not escaped by a backslash.
fn contains_unescaped_double_star(text: &str) -> bool {
    let mut index = 0;
    while index < text.len() {
        let rest = &text[index..];
        let ch = rest.chars().next().expect("non-empty rest");
        if ch == '\\' {
            index += 1;
            if let Some(next) = text[index..].chars().next() {
                index += next.len_utf8();
            }
        } else if rest.starts_with("**") {
            return true;
        } else {
            index += ch.len_utf8();
        }
    }
    false
}

/// Consume a backslash-prefixed character, returning how many bytes were read.
fn push_escaped(rest: &str, plain: &mut String) -> usize {
    match rest[1..].chars().next() {
        Some(ch) => {
            plain.push(ch);
            1 + ch.len_utf8()
        }
        None => {
            plain.push('\\');
            1
        }
    }
}

fn parse_inline_bold(text: &str, initial_bold: bool) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut plain = String::new();
    let mut bold = initial_bold;
    let mut index = 0;
    while index < text.len() {
        let rest = &text[index..];
        if rest.starts_with('\\') {
            index += push_escaped(rest, &mut plain);
            continue;
        }
        if rest.starts_with("**") && (bold || contains_unescaped_double_star(&rest[2..])) {
            if !plain.is_empty() {
                spans.push(Span {
                    text: std::mem::take(&mut plain),
                    bold,
                    link: None,
                });
            }
            bold = !bold;
            index += 2;
            continue;
        }
        let ch = rest.chars().next().expect("non-empty rest");
        plain.push(ch);
        index += ch.len_utf8();
    }
    if !plain.is_empty() {
        spans.push(Span {
            text: plain,
            bold,
            link: None,
        });
    }
    normalize_spans(spans)
}

fn parse_inline(text: &str) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    let mut plain = String::new();
    let mut bold = false;
    let mut index = 0;

    let flush = |plain: &mut String, spans: &mut Vec<Span>, bold: bool| {
        if !plain.is_empty() {
            spans.push(Span {
                text: std::mem::take(plain),
                bold,
                link: None,
            });
        }
    };

    while index < text.len() {
        let rest = &text[index..];

        if rest.starts_with('\\') {
            index += push_escaped(rest, &mut plain);
            continue;
        }

        // Inline image syntax is not a feature. Keep `![alt](src)` literal
        // instead of letting the link scanner turn it into `!` plus a link.
        if let Some(after_bang) = rest.strip_prefix('!')
            && let Some(body) = after_bang.strip_prefix('[')
            && let Some((_, _, consumed)) = parse_link_body(body)
        {
            let total = consumed + 2;
            plain.push_str(&rest[..total]);
            index += total;
            continue;
        }

        if rest.starts_with("**") && (bold || contains_unescaped_double_star(&rest[2..])) {
            flush(&mut plain, &mut spans, bold);
            bold = !bold;
            index += 2;
            continue;
        }

        if let Some(after_bracket) = rest.strip_prefix('[')
            && let Some((label, url, consumed)) = parse_link_body(after_bracket)
            && !label.is_empty()
            && supported_link_url(&url)
        {
            flush(&mut plain, &mut spans, bold);
            for mut span in parse_inline_bold(label, bold) {
                span.link = Some(url.clone());
                spans.push(span);
            }
            index += consumed + 1;
            continue;
        }

        let ch = rest.chars().next().expect("non-empty rest");
        plain.push(ch);
        index += ch.len_utf8();
    }
    flush(&mut plain, &mut spans, bold);
    normalize_spans(spans)
}

fn supported_local_image(src: &str) -> bool {
    if src.is_empty()
        || src.contains("://")
        || src.contains(':')
        || src.starts_with(['/', '\\'])
        || src.chars().any(char::is_control)
    {
        return false;
    }
    Path::new(src)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            IMAGE_EXTENSIONS
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

fn parse_standalone_image(line: &str) -> Option<(String, String)> {
    let body = line.strip_prefix("![")?;
    let (alt, src, consumed) = parse_link_body(body)?;
    if consumed != body.len() || !supported_local_image(&src) {
        return None;
    }
    Some((alt.to_owned(), src))
}

fn strip_heading(content: &str, level: u8) -> Option<String> {
    let hashes = "#".repeat(level as usize);
    let rest = content.strip_prefix(&hashes)?;
    if rest.is_empty() {
        return Some(String::new());
    }
    if rest.starts_with([' ', '\t']) {
        return Some(rest.trim_start().to_owned());
    }
    None
}

fn strip_unordered(content: &str) -> Option<&str> {
    let rest = content.strip_prefix("- ").or_else(|| {
        content
            .strip_prefix("* ")
            .or_else(|| content.strip_prefix("+ "))
    })?;
    Some(rest)
}

fn strip_ordered(content: &str) -> Option<&str> {
    let digits = content.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 || digits > 9 {
        return None;
    }
    let rest = &content[digits..];
    let rest = rest.strip_prefix('.').or_else(|| rest.strip_prefix(')'))?;
    (rest.is_empty() || rest.starts_with([' ', '\t'])).then(|| rest.trim_start())
}

/// Whether `line` would be parsed as a heading, list item or image block.
fn contains_block_marker(line: &str) -> bool {
    let content = line.trim_start();
    if parse_standalone_image(content.trim()).is_some() {
        return true;
    }
    for level in (1..=3).rev() {
        if strip_heading(content, level).is_some() {
            return true;
        }
    }
    strip_unordered(content).is_some() || strip_ordered(content).is_some()
}

/// A single backslash before a would-be block marker marks the line as literal
/// paragraph text. Literal leading backslashes are doubled by the serializer,
/// so they can never be mistaken for this escape.
fn parse_block_escape(line: &str) -> Option<Block> {
    let leading = line.len() - line.trim_start().len();
    let rest = &line[leading..];
    let after = rest.strip_prefix('\\')?;
    if after.starts_with('\\') || !contains_block_marker(after) {
        return None;
    }
    let mut unescaped = String::with_capacity(line.len() - 1);
    unescaped.push_str(&line[..leading]);
    unescaped.push_str(after);
    Some(Block::text_block(
        BlockKind::Paragraph,
        parse_inline(&unescaped),
    ))
}

fn parse_block(line: &str) -> Block {
    if let Some(block) = parse_block_escape(line) {
        return block;
    }
    if let Some((alt, src)) = parse_standalone_image(line.trim()) {
        return Block::Image { alt, src };
    }

    let content = line.trim_start();
    for level in (1..=3).rev() {
        if let Some(text) = strip_heading(content, level) {
            return Block::text_block(
                BlockKind::heading(level).expect("validated heading level"),
                parse_inline(&text),
            );
        }
    }

    if let Some(after_marker) = strip_unordered(content) {
        // `- [ ] task` / `- [x] task`: the checkbox marker is only recognised
        // directly after the list marker and followed by whitespace or end.
        let task = after_marker
            .strip_prefix("[ ]")
            .map(|rest| (false, rest))
            .or_else(|| after_marker.strip_prefix("[x]").map(|rest| (true, rest)))
            .or_else(|| after_marker.strip_prefix("[X]").map(|rest| (true, rest)))
            .filter(|(_, rest)| rest.is_empty() || rest.starts_with([' ', '\t']));
        return match task {
            Some((checked, rest)) => {
                Block::text_block(BlockKind::Todo(checked), parse_inline(rest.trim_start()))
            }
            None => Block::text_block(BlockKind::Bullet, parse_inline(after_marker.trim_start())),
        };
    }

    if let Some(text) = strip_ordered(content) {
        return Block::text_block(BlockKind::Ordered, parse_inline(text));
    }

    Block::text_block(BlockKind::Paragraph, parse_inline(line))
}

impl Block {
    pub fn text_block(kind: BlockKind, spans: Vec<Span>) -> Self {
        Self::Text {
            kind,
            spans: normalize_spans(spans),
        }
    }

    pub fn plain_text_block(kind: BlockKind, text: &str) -> Self {
        Self::text_block(
            kind,
            vec![Span {
                text: text.to_owned(),
                bold: false,
                link: None,
            }],
        )
    }

    pub fn paragraph() -> Self {
        Self::plain_text_block(BlockKind::Paragraph, "")
    }

    pub fn kind(&self) -> Option<BlockKind> {
        match self {
            Self::Text { kind, .. } => Some(*kind),
            Self::Image { .. } => None,
        }
    }

    pub fn is_image(&self) -> bool {
        matches!(self, Self::Image { .. })
    }

    pub fn text(&self) -> String {
        match self {
            Self::Text { spans, .. } => spans.iter().map(|span| span.text.as_str()).collect(),
            Self::Image { .. } => String::new(),
        }
    }

    pub fn text_len(&self) -> usize {
        match self {
            Self::Text { spans, .. } => spans.iter().map(|span| span.text.len()).sum(),
            Self::Image { .. } => 0,
        }
    }

    pub fn spans(&self) -> &[Span] {
        match self {
            Self::Text { spans, .. } => spans,
            Self::Image { .. } => &[],
        }
    }

    pub fn normalize(&mut self) {
        if let Self::Text { spans, .. } = self {
            *spans = normalize_spans(std::mem::take(spans));
        }
    }

    pub fn style_at(&self, offset: usize) -> SpanStyle {
        let Self::Text { spans, .. } = self else {
            return SpanStyle::default();
        };
        let mut start = 0;
        let mut before = None;
        let mut after = None;
        for span in spans {
            let end = start + span.text.len();
            if start < offset && offset <= end {
                before = Some(SpanStyle {
                    bold: span.bold,
                    link: span.link.clone(),
                });
            }
            if start <= offset && offset < end && after.is_none() {
                after = Some(SpanStyle {
                    bold: span.bold,
                    link: span.link.clone(),
                });
            }
            start = end;
        }
        let bold = before
            .as_ref()
            .map(|style| style.bold)
            .or_else(|| after.as_ref().map(|style| style.bold))
            .unwrap_or(false);
        let link = after.and_then(|style| style.link);
        SpanStyle { bold, link }
    }

    pub fn style_for_typing(&self, offset: usize, pending_bold: Option<bool>) -> SpanStyle {
        let mut style = self.style_at(offset);
        if let Some(bold) = pending_bold {
            style.bold = bold;
        }
        style
    }

    fn insert_span(&mut self, offset: usize, text: &str, style: SpanStyle) {
        if text.is_empty() {
            return;
        }
        let len = self.text_len();
        let Self::Text { spans, .. } = self else {
            return;
        };
        let offset = offset.min(len);
        let inserted = Span {
            text: text.to_owned(),
            bold: style.bold,
            link: style.link,
        };
        let mut out = Vec::with_capacity(spans.len() + 1);
        let mut start = 0;
        let mut done = false;
        for span in spans.drain(..) {
            let end = start + span.text.len();
            if offset < start || offset > end {
                out.push(span);
                start = end;
                continue;
            }
            if offset == start {
                if !done {
                    out.push(inserted.clone());
                    done = true;
                }
                out.push(span);
            } else if offset == end {
                out.push(span);
                if !done {
                    out.push(inserted.clone());
                    done = true;
                }
            } else {
                let cut = offset - start;
                out.push(Span {
                    text: span.text[..cut].to_owned(),
                    bold: span.bold,
                    link: span.link.clone(),
                });
                out.push(inserted.clone());
                out.push(Span {
                    text: span.text[cut..].to_owned(),
                    bold: span.bold,
                    link: span.link,
                });
                done = true;
            }
            start = end;
        }
        if !done {
            out.push(inserted);
        }
        *spans = out;
        self.normalize();
    }

    fn remove_span_range(&mut self, start: usize, end: usize) {
        if start >= end {
            return;
        }
        let len = self.text_len();
        let Self::Text { spans, .. } = self else {
            return;
        };
        let start = start.min(len);
        let end = end.min(len);
        let mut out = Vec::with_capacity(spans.len());
        let mut position = 0;
        for span in spans.drain(..) {
            let span_end = position + span.text.len();
            if span_end <= start || position >= end {
                out.push(span);
                position = span_end;
                continue;
            }
            let cut_start = start.saturating_sub(position);
            let cut_end = (end - position).min(span.text.len());
            if cut_start > 0 {
                out.push(Span {
                    text: span.text[..cut_start].to_owned(),
                    bold: span.bold,
                    link: span.link.clone(),
                });
            }
            if cut_end < span.text.len() {
                out.push(Span {
                    text: span.text[cut_end..].to_owned(),
                    bold: span.bold,
                    link: span.link,
                });
            }
            position = span_end;
        }
        *spans = out;
        self.normalize();
    }

    fn map_style_range(
        &mut self,
        start: usize,
        end: usize,
        mut update: impl FnMut(&mut SpanStyle),
    ) {
        let len = self.text_len();
        let Self::Text { spans, .. } = self else {
            return;
        };
        let start = start.min(len);
        let end = end.min(len);
        if start >= end {
            return;
        }
        let mut out = Vec::with_capacity(spans.len() + 1);
        let mut position = 0;
        for span in spans.drain(..) {
            let span_end = position + span.text.len();
            if span_end <= start || position >= end {
                out.push(span);
                position = span_end;
                continue;
            }
            let cut_start = start.saturating_sub(position);
            let cut_end = (end - position).min(span.text.len());
            if cut_start > 0 {
                out.push(Span {
                    text: span.text[..cut_start].to_owned(),
                    bold: span.bold,
                    link: span.link.clone(),
                });
            }
            let mut style = SpanStyle {
                bold: span.bold,
                link: span.link.clone(),
            };
            update(&mut style);
            out.push(Span {
                text: span.text[cut_start..cut_end].to_owned(),
                bold: style.bold,
                link: style.link,
            });
            if cut_end < span.text.len() {
                out.push(Span {
                    text: span.text[cut_end..].to_owned(),
                    bold: span.bold,
                    link: span.link,
                });
            }
            position = span_end;
        }
        *spans = out;
        self.normalize();
    }

    fn set_bold_range(&mut self, start: usize, end: usize, bold: bool) {
        self.map_style_range(start, end, |style| style.bold = bold);
    }

    fn set_link_range(&mut self, start: usize, end: usize, link: Option<&str>) {
        self.map_style_range(start, end, |style| style.link = link.map(str::to_owned));
    }

    /// Split this block at `offset`, returning the new right-hand block. The
    /// left block keeps its kind; callers adjust the returned kind when Enter
    /// ends a heading.
    fn split_off(&mut self, offset: usize) -> Self {
        let Self::Text { kind, spans } = self else {
            return Self::paragraph();
        };
        let kind = *kind;
        let len: usize = spans.iter().map(|span| span.text.len()).sum();
        let offset = offset.min(len);
        let mut left = Vec::new();
        let mut right = Vec::new();
        let mut position = 0;
        for span in spans.drain(..) {
            let end = position + span.text.len();
            if end <= offset {
                left.push(span);
            } else if position >= offset {
                right.push(span);
            } else {
                let cut = offset - position;
                left.push(Span {
                    text: span.text[..cut].to_owned(),
                    bold: span.bold,
                    link: span.link.clone(),
                });
                right.push(Span {
                    text: span.text[cut..].to_owned(),
                    bold: span.bold,
                    link: span.link,
                });
            }
            position = end;
        }
        *spans = normalize_spans(left);
        Self::text_block(kind, right)
    }

    /// Whether every character in the range is bold. Empty ranges report
    /// `false`; callers only use this for a non-empty selection.
    fn all_bold(&self, start: usize, end: usize) -> bool {
        let Self::Text { spans, .. } = self else {
            return false;
        };
        let mut position = 0;
        let mut saw_text = false;
        for span in spans {
            let span_end = position + span.text.len();
            let overlap_start = start.max(position);
            let overlap_end = end.min(span_end);
            if overlap_start < overlap_end {
                saw_text = true;
                if !span.bold {
                    return false;
                }
            }
            position = span_end;
        }
        saw_text
    }

    /// `(start, end, url)` of the link containing (or touching the end of)
    /// `offset`. The end boundary belongs to the link on its left.
    pub fn link_at(&self, offset: usize) -> Option<(Range<usize>, String)> {
        let Self::Text { spans, .. } = self else {
            return None;
        };
        let mut position = 0;
        for span in spans {
            let end = position + span.text.len();
            if let Some(url) = &span.link
                && (position <= offset && offset < end || offset == end)
            {
                return Some((position..end, url.clone()));
            }
            position = end;
        }
        None
    }

    fn selected_text(&self, start: usize, end: usize) -> String {
        let text = self.text();
        let start = start.min(text.len());
        let end = end.min(text.len());
        text.get(start..end).unwrap_or_default().to_owned()
    }

    fn concat_spans(&mut self, other: Self) {
        if let Self::Text { spans, .. } = self
            && let Self::Text { spans: right, .. } = other
        {
            spans.extend(right);
        }
        self.normalize();
    }
}

impl Document {
    pub fn empty() -> Self {
        Self {
            blocks: vec![Block::paragraph()],
        }
    }

    pub fn parse(text: &str) -> Self {
        let blocks: Vec<Block> = text
            .split('\n')
            .map(|line| line.strip_suffix('\r').unwrap_or(line))
            .filter(|line| !line.trim().is_empty())
            .map(parse_block)
            .collect();
        let mut document = Self { blocks };
        document.normalize();
        document
    }

    fn serialize_block(&self, index: usize, ordered_number: usize) -> String {
        match &self.blocks[index] {
            Block::Image { alt, src } => format!("![{alt}]({src})"),
            Block::Text { kind, spans } => {
                let text = serialize_spans(spans);
                match kind {
                    BlockKind::Paragraph => {
                        let mut line = text;
                        if contains_block_marker(&line) {
                            let leading = line.len() - line.trim_start().len();
                            line.insert(leading, '\\');
                        }
                        line
                    }
                    BlockKind::Heading1 => format_heading(1, &text),
                    BlockKind::Heading2 => format_heading(2, &text),
                    BlockKind::Heading3 => format_heading(3, &text),
                    BlockKind::Bullet => {
                        if text.is_empty() {
                            "- ".to_owned()
                        } else {
                            format!("- {text}")
                        }
                    }
                    BlockKind::Ordered => format!("{ordered_number}. {text}"),
                    BlockKind::Todo(checked) => {
                        let mark = if *checked { "x" } else { " " };
                        if text.is_empty() {
                            format!("- [{mark}] ")
                        } else {
                            format!("- [{mark}] {text}")
                        }
                    }
                }
            }
        }
    }

    pub fn serialize(&self) -> String {
        let mut lines = Vec::new();
        let mut ordered_number = 0usize;
        for (index, block) in self.blocks.iter().enumerate() {
            let is_ordered = block.kind() == Some(BlockKind::Ordered);
            if is_ordered {
                ordered_number += 1;
            } else {
                ordered_number = 0;
            }
            let line = self.serialize_block(index, ordered_number.max(1));
            // Empty paragraphs exist only to give the caret a place before or
            // after images; they are not content and never reach the file.
            if line.trim().is_empty() {
                continue;
            }
            lines.push(line);
        }
        if lines.is_empty() {
            String::new()
        } else {
            let mut text = lines.join("\n\n");
            text.push('\n');
            text
        }
    }

    /// The first non-empty text block, with markers already stripped. Used for
    /// file names and window/tray titles.
    pub fn first_text(&self, limit: usize) -> String {
        self.blocks
            .iter()
            .filter_map(|block| match block {
                Block::Text { .. } => {
                    let text = block.text();
                    (!text.trim().is_empty()).then_some(text)
                }
                Block::Image { .. } => None,
            })
            .next()
            .map(|text| {
                text.trim()
                    .chars()
                    .take(limit)
                    .collect::<String>()
                    .trim()
                    .to_owned()
            })
            .unwrap_or_default()
    }

    pub fn title(&self, limit: usize) -> String {
        self.first_text(limit)
    }

    /// Normalise spans and guarantee text positions before and after images.
    pub fn normalize(&mut self) {
        for block in &mut self.blocks {
            block.normalize();
        }
        if self.blocks.is_empty() {
            self.blocks.push(Block::paragraph());
            return;
        }
        if self.blocks[0].is_image() {
            self.blocks.insert(0, Block::paragraph());
        }
        if self.blocks.last().is_some_and(Block::is_image) {
            self.blocks.push(Block::paragraph());
        }
    }

    pub fn text_blocks(&self) -> impl Iterator<Item = usize> + '_ {
        self.blocks
            .iter()
            .enumerate()
            .filter_map(|(index, block)| (!block.is_image()).then_some(index))
    }

    pub fn clamp_position(&self, position: Position) -> Position {
        if self.blocks.is_empty() {
            return Position::default();
        }
        let block = position.block.min(self.blocks.len() - 1);
        if self.blocks[block].is_image() {
            let next = (block..self.blocks.len()).find(|&index| !self.blocks[index].is_image());
            return match next {
                Some(index) => Position::new(index, 0),
                None => self
                    .blocks
                    .iter()
                    .rposition(|candidate| !candidate.is_image())
                    .map(|index| Position::new(index, self.blocks[index].text_len()))
                    .unwrap_or_default(),
            };
        }
        Position::new(block, position.offset.min(self.blocks[block].text_len()))
    }

    pub fn clamp_selection(&self, selection: Selection) -> Selection {
        Selection {
            anchor: self.clamp_position(selection.anchor),
            focus: self.clamp_position(selection.focus),
        }
    }

    fn insert_style(&self, position: Position, pending_bold: Option<bool>) -> SpanStyle {
        self.blocks
            .get(position.block)
            .map(|block| block.style_for_typing(position.offset, pending_bold))
            .unwrap_or_default()
    }

    /// Delete the text/blocks between two positions. Returns the caret after
    /// the deletion. Images between the positions are removed as well.
    fn delete_range(&mut self, start: Position, end: Position) -> Position {
        let start = self.clamp_position(start);
        let end = self.clamp_position(end);
        if start > end {
            return self.delete_range(end, start);
        }
        if start == end || start.block == end.block {
            if start.block == end.block
                && start != end
                && let Some(block) = self.blocks.get_mut(start.block)
            {
                block.remove_span_range(start.offset, end.offset);
            }
            return start;
        }

        // Blocks strictly inside the range (including images) disappear. The
        // left and right remainders are merged into the start block; when the
        // start block itself is an image, it is removed and the right side
        // takes its place.
        let start_is_text = !self.blocks[start.block].is_image();
        let end_is_text = !self.blocks[end.block].is_image();
        let mut merged: Option<Block> = None;
        let mut caret_offset = 0;
        if start_is_text {
            if let Some(block) = self.blocks.get_mut(start.block) {
                let len = block.text_len();
                block.remove_span_range(start.offset.min(len), len);
                caret_offset = block.text_len();
            }
            merged = Some(self.blocks[start.block].clone());
        }
        let right = if end_is_text {
            let mut block = self.blocks[end.block].clone();
            block.remove_span_range(0, end.offset);
            Some(block)
        } else {
            None
        };
        match (&mut merged, right) {
            (Some(left), Some(right)) => {
                left.concat_spans(right);
                self.blocks.splice(start.block..=end.block, [left.clone()]);
                self.normalize();
                Position::new(start.block, caret_offset)
            }
            (Some(left), None) => {
                self.blocks.splice(start.block..=end.block, [left.clone()]);
                self.normalize();
                Position::new(start.block, caret_offset.min(left.text_len()))
            }
            (None, Some(right)) => {
                self.blocks.splice(start.block..=end.block, [right]);
                self.normalize();
                Position::new(start.block, 0)
            }
            (None, None) => {
                self.blocks
                    .splice(start.block..=end.block, [Block::paragraph()]);
                self.normalize();
                Position::new(start.block, 0)
            }
        }
    }

    fn split_uniform(&mut self, position: Position) -> Position {
        let position = self.clamp_position(position);
        let Some(block) = self.blocks.get(position.block) else {
            return position;
        };
        let Block::Text { kind, .. } = block else {
            return position;
        };
        let kind = *kind;
        // Splitting a heading starts ordinary text; splitting a list continues
        // the list, and a new task item starts unchecked.
        let right_kind = match kind {
            BlockKind::Heading1 | BlockKind::Heading2 | BlockKind::Heading3 => BlockKind::Paragraph,
            BlockKind::Todo(_) => BlockKind::Todo(false),
            other => other,
        };
        let right = self.blocks[position.block].split_off(position.offset);
        let right = match right {
            Block::Text { spans, .. } => Block::text_block(right_kind, spans),
            other => other,
        };
        self.blocks.insert(position.block + 1, right);
        Position::new(position.block + 1, 0)
    }

    /// Replace a range with plain text that may contain newlines. This is the
    /// path used by typing, IME commits, cut/paste and deletions. `style = None`
    /// inherits formatting at the insertion point.
    pub fn replace(
        &mut self,
        start: Position,
        end: Position,
        text: &str,
        style: Option<SpanStyle>,
        pending_bold: Option<bool>,
    ) -> Position {
        if start > end {
            return self.replace(end, start, text, style, pending_bold);
        }
        let start = self.clamp_position(start);
        let end = self.clamp_position(end);
        let style = style.unwrap_or_else(|| self.insert_style(start, pending_bold));
        let mut caret = self.delete_range(start, end);
        if text.is_empty() {
            return caret;
        }
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        for (index, line) in normalized.split('\n').enumerate() {
            if index > 0 {
                caret = self.split_uniform(caret);
            }
            if !line.is_empty() {
                if let Some(block) = self.blocks.get_mut(caret.block) {
                    block.insert_span(caret.offset, line, style.clone());
                }
                caret.offset += line.len();
            }
        }
        self.normalize();
        caret
    }

    /// Enter: delete any selection, then split the current block respecting
    /// heading/list rules.
    pub fn enter(&mut self, selection: Selection) -> Position {
        let selection = self.clamp_selection(selection);
        let (start, end) = selection.ordered();
        let caret = self.delete_range(start, end);
        let Some(block) = self.blocks.get(caret.block) else {
            return caret;
        };
        let Block::Text { kind, .. } = block else {
            return caret;
        };
        let kind = *kind;
        let empty = block.text_len() == 0;
        if empty {
            match kind {
                BlockKind::Paragraph => return caret,
                BlockKind::Heading1 | BlockKind::Heading2 | BlockKind::Heading3 => {
                    if let Some(Block::Text { kind: current, .. }) =
                        self.blocks.get_mut(caret.block)
                    {
                        *current = BlockKind::Paragraph;
                    }
                    return caret;
                }
                BlockKind::Bullet | BlockKind::Ordered | BlockKind::Todo(_) => {
                    if let Some(Block::Text { kind: current, .. }) =
                        self.blocks.get_mut(caret.block)
                    {
                        *current = BlockKind::Paragraph;
                    }
                    return Position::new(caret.block, 0);
                }
            }
        }

        match kind {
            BlockKind::Paragraph => {
                let right = self.blocks[caret.block].split_off(caret.offset);
                self.blocks.insert(caret.block + 1, right);
                Position::new(caret.block + 1, 0)
            }
            BlockKind::Heading1 | BlockKind::Heading2 | BlockKind::Heading3 => {
                if caret.offset == 0 {
                    self.blocks.insert(caret.block, Block::paragraph());
                    Position::new(caret.block, 0)
                } else {
                    let right = self.blocks[caret.block].split_off(caret.offset);
                    let right = match right {
                        Block::Text { spans, .. } => Block::text_block(BlockKind::Paragraph, spans),
                        other => other,
                    };
                    self.blocks.insert(caret.block + 1, right);
                    Position::new(caret.block + 1, 0)
                }
            }
            BlockKind::Bullet => {
                let right = self.blocks[caret.block].split_off(caret.offset);
                let right = match right {
                    Block::Text { spans, .. } => Block::text_block(BlockKind::Bullet, spans),
                    other => other,
                };
                self.blocks.insert(caret.block + 1, right);
                Position::new(caret.block + 1, 0)
            }
            BlockKind::Ordered => {
                let right = self.blocks[caret.block].split_off(caret.offset);
                let right = match right {
                    Block::Text { spans, .. } => Block::text_block(BlockKind::Ordered, spans),
                    other => other,
                };
                self.blocks.insert(caret.block + 1, right);
                Position::new(caret.block + 1, 0)
            }
            BlockKind::Todo(_) => {
                let right = self.blocks[caret.block].split_off(caret.offset);
                let right = match right {
                    Block::Text { spans, .. } => Block::text_block(BlockKind::Todo(false), spans),
                    other => other,
                };
                self.blocks.insert(caret.block + 1, right);
                Position::new(caret.block + 1, 0)
            }
        }
    }

    /// Backspace. With a selection it deletes the selection; with a caret it
    /// removes the preceding character or applies a structural rule.
    pub fn backspace(&mut self, selection: Selection) -> Position {
        let selection = self.clamp_selection(selection);
        let (start, end) = selection.ordered();
        if start != end {
            return self.delete_range(start, end);
        }
        let caret = start;
        let Some(block) = self.blocks.get(caret.block) else {
            return caret;
        };
        if caret.offset > 0 {
            let text = block.text();
            let previous = text[..caret.offset]
                .char_indices()
                .next_back()
                .map_or(0, |(index, _)| index);
            let previous_position = Position::new(caret.block, previous);
            return self.delete_range(previous_position, caret);
        }

        let Some(kind) = block.kind() else {
            return caret;
        };
        match kind {
            BlockKind::Heading1 | BlockKind::Heading2 | BlockKind::Heading3 => {
                if let Some(Block::Text { kind, .. }) = self.blocks.get_mut(caret.block) {
                    *kind = BlockKind::Paragraph;
                }
                caret
            }
            BlockKind::Bullet | BlockKind::Ordered | BlockKind::Todo(_) => {
                if let Some(Block::Text { kind, .. }) = self.blocks.get_mut(caret.block) {
                    *kind = BlockKind::Paragraph;
                }
                caret
            }
            BlockKind::Paragraph => {
                if let Some(previous) = caret.block.checked_sub(1) {
                    if self.blocks[previous].is_image() {
                        self.blocks.remove(previous);
                        let current = caret.block - 1;
                        if self.blocks[current].text_len() == 0
                            && current > 0
                            && !self.blocks[current - 1].is_image()
                        {
                            self.blocks.remove(current);
                            self.normalize();
                            let target = current - 1;
                            return Position::new(target, self.blocks[target].text_len());
                        }
                        self.normalize();
                        return Position::new(current, 0);
                    }
                    let boundary = self.blocks[previous].text_len();
                    let current = self.blocks.remove(caret.block);
                    if let Some(left) = self.blocks.get_mut(previous) {
                        left.concat_spans(current);
                    }
                    self.normalize();
                    return Position::new(previous, boundary);
                }
                caret
            }
        }
    }

    /// Delete the next character, or merge/remove the next block at the end of
    /// the current one.
    pub fn delete_forward(&mut self, selection: Selection) -> Position {
        let selection = self.clamp_selection(selection);
        let (start, end) = selection.ordered();
        if start != end {
            return self.delete_range(start, end);
        }
        let caret = start;
        let Some(block) = self.blocks.get(caret.block) else {
            return caret;
        };
        let len = block.text_len();
        if caret.offset < len {
            let text = block.text();
            let next = text[caret.offset..]
                .chars()
                .next()
                .map_or(caret.offset, |ch| caret.offset + ch.len_utf8());
            return self.delete_range(caret, Position::new(caret.block, next));
        }
        let Some(next) = caret.block.checked_add(1) else {
            return caret;
        };
        if next >= self.blocks.len() {
            return caret;
        }
        if self.blocks[next].is_image() {
            self.blocks.remove(next);
            self.normalize();
            return caret;
        }
        if len == 0 {
            let replacement = self.blocks.remove(next);
            self.blocks[caret.block] = replacement;
            self.normalize();
            return Position::new(caret.block, 0);
        }
        let following = self.blocks.remove(next);
        if let Some(current) = self.blocks.get_mut(caret.block) {
            current.concat_spans(following);
        }
        self.normalize();
        caret
    }

    fn selection_block_range(&self, selection: Selection) -> Range<usize> {
        let (start, end) = selection.ordered();
        let start = start.block.min(self.blocks.len().saturating_sub(1));
        let end = end.block.min(self.blocks.len().saturating_sub(1));
        start..end + 1
    }

    /// The heading level shared by every text block touched by the selection.
    pub fn active_heading(&self, selection: Selection) -> Option<u8> {
        let selection = self.clamp_selection(selection);
        let mut active = None;
        for block in &self.blocks[self.selection_block_range(selection)] {
            let Some(kind) = block.kind() else {
                continue;
            };
            let level = kind.heading_level()?;
            match active {
                Some(current) if current != level => return None,
                None => active = Some(level),
                _ => {}
            }
        }
        active
    }

    /// The list kind shared by every text block touched by the selection.
    /// Checked and unchecked task items count as the same kind.
    pub fn active_list(&self, selection: Selection) -> Option<BlockKind> {
        let selection = self.clamp_selection(selection);
        let mut active = None;
        for block in &self.blocks[self.selection_block_range(selection)] {
            let Some(kind) = block.kind() else {
                continue;
            };
            if !kind.is_list() {
                return None;
            }
            let normalized = if kind.is_todo() {
                BlockKind::Todo(false)
            } else {
                kind
            };
            match active {
                Some(current) if current != normalized => return None,
                None => active = Some(normalized),
                _ => {}
            }
        }
        active
    }

    pub fn active_bold(&self, selection: Selection, pending: Option<bool>) -> bool {
        let selection = self.clamp_selection(selection);
        if selection.is_empty() {
            return pending.unwrap_or_else(|| {
                self.blocks
                    .get(selection.focus.block)
                    .is_some_and(|block| block.style_at(selection.focus.offset).bold)
            });
        }
        self.selection_all_bold(selection)
    }

    pub fn toggle_heading(&mut self, selection: Selection, level: u8) {
        let Some(target) = BlockKind::heading(level) else {
            return;
        };
        let selection = self.clamp_selection(selection);
        let range = self.selection_block_range(selection);
        let all = range
            .clone()
            .filter_map(|index| self.blocks[index].kind())
            .all(|kind| kind == target);
        let next = if all { BlockKind::Paragraph } else { target };
        if let Some(blocks) = self.blocks.get_mut(range) {
            for block in blocks {
                if let Block::Text { kind, .. } = block {
                    *kind = next;
                }
            }
        }
    }

    pub fn toggle_list(&mut self, selection: Selection, target: BlockKind) {
        if !target.is_list() {
            return;
        }
        let selection = self.clamp_selection(selection);
        let range = self.selection_block_range(selection);
        let same = |kind: BlockKind| match target {
            BlockKind::Todo(_) => kind.is_todo(),
            other => kind == other,
        };
        let all = range
            .clone()
            .filter_map(|index| self.blocks[index].kind())
            .all(same);
        for index in range {
            if let Some(Block::Text { kind, .. }) = self.blocks.get_mut(index) {
                *kind = if all {
                    BlockKind::Paragraph
                } else {
                    match (target, *kind) {
                        (BlockKind::Todo(_), BlockKind::Todo(checked)) => BlockKind::Todo(checked),
                        (other, _) => other,
                    }
                };
            }
        }
    }

    pub fn toggle_task(&mut self, block: usize) -> bool {
        let Some(Block::Text {
            kind: BlockKind::Todo(checked),
            ..
        }) = self.blocks.get_mut(block)
        else {
            return false;
        };
        *checked = !*checked;
        true
    }

    pub fn selection_all_bold(&self, selection: Selection) -> bool {
        let (start, end) = selection.ordered();
        if start == end {
            return self
                .blocks
                .get(start.block)
                .is_some_and(|block| block.style_at(start.offset).bold);
        }
        let mut saw_text = false;
        for index in self.selection_block_range(selection) {
            let block = &self.blocks[index];
            if block.is_image() {
                continue;
            }
            let from = if index == start.block {
                start.offset
            } else {
                0
            };
            let to = if index == end.block {
                end.offset
            } else {
                block.text_len()
            };
            if from >= to {
                continue;
            }
            saw_text = true;
            if !block.all_bold(from, to) {
                return false;
            }
        }
        saw_text
    }

    pub fn toggle_bold(&mut self, selection: Selection) {
        let selection = self.clamp_selection(selection);
        let (start, end) = selection.ordered();
        if start == end {
            return;
        }
        let new_bold = !self.selection_all_bold(selection);
        for index in self.selection_block_range(selection) {
            let block = &mut self.blocks[index];
            if block.is_image() {
                continue;
            }
            let (from, to) = if index == start.block && index == end.block {
                (start.offset, end.offset)
            } else if index == start.block {
                (start.offset, block.text_len())
            } else if index == end.block {
                (0, end.offset)
            } else {
                (0, block.text_len())
            };
            block.set_bold_range(from, to, new_bold);
        }
    }

    pub fn link_selection_state(&self, selection: Selection) -> (Option<String>, bool) {
        let selection = self.clamp_selection(selection);
        let (start, end) = selection.ordered();
        if start == end {
            let link = self
                .blocks
                .get(start.block)
                .and_then(|block| block.link_at(start.offset));
            return (link.as_ref().map(|(_, url)| url.clone()), link.is_some());
        }
        let mut url: Option<String> = None;
        let mut uniform = true;
        let mut any = false;
        for index in self.selection_block_range(selection) {
            let block = &self.blocks[index];
            if block.is_image() {
                continue;
            }
            let from = if index == start.block {
                start.offset
            } else {
                0
            };
            let to = if index == end.block {
                end.offset
            } else {
                block.text_len()
            };
            if from >= to {
                continue;
            }
            let mut position = 0;
            for span in block.spans() {
                let span_end = position + span.text.len();
                if from < span_end && to > position {
                    match &span.link {
                        Some(link) => {
                            any = true;
                            if let Some(current) = &url
                                && current != link
                            {
                                uniform = false;
                            } else {
                                url = Some(link.clone());
                            }
                        }
                        None => uniform = false,
                    }
                }
                position = span_end;
            }
        }
        (uniform.then_some(url).flatten(), any)
    }

    pub fn apply_link(&mut self, selection: Selection, url: Option<&str>) -> bool {
        let selection = self.clamp_selection(selection);
        let (start, end) = selection.ordered();
        if start == end {
            let Some(range) = self
                .blocks
                .get(start.block)
                .and_then(|block| block.link_at(start.offset))
                .map(|(range, _)| range)
            else {
                return false;
            };
            self.blocks[start.block].set_link_range(range.start, range.end, url);
            return true;
        }
        for index in self.selection_block_range(selection) {
            let block = &mut self.blocks[index];
            if block.is_image() {
                continue;
            }
            let from = if index == start.block {
                start.offset
            } else {
                0
            };
            let to = if index == end.block {
                end.offset
            } else {
                block.text_len()
            };
            block.set_link_range(from, to, url);
        }
        true
    }

    /// Insert text as a link when nothing is selected and the caret is not
    /// already in a link. Used by the link dialog's "insert" flow.
    pub fn insert_link_text(&mut self, selection: Selection, label: &str, url: &str) -> Position {
        let selection = self.clamp_selection(selection);
        let (start, end) = selection.ordered();
        let style = SpanStyle {
            bold: false,
            link: Some(url.to_owned()),
        };
        self.replace(start, end, label, Some(style), None)
    }

    /// Insert image blocks at the caret (replacing any selection) and leave
    /// the caret in the text block that follows them.
    pub fn insert_images(&mut self, selection: Selection, images: &[(String, String)]) -> Position {
        let selection = self.clamp_selection(selection);
        let (start, end) = selection.ordered();
        let caret = self.delete_range(start, end);
        if images.is_empty() {
            return caret;
        }
        let right = self.blocks[caret.block].split_off(caret.offset);
        let count = images.len();
        let mut new_blocks = Vec::with_capacity(count + 1);
        for (alt, src) in images {
            new_blocks.push(Block::Image {
                alt: alt.clone(),
                src: src.clone(),
            });
        }
        new_blocks.push(right);
        self.blocks
            .splice(caret.block + 1..caret.block + 1, new_blocks);
        self.normalize();
        Position::new(caret.block + 1 + count, 0)
    }

    /// Markdown-style block prefixes typed at the start of an empty paragraph.
    /// Returns true when the paragraph was converted.
    pub fn convert_prefix(&mut self, caret: Position) -> bool {
        let Some(Block::Text { kind, spans }) = self.blocks.get(caret.block) else {
            return false;
        };
        if *kind != BlockKind::Paragraph {
            return false;
        }
        let text = Block::Text {
            kind: BlockKind::Paragraph,
            spans: spans.clone(),
        }
        .text();
        if caret.offset != text.len() {
            return false;
        }
        let next = if text == "# " {
            Some(BlockKind::Heading1)
        } else if text == "## " {
            Some(BlockKind::Heading2)
        } else if text == "### " {
            Some(BlockKind::Heading3)
        } else if text == "- " || text == "* " || text == "+ " {
            Some(BlockKind::Bullet)
        } else if text == "[] " || text == "[ ] " {
            Some(BlockKind::Todo(false))
        } else if ordered_prefix(&text) {
            Some(BlockKind::Ordered)
        } else {
            None
        };
        if let Some(next) = next {
            if let Some(Block::Text { kind, spans }) = self.blocks.get_mut(caret.block) {
                *kind = next;
                *spans = vec![Span {
                    text: String::new(),
                    bold: false,
                    link: None,
                }];
            }
            return true;
        }
        false
    }

    /// Flat text exposed to the platform IME: text blocks joined by newlines.
    /// Image blocks have no textual representation.
    pub fn flat_text(&self) -> String {
        let text_blocks: Vec<String> = self
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::Text { .. } => Some(block.text()),
                Block::Image { .. } => None,
            })
            .collect();
        text_blocks.join("\n")
    }

    fn flat_index(&self, position: Position) -> usize {
        let position = self.clamp_position(position);
        let mut index = 0usize;
        for (block_index, block) in self.blocks.iter().enumerate() {
            if block_index == position.block {
                index += block.text()[..position.offset.min(block.text_len())]
                    .encode_utf16()
                    .count();
                break;
            }
            if !block.is_image() {
                index += block.text().encode_utf16().count() + 1;
            }
        }
        index
    }

    pub fn flat_selection(&self, selection: Selection) -> Range<usize> {
        let (start, end) = selection.ordered();
        self.flat_index(start)..self.flat_index(end)
    }

    /// Convert a UTF-16 offset in [`Document::flat_text`] back to a position.
    pub fn position_from_flat(&self, flat: usize) -> Position {
        let flat_text = self.flat_text();
        let byte = utf16_to_byte(&flat_text, flat);
        let flat = &flat_text[..byte];
        let mut offset = 0usize;
        for (block_index, block) in self.blocks.iter().enumerate() {
            if block.is_image() {
                continue;
            }
            let length = block.text_len();
            if flat.len() <= offset + length {
                return Position::new(block_index, flat.len().saturating_sub(offset).min(length));
            }
            offset += length + 1;
        }
        self.blocks
            .iter()
            .rposition(|block| !block.is_image())
            .map(|index| Position::new(index, self.blocks[index].text_len()))
            .unwrap_or_default()
    }

    pub fn copy_text(&self, selection: Selection) -> String {
        let selection = self.clamp_selection(selection);
        let (start, end) = selection.ordered();
        if start == end {
            return String::new();
        }
        let mut parts = Vec::new();
        let last = end.block.min(self.blocks.len().saturating_sub(1));
        for (index, block) in self
            .blocks
            .iter()
            .enumerate()
            .take(last + 1)
            .skip(start.block)
        {
            if block.is_image() {
                continue;
            }
            let from = if index == start.block {
                start.offset
            } else {
                0
            };
            let to = if index == end.block {
                end.offset
            } else {
                block.text_len()
            };
            if from <= to {
                parts.push(block.selected_text(from, to));
            }
        }
        parts.join("\n")
    }

    pub fn select_all(&self) -> Selection {
        let first = self.text_blocks().next().unwrap_or(0);
        let last = self
            .blocks
            .iter()
            .rposition(|block| !block.is_image())
            .unwrap_or(first);
        Selection {
            anchor: Position::new(first, 0),
            focus: Position::new(last, self.blocks[last].text_len()),
        }
    }

    pub fn image_blocks(&self) -> impl Iterator<Item = (usize, &str, &str)> + '_ {
        self.blocks
            .iter()
            .enumerate()
            .filter_map(|(index, block)| match block {
                Block::Image { alt, src } => Some((index, alt.as_str(), src.as_str())),
                Block::Text { .. } => None,
            })
    }
}

fn format_heading(level: usize, text: &str) -> String {
    let hashes = "#".repeat(level);
    if text.is_empty() {
        hashes
    } else {
        format!("{hashes} {text}")
    }
}

fn ordered_prefix(text: &str) -> bool {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    digits == 1
        && text
            .get(digits..)
            .is_some_and(|rest| rest == ". " || rest == ") ")
        && !matches!(text.as_bytes()[0], b'0')
}

fn push_literal(out: &mut String, text: &str) {
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '*' => out.push_str("\\*"),
            '[' => out.push_str("\\["),
            ']' => out.push_str("\\]"),
            _ => out.push(ch),
        }
    }
}

/// Escape a literal `!` at the end of `out` when it would otherwise turn the
/// opening bracket of the next link into image syntax. A `!` preceded by an
/// odd number of backslashes is already escaped.
fn escape_trailing_bang(out: &mut String) {
    if !out.ends_with('!') {
        return;
    }
    let bytes = out.as_bytes();
    let mut index = bytes.len() - 1;
    let mut backslashes = 0;
    while index > 0 && bytes[index - 1] == b'\\' {
        backslashes += 1;
        index -= 1;
    }
    if backslashes % 2 == 0 {
        out.pop();
        out.push_str("\\!");
    }
}

fn serialize_spans(spans: &[Span]) -> String {
    let mut out = String::new();
    let mut index = 0;
    while index < spans.len() {
        let link = spans[index].link.as_deref();
        let start = index;
        while index < spans.len() && spans[index].link.as_deref() == link {
            index += 1;
        }
        let group = &spans[start..index];
        let mut text = String::new();
        let mut bold = false;
        for span in group {
            if span.bold != bold {
                text.push_str("**");
                bold = span.bold;
            }
            push_literal(&mut text, &span.text);
        }
        if bold {
            text.push_str("**");
        }
        if let Some(url) = link {
            escape_trailing_bang(&mut out);
            out.push('[');
            out.push_str(&text);
            out.push_str("](");
            out.push_str(url);
            out.push(')');
        } else {
            out.push_str(&text);
        }
    }
    out
}

fn utf16_to_byte(text: &str, utf16: usize) -> usize {
    let mut units = 0;
    for (index, ch) in text.char_indices() {
        if units >= utf16 {
            return index;
        }
        let width = ch.len_utf16();
        if units + width > utf16 {
            return index;
        }
        units += width;
    }
    text.len()
}

pub fn byte_to_utf16(text: &str, byte: usize) -> usize {
    text[..byte.min(text.len())].encode_utf16().count()
}

pub fn utf16_to_byte_in(text: &str, utf16: usize) -> usize {
    utf16_to_byte(text, utf16)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sel(block: usize, anchor: usize, focus: usize) -> Selection {
        Selection {
            anchor: Position::new(block, anchor),
            focus: Position::new(block, focus),
        }
    }

    fn kinds(document: &Document) -> Vec<BlockKind> {
        document.blocks.iter().filter_map(Block::kind).collect()
    }

    #[test]
    fn parses_the_supported_subset_and_normalizes_lists() {
        let source = "# 标题\n\n## 二级\n\n### 三级\n\n普通 **粗体** 和 [链接](https://example.com/a_(b))\n\n- 子弹\n* 星号\n+ 加号\n\n1. 第一项\n2) 第二项\n\n- [ ] 待办\n- [x] 完成\n\n![图片](SnowNote-images/image-1.png)\n";
        let document = Document::parse(source);
        assert_eq!(
            kinds(&document),
            vec![
                BlockKind::Heading1,
                BlockKind::Heading2,
                BlockKind::Heading3,
                BlockKind::Paragraph,
                BlockKind::Bullet,
                BlockKind::Bullet,
                BlockKind::Bullet,
                BlockKind::Ordered,
                BlockKind::Ordered,
                BlockKind::Todo(false),
                BlockKind::Todo(true),
                BlockKind::Paragraph,
            ]
        );
        let inline = &document.blocks[3];
        assert_eq!(inline.text(), "普通 粗体 和 链接");
        assert!(inline.spans()[1].bold);
        assert_eq!(
            inline.spans().last().unwrap().link.as_deref(),
            Some("https://example.com/a_(b)")
        );
        assert!(document.blocks.iter().any(|block| block
            == &Block::Image {
                alt: "图片".into(),
                src: "SnowNote-images/image-1.png".into(),
            }));
        assert_eq!(
            document.serialize(),
            "# 标题\n\n## 二级\n\n### 三级\n\n普通 **粗体** 和 [链接](https://example.com/a_(b))\n\n- 子弹\n\n- 星号\n\n- 加号\n\n1. 第一项\n\n2. 第二项\n\n- [ ] 待办\n\n- [x] 完成\n\n![图片](SnowNote-images/image-1.png)\n"
        );
    }

    #[test]
    fn keeps_unsupported_markdown_literal() {
        let source = "#### 四级标题\n\n*斜体* _也不支持_\n\n> 引用\n\n```\n代码\n```\n\n| a | b |\n|---|---|\n\n![远程](https://example.com/a.png)\n\n![本地绝对](/tmp/a.png)\n";
        let document = Document::parse(source);
        assert!(document.blocks.iter().all(|block| !block.is_image()));
        assert_eq!(document.blocks[0].text(), "#### 四级标题");
        assert_eq!(document.blocks[1].text(), "*斜体* _也不支持_");
        assert_eq!(document.blocks[2].text(), "> 引用");
        assert!(document.blocks[8].text().starts_with("![远程](https://"));
        assert!(document.blocks[9].text().starts_with("![本地绝对](/tmp/"));
        assert_eq!(
            document.serialize(),
            "#### 四级标题\n\n\\*斜体\\* _也不支持_\n\n> 引用\n\n```\n\n代码\n\n```\n\n| a | b |\n\n|---|---|\n\n!\\[远程\\](https://example.com/a.png)\n\n!\\[本地绝对\\](/tmp/a.png)\n"
        );
    }

    #[test]
    fn round_trips_inline_styles_using_byte_offsets() {
        let mut document = Document::empty();
        let text = "普通 粗体 链接";
        let caret = document.replace(Position::default(), Position::default(), text, None, None);
        assert_eq!(caret, Position::new(0, text.len()));
        let bold_start = "普通 ".len();
        let bold_end = bold_start + "粗体".len();
        let link_start = bold_end + 1;
        document.toggle_bold(sel(0, bold_start, bold_end));
        document.apply_link(sel(0, link_start, text.len()), Some("https://example.com"));
        let saved = "普通 **粗体** [链接](https://example.com)\n";
        assert_eq!(document.serialize(), saved);
        assert_eq!(
            Document::parse(saved),
            Document {
                blocks: vec![Block::text_block(
                    BlockKind::Paragraph,
                    vec![
                        Span {
                            text: "普通 ".into(),
                            bold: false,
                            link: None
                        },
                        Span {
                            text: "粗体".into(),
                            bold: true,
                            link: None
                        },
                        Span {
                            text: " ".into(),
                            bold: false,
                            link: None
                        },
                        Span {
                            text: "链接".into(),
                            bold: false,
                            link: Some("https://example.com".into()),
                        },
                    ]
                )]
            }
        );
    }

    #[test]
    fn bold_links_round_trip() {
        let mut document = Document::empty();
        let text = "粗体链接";
        document.replace(Position::default(), Position::default(), text, None, None);
        document.toggle_bold(sel(0, 0, text.len()));
        document.apply_link(sel(0, 0, text.len()), Some("https://example.com"));
        let saved = document.serialize();
        assert_eq!(saved, "[**粗体链接**](https://example.com)\n");
        assert_eq!(Document::parse(&saved).serialize(), saved);
    }

    #[test]
    fn bold_selection_uses_all_or_nothing() {
        let mut document = Document::parse("abc **de**");
        let all = "abc de".len();
        assert!(!document.selection_all_bold(sel(0, 0, all)));
        document.toggle_bold(sel(0, 0, all));
        assert!(document.selection_all_bold(sel(0, 0, all)));
        assert_eq!(document.serialize(), "**abc de**\n");
        document.toggle_bold(sel(0, 0, all));
        assert_eq!(document.serialize(), "abc de\n");
    }

    #[test]
    fn enter_splits_paragraphs_headings_and_lists() {
        let mut heading = Document::parse("# 标题");
        let end = heading.blocks[0].text_len();
        let caret = heading.enter(sel(0, end, end));
        assert_eq!(caret, Position::new(1, 0));
        assert_eq!(
            kinds(&heading),
            vec![BlockKind::Heading1, BlockKind::Paragraph]
        );
        assert_eq!(heading.blocks[0].text(), "标题");

        let mut start = Document::parse("段落");
        let caret = start.enter(sel(0, 0, 0));
        assert_eq!(caret, Position::new(1, 0));
        assert_eq!(start.blocks[0].text(), "");
        assert_eq!(start.blocks[1].text(), "段落");

        let mut bullet = Document::parse("- 项目");
        let end = bullet.blocks[0].text_len();
        let caret = bullet.enter(sel(0, end, end));
        assert_eq!(caret, Position::new(1, 0));
        assert_eq!(bullet.blocks[1].kind(), Some(BlockKind::Bullet));
        assert_eq!(bullet.blocks[1].text(), "");
        let caret = bullet.enter(Selection::caret(caret));
        assert_eq!(caret, Position::new(1, 0));
        assert_eq!(bullet.blocks.len(), 2);
        assert_eq!(bullet.blocks[1].kind(), Some(BlockKind::Paragraph));

        let mut todo = Document::parse("- [x] 完成");
        let end = todo.blocks[0].text_len();
        let _ = todo.enter(sel(0, end, end));
        assert_eq!(todo.blocks[0].kind(), Some(BlockKind::Todo(true)));
        assert_eq!(todo.blocks[1].kind(), Some(BlockKind::Todo(false)));

        let mut empty = Document::empty();
        assert_eq!(
            empty.enter(Selection::caret(Position::default())),
            Position::default()
        );
        assert_eq!(empty.blocks.len(), 1);
    }

    #[test]
    fn backspace_and_delete_cross_blocks_and_images() {
        let mut document = Document::parse("第一段\n\n![图片](SnowNote-images/a.png)\n\n第二段");
        assert_eq!(document.blocks.len(), 3);
        let caret = document.backspace(Selection::caret(Position::new(2, 0)));
        assert_eq!(caret, Position::new(1, 0));
        assert_eq!(document.blocks.len(), 2);
        assert!(!document.blocks[1].is_image());
        let caret = document.backspace(Selection::caret(caret));
        assert_eq!(caret, Position::new(0, "第一段".len()));
        assert_eq!(document.blocks.len(), 1);
        assert_eq!(document.blocks[0].text(), "第一段第二段");

        let mut document = Document::parse("A\n\nB");
        let caret = document.delete_forward(Selection::caret(Position::new(0, 1)));
        assert_eq!(caret, Position::new(0, 1));
        assert_eq!(document.blocks.len(), 1);
        assert_eq!(document.serialize(), "AB\n");

        let mut document = Document::parse("A\n\n![x](SnowNote-images/a.png)\n\nB");
        let caret = document.backspace(Selection {
            anchor: Position::new(0, 0),
            focus: Position::new(2, 1),
        });
        assert_eq!(caret, Position::new(0, 0));
        assert_eq!(document.blocks.len(), 1);
        assert_eq!(document.serialize(), "");

        let mut document = Document::parse("## 标题");
        let caret = document.backspace(Selection::caret(Position::new(0, 0)));
        assert_eq!(caret, Position::new(0, 0));
        assert_eq!(document.blocks[0].kind(), Some(BlockKind::Paragraph));
        assert_eq!(document.blocks[0].text(), "标题");
    }

    #[test]
    fn list_toggles_and_checkbox_toggle() {
        let mut document = Document::parse("一\n\n二");
        let selection = Selection {
            anchor: Position::new(0, 0),
            focus: Position::new(1, "二".len()),
        };
        document.toggle_list(selection, BlockKind::Todo(false));
        assert_eq!(
            kinds(&document),
            vec![BlockKind::Todo(false), BlockKind::Todo(false)]
        );
        document.toggle_list(selection, BlockKind::Bullet);
        assert_eq!(kinds(&document), vec![BlockKind::Bullet, BlockKind::Bullet]);
        document.toggle_list(selection, BlockKind::Bullet);
        assert_eq!(
            kinds(&document),
            vec![BlockKind::Paragraph, BlockKind::Paragraph]
        );
        assert!(!document.toggle_task(0));

        let mut todo = Document::parse("- [ ] 做");
        assert!(todo.toggle_task(0));
        assert_eq!(todo.serialize(), "- [x] 做\n");
        assert!(todo.toggle_task(0));
        assert_eq!(todo.serialize(), "- [ ] 做\n");

        let mut mixed = Document::parse("- [x] 一\n\n- [ ] 二");
        mixed.toggle_list(
            Selection {
                anchor: Position::new(0, 0),
                focus: Position::new(2, "二".len()),
            },
            BlockKind::Bullet,
        );
        assert_eq!(kinds(&mixed), vec![BlockKind::Bullet, BlockKind::Bullet]);
    }

    #[test]
    fn headings_apply_to_every_selected_text_block() {
        let mut document = Document::parse("一\n\n二\n\n![x](SnowNote-images/a.png)\n\n三");
        let selection = Selection {
            anchor: Position::new(0, 0),
            focus: Position::new(4, "三".len()),
        };
        document.toggle_heading(selection, 2);
        assert_eq!(document.blocks[0].kind(), Some(BlockKind::Heading2));
        assert_eq!(document.blocks[1].kind(), Some(BlockKind::Heading2));
        assert_eq!(document.blocks[2].kind(), None);
        assert_eq!(document.blocks[3].kind(), Some(BlockKind::Heading2));
        document.toggle_heading(selection, 2);
        assert_eq!(document.blocks[0].kind(), Some(BlockKind::Paragraph));
    }

    #[test]
    fn prefix_shortcuts_only_apply_after_the_trailing_space() {
        for (prefix, expected) in [
            ("# ", BlockKind::Heading1),
            ("## ", BlockKind::Heading2),
            ("### ", BlockKind::Heading3),
            ("- ", BlockKind::Bullet),
            ("[] ", BlockKind::Todo(false)),
            ("1. ", BlockKind::Ordered),
        ] {
            let mut document = Document::empty();
            let caret =
                document.replace(Position::default(), Position::default(), prefix, None, None);
            assert!(document.convert_prefix(caret));
            assert_eq!(document.blocks[0].kind(), Some(expected));
            assert_eq!(document.blocks[0].text(), "");
        }
        let mut document = Document::empty();
        for prefix in ["#", "##", "###"] {
            let mut candidate = Document::empty();
            let caret =
                candidate.replace(Position::default(), Position::default(), prefix, None, None);
            assert!(!candidate.convert_prefix(caret));
        }
        let caret = document.replace(
            Position::default(),
            Position::default(),
            "前缀# ",
            None,
            None,
        );
        assert!(!document.convert_prefix(caret));
    }

    #[test]
    fn flat_mapping_skips_images_and_handles_wide_chars() {
        let document = Document::parse("A❄\n\n![x](SnowNote-images/a.png)\n\nB");
        assert_eq!(document.blocks.len(), 3);
        assert_eq!(document.flat_text(), "A❄\nB");
        assert_eq!(document.flat_selection(sel(0, 0, "A❄".len())), 0..2);
        assert_eq!(document.flat_selection(sel(2, 0, 1)), 3..4);
        assert_eq!(document.position_from_flat(3), Position::new(2, 0));
        let mut document = document;
        let caret = document.replace(Position::new(0, 1), Position::new(2, 1), "新", None, None);
        assert_eq!(caret, Position::new(0, 1 + "新".len()));
        assert_eq!(document.flat_text(), "A新");
    }

    #[test]
    fn images_insert_between_text_and_keep_a_caret_block() {
        let mut document = Document::parse("AB");
        let caret = document.insert_images(
            Selection::caret(Position::new(0, 1)),
            &[
                ("图片".into(), "SnowNote-images/a.png".into()),
                ("图片".into(), "SnowNote-images/b.png".into()),
            ],
        );
        assert_eq!(caret, Position::new(3, 0));
        assert_eq!(document.blocks[0].text(), "A");
        assert!(document.blocks[1].is_image());
        assert!(document.blocks[2].is_image());
        assert_eq!(document.blocks[3].text(), "B");
        assert_eq!(
            document.serialize(),
            "A\n\n![图片](SnowNote-images/a.png)\n\n![图片](SnowNote-images/b.png)\n\nB\n"
        );

        let mut only_image = Document::parse("![x](SnowNote-images/a.png)");
        assert_eq!(only_image.blocks.len(), 3);
        assert!(only_image.blocks[0].kind() == Some(BlockKind::Paragraph));
        assert!(only_image.blocks[1].is_image());
        only_image.normalize();
        assert_eq!(only_image.blocks.len(), 3);
        assert_eq!(only_image.serialize(), "![x](SnowNote-images/a.png)\n");
    }

    #[test]
    fn multiline_insert_splits_and_keeps_list_kind() {
        let mut document = Document::parse("- 项目");
        let len = document.blocks[0].text_len();
        let caret = document.replace(
            Position::new(0, len),
            Position::new(0, len),
            "甲\n乙\n丙",
            None,
            None,
        );
        assert_eq!(document.blocks.len(), 3);
        assert!(
            document
                .blocks
                .iter()
                .all(|block| block.kind() == Some(BlockKind::Bullet))
        );
        assert_eq!(document.blocks[0].text(), "项目甲");
        assert_eq!(document.blocks[1].text(), "乙");
        assert_eq!(document.blocks[2].text(), "丙");
        assert_eq!(caret, Position::new(2, "丙".len()));
        assert_eq!(document.serialize(), "- 项目甲\n\n- 乙\n\n- 丙\n");
    }

    #[test]
    fn link_editing_and_url_normalization() {
        assert_eq!(
            normalize_link_url("example.com/a"),
            Some("https://example.com/a".into())
        );
        assert_eq!(
            normalize_link_url("http://example.com"),
            Some("http://example.com".into())
        );
        assert_eq!(
            normalize_link_url("mailto:a@b.com"),
            Some("mailto:a@b.com".into())
        );
        assert_eq!(normalize_link_url("not a url"), None);
        assert_eq!(normalize_link_url("javascript:alert(1)"), None);

        let document = Document::parse("[文字](https://example.com) 常规");
        let link_end = "文字".len();
        assert_eq!(
            document.link_selection_state(sel(0, 0, link_end)),
            (Some("https://example.com".into()), true)
        );
        assert_eq!(document.link_selection_state(sel(0, 0, 13)), (None, true));
        assert_eq!(document.link_selection_state(sel(0, 7, 13)), (None, false));

        let mut document = document;
        let caret = Position::new(0, link_end);
        assert!(document.apply_link(Selection::caret(caret), Some("https://new.example")));
        assert_eq!(document.serialize(), "[文字](https://new.example) 常规\n");
        assert!(document.apply_link(Selection::caret(caret), None));
        assert_eq!(document.serialize(), "文字 常规\n");
        assert!(!document.apply_link(Selection::caret(caret), None));

        let mut document = Document::parse("普通");
        let caret = document.insert_link_text(
            Selection::caret(Position::new(0, "普通".len())),
            "https://example.com",
            "https://example.com",
        );
        assert_eq!(caret.offset, "普通https://example.com".len());
        assert_eq!(
            document.serialize(),
            "普通[https://example.com](https://example.com)\n"
        );
    }

    #[test]
    fn copy_text_and_select_all_span_blocks() {
        let document = Document::parse("第一\n\n![x](SnowNote-images/a.png)\n\n第二");
        let selection = document.select_all();
        assert_eq!(document.copy_text(selection), "第一\n第二");
        assert_eq!(document.title(26), "第一");
        assert_eq!(document.first_text(3), "第一");
        assert_eq!(Document::parse("").title(26), "");
    }

    #[test]
    fn editing_never_produces_an_image_only_document() {
        let mut document = Document::parse("![x](SnowNote-images/a.png)");
        assert_eq!(
            kinds(&document),
            vec![BlockKind::Paragraph, BlockKind::Paragraph]
        );
        document.backspace(Selection::caret(Position::new(2, 0)));
        assert_eq!(document.blocks.len(), 1);
        assert_eq!(document.blocks[0].kind(), Some(BlockKind::Paragraph));
        assert_eq!(document.serialize(), "");
    }

    #[test]
    fn literal_block_markers_round_trip_as_paragraphs() {
        for text in [
            "# 不是标题",
            "## 也不是",
            "- 不是列表",
            "1. 不是有序项",
            "#",
            "1.",
        ] {
            let mut document = Document::empty();
            document.replace(Position::default(), Position::default(), text, None, None);
            let saved = document.serialize();
            let reparsed = Document::parse(&saved);
            assert_eq!(reparsed.blocks.len(), 1, "{saved:?}");
            assert_eq!(
                reparsed.blocks[0].kind(),
                Some(BlockKind::Paragraph),
                "{saved:?}"
            );
            assert_eq!(reparsed.blocks[0].text(), text, "{saved:?}");
            assert_eq!(reparsed.serialize(), saved, "{saved:?}");
        }

        let mut document = Document::empty();
        document.replace(
            Position::default(),
            Position::default(),
            "  - 缩进文字",
            None,
            None,
        );
        let saved = document.serialize();
        assert!(saved.starts_with("  \\-"), "{saved:?}");
        let reparsed = Document::parse(&saved);
        assert_eq!(reparsed.blocks[0].kind(), Some(BlockKind::Paragraph));
        assert_eq!(reparsed.blocks[0].text(), "  - 缩进文字");
        assert_eq!(reparsed.serialize(), saved);
    }

    #[test]
    fn literal_inline_markers_round_trip_without_becoming_styles() {
        for text in [
            "**不是粗体**",
            "[不是链接](https://example.com)",
            "![不是图片](SnowNote-images/a.png)",
            "a * b [c] d \\ e",
        ] {
            let mut document = Document::empty();
            document.replace(Position::default(), Position::default(), text, None, None);
            let saved = document.serialize();
            let reparsed = Document::parse(&saved);
            assert_eq!(reparsed.blocks.len(), 1, "{saved:?}");
            assert_eq!(reparsed.blocks[0].text(), text, "{saved:?}");
            assert!(
                reparsed.blocks[0]
                    .spans()
                    .iter()
                    .all(|span| !span.bold && span.link.is_none()),
                "{saved:?}"
            );
            assert_eq!(reparsed.serialize(), saved, "{saved:?}");
        }
    }

    #[test]
    fn literal_bang_before_a_real_link_is_escaped() {
        let mut document = Document::empty();
        let text = "看!这里";
        document.replace(Position::default(), Position::default(), text, None, None);
        let link_start = "看!".len();
        document.apply_link(
            Selection {
                anchor: Position::new(0, link_start),
                focus: Position::new(0, text.len()),
            },
            Some("https://example.com"),
        );
        let saved = document.serialize();
        assert_eq!(saved, "看\\![这里](https://example.com)\n");
        let reparsed = Document::parse(&saved);
        assert_eq!(reparsed.blocks[0].text(), text);
        assert!(reparsed.blocks[0].spans().iter().any(|span| {
            span.link.as_deref() == Some("https://example.com") && span.text == "这里"
        }));
        assert_eq!(reparsed.serialize(), saved);
    }

    #[test]
    fn escaped_markers_parse_as_literals() {
        let document = Document::parse(
            "\\*不是粗体\\* \\[不是链接\\](https://example.com) \\![x\\](a.png) \\\\",
        );
        assert_eq!(document.blocks.len(), 1);
        assert_eq!(document.blocks[0].kind(), Some(BlockKind::Paragraph));
        assert_eq!(
            document.blocks[0].text(),
            "*不是粗体* [不是链接](https://example.com) ![x](a.png) \\"
        );
        assert!(
            document.blocks[0]
                .spans()
                .iter()
                .all(|span| !span.bold && span.link.is_none())
        );
    }
}
