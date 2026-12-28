use super::*;
use std::rc::Rc;

impl Panel {
    pub(super) fn editor_body(
        &self,
        layout: Option<Rc<rich::EditorLayout>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let editor = self.editor.clone();
        let focus = editor.read(cx).focus_handle();
        let paper = self.note.paper;
        let scroll = editor.read(cx).scroll_handle();
        let scroll_viewport = scroll.bounds();
        let scroll_offset = scroll.offset();
        let content_top = scroll_viewport.top() + scroll_offset.y;
        let cull_images = scroll_viewport.size.height > px(0.);

        let mut body = div()
            .id("rich-editor")
            .absolute()
            .inset_0()
            .track_focus(&focus)
            .cursor_text()
            .on_key_down({
                let editor = editor.clone();
                move |event: &KeyDownEvent, window, cx| {
                    editor.update(cx, |editor, cx| editor.on_key_down(event, window, cx));
                }
            })
            .on_mouse_down(MouseButton::Left, {
                let editor = editor.clone();
                move |event: &MouseDownEvent, window, cx| {
                    editor.update(cx, |editor, cx| editor.on_mouse_down(event, window, cx));
                }
            })
            .on_mouse_move({
                let editor = editor.clone();
                move |event: &MouseMoveEvent, window, cx| {
                    editor.update(cx, |editor, cx| editor.on_mouse_move(event, window, cx));
                }
            })
            .on_mouse_up(MouseButton::Left, {
                let editor = editor.clone();
                move |_: &MouseUpEvent, window, cx| {
                    editor.update(cx, |editor, cx| editor.on_mouse_up(window, cx));
                }
            })
            .on_mouse_up_out(MouseButton::Left, {
                let editor = editor.clone();
                move |_: &MouseUpEvent, window, cx| {
                    editor.update(cx, |editor, cx| editor.on_mouse_up(window, cx));
                }
            })
            .on_hover({
                let editor = editor.clone();
                move |inside: &bool, _, cx| {
                    if !*inside {
                        editor.update(cx, |editor, cx| editor.clear_checkbox_hover(cx));
                    }
                }
            })
            .child(rich::editor_canvas(self.editor.clone()));

        if let Some(layout) = layout {
            for image in layout.images() {
                if cull_images {
                    let top = content_top + image.top;
                    if top + image.height < scroll_viewport.top() || top > scroll_viewport.bottom()
                    {
                        continue;
                    }
                }
                let image_element = if let Some(path) = image.path.clone() {
                    let open = path.clone();
                    let menu_path = path.clone();
                    div()
                        .id(("editor-image", image.block))
                        .absolute()
                        .left(image.x)
                        .top(image.top)
                        .w(image.width)
                        .h(image.height)
                        .overflow_hidden()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |event: &ClickEvent, _, _| {
                            if event.standard_click() {
                                send(Command::OpenImage(open.clone()));
                            }
                        })
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |panel, event: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                panel.open_image_menu(&menu_path, event.position, window, cx);
                            }),
                        )
                        .child(img(path).size_full().object_fit(ObjectFit::Contain))
                        .into_any_element()
                } else {
                    div()
                        .id(("missing-image", image.block))
                        .absolute()
                        .left(image.x)
                        .top(image.top)
                        .w(image.width)
                        .h(image.height)
                        .flex()
                        .items_center()
                        .justify_center()
                        .overflow_hidden()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgba(if paper.is_light() {
                            0x25283125
                        } else {
                            0xffffff20
                        }))
                        .text_size(px(12.))
                        .text_color(design::placeholder_color(paper))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(format!("图片不可用：{}", image.src))
                        .into_any_element()
                };
                body = body.child(image_element);
            }
        }

        body.into_any_element()
    }
}
