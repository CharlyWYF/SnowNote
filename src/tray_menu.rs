use crate::{
    APP_NAME, Command,
    design::{self, Surface},
    platform,
    storage::Accent,
};
use gpui::prelude::FluentBuilder;
use gpui::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Main,
    Notes,
    Accent,
}

pub struct TrayMenu {
    notes: Vec<(u64, String)>,
    accent: Accent,
    page: Page,
    columns: Option<platform::TrayColumns>,
    focus: FocusHandle,
    was_active: bool,
}

impl TrayMenu {
    pub const WIDTH: f32 = 161.;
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_window_activation(window, |menu, window, _| {
            if window.is_window_active() {
                menu.was_active = true;
            } else if menu.was_active
                && platform::foreground_is_outside(platform::window_ref(window))
            {
                window.remove_window();
            }
        })
        .detach();
        Self {
            notes,
            accent,
            page: Page::Main,
            columns: None,
            focus: cx.focus_handle(),
            was_active: window.is_window_active(),
        }
    }

    pub fn focus(&self, window: &mut Window) {
        self.focus.focus(window);
    }

    pub fn max_submenu_height(&self) -> f32 {
        self.page_height(Page::Notes)
            .max(self.page_height(Page::Accent))
    }

    pub fn set_columns(&mut self, columns: platform::TrayColumns, cx: &mut Context<Self>) {
        self.columns = Some(columns);
        cx.notify();
    }

    fn set_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if self.page == page {
            return;
        }
        let Some(columns) = self.columns else {
            return;
        };
        self.page = page;
        let submenu = (page != Page::Main).then(|| self.page_height(page));
        let window_ref = platform::window_ref(window);
        let weak = cx.weak_entity();
        // Commit the hit region just before the frame that paints the submenu.
        window.on_next_frame(move |_, cx| {
            if weak
                .update(cx, |menu, _| menu.page == page)
                .unwrap_or(false)
            {
                platform::clip_tray_menu(window_ref, columns, submenu);
            }
        });
        cx.notify();
    }

    fn page_height(&self, page: Page) -> f32 {
        match page {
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
        surface: Surface,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .flex()
            .items_center()
            .gap_2()
            .h(px(Self::ROW_HEIGHT))
            .flex_shrink_0()
            .px_2()
            .rounded(px(design::CONTROL_RADIUS))
            .cursor_pointer()
            .hover(move |row| row.bg(rgb(surface.hover)))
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
        surface: Surface,
    ) -> impl IntoElement {
        Self::row(id, label, Self::icon(icon, surface.muted), surface).on_click(
            move |_, window, _| {
                window.remove_window();
                platform::send(command.clone());
            },
        )
    }
    fn page_panel(
        &self,
        page: Page,
        width: Pixels,
        height: Pixels,
        surface: Surface,
        cx: &mut Context<Self>,
    ) -> Div {
        let separator = || {
            div()
                .mx_2()
                .my(px(Self::GAP))
                .h(px(Self::SEPARATOR_HEIGHT))
                .flex_shrink_0()
                .bg(rgb(surface.border))
        };
        let chevron = || {
            div().text_color(rgb(surface.muted)).text_sm().child(
                if self.columns.is_some_and(|columns| columns.submenu_left) {
                    "‹"
                } else {
                    "›"
                },
            )
        };
        let heading = match page {
            Page::Main => APP_NAME,
            Page::Notes => "便签列表",
            Page::Accent => "强调色",
        };
        let mut body = div()
            .id(("tray-menu-body", page as usize))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .when(height < px(self.page_height(page) - 2.), |body| {
                body.overflow_y_scroll()
            })
            .gap(px(Self::GAP));
        match page {
            Page::Main => {
                body = body
                    .child(Self::command(
                        "new",
                        "新建便签",
                        "tray-new",
                        Command::New,
                        surface,
                    ))
                    .child(Self::command(
                        "open",
                        "打开 TXT…",
                        "tray-open",
                        Command::Open,
                        surface,
                    ))
                    .child(separator())
                    .child(
                        Self::row(
                            "notes",
                            "便签列表",
                            Self::icon("tray-note", surface.muted),
                            surface,
                        )
                        .when(self.page == Page::Notes, |row| row.bg(rgb(surface.hover)))
                        .child(chevron())
                        .on_hover(cx.listener(|menu, hovered: &bool, window, cx| {
                            if *hovered {
                                menu.set_page(Page::Notes, window, cx);
                            }
                        }))
                        .on_click(cx.listener(|menu, _, window, cx| {
                            menu.set_page(Page::Notes, window, cx);
                        })),
                    )
                    .child(
                        Self::row("accents", "强调色", Self::swatch(self.accent), surface)
                            .when(self.page == Page::Accent, |row| row.bg(rgb(surface.hover)))
                            .child(chevron())
                            .on_hover(cx.listener(|menu, hovered: &bool, window, cx| {
                                if *hovered {
                                    menu.set_page(Page::Accent, window, cx);
                                }
                            }))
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
                        surface,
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
                        .text_color(rgb(surface.muted))
                        .child("暂无打开的便签"),
                );
            }
            Page::Notes => {
                body = body.children(self.notes.iter().map(|(id, title)| {
                    let id = *id;
                    Self::row(
                        ("note", id),
                        title.clone(),
                        Self::icon("tray-note", surface.muted),
                        surface,
                    )
                    .on_click(move |_, window, _| {
                        window.remove_window();
                        platform::send(Command::Show(id));
                    })
                }));
            }
            Page::Accent => {
                body = body.children(Accent::PALETTE.into_iter().map(|(color, label, _)| {
                    let mut row = Self::row(label, label, Self::swatch(color), surface);
                    if color == self.accent {
                        row = row.child(div().text_color(rgb(surface.accent)).child("✓"));
                    }
                    row.on_click(move |_, window, _| {
                        window.remove_window();
                        platform::send(Command::Accent(color));
                    })
                }));
            }
        }

        div()
            .w(width)
            .h(height)
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(Self::GAP))
            .p(px(Self::PADDING))
            .rounded(px(design::POPUP_RADIUS))
            .border_1()
            .border_color(rgb(surface.border))
            .bg(rgb(surface.background))
            .text_color(rgb(surface.foreground))
            .text_size(px(14.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .h(px(Self::HEADER_HEIGHT))
                    .flex_shrink_0()
                    .px_2()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(heading)),
            )
            .child(body)
    }
}

impl Render for TrayMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let surface = Surface::for_appearance(window.appearance());
        let columns = self.columns.unwrap_or(platform::TrayColumns {
            main_width: Self::WIDTH,
            main_height: Self::MAIN_HEIGHT,
            ..Default::default()
        });
        let main = self
            .page_panel(
                Page::Main,
                px(columns.main_width).min(viewport.width),
                px(columns.main_height).min(viewport.height),
                surface,
                cx,
            )
            .mt(px(columns.main_top));
        let submenu = (self.page != Page::Main && columns.submenu_width > 0.).then(|| {
            self.page_panel(
                self.page,
                px(columns.submenu_width),
                px(self.page_height(self.page)).min(viewport.height),
                surface,
                cx,
            )
        });
        let row = div()
            .id("tray-menu")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|menu, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "escape" if menu.page == Page::Main => window.remove_window(),
                    "escape" | "left" if menu.page != Page::Main => {
                        menu.set_page(Page::Main, window, cx)
                    }
                    _ => {}
                }
            }))
            .size_full()
            .flex()
            .items_start();
        if columns.submenu_left {
            row.children(submenu).child(main)
        } else {
            row.child(main).children(submenu)
        }
    }
}
