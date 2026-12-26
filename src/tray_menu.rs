use crate::{APP_NAME, Command, native, storage::Accent};
use gpui::prelude::FluentBuilder;
use gpui::*;

#[derive(Clone, Copy)]
enum Page {
    Main,
    Notes,
    Accent,
}

pub struct TrayMenu {
    notes: Vec<(u64, String)>,
    accent: Accent,
    page: Page,
    focus: FocusHandle,
    was_active: bool,
    anchor: (i32, i32),
}

impl TrayMenu {
    pub const WIDTH: f32 = 268.;
    const ROW_HEIGHT: f32 = 37.;
    const GAP: f32 = 4.;
    const PADDING: f32 = 8.;
    const HEADER_HEIGHT: f32 = 32.;
    const SEPARATOR_HEIGHT: f32 = 1.;
    const BORDER: f32 = 1.;
    // Leave two logical pixels for client-area rounding at fractional DPI.
    const FRAME_HEIGHT: f32 =
        Self::HEADER_HEIGHT + Self::GAP + 2. * (Self::PADDING + Self::BORDER) + 2.;
    pub const MAIN_HEIGHT: f32 =
        Self::FRAME_HEIGHT + 5. * Self::ROW_HEIGHT + 2. * Self::SEPARATOR_HEIGHT + 10. * Self::GAP;

    pub fn new(
        notes: Vec<(u64, String)>,
        accent: Accent,
        anchor: (i32, i32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_window_activation(window, |menu, window, _| {
            if window.is_window_active() {
                menu.was_active = true;
            } else if menu.was_active && native::foreground_is_outside(native::hwnd(window)) {
                window.remove_window();
            }
        })
        .detach();
        Self {
            notes,
            accent,
            page: Page::Main,
            focus: cx.focus_handle(),
            was_active: window.is_window_active(),
            anchor,
        }
    }

    pub fn focus(&self, window: &mut Window) {
        self.focus.focus(window);
    }

    fn set_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.page = page;
        let height = self.page_height();
        let (x, y) = self.anchor;
        let hwnd = native::hwnd(window);
        // Let the click handler finish before SetWindowPos sends WM_SIZE
        // back into GPUI.
        cx.spawn(async move |_, _| {
            native::resize_tray_menu(hwnd, x, y, Self::WIDTH, height);
        })
        .detach();
        cx.notify();
    }

    fn page_height(&self) -> f32 {
        match self.page {
            Page::Main => Self::MAIN_HEIGHT,
            Page::Notes if self.notes.is_empty() => Self::FRAME_HEIGHT + 49.,
            Page::Notes => Self::list_height(self.notes.len()),
            Page::Accent => Self::list_height(Accent::PALETTE.len()),
        }
    }

    fn list_height(rows: usize) -> f32 {
        Self::FRAME_HEIGHT
            + rows as f32 * Self::ROW_HEIGHT
            + rows.saturating_sub(1) as f32 * Self::GAP
    }

    fn swatch(color: Accent) -> Div {
        div().size(px(12.)).rounded_full().bg(rgb(color.rgb()))
    }

    fn row(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        marker: impl IntoElement,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .flex()
            .items_center()
            .gap_3()
            .h(px(Self::ROW_HEIGHT))
            .flex_shrink_0()
            .px_3()
            .rounded(px(7.))
            .cursor_pointer()
            .hover(|row| row.bg(rgb(0x343a47)))
            .child(
                div()
                    .size(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(marker),
            )
            .child(div().flex_1().min_w_0().truncate().child(label.into()))
    }

    fn icon(name: &'static str, color: u32) -> Svg {
        svg().path(name).size(px(17.)).text_color(rgb(color))
    }

    fn command(
        id: &'static str,
        label: &'static str,
        icon: &'static str,
        command: Command,
    ) -> impl IntoElement {
        Self::row(id, label, Self::icon(icon, 0xcbd8f2)).on_click(move |_, window, _| {
            window.remove_window();
            native::send(command.clone());
        })
    }
}

impl Render for TrayMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let separator = || {
            div()
                .mx_2()
                .my(px(Self::GAP))
                .h(px(Self::SEPARATOR_HEIGHT))
                .flex_shrink_0()
                .bg(rgba(0xffffff19))
        };
        let chevron = || div().text_color(rgb(0x9ba8bf)).text_sm().child("›");
        let heading = match self.page {
            Page::Main => APP_NAME,
            Page::Notes => "便签列表",
            Page::Accent => "强调色",
        };
        let mut body = div()
            .id("tray-menu-body")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .when(
                window.viewport_size().height < px(self.page_height() - 2.),
                |body| body.overflow_y_scroll(),
            )
            .gap(px(Self::GAP));
        match self.page {
            Page::Main => {
                body = body
                    .child(Self::command("new", "新建便签", "tray-new", Command::New))
                    .child(Self::command(
                        "open",
                        "打开 TXT…",
                        "tray-open",
                        Command::Open,
                    ))
                    .child(separator())
                    .child(
                        Self::row("notes", "便签列表", Self::icon("tray-note", 0xcbd8f2))
                            .child(chevron())
                            .on_click(cx.listener(|menu, _, window, cx| {
                                menu.set_page(Page::Notes, window, cx);
                            })),
                    )
                    .child(
                        Self::row("accents", "强调色", Self::swatch(self.accent))
                            .child(chevron())
                            .on_click(cx.listener(|menu, _, window, cx| {
                                menu.set_page(Page::Accent, window, cx);
                            })),
                    )
                    .child(separator())
                    .child(Self::command(
                        "quit",
                        "退出 SnowNote",
                        "tray-quit",
                        Command::Quit,
                    ));
            }
            Page::Notes if self.notes.is_empty() => {
                body = body.child(
                    div()
                        .h(px(49.))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .px_3()
                        .text_color(rgb(0xaeb8c8))
                        .child("暂无打开的便签"),
                );
            }
            Page::Notes => {
                body = body.children(self.notes.iter().map(|(id, title)| {
                    let id = *id;
                    Self::row(
                        ("note", id),
                        title.clone(),
                        Self::icon("tray-note", 0xcbd8f2),
                    )
                    .on_click(move |_, window, _| {
                        window.remove_window();
                        native::send(Command::Show(id));
                    })
                }));
            }
            Page::Accent => {
                body = body.children(Accent::PALETTE.into_iter().map(|(color, label, _)| {
                    let mut row = Self::row(label, label, Self::swatch(color));
                    if color == self.accent {
                        row = row.child(div().text_color(rgb(0xa7c7ff)).child("✓"));
                    }
                    row.on_click(move |_, window, _| {
                        window.remove_window();
                        native::send(Command::Accent(color));
                    })
                }));
            }
        }

        div()
            .id("tray-menu")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|menu, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    if matches!(menu.page, Page::Main) {
                        window.remove_window();
                    } else {
                        menu.set_page(Page::Main, window, cx);
                    }
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .gap(px(Self::GAP))
            .p(px(Self::PADDING))
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(0x424958))
            .bg(rgb(0x22262f))
            .text_color(rgb(0xf0f2f7))
            .text_size(px(14.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .h(px(Self::HEADER_HEIGHT))
                    .flex_shrink_0()
                    .px_2()
                    .when(!matches!(self.page, Page::Main), |header| {
                        header.child(
                            div()
                                .id("menu-back")
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(25.))
                                .rounded_md()
                                .cursor_pointer()
                                .hover(|button| button.bg(rgb(0x343a47)))
                                .child("‹")
                                .on_click(cx.listener(|menu, _, window, cx| {
                                    menu.set_page(Page::Main, window, cx);
                                })),
                        )
                    })
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(heading)),
            )
            .child(body)
    }
}
