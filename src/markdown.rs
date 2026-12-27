use crate::storage::{Accent, PaperColor};
use gpui::*;
use gpui_component::{
    Theme, ThemeMode,
    highlighter::{LanguageConfig, LanguageRegistry, ThemeStyle},
};
use std::sync::Arc;

pub fn sync_editor_colors(paper: PaperColor, cx: &mut App) {
    let mode = if paper.is_light() {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    if Theme::global(cx).mode != mode {
        Theme::change(mode, None, cx);
    }

    let accent: Hsla = rgb(paper.accent_color(cx.global::<Accent>().rgb())).into();
    let foreground: Hsla = rgb(paper.foreground()).into();
    let muted = crate::design::placeholder_color(paper);
    let current = Theme::global(cx);
    let syntax = &current.highlight_theme.style.syntax;
    if current.foreground == foreground
        && current.muted_foreground == muted
        && current.background == transparent_black()
        && ["title", "keyword", "comment"]
            .into_iter()
            .all(|name| syntax.style(name).and_then(|style| style.color) == Some(accent))
    {
        return;
    }

    // ThemeStyle's public constructor is the same serialized form used by
    // GPUI Component theme files.
    let token: ThemeStyle = serde_json::from_value(serde_json::json!({ "color": accent }))
        .expect("valid GPUI syntax color");
    let editor = Theme::global_mut(cx);
    crate::design::Surface::for_paper(paper).apply(editor);
    // Root draws this behind the paper. Keep the backing transparent when
    // switching editor themes so it cannot fill the paper's rounded corners.
    editor.background = transparent_black();
    editor.foreground = foreground;
    editor.muted_foreground = muted;
    let syntax = &mut Arc::make_mut(&mut editor.highlight_theme).style.syntax;
    syntax.title = Some(token);
    syntax.keyword = Some(token);
    syntax.comment = Some(token);
}

pub fn init() {
    let reg = LanguageRegistry::singleton();
    reg.register(
        "snownote-inline",
        &LanguageConfig::new(
            "snownote-inline",
            tree_sitter_md::INLINE_LANGUAGE.into(),
            vec![],
            "[(strong_emphasis) (emphasis) (code_span_delimiter) (link_destination)] @keyword\n(strikethrough) @comment",
            "",
            "",
        ),
    );
    reg.register("snownote",&LanguageConfig::new("snownote",tree_sitter_md::LANGUAGE.into(),vec!["snownote-inline".into()],
 "[(atx_heading) (setext_heading)] @title\n[(list_marker_minus) (list_marker_plus) (list_marker_star) (list_marker_dot) (list_marker_parenthesis) (task_list_marker_checked) (task_list_marker_unchecked) (block_quote_marker) (fenced_code_block_delimiter) (thematic_break) (pipe_table_delimiter_row)] @keyword",
 "((inline) @injection.content (#set! injection.language \"snownote-inline\"))",""));
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FormatAction {
    Bold,
    Italic,
    Strike,
    Heading,
    Bullet,
    Ordered,
    Task,
    Quote,
    Code,
    Rule,
}

impl FormatAction {
    pub const TOOLBAR: [(Self, &'static str, &'static str); 10] = [
        (Self::Bold, "md-bold", "bold"),
        (Self::Italic, "md-italic", "italic"),
        (Self::Strike, "md-strike", "strikethrough"),
        (Self::Heading, "md-heading", "heading level"),
        (Self::Bullet, "md-list", "bullet list"),
        (Self::Ordered, "md-ordered", "numbered list"),
        (Self::Task, "md-todo", "task list"),
        (Self::Quote, "md-quote", "quote"),
        (Self::Code, "md-code", "inline code"),
        (Self::Rule, "md-rule", "horizontal rule"),
    ];

    pub fn is_inline(self) -> bool {
        matches!(self, Self::Bold | Self::Italic | Self::Strike | Self::Code)
    }

    pub fn apply_to_selection(self, selection: &str) -> String {
        selection
            .split('\n')
            .map(|line| {
                if line.trim().is_empty() {
                    line.to_owned()
                } else {
                    self.format_inline(line)
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn format_inline(self, text: &str) -> String {
        let core = text.trim();
        if core.is_empty() && !text.is_empty() {
            return text.to_owned();
        }
        let start = text.len() - text.trim_start().len();
        let end = start + core.len();
        let token = match self {
            Self::Bold => "**",
            Self::Italic => "*",
            Self::Strike => "~~",
            Self::Code => BACKTICK,
            _ => return text.to_owned(),
        };
        let unwrap = |delimiter: &str| {
            core.strip_prefix(delimiter)
                .and_then(|s| s.strip_suffix(delimiter))
        };
        let replacement = match self {
            Self::Italic => unwrap("*")
                .filter(|inner| !inner.starts_with('*') && !inner.ends_with('*'))
                .or_else(|| {
                    unwrap("_").filter(|inner| !inner.starts_with('_') && !inner.ends_with('_'))
                })
                .map_or_else(|| format!("*{core}*"), str::to_owned),
            Self::Bold => unwrap("**")
                .or_else(|| unwrap("__"))
                .map_or_else(|| format!("**{core}**"), str::to_owned),
            Self::Code => {
                let opening = core.bytes().take_while(|b| *b == b'`').count();
                let closing = core.bytes().rev().take_while(|b| *b == b'`').count();
                if opening > 0 && opening == closing && opening * 2 < core.len() {
                    let content = &core[opening..core.len() - closing];
                    if longest_backtick_run(content) < opening {
                        let unpadded = content
                            .strip_prefix(' ')
                            .and_then(|s| s.strip_suffix(' '))
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or(content);
                        return format!("{}{unpadded}{}", &text[..start], &text[end..]);
                    }
                }
                let fence = BACKTICK.repeat(longest_backtick_run(core) + 1);
                let pad = if opening > 0 || closing > 0 { " " } else { "" };
                format!("{fence}{pad}{core}{pad}{fence}")
            }
            _ => unwrap(token).map_or_else(|| format!("{token}{core}{token}"), str::to_owned),
        };
        format!("{}{replacement}{}", &text[..start], &text[end..])
    }

    pub fn insert_rule(line: &str, previous_has_text: bool) -> (String, u32) {
        if line.trim().is_empty() {
            // A preceding paragraph must be separated by a blank line,
            // otherwise CommonMark interprets dashes as a Setext heading.
            if previous_has_text {
                ("\n---\n".into(), 2)
            } else {
                ("---\n".into(), 1)
            }
        } else {
            (format!("{line}\n\n---\n"), 3)
        }
    }

    pub fn apply(self, line: &str) -> String {
        let left = line.trim_start_matches([' ', '\t']);
        let indent = &line[..line.len() - left.len()];
        if self == Self::Quote {
            return if let Some(rest) = left.strip_prefix('>') {
                format!("{indent}{}", rest.strip_prefix(' ').unwrap_or(rest))
            } else {
                format!("{indent}> {left}")
            };
        }

        let (quote_prefix, body) = quotes(left);
        let prefix = format!("{indent}{quote_prefix}");
        let marker = list_marker(body);
        let after_list = marker.map_or(body, |skip| &body[skip..]);
        let checked = marker.is_some()
            && matches!(
                after_list.as_bytes().get(..3),
                Some(b"[ ]" | b"[x]" | b"[X]")
            )
            && after_list
                .as_bytes()
                .get(3)
                .is_none_or(|b| b.is_ascii_whitespace());
        let after_check = if checked {
            after_list[3..].trim_start_matches([' ', '\t'])
        } else {
            after_list
        };
        let heading = heading_level(after_check);
        let text = if heading > 0 {
            after_check[heading..].trim_start_matches([' ', '\t'])
        } else {
            after_check
        };

        match self {
            Self::Heading => {
                let next = (heading + 1) % 7;
                if next == 0 {
                    format!("{prefix}{text}")
                } else {
                    format!("{prefix}{} {text}", "#".repeat(next))
                }
            }
            Self::Bullet | Self::Ordered => {
                let ordered = body.as_bytes().first().is_some_and(u8::is_ascii_digit);
                if marker.is_some() && ordered == (self == Self::Ordered) && !checked {
                    format!("{prefix}{text}")
                } else {
                    format!(
                        "{prefix}{}{text}",
                        if self == Self::Bullet { "- " } else { "1. " }
                    )
                }
            }
            Self::Task => {
                if checked {
                    format!("{prefix}{}{text}", &body[..marker.unwrap_or_default()])
                } else {
                    let list = marker.map_or("- ", |skip| &body[..skip]);
                    // A bare list marker has no separator yet.
                    let separator = if list.ends_with([' ', '\t']) { "" } else { " " };
                    format!("{prefix}{list}{separator}[ ] {text}")
                }
            }
            Self::Bold | Self::Italic | Self::Strike | Self::Code => {
                let syntax = &body[..body.len() - text.len()];
                format!("{prefix}{syntax}{}", self.format_inline(text))
            }
            Self::Rule => Self::insert_rule(line, false).0,
            Self::Quote => unreachable!(),
        }
    }
}

const BACKTICK: &str = "\u{60}";

fn longest_backtick_run(text: &str) -> usize {
    let mut run = 0;
    let mut longest = 0;
    for byte in text.bytes() {
        run = if byte == b'`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    longest
}

fn quotes(line: &str) -> (&str, &str) {
    let mut rest = line;
    while let Some(after) = rest.strip_prefix('>') {
        rest = after.trim_start_matches([' ', '\t']);
    }
    (&line[..line.len() - rest.len()], rest)
}

fn heading_level(line: &str) -> usize {
    let count = line.bytes().take_while(|&c| c == b'#').count();
    if (1..=6).contains(&count)
        && line
            .as_bytes()
            .get(count)
            .is_none_or(|b| matches!(b, b' ' | b'\t'))
    {
        count
    } else {
        0
    }
}

/// Return the byte offset just after a valid unordered or ordered list marker.
pub fn list_marker(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let marker = match bytes.first()? {
        b'-' | b'+' | b'*' => 1,
        b'0'..=b'9' => {
            let digits = bytes.iter().take_while(|n| n.is_ascii_digit()).count();
            if digits > 9 || !matches!(bytes.get(digits), Some(b'.' | b')')) {
                return None;
            }
            digits + 1
        }
        _ => return None,
    };
    match bytes.get(marker) {
        None => Some(marker),
        Some(b' ' | b'\t') => Some(
            marker
                + bytes[marker..]
                    .iter()
                    .take_while(|&&c| matches!(c, b' ' | b'\t'))
                    .count(),
        ),
        _ => None,
    }
}
