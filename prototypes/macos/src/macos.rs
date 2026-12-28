#[path = "../../../src/platform/macos/dock.rs"]
mod dock;
use dock::{Edge, place, snap};
use gpui::{prelude::*, *};
use objc2::{MainThreadMarker, rc::Retained, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSEvent, NSFloatingWindowLevel, NSMenu,
    NSNormalWindowLevel, NSStatusBar, NSStatusItem, NSView, NSWindow,
};
use objc2_foundation::{NSPoint, NSRect, ns_string};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::time::Duration;

fn appkit(window: &Window) -> Retained<NSWindow> {
    let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(window).unwrap().as_raw()
    else {
        unreachable!()
    };
    // GPUI lends its NSView for the lifetime of the handle. Resolve it on
    // the main thread and keep only the retained window, never the raw view.
    MainThreadMarker::new().unwrap();
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    view.window().expect("GPUI view attached")
}

fn status_menu(window: &NSWindow, mtm: MainThreadMarker) -> Retained<NSStatusItem> {
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(-1.);
    item.button(mtm).unwrap().setTitle(ns_string!("❄︎ Snow"));
    let menu = NSMenu::new(mtm);
    let show = unsafe {
        menu.addItemWithTitle_action_keyEquivalent(
            ns_string!("显示 SnowNote"),
            Some(sel!(makeKeyAndOrderFront:)),
            ns_string!(""),
        )
    };
    // The note owns both the menu and the target window. Each selector
    // accepts the menu's sender parameter.
    unsafe {
        show.setTarget(Some(window));
        menu.addItemWithTitle_action_keyEquivalent(
            ns_string!("退出原型"),
            Some(sel!(terminate:)),
            ns_string!("q"),
        );
    }
    item.setMenu(Some(&menu));
    item
}

struct Note {
    _status: Retained<NSStatusItem>,
    win: Retained<NSWindow>,
    docked: Option<(Edge, NSRect)>,
    folded: bool,
    pinned: bool,
    dragging: bool,
    hover_task: Option<Task<()>>,
    last_render: Option<(bool, Size<Pixels>)>,
}

impl Note {
    fn layout(&mut self, folded: bool, cx: &mut Context<Self>) {
        let Some((edge, original)) = self.docked else {
            return;
        };
        let Some(screen) = self.win.screen() else {
            return;
        };
        let frame = place(original, screen.visibleFrame(), edge, folded);
        self.folded = folded;
        // Let GPUI release its app borrow before AppKit synchronously
        // calls back into GPUI to resize the Metal drawable and viewport.
        let win = self.win.clone();
        cx.spawn(async move |_, _| {
            win.setFrame_display(frame, true);
        })
        .detach();
        cx.notify();
    }

    // Resize outside GPUI mouse dispatch so synchronous AppKit resize
    // callbacks can update the GPUI viewport even when the window isn't key.
    fn watch_hover(&mut self, cx: &mut Context<Self>) {
        let win = self.win.clone();
        let mut inside = dock::contains(win.frame(), NSEvent::mouseLocation());
        self.hover_task = Some(cx.spawn(async move |weak, cx| {
            loop {
                Timer::after(Duration::from_millis(40)).await;
                let now_inside = dock::contains(win.frame(), NSEvent::mouseLocation());
                if now_inside == inside {
                    continue;
                }
                inside = now_inside;
                if weak
                    .update(cx, |note, cx| {
                        if note.folded == inside {
                            note.layout(!inside, cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    fn drag(&mut self, cx: &mut Context<Self>) {
        if self.dragging || self.folded {
            return;
        }
        self.hover_task = None;
        self.docked = None;
        self.dragging = true;
        let start = NSEvent::mouseLocation();
        let origin = self.win.frame().origin;
        cx.spawn(async move |weak, cx| {
            loop {
                Timer::after(Duration::from_millis(12)).await;
                let active = weak.update(cx, |note, cx| {
                    let p = NSEvent::mouseLocation();
                    note.win.setFrameOrigin(NSPoint::new(
                        origin.x + p.x - start.x,
                        origin.y + p.y - start.y,
                    ));
                    if NSEvent::pressedMouseButtons() & 1 != 0 {
                        return true;
                    }
                    note.dragging = false;
                    let frame = note.win.frame();
                    if let Some(screen) = note.win.screen()
                        && let Some(edge) = snap(frame, screen.visibleFrame())
                    {
                        note.docked = Some((edge, frame));
                        note.layout(true, cx);
                        note.watch_hover(cx);
                    }
                    cx.notify();
                    false
                });
                if !matches!(active, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }
}

impl Render for Note {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.last_render = Some((self.folded, window.viewport_size()));
        let root = div()
            .id("paper")
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0xffefb8))
            .text_color(rgb(0x42351c))
            .rounded_lg()
            .overflow_hidden();
        if self.folded {
            return root.justify_center().items_center().child("✳");
        }
        root.p_4()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .child(
                        div()
                            .flex_1()
                            .cursor_move()
                            .child("❄︎  SnowNote   ·   拖动此处")
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|note, _, _, cx| note.drag(cx)),
                            ),
                    )
                    .child(
                        div()
                            .id("pin")
                            .cursor_pointer()
                            .rounded_md()
                            .px_2()
                            .py_1()
                            .bg(rgb(if self.pinned { 0xf5cf65 } else { 0xf8e4a6 }))
                            .child(if self.pinned { "已置顶" } else { "置顶" })
                            .on_click(cx.listener(|note, _, _, cx| {
                                note.pinned = !note.pinned;
                                note.win.setLevel(if note.pinned {
                                    NSFloatingWindowLevel
                                } else {
                                    NSNormalWindowLevel
                                });
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("quit")
                            .cursor_pointer()
                            .px_1()
                            .child("×")
                            .on_click(|_, _, cx| cx.quit()),
                    ),
            )
            .child(div().h_px().bg(rgb(0xe3cd8c)))
            .child(div().text_xl().child("试试贴边收起"))
            .child(
                div()
                    .text_sm()
                    .child("拖动顶部到屏幕左侧、右侧或上方。松开后，将鼠标移到窄条上展开。"),
            )
            .child(div().flex_1())
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(0x786434))
                    .child(if self.docked.is_some() {
                        "已贴边  ·  拖离边缘即可解除"
                    } else {
                        "macOS  /  Phase 0   ·   仅演示窗口交互"
                    }),
            )
    }
}

pub(crate) fn run() {
    Application::new().run(|cx| {
        let mtm = MainThreadMarker::new().unwrap();
        NSApplication::sharedApplication(mtm)
            .setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        let bounds = Bounds::centered(None, size(px(332.), px(232.)), cx);
        let testing = std::env::args().any(|a| a == "--smoke");
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                focus: !testing,
                titlebar: None,
                is_movable: false,
                is_resizable: false,
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            },
            move |window, cx| {
                let win = appkit(window);
                let status = status_menu(&win, mtm);
                cx.new(|cx| {
                    if testing {
                        smoke(cx);
                    }
                    Note {
                        win,
                        _status: status,
                        docked: None,
                        dragging: false,
                        hover_task: None,
                        last_render: None,
                        pinned: false,
                        folded: false,
                    }
                })
            },
        )
        .unwrap();
        if !testing {
            cx.activate(true);
        }
    });
}

fn smoke(cx: &mut Context<Note>) {
    cx.spawn(async move |weak, cx| {
        Timer::after(Duration::from_millis(600)).await;
        let initial = weak
            .update(cx, |note, _| {
                assert!(note.win.isVisible());
                assert!(note._status.isVisible());
                assert!(!note.win.isOpaque());
                note.win.setLevel(NSFloatingWindowLevel);
                assert_eq!(note.win.level(), NSFloatingWindowLevel);
                note.win.setLevel(NSNormalWindowLevel);
                assert_eq!(note.win.level(), NSNormalWindowLevel);
                println!("Visible transparent window, status item and level changes OK");
                note.win.frame()
            })
            .unwrap();
        for edge in [Edge::Left, Edge::Right, Edge::Top] {
            for folded in [true, false] {
                weak.update(cx, |note, cx| {
                    note.docked = Some((edge, initial));
                    note.last_render = None;
                    note.layout(folded, cx);
                })
                .unwrap();
                Timer::after(Duration::from_millis(250)).await;
                weak.update(cx, |note, _| {
                    let actual = note.win.frame();
                    let expected = place(
                        initial,
                        note.win.screen().unwrap().visibleFrame(),
                        edge,
                        folded,
                    );
                    println!("{edge:?} folded={folded}: {actual:?}");
                    assert_eq!(actual, expected);
                    let frame = note.win.frame();
                    let expected = size(px(frame.size.width as f32), px(frame.size.height as f32));
                    println!(
                        "key={} rendered={:?}",
                        note.win.isKeyWindow(),
                        note.last_render
                    );
                    assert_eq!(note.last_render, Some((folded, expected)));
                })
                .unwrap();
            }
        }
        weak.update(cx, |_, cx| {
            println!("SMOKE PASS");
            cx.quit();
        })
        .unwrap();
    })
    .detach();
}
