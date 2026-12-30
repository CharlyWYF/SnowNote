use super::*;
use gpui::prelude::FluentBuilder;
impl Panel {
    pub fn layout(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        self.layout_generation = self.layout_generation.wrapping_add(1);
        if self.layout_pending {
            return;
        }
        self.layout_pending = true;
        cx.spawn(async move |weak, cx| {
            let Ok((note, window_ref, folded, animated, hover_expansion, generation)) = weak
                .update(cx, |panel, _| {
                    panel.layout_pending = false;
                    (
                        panel.note.clone(),
                        panel.win,
                        panel.folded,
                        std::mem::take(&mut panel.animate_layout),
                        std::mem::take(&mut panel.hover_expansion),
                        panel.layout_generation,
                    )
                })
            else {
                return;
            };
            // Native frame changes can synchronously re-enter the GPUI resize callback.
            let placement = platform::placement(&note, window_ref, folded);
            let start = platform::rect(window_ref);
            if animated && platform::animations_enabled() {
                let duration = if folded {
                    design::DOCK_CLOSE_DURATION
                } else {
                    design::DOCK_OPEN_DURATION
                };
                let start_time = Instant::now();
                loop {
                    let elapsed =
                        (start_time.elapsed().as_secs_f32() / duration.as_secs_f32()).min(1.);
                    if elapsed >= 1. {
                        break;
                    }
                    let surface = placement.apply(&note, window_ref, folded, start, elapsed);
                    if !weak
                        .update(cx, |panel, cx| {
                            if panel.layout_generation != generation {
                                return false;
                            }
                            panel.set_dock_surface(surface, false, cx);
                            true
                        })
                        .unwrap_or(false)
                    {
                        return;
                    }
                    Timer::after(design::DOCK_FRAME_INTERVAL).await;
                    if !weak
                        .update(cx, |panel, _| panel.layout_generation == generation)
                        .unwrap_or(false)
                    {
                        return;
                    }
                }
            }
            let surface = placement.apply(&note, window_ref, folded, start, 1.);
            if weak
                .update(cx, |panel, cx| {
                    if panel.layout_generation != generation {
                        return false;
                    }
                    panel.set_dock_surface(surface, folded, cx);
                    std::mem::take(&mut panel.focus_after_layout)
                })
                .unwrap_or(false)
            {
                send(Command::Focus(note.id));
            }
            if hover_expansion && platform::pointer_is_outside(window_ref) {
                send(Command::PointerLeft(note.id));
            }
        })
        .detach();
    }
    pub(super) fn set_dock_surface(
        &mut self,
        surface: Option<Bounds<Pixels>>,
        settled: bool,
        cx: &mut Context<Self>,
    ) {
        if self.dock_surface != surface || self.dock_settled != settled {
            self.dock_surface = surface;
            self.dock_settled = settled;
            cx.notify();
        }
    }

    pub fn fold(&mut self, cx: &mut Context<Self>) {
        if self.note.edge != 0 && !self.folded {
            platform::hide_tooltip(self.win);
            self.animate_layout = !self.folded;
            self.hover = false;
            self.alpha = 0.;
            self.fade = None;
            self.icon_hover = None;
            self.icon_motion = None;
            self.close_file_menu(cx);
            self.set_color_picker_open(false, cx);
            self.palette_transition = None;
            self.commit_rename(true, cx);
            self.folded = true;
            self.text_menu = None;
            self.link_input = None;
            self.link_error = None;
            self.layout(cx)
        }
    }
    pub fn unfold(&mut self, from_hover: bool, cx: &mut Context<Self>) {
        self.animate_layout = self.folded;
        self.hover_expansion = self.folded && from_hover;
        self.folded = false;
        if from_hover {
            self.reveal_toolbar(cx);
        }
        self.layout(cx)
    }
    pub(super) fn reveal_toolbar(&mut self, cx: &mut Context<Self>) {
        self.fade = None;
        self.hover = true;
        self.alpha = 1.;
        cx.notify();
    }
    pub fn fade_to(&mut self, hover: bool, cx: &mut Context<Self>) {
        if self.hover == hover {
            return;
        }
        self.hover = hover;
        if !hover {
            self.close_file_menu(cx);
        }
        let from = self.alpha;
        let target = if hover { 1. } else { 0. };
        self.fade = Some(cx.spawn(async move |weak, cx| {
            for step in 1..=7 {
                Timer::after(Duration::from_millis(16)).await;
                if weak
                    .update(cx, |v, cx| {
                        v.alpha = from + (target - from) * (step as f32 / 7.);
                        cx.notify()
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }
    pub(super) fn hover_icon(
        &mut self,
        key: &'static str,
        label: &'static str,
        inside: bool,
        cx: &mut Context<Self>,
    ) {
        if !inside {
            if self.icon_hover.is_some_and(|(hovered, _)| hovered == key) {
                self.icon_hover = None;
                self.icon_motion = None;
                platform::hide_tooltip(self.win);
                cx.notify();
            }
            return;
        }
        if self.icon_hover.is_some_and(|(hovered, _)| hovered == key) {
            return;
        }
        platform::show_tooltip(self.win, label, Surface::for_paper(self.note.paper));
        self.icon_motion = None;
        if !platform::animations_enabled() {
            self.icon_hover = Some((key, icons::LAST_HOVER_FRAME));
        } else {
            self.icon_hover = Some((key, 1));
            self.icon_motion = Some(cx.spawn(async move |weak, cx| {
                let started = Instant::now();
                let duration = if key == "open" { 300. } else { 250. };
                loop {
                    Timer::after(Duration::from_millis(16)).await;
                    let elapsed = started.elapsed().as_secs_f32() * 1000.;
                    let frame = 1
                        + ((icons::LAST_HOVER_FRAME - 1) as f32 * (elapsed / duration).min(1.))
                            .round() as usize;
                    if weak
                        .update(cx, |panel, cx| {
                            panel.icon_hover = Some((key, frame));
                            cx.notify();
                        })
                        .is_err()
                        || frame >= icons::LAST_HOVER_FRAME
                    {
                        break;
                    }
                }
            }));
        }
        cx.notify();
    }
    pub(super) fn button(
        &self,
        key: &'static str,
        icon: &'static str,
        active: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = self.note.id;
        let frame = self
            .icon_hover
            .filter(|(hovered, _)| *hovered == key)
            .map_or(0, |(_, index)| index);
        let hovered = frame != 0;
        let label = match key {
            "new" => "new",
            "open" => "open",
            "save" => "export",
            "location" => "打开文件位置",
            "pin" => "pin",
            _ => "close",
        };
        let paper = self.note.paper;
        let file_action = matches!(key, "new" | "open" | "save" | "location");
        let color = rgb(match (key, hovered, active) {
            ("close", false, _) => paper.accent_color(design::DANGER),
            ("close", true, _) => paper.accent_color(design::DANGER_HOVER),
            (_, true, _) => paper.accent_color(design::INTERACTION_BLUE),
            (_, false, true) => paper.accent_color(Accent::Yellow.rgb()),
            _ => design::toolbar_icon_color(paper),
        });
        design::icon_button(
            key,
            px(if file_action {
                36.
            } else {
                design::TOOLBAR_BUTTON
            }),
            px(design::TOOLBAR_ICON),
            format!("{icon}/{frame}"),
            color,
        )
        .flex_shrink_0()
        .opacity(self.alpha)
        .map(|button| {
            if file_action {
                let surface = Surface::for_paper(paper);
                button
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(surface.border))
                    .bg(rgb(if hovered {
                        surface.hover
                    } else {
                        surface.background
                    }))
            } else {
                button
            }
        })
        .on_hover(cx.listener(move |panel, inside: &bool, _, cx| {
            if !file_action || panel.file_menu != FileMenu::Closed {
                panel.hover_icon(key, label, *inside, cx);
            }
        }))
        .on_click(cx.listener(move |v, _, _, cx| {
            if file_action && v.file_menu == FileMenu::Closed {
                return;
            }
            platform::hide_tooltip(v.win);
            v.close_file_menu(cx);
            match key {
                "new" => send(Command::New),
                "open" => send(Command::Open),
                "save" => send(Command::SaveAs(id)),
                "location" => send(Command::RevealFileLocation(id)),
                "pin" => {
                    v.note.pin = !v.note.pin;
                    send(Command::Layout(id))
                }
                _ => send(Command::Close(id)),
            }
        }))
    }
}
