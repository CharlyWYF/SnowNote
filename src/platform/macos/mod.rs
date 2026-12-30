mod animation;
mod dock;
mod menu;
mod pasteboard;
use crate::{Command, design::Surface, storage::Note};
use dock::{Edge, place, snap};
use gpui::*;
pub use menu::*;
use objc2::{MainThreadMarker, Message, rc::Retained, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSEvent, NSFloatingWindowLevel, NSMenu,
    NSNormalWindowLevel, NSStatusBar, NSStatusItem, NSView, NSWindow,
};
use objc2_foundation::{NSPoint, NSRect, ns_string};
use objc2_foundation::{NSSize, NSString};
pub use pasteboard::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::time::Duration;
use std::{cell::RefCell, collections::HashMap, path::PathBuf};

fn gpui_view(window: &Window) -> Retained<NSView> {
    let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(window).unwrap().as_raw()
    else {
        unreachable!()
    };
    // GPUI lends its NSView for the lifetime of the handle. Resolve it on
    // the main thread and retain the NSView before releasing the borrow.
    MainThreadMarker::new().unwrap();
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    view.retain()
}

pub fn redraw(window: &Window) {
    gpui_view(window).setNeedsDisplay(true);
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub struct WindowRef(usize);
struct Native {
    win: Retained<NSWindow>,
    id: u64,
    folded: bool,
    watching: bool,
    expanded_edge: Option<Edge>,
    inside: bool,
    revealed: bool,
    moving: bool,
    animating: bool,
}
thread_local! {
    static WINDOWS: RefCell<HashMap<WindowRef,Native>> = RefCell::new(HashMap::new());
    static BUS: RefCell<Option<async_channel::Sender<Command>>> = const {RefCell::new(None)};
}

pub fn send(cmd: Command) {
    BUS.with_borrow(|tx| {
        if let Some(tx) = tx {
            let _ = tx.try_send(cmd);
        }
    });
}
pub fn window_ref(window: &Window) -> WindowRef {
    let win = gpui_view(window).window().expect("GPUI view attached");
    let key = WindowRef(Retained::as_ptr(&win) as usize);
    WINDOWS.with_borrow_mut(|map| {
        map.entry(key).or_insert_with(|| Native {
            win,
            id: 0,
            folded: false,
            watching: false,
            expanded_edge: None,
            inside: false,
            revealed: false,
            moving: false,
            animating: false,
        });
    });
    key
}
pub fn bind(key: WindowRef, id: u64) {
    WINDOWS.with_borrow_mut(|map| map.get_mut(&key).unwrap().id = id);
}
pub fn unbind(key: WindowRef) {
    WINDOWS.with_borrow_mut(|map| map.remove(&key));
}
fn window(key: WindowRef) -> Option<Retained<NSWindow>> {
    WINDOWS.with_borrow(|map| map.get(&key).map(|v| v.win.clone()))
}
fn frame([x, y, w, h]: [i32; 4]) -> NSRect {
    NSRect::new(
        NSPoint::new(x.into(), y.into()),
        NSSize::new(w.into(), h.into()),
    )
}
fn bounds(f: NSRect) -> [i32; 4] {
    [f.origin.x, f.origin.y, f.size.width, f.size.height].map(|n| n.round() as i32)
}
pub fn rect(key: WindowRef) -> [i32; 4] {
    window(key).map_or([0, 0, 350, 350], |w| bounds(w.frame()))
}
fn work(f: NSRect) -> NSRect {
    use objc2_app_kit::NSScreen;
    let screens = NSScreen::screens(MainThreadMarker::new().unwrap());
    let mut best = None;
    let mut overlap = -1.;
    for screen in screens.iter() {
        let a = screen.visibleFrame();
        let dx =
            (a.origin.x + a.size.width).min(f.origin.x + f.size.width) - a.origin.x.max(f.origin.x);
        let dy = (a.origin.y + a.size.height).min(f.origin.y + f.size.height)
            - a.origin.y.max(f.origin.y);
        let area = dx.max(0.) * dy.max(0.);
        if area > overlap {
            best = Some(a);
            overlap = area;
        }
    }
    best.unwrap_or(f)
}
pub fn work_area(key: WindowRef) -> [i32; 4] {
    bounds(work(frame(rect(key))))
}
pub fn pointer_is_outside(key: WindowRef) -> bool {
    WINDOWS.with_borrow(|map| {
        map.get(&key).is_none_or(|v| {
            !v.moving && !v.animating && !dock::contains(v.win.frame(), NSEvent::mouseLocation())
        })
    })
}

pub fn pointer_is_outside_dock(key: WindowRef, edge: Edge) -> bool {
    WINDOWS.with_borrow(|map| {
        map.get(&key).is_none_or(|v| {
            !v.moving
                && !v.animating
                && !dock::contains(
                    dock::stay_bounds(v.win.frame(), edge),
                    NSEvent::mouseLocation(),
                )
        })
    })
}
pub fn snap_after_drag(n: &mut Note, r: [i32; 4]) {
    let f = frame(r);
    n.edge = snap(f, work(f)).map_or(0, |e| e as i32);
    n.rect = Some(r);
}
pub struct Placement {
    target: NSRect,
    full: NSSize,
}
pub fn placement(n: &Note, key: WindowRef, fold: bool) -> Placement {
    let mut f = frame(n.rect.unwrap_or_else(|| rect(key)));
    let area = work(f);
    f.size.width = f.size.width.clamp(280., area.size.width.max(280.));
    f.size.height = f.size.height.clamp(180., area.size.height.max(180.));
    if let Some(edge) = Edge::from_saved(n.edge) {
        return Placement {
            target: place(f, area, edge, fold),
            full: f.size,
        };
    }
    f.origin.x = f.origin.x.clamp(
        area.origin.x,
        area.origin.x + (area.size.width - f.size.width).max(0.),
    );
    f.origin.y = f.origin.y.clamp(
        area.origin.y,
        area.origin.y + (area.size.height - f.size.height).max(0.),
    );
    Placement {
        target: f,
        full: f.size,
    }
}
fn level(w: &NSWindow, top: bool) {
    w.setLevel(if top {
        NSFloatingWindowLevel
    } else {
        NSNormalWindowLevel
    });
}
impl Placement {
    pub fn apply(
        &self,
        n: &Note,
        key: WindowRef,
        folded: bool,
        start: [i32; 4],
        progress: f32,
    ) -> Option<Bounds<Pixels>> {
        let w = window(key)?;
        // Called by Panel's foreground task outside the GPUI app borrow.
        let done = progress >= 1.;
        let edge = Edge::from_saved(n.edge);
        let current = match edge {
            Some(edge) if !done => {
                animation::interpolate(frame(start), self.target, edge, progress)
            }
            _ => self.target,
        };
        // AppKit's titled mask clips all four corners, even on a transparent window.
        if !w.styleMask().is_empty() {
            // Rebuilding the AppKit frame resets the responder that GPUI
            // installed for keyboard, IME and mouse-moved events. Restore it
            // once, without activating the window or interrupting later edits.
            let responder = w.firstResponder();
            w.setStyleMask(objc2_app_kit::NSWindowStyleMask::Borderless);
            if let Some(view) = responder {
                w.makeFirstResponder(Some(&view));
            }
        }
        let shadow = done && !folded;
        if w.hasShadow() != shadow {
            w.setHasShadow(shadow);
        }
        if w.frame() != current {
            w.setFrame_display(current, true);
        }
        if !w.isVisible() && !w.isMiniaturized() {
            w.orderFront(None);
        }
        let revealed = WINDOWS.with_borrow_mut(|map| {
            let Some(v) = map.get_mut(&key) else {
                return false;
            };
            let expanded = done && !folded;
            let just_expanded = expanded && (v.folded || v.animating);
            v.folded = folded;
            v.animating = !done;
            v.watching = done && n.edge != 0;
            v.expanded_edge = if expanded { edge } else { None };
            let bounds = v
                .expanded_edge
                .map_or(current, |edge| dock::stay_bounds(current, edge));
            v.inside = just_expanded || dock::contains(bounds, NSEvent::mouseLocation());
            v.revealed
        });
        level(&w, !done || folded || n.pin || revealed);
        if done && !folded {
            return None;
        }
        edge.map(|e| animation::paper(current.size, self.full, e))
    }
}
pub fn set_tray_reveal(key: WindowRef, on: bool, pin: bool) {
    WINDOWS.with_borrow_mut(|map| {
        if let Some(v) = map.get_mut(&key) {
            v.revealed = on;
        }
    });
    if let Some(w) = window(key) {
        level(&w, on || pin);
        if on {
            w.orderFrontRegardless();
        }
    }
}
pub fn animations_enabled() -> bool {
    if testing() && std::env::var_os("SNOWNOTE_SMOKE_REDUCE_MOTION").is_some() {
        return false;
    }
    !objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}
pub fn hide_tooltip(key: WindowRef) {
    if let Some(view) = window(key).and_then(|w| w.contentView()) {
        view.setToolTip(None);
    }
}
pub fn show_tooltip(key: WindowRef, label: &str, _surface: Surface) {
    if let Some(view) = window(key).and_then(|w| w.contentView()) {
        view.setToolTip(Some(&NSString::from_str(label)));
    }
}
pub use show_tooltip as show_tooltip_above_pointer;

fn watch(cx: &mut App) {
    cx.spawn(async move |_| {
        loop {
            let active = WINDOWS.with_borrow_mut(|map| {
                let mut active = false;
                for v in map.values_mut().filter(|v| v.watching && !v.moving) {
                    active = true;
                    let frame = v.win.frame();
                    let bounds = v
                        .expanded_edge
                        .map_or(frame, |edge| dock::stay_bounds(frame, edge));
                    let inside = dock::contains(bounds, NSEvent::mouseLocation());
                    if v.inside != inside {
                        v.inside = inside;
                        if inside && v.folded {
                            send(Command::Hover(v.id));
                        } else if inside {
                            send(Command::PointerEntered(v.id));
                        } else if !v.folded {
                            send(Command::PointerLeft(v.id));
                        }
                    }
                }
                active
            });
            Timer::after(Duration::from_millis(if active { 40 } else { 200 })).await;
        }
    })
    .detach();
}

#[derive(Clone, Copy, PartialEq)]
pub enum Drag {
    Move,
    Left,
    Right,
    Bottom,
    BottomLeft,
    BottomRight,
}

impl Drag {
    fn frame(self, initial: NSRect, dx: f64, dy: f64) -> NSRect {
        let mut f = initial;
        match self {
            Self::Move => {
                f.origin.x += dx;
                f.origin.y += dy;
            }
            Self::Left | Self::BottomLeft => {
                f.size.width = (initial.size.width - dx).max(280.);
                f.origin.x += initial.size.width - f.size.width;
            }
            Self::Right | Self::BottomRight => {
                f.size.width = (initial.size.width + dx).max(280.);
            }
            Self::Bottom => {}
        }
        if matches!(self, Self::Bottom | Self::BottomLeft | Self::BottomRight) {
            f.size.height = (initial.size.height - dy).max(180.);
            f.origin.y += initial.size.height - f.size.height;
        }
        f
    }
}

#[::core::prelude::v1::test]
fn resize_anchors_opposite_edges() {
    let rect = |x, y, w, h| NSRect::new(NSPoint::new(x, y), NSSize::new(w, h));
    let start = rect(-500., 100., 320., 240.);
    assert_eq!(
        Drag::Left.frame(start, -50., 20.),
        rect(-550., 100., 370., 240.)
    );
    assert_eq!(
        Drag::Right.frame(start, 50., 20.),
        rect(-500., 100., 370., 240.)
    );
    assert_eq!(
        Drag::Bottom.frame(start, -50., 20.),
        rect(-500., 120., 320., 220.)
    );
    assert_eq!(
        Drag::BottomLeft.frame(start, 90., 90.),
        rect(-460., 160., 280., 180.)
    );
    assert_eq!(
        Drag::BottomRight.frame(start, 50., -20.),
        rect(-500., 80., 370., 260.)
    );
}

pub fn drag(key: WindowRef, mode: Drag, cx: &mut App) {
    let resize = mode != Drag::Move;
    if WINDOWS.with_borrow(|map| map.get(&key).is_none_or(|v| v.animating || v.moving)) {
        return;
    }
    let Some(w) = window(key) else { return };
    let initial = w.frame();
    let start = NSEvent::mouseLocation();
    WINDOWS.with_borrow_mut(|map| map.get_mut(&key).unwrap().moving = true);
    cx.spawn(async move |_| {
        let mut moved = false;
        loop {
            Timer::after(Duration::from_millis(12)).await;
            if window(key).is_none() {
                return;
            }
            let p = NSEvent::mouseLocation();
            let (dx, dy) = (p.x - start.x, p.y - start.y);
            moved |= dx.abs().max(dy.abs()) >= 3.;
            if moved {
                let f = mode.frame(initial, dx, dy);
                if resize {
                    w.setFrame_display(f, true);
                } else {
                    w.setFrameOrigin(f.origin);
                }
            }
            if NSEvent::pressedMouseButtons() & 1 == 0 {
                break;
            }
        }
        WINDOWS.with_borrow_mut(|map| {
            if let Some(v) = map.get_mut(&key) {
                v.moving = false;
                if moved {
                    let r = bounds(w.frame());
                    send(if resize {
                        Command::Resized(v.id, r)
                    } else {
                        Command::Dragged(v.id, r)
                    });
                }
            }
        });
    })
    .detach();
}

pub(crate) fn smoke_mouse_events(
    window: &Window,
    events: Vec<gpui::PlatformInput>,
) -> impl FnOnce() + use<> {
    use objc2_app_kit::{NSEventModifierFlags, NSEventType};

    let view = gpui_view(window);
    let win = view.window().expect("attached GPUI view");
    let height = window.viewport_size().height;
    move || {
        for event in events {
            let (kind, position, clicks) = match event {
                gpui::PlatformInput::MouseMove(event) => {
                    (NSEventType::MouseMoved, event.position, 0)
                }
                gpui::PlatformInput::MouseDown(event) => {
                    (NSEventType::LeftMouseDown, event.position, 1)
                }
                gpui::PlatformInput::MouseUp(event) => {
                    (NSEventType::LeftMouseUp, event.position, 1)
                }
                _ => unreachable!(),
            };
            let location = NSPoint::new(position.x.into(), (height - position.y).into());
            let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                kind, location, NSEventModifierFlags::empty(), 0., win.windowNumber(), None, 0, clicks, 0.,
            )
            .expect("synthetic mouse event");
            match kind {
                NSEventType::MouseMoved => view.mouseMoved(&event),
                NSEventType::LeftMouseDown => view.mouseDown(&event),
                NSEventType::LeftMouseUp => view.mouseUp(&event),
                _ => unreachable!(),
            }
        }
    }
}

pub(crate) fn check_input_route(window: &Window) {
    let view = gpui_view(window);
    let win = view.window().expect("attached GPUI view");
    let responder = win.firstResponder().expect("window first responder");
    let active = Retained::as_ptr(&responder).cast::<()>() == Retained::as_ptr(&view).cast::<()>();
    println!(
        "GPUI responder={active}, mouseMoved={}, keyable={}, mask={:?}",
        win.acceptsMouseMovedEvents(),
        win.canBecomeKeyWindow(),
        win.styleMask()
    );
    assert!(active && win.acceptsMouseMovedEvents() && win.canBecomeKeyWindow());
    let content = win.contentView().unwrap();
    let size = content.bounds().size;
    for point in [
        NSPoint::new(22., size.height - 15.),
        NSPoint::new(size.width / 2., size.height / 2.),
    ] {
        let hit = content
            .hitTest(point)
            .expect("toolbar and body must be hit-testable");
        assert_eq!(Retained::as_ptr(&hit), Retained::as_ptr(&view));
    }
}
