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

pub use snownote::formatting::{FormatAction, list_marker};
