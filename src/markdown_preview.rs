use crate::{markdown::list_marker, storage::PaperColor};
use ::markdown::{
    ParseOptions,
    mdast::{AlignKind, Node},
    to_mdast,
};
use gpui::{prelude::FluentBuilder, *};
use std::{
    cell::RefCell,
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
};

type TaskClick = Rc<dyn Fn(usize, bool, &mut Window, &mut App)>;
type ImageClick = Rc<dyn Fn(&Path, Option<Point<Pixels>>, &mut Window, &mut App)>;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct TextPoint(usize, usize);

struct ReadingText {
    text: SharedString,
    layout: TextLayout,
    source: Range<usize>,
    spans: Vec<(Range<usize>, Range<usize>)>,
}

#[derive(Default)]
pub struct ReadingSelection {
    texts: RefCell<Vec<ReadingText>>,
    anchor: Option<TextPoint>,
    end: Option<TextPoint>,
}

impl ReadingSelection {
    pub fn hit(&self, position: Point<Pixels>) -> Option<TextPoint> {
        let texts = self.texts.borrow();
        let (index, text) = texts.iter().enumerate().min_by_key(|(_, text)| {
            let bounds = text.layout.bounds();
            let dx = (bounds.left() - position.x)
                .max(position.x - bounds.right())
                .max(px(0.));
            let dy = (bounds.top() - position.y)
                .max(position.y - bounds.bottom())
                .max(px(0.));
            dx + dy
        })?;
        let offset = text
            .layout
            .index_for_position(position)
            .unwrap_or_else(|index| index);
        Some(TextPoint(
            index,
            text.text.floor_char_boundary(offset.min(text.text.len())),
        ))
    }

    pub fn begin(&mut self, position: Point<Pixels>) {
        self.anchor = self.hit(position);
        self.end = self.anchor;
    }

    pub fn extend(&mut self, position: Point<Pixels>) -> bool {
        let end = self.hit(position);
        if self.anchor.is_none() || self.end == end {
            return false;
        }
        self.end = end;
        true
    }

    fn range(&self) -> Option<(TextPoint, TextPoint)> {
        let a = self.anchor?;
        let b = self.end?;
        (a != b).then(|| (a.min(b), a.max(b)))
    }

    pub fn has_selection(&self) -> bool {
        self.range().is_some()
    }

    pub fn select_all(&mut self) {
        let texts = self.texts.borrow();
        self.anchor = texts.first().map(|_| TextPoint(0, 0));
        self.end = texts
            .last()
            .map(|text| TextPoint(texts.len() - 1, text.text.len()));
    }

    fn selected_in(&self, index: usize, len: usize) -> Option<Range<usize>> {
        let (start, end) = self.range()?;
        if !(start.0..=end.0).contains(&index) {
            return None;
        }
        let from = if start.0 == index {
            start.1.min(len)
        } else {
            0
        };
        let to = if end.0 == index { end.1.min(len) } else { len };
        Some(from..to)
    }

    pub fn copied_text(&self) -> Option<String> {
        self.range()?;
        let texts = self.texts.borrow();
        Some(
            texts
                .iter()
                .enumerate()
                .filter_map(|(index, text)| {
                    text.text.get(self.selected_in(index, text.text.len())?)
                })
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }

    pub fn source_at(&self, position: Point<Pixels>) -> Option<usize> {
        let TextPoint(index, offset) = self.hit(position)?;
        let texts = self.texts.borrow();
        let text = texts.get(index)?;
        Some(
            text.spans
                .iter()
                .find_map(|(rendered, source)| {
                    (rendered.start <= offset && offset <= rendered.end)
                        .then(|| source.start + (offset - rendered.start).min(source.len()))
                })
                .unwrap_or(text.source.start + offset.min(text.source.len())),
        )
    }

    pub fn y_for_source(&self, offset: usize) -> Option<Pixels> {
        let texts = self.texts.borrow();
        let text = texts.iter().min_by_key(|text| {
            let distance = text
                .source
                .start
                .saturating_sub(offset)
                .max(offset.saturating_sub(text.source.end));
            (
                distance,
                !(text.source.start..text.source.end).contains(&offset),
            )
        })?;
        let index = text
            .spans
            .iter()
            .min_by_key(|(_, source)| {
                source
                    .start
                    .saturating_sub(offset)
                    .max(offset.saturating_sub(source.end))
            })
            .map_or_else(
                || {
                    if offset >= text.source.end {
                        text.text.len()
                    } else {
                        0
                    }
                },
                |(rendered, source)| {
                    rendered.start + offset.saturating_sub(source.start).min(rendered.len())
                },
            );
        let index = text.text.floor_char_boundary(index);
        let bounds = text.layout.bounds();
        let last_line = (bounds.bottom() - text.layout.line_height()).max(bounds.top());
        Some(text.layout.position_for_index(index).map_or_else(
            || if index == 0 { bounds.top() } else { last_line },
            |p| p.y,
        ))
    }
}

pub struct Preview {
    source: SharedString,
    tree: Option<Node>,
    definitions: HashMap<String, String>,
    image_ratios: RefCell<HashMap<PathBuf, Option<f32>>>,
}

impl Preview {
    pub fn new(source: SharedString) -> Self {
        let tree = to_mdast(&source, &ParseOptions::gfm()).ok();
        let mut definitions = HashMap::new();
        if let Some(tree) = &tree {
            collect_definitions(tree, &mut definitions);
        }
        Self {
            source,
            tree,
            definitions,
            image_ratios: RefCell::new(HashMap::new()),
        }
    }

    fn image_ratio(&self, path: &Path) -> Option<f32> {
        let mut ratios = self.image_ratios.borrow_mut();
        if let Some(ratio) = ratios.get(path) {
            return *ratio;
        }
        let ratio = image::image_dimensions(path)
            .ok()
            .and_then(|(width, height)| {
                (width > 0 && height > 0).then(|| width as f32 / height as f32)
            });
        ratios.insert(path.to_owned(), ratio);
        ratio
    }

    pub fn render(
        &self,
        path: &Path,
        paper: PaperColor,
        accent: Hsla,
        task_click: TaskClick,
        image_click: ImageClick,
        reading: &ReadingSelection,
    ) -> Div {
        reading.texts.borrow_mut().clear();
        let renderer = Renderer {
            preview: self,
            path,
            paper,
            accent,
            task_click,
            image_click,
            reading,
        };
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_2()
            .min_w_0()
            .whitespace_normal()
            .child(self.tree.as_ref().map_or_else(
                || {
                    renderer.readable(
                        0..self.source.len(),
                        Inline {
                            text: self.source.to_string(),
                            ..Default::default()
                        },
                    )
                },
                |tree| renderer.block(tree),
            ))
    }
}

fn collect_definitions(node: &Node, definitions: &mut HashMap<String, String>) {
    if let Node::Definition(definition) = node {
        definitions
            .entry(definition.identifier.clone())
            .or_insert_with(|| definition.url.clone());
    }
    if let Some(children) = node.children() {
        for child in children {
            collect_definitions(child, definitions);
        }
    }
}

struct Renderer<'a> {
    preview: &'a Preview,
    path: &'a Path,
    paper: PaperColor,
    accent: Hsla,
    task_click: TaskClick,
    image_click: ImageClick,
    reading: &'a ReadingSelection,
}

#[derive(Default)]
struct Inline {
    text: String,
    styles: Vec<(Range<usize>, HighlightStyle)>,
    links: Vec<(Range<usize>, String)>,
    spans: Vec<(Range<usize>, Range<usize>)>,
}

impl Renderer<'_> {
    fn wash(&self) -> Rgba {
        rgba(if self.paper.is_light() {
            0x2838500e
        } else {
            0xffffff0c
        })
    }

    fn outline(&self) -> Rgba {
        rgba(if self.paper.is_light() {
            0x2838502a
        } else {
            0xffffff26
        })
    }

    fn blocks(&self, children: &[Node], gap: Pixels) -> Div {
        div().flex().flex_col().gap(gap).min_w_0().children(
            children
                .iter()
                .filter(|node| !matches!(node, Node::Definition(_)))
                .map(|node| self.block(node)),
        )
    }

    fn block(&self, node: &Node) -> AnyElement {
        match node {
            Node::Root(root) => self.blocks(&root.children, px(8.)).into_any_element(),
            Node::Heading(heading) => {
                let sizes = [25., 22., 19., 17., 15., 14.];
                div()
                    .text_size(px(sizes[heading.depth.saturating_sub(1).min(5) as usize]))
                    .line_height(px(30.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(self.accent)
                    .child(self.paragraph(node, &heading.children))
                    .into_any_element()
            }
            Node::Paragraph(paragraph) => {
                if paragraph.children.len() == 1 {
                    if let Some((url, alt)) = self.image_parts(&paragraph.children[0]) {
                        if let Some(path) = local_image(self.path, url) {
                            let open = self.image_click.clone();
                            let menu = self.image_click.clone();
                            let open_path = path.clone();
                            let menu_path = path.clone();
                            let offset =
                                node.position().map_or(0, |position| position.start.offset);
                            let max_height = 164.;
                            let mut frame = div()
                                .id(("preview-image", offset))
                                .relative()
                                .w_full()
                                .max_h(px(max_height))
                                .mx_auto()
                                .min_w_0()
                                .flex_shrink_0()
                                .overflow_hidden()
                                .rounded_md()
                                .cursor_pointer();
                            if let Some(ratio) = self.preview.image_ratio(&path) {
                                frame = frame.max_w(px(max_height * ratio));
                                frame.style().aspect_ratio = Some(ratio);
                            } else {
                                frame = frame.h(px(max_height));
                            }
                            return frame
                                .child(
                                    img(path)
                                        .absolute()
                                        .inset_0()
                                        .size_full()
                                        .object_fit(ObjectFit::Contain),
                                )
                                .on_click(move |event, window, cx| {
                                    if event.standard_click() {
                                        cx.stop_propagation();
                                        open(&open_path, None, window, cx);
                                    }
                                })
                                .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                                    cx.stop_propagation();
                                    menu(&menu_path, Some(event.position), window, cx);
                                })
                                .into_any_element();
                        }
                        if !web_link(url) && alt.is_empty() {
                            return div()
                                .text_color(rgb(self.paper.muted()))
                                .child("图片")
                                .into_any_element();
                        }
                    }
                }
                self.paragraph(node, &paragraph.children)
            }
            Node::Blockquote(quote) => self
                .blocks(&quote.children, px(6.))
                .border_l_2()
                .border_color(self.accent.opacity(0.75))
                .bg(self.wash())
                .px_3()
                .py_1()
                .into_any_element(),
            Node::List(list) => div()
                .flex()
                .flex_col()
                .gap(if list.spread { px(6.) } else { px(2.) })
                .children(list.children.iter().enumerate().map(|(index, child)| {
                    self.list_item(child, list.start.map(|n| n as usize + index))
                }))
                .into_any_element(),
            Node::Code(code) => div()
                .bg(self.wash())
                .border_1()
                .border_color(self.outline())
                .rounded_md()
                .p_2()
                .font_family("Consolas")
                .text_size(px(13.))
                .line_height(px(19.))
                .whitespace_normal()
                .child(self.literal(node, &code.value))
                .into_any_element(),
            Node::ThematicBreak(_) => div().h(px(1.)).my_1().bg(self.outline()).into_any_element(),
            Node::Table(table) => div()
                .border_1()
                .border_color(self.outline())
                .rounded_md()
                .flex()
                .flex_col()
                .overflow_hidden()
                .children(
                    table
                        .children
                        .iter()
                        .enumerate()
                        .filter_map(|(index, node)| {
                            let Node::TableRow(row) = node else {
                                return None;
                            };
                            Some(
                                div()
                                    .flex()
                                    .items_start()
                                    .when(index == 0, |row| {
                                        row.bg(self.wash()).font_weight(FontWeight::SEMIBOLD)
                                    })
                                    .when(index > 0, |row| {
                                        row.border_t_1().border_color(self.outline())
                                    })
                                    .children(row.children.iter().enumerate().map(
                                        |(column, cell)| {
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .px_2()
                                                .py_1()
                                                .when(column > 0, |cell| {
                                                    cell.border_l_1().border_color(self.outline())
                                                })
                                                .when(
                                                    table.align.get(column)
                                                        == Some(&AlignKind::Center),
                                                    |cell| cell.text_center(),
                                                )
                                                .when(
                                                    table.align.get(column)
                                                        == Some(&AlignKind::Right),
                                                    |cell| cell.text_right(),
                                                )
                                                .child(self.paragraph(
                                                    cell,
                                                    cell.children().map_or(&[], Vec::as_slice),
                                                ))
                                        },
                                    )),
                            )
                        }),
                )
                .into_any_element(),
            Node::Html(html) => div()
                .font_family("Consolas")
                .text_size(px(13.))
                .child(self.literal(node, &html.value))
                .into_any_element(),
            Node::Definition(_) => div().into_any_element(),
            Node::FootnoteDefinition(note) => div()
                .flex()
                .items_start()
                .gap_2()
                .min_w_0()
                .child(div().text_color(self.accent).child(format!(
                    "[{}]",
                    note.label.as_deref().unwrap_or(&note.identifier)
                )))
                .child(self.blocks(&note.children, px(4.)).flex_1())
                .into_any_element(),
            other => {
                if let Some(children) = other.children() {
                    self.blocks(children, px(4.)).into_any_element()
                } else {
                    self.literal(node, &other.to_string())
                }
            }
        }
    }

    fn list_item(&self, node: &Node, number: Option<usize>) -> AnyElement {
        let Node::ListItem(item) = node else {
            return self.block(node);
        };
        let marker = match item.checked {
            Some(checked) => {
                let offset = item
                    .position
                    .as_ref()
                    .and_then(|pos| self.task_offset(pos.start.offset));
                let task_click = self.task_click.clone();
                let button = div()
                    .size(px(20.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .mt(px(2.))
                    .rounded_sm()
                    .child(
                        svg()
                            .path(if checked {
                                "md-checked"
                            } else {
                                "md-unchecked"
                            })
                            .size(px(16.))
                            .text_color(self.accent),
                    );
                if let Some(offset) = offset {
                    button
                        .id(("markdown-task", offset))
                        .cursor_pointer()
                        .hover(|button| button.bg(self.wash()))
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            task_click(offset, checked, window, cx);
                        })
                        .into_any_element()
                } else {
                    button.into_any_element()
                }
            }
            None => div()
                .min_w(px(16.))
                .flex_shrink_0()
                .text_color(self.accent)
                .child(number.map_or_else(|| "•".into(), |n| format!("{n}.")))
                .into_any_element(),
        };
        div()
            .flex()
            .items_start()
            .gap_1()
            .child(marker)
            .child(self.blocks(&item.children, px(3.)).flex_1())
            .into_any_element()
    }

    fn task_offset(&self, start: usize) -> Option<usize> {
        let item = self.preview.source.get(start..)?;
        let marker = item.trim_start();
        let after = marker.get(list_marker(marker)?..)?;
        let checkbox = after.trim_start();
        if matches!(checkbox.as_bytes().get(..3), Some(b"[ ]" | b"[x]" | b"[X]")) {
            Some(start + item.len() - checkbox.len())
        } else {
            None
        }
    }

    fn image_parts<'a>(&'a self, node: &'a Node) -> Option<(&'a str, &'a str)> {
        match node {
            Node::Image(image) => Some((&image.url, &image.alt)),
            Node::ImageReference(image) => self
                .preview
                .definitions
                .get(&image.identifier)
                .map(|url| (url.as_str(), image.alt.as_str())),
            _ => None,
        }
    }

    fn paragraph(&self, node: &Node, children: &[Node]) -> AnyElement {
        let mut inline = Inline::default();
        for child in children {
            self.inline(child, HighlightStyle::default(), &mut inline);
        }
        self.readable(Self::source_range(node), inline)
    }

    fn source_range(node: &Node) -> Range<usize> {
        node.position()
            .map_or(0..0, |pos| pos.start.offset..pos.end.offset)
    }

    fn literal(&self, node: &Node, value: &str) -> AnyElement {
        let source = Self::source_range(node);
        let start = self
            .preview
            .source
            .get(source.clone())
            .and_then(|raw| raw.find(value))
            .map_or(source.start, |index| source.start + index);
        self.readable(
            source,
            Inline {
                text: value.to_owned(),
                spans: vec![(0..value.len(), start..start + value.len())],
                ..Default::default()
            },
        )
    }

    fn readable(&self, source: Range<usize>, inline: Inline) -> AnyElement {
        let mut texts = self.reading.texts.borrow_mut();
        let text: SharedString = inline.text.into();
        let selection = self
            .reading
            .selected_in(texts.len(), text.len())
            .map(|range| {
                (
                    text.floor_char_boundary(range.start)..text.floor_char_boundary(range.end),
                    HighlightStyle {
                        background_color: Some(rgba(0x579dff64).into()),
                        ..Default::default()
                    },
                )
            });
        let styled = StyledText::new(text.clone())
            .with_highlights(combine_highlights(inline.styles, selection));
        let offset = source.start;
        texts.push(ReadingText {
            text,
            layout: styled.layout().clone(),
            source,
            spans: inline.spans,
        });
        if inline.links.is_empty() {
            return styled.into_any_element();
        }
        let (ranges, urls): (Vec<_>, Vec<_>) = inline.links.into_iter().unzip();
        InteractiveText::new(("markdown-links", offset), styled)
            .on_click(ranges, move |index, _, cx| {
                if let Some(url) = urls.get(index) {
                    cx.stop_propagation();
                    cx.open_url(url);
                }
            })
            .into_any_element()
    }

    fn inline(&self, node: &Node, mut style: HighlightStyle, out: &mut Inline) {
        let start = out.text.len();
        let url = match node {
            Node::Link(link) => Some(link.url.as_str()),
            Node::LinkReference(link) => self
                .preview
                .definitions
                .get(&link.identifier)
                .map(String::as_str),
            _ => self.image_parts(node).map(|(url, _)| url),
        }
        .filter(|url| web_link(url));

        match node {
            Node::Strong(_) => {
                style.font_weight = Some(FontWeight::BOLD);
                style.color = Some(self.accent);
            }
            Node::Emphasis(_) => style.font_style = Some(FontStyle::Italic),
            Node::Delete(_) => {
                style.strikethrough = Some(StrikethroughStyle {
                    thickness: px(1.),
                    color: None,
                })
            }
            Node::InlineCode(_) => {
                style.background_color = Some(self.wash().into());
                style.color = Some(self.accent);
            }
            Node::FootnoteReference(_) => style.color = Some(self.accent),
            _ => {}
        }
        if url.is_some() {
            style.color = Some(self.accent);
            style.underline = Some(UnderlineStyle {
                thickness: px(1.),
                color: None,
                wavy: false,
            });
        }

        if let Some(children) = node.children() {
            for child in children {
                self.inline(child, style, out);
            }
        } else {
            match node {
                Node::Text(text) => out.text.push_str(&text.value),
                Node::Break(_) => out.text.push('\n'),
                Node::InlineCode(code) => out.text.push_str(&code.value),
                Node::FootnoteReference(note) => {
                    out.text.push('[');
                    out.text
                        .push_str(note.label.as_deref().unwrap_or(&note.identifier));
                    out.text.push(']');
                }
                Node::Image(image) => out.text.push_str(if image.alt.is_empty() {
                    "图片"
                } else {
                    &image.alt
                }),
                Node::ImageReference(image) => out.text.push_str(if image.alt.is_empty() {
                    "图片"
                } else {
                    &image.alt
                }),
                Node::Html(html) => out.text.push_str(&html.value),
                other => out.text.push_str(&other.to_string()),
            }
            if out.text.len() > start && style != HighlightStyle::default() {
                out.styles.push((start..out.text.len(), style));
            }
            if out.text.len() > start {
                let range = Self::source_range(node);
                let rendered = start..out.text.len();
                let mapped = self
                    .preview
                    .source
                    .get(range.clone())
                    .and_then(|raw| raw.find(&out.text[rendered.clone()]))
                    .map_or(range, |index| {
                        let start = Self::source_range(node).start + index;
                        start..start + rendered.len()
                    });
                out.spans.push((rendered, mapped));
            }
        }
        if let Some(url) = url {
            if out.text.len() > start {
                out.links.push((start..out.text.len(), url.to_owned()));
            }
        }
    }
}

fn web_link(url: &str) -> bool {
    !url.chars().any(char::is_control)
        && url.split_once(':').is_some_and(|(scheme, _)| {
            ["http", "https", "mailto"]
                .iter()
                .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
        })
}

fn local_image(note: &Path, url: &str) -> Option<PathBuf> {
    if url.contains("://") || url.starts_with(['/', '\\']) {
        return None;
    }
    let path = note.parent()?.join(url.replace("%20", " "));
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    if matches!(
        extension.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp"
    ) && path.is_file()
    {
        Some(path)
    } else {
        None
    }
}
