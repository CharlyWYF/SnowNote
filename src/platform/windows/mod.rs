use crate::{APP_NAME, Command, storage::Note};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::*,
        HiDpi::*,
        Input::KeyboardAndMouse::{TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent},
        Shell::*,
        WindowsAndMessaging::*,
    },
};

mod clipboard;
mod placement;
pub(crate) mod shell_files;
mod tooltip;
mod tray;
pub(crate) use clipboard::*;
pub(crate) use placement::*;
use snownote::docking::{self, Edge};
pub(crate) use tooltip::*;
pub(crate) use tray::*;
const FLOATING: usize = 0;
const FOLDED: usize = 1;
const ANIMATING: usize = 2;
const DOCKED_LEFT: usize = 3;
const DOCKED_RIGHT: usize = 4;
const DOCKED_TOP: usize = 5;
const TOP_EDGE: i32 = Edge::Top as i32;
const MIN_NOTE_WIDTH: i32 = 200;
const MIN_NOTE_HEIGHT: i32 = 150;
const DOCK_POINTER_TIMER: usize = 0x534e01;

struct NoteDrag {
    window: HWND,
    cursor_start: POINT,
    bounds: [i32; 4],
    moved: bool,
}

thread_local! {
 static NOTE_DRAG:RefCell<Option<NoteDrag>>=const{RefCell::new(None)};
 static NOTE_RESIZE:Cell<isize>=const{Cell::new(0)};
 static DOCK_POINTER_MONITORS:RefCell<HashSet<isize>>=RefCell::new(HashSet::new());
 static NOTE_POINTERS:RefCell<HashSet<isize>>=RefCell::new(HashSet::new());
 static TRAY_REVEALED:RefCell<HashSet<isize>>=RefCell::new(HashSet::new());
 static TABS:RefCell<std::collections::HashMap<isize,(i32,i32,i32)>>=RefCell::new(std::collections::HashMap::new());
 static BUS:RefCell<Option<async_channel::Sender<Command>>>=const{RefCell::new(None)};
 static TOOLTIP:RefCell<Option<Tooltip>>=const{RefCell::new(None)};
}

fn track_pointer_leave(hwnd: HWND, non_client: bool) {
    let mut tracking = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE | if non_client { TME_NONCLIENT } else { 0 },
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    unsafe {
        TrackMouseEvent(&mut tracking);
    }
}

fn watch_dock_pointer(hwnd: HWND) {
    // A short-lived fallback covers the transition from the client to a
    // resize border, where Windows can deliver the corresponding leave late
    // or suppress it while the mouse is captured. Folded notes have no timer.
    DOCK_POINTER_MONITORS.with_borrow_mut(|monitors| {
        if !monitors.contains(&(hwnd as isize))
            && unsafe { SetTimer(hwnd, DOCK_POINTER_TIMER, 125, None) } != 0
        {
            monitors.insert(hwnd as isize);
        }
    });
}

fn stop_dock_pointer_watch(hwnd: HWND) {
    if DOCK_POINTER_MONITORS.with_borrow_mut(|monitors| monitors.remove(&(hwnd as isize))) {
        unsafe {
            KillTimer(hwnd, DOCK_POINTER_TIMER);
        }
    }
}

fn dock_pointer_is_watched(hwnd: HWND) -> bool {
    DOCK_POINTER_MONITORS.with_borrow(|monitors| monitors.contains(&(hwnd as isize)))
}

pub fn begin_note_drag(WindowRef(window): WindowRef) {
    hide_tooltip(WindowRef(window));
    let mut cursor_start = POINT { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut cursor_start) } == 0 {
        return;
    }
    // GPUI already captures the mouse when it dispatches the button press.
    NOTE_DRAG.replace(Some(NoteDrag {
        window: window as HWND,
        cursor_start,
        bounds: rect(WindowRef(window)),
        moved: false,
    }));
}

fn track_note_drag(window: HWND) -> bool {
    let mut cursor = POINT { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut cursor) } == 0 {
        return false;
    }
    let drag = NOTE_DRAG.with_borrow_mut(|active| {
        let drag = active.as_mut().filter(|drag| drag.window == window)?;
        let dx = cursor.x - drag.cursor_start.x;
        let dy = cursor.y - drag.cursor_start.y;
        if !drag.moved && dx.abs().max(dy.abs()) < 3 {
            return None;
        }
        drag.moved = true;
        Some((drag.bounds, dx, dy))
    });
    let Some(([x, y, width, height], dx, dy)) = drag else {
        return false;
    };
    let area = work([cursor.x, cursor.y, 1, 1]);
    let left = (x + dx).clamp(area.left, (area.right - width).max(area.left));
    let top = (y + dy).clamp(area.top, (area.bottom - height).max(area.top));
    unsafe {
        SetWindowPos(
            window,
            null_mut(),
            left,
            top,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER,
        );
    }
    true
}

fn finish_note_drag(window: HWND, id: u64) {
    let moved = NOTE_DRAG.with_borrow_mut(|active| {
        if active.as_ref().is_some_and(|drag| drag.window == window) {
            active.take().is_some_and(|drag| drag.moved)
        } else {
            false
        }
    });
    if moved {
        send(Command::Dragged(id, rect(WindowRef(window as isize))));
    }
}
pub fn send(c: Command) {
    BUS.with_borrow(|b| {
        if let Some(tx) = b {
            let _ = tx.try_send(c);
        }
    })
}
/// Non-owning reference. GPUI owns the window for the lifetime of its panel.
#[derive(Clone, Copy)]
pub struct WindowRef(isize);

pub fn window_ref(w: &gpui::Window) -> WindowRef {
    match HasWindowHandle::window_handle(w).unwrap().as_raw() {
        RawWindowHandle::Win32(h) => WindowRef(h.hwnd.get()),
        _ => unreachable!(),
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn contains(r: RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}
unsafe extern "system" fn moves(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    mode: usize,
) -> LRESULT {
    unsafe {
        let dock_edge = match mode {
            DOCKED_LEFT => Some(Edge::Left),
            DOCKED_RIGHT => Some(Edge::Right),
            DOCKED_TOP => Some(Edge::Top),
            _ => None,
        };
        // Report deactivation straight from Win32 instead of relying only on
        // GPUI's async activation observers and foreground-window checks.
        if (msg == WM_ACTIVATE && (wp as u32 & 0xffff) == WA_INACTIVE)
            || (msg == WM_ACTIVATEAPP && wp == 0)
        {
            send(Command::Blur(id as u64));
        }
        if msg == WM_TIMER && wp == DOCK_POINTER_TIMER {
            if dock_pointer_is_watched(h)
                && dock_edge
                    .is_some_and(|edge| pointer_is_outside_dock(WindowRef(h as isize), edge))
            {
                send(Command::PointerLeft(id as u64));
            }
            return 0;
        }
        if !matches!(mode, FOLDED | ANIMATING)
            && matches!(msg, WM_MOUSEMOVE | WM_NCMOUSEMOVE)
            && !pointer_is_outside(WindowRef(h as isize))
        {
            track_pointer_leave(h, msg == WM_NCMOUSEMOVE);
            if NOTE_POINTERS.with_borrow_mut(|notes| notes.insert(h as isize)) {
                send(Command::PointerEntered(id as u64));
            }
            if dock_edge.is_some() {
                watch_dock_pointer(h);
            }
        }
        // Keep the same client size for a given HWND size in every state.
        // Removing the native frame only after docking made the paper jump.
        if msg == WM_NCCALCSIZE {
            return 0;
        }
        if matches!(mode, FOLDED | ANIMATING) {
            match msg {
                WM_NCHITTEST => return HTCLIENT as _,
                WM_GETMINMAXINFO => {
                    let info = &mut *(lp as *mut MINMAXINFO);
                    info.ptMinTrackSize = POINT { x: 1, y: 1 };
                    return 0;
                }
                WM_MOUSEMOVE | WM_LBUTTONDOWN => {
                    if mode == FOLDED {
                        send(Command::Hover(id as u64));
                    }
                    return 0;
                }
                WM_EXITSIZEMOVE => return 0,
                _ => {}
            }
        }
        match msg {
            WM_NCHITTEST => {
                if let Some(edge) = resize_edge_at(h, lp, mode) {
                    return edge as LRESULT;
                }
            }
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if is_resize_edge(wp) => {
                // Keep edge presses out of the GPUI title drag and editor.
                return DefWindowProcW(h, msg, wp, lp);
            }
            WM_GETMINMAXINFO => {
                let result = DefSubclassProc(h, msg, wp, lp);
                let dpi = GetDpiForWindow(h).max(96) as f32 / 96.;
                let info = &mut *(lp as *mut MINMAXINFO);
                info.ptMinTrackSize = POINT {
                    x: (MIN_NOTE_WIDTH as f32 * dpi).round() as i32,
                    y: (MIN_NOTE_HEIGHT as f32 * dpi).round() as i32,
                };
                return result;
            }
            WM_ENTERSIZEMOVE => NOTE_RESIZE.set(h as isize),
            WM_MOUSEMOVE if track_note_drag(h) => return 0,
            WM_LBUTTONUP => {
                track_note_drag(h);
                finish_note_drag(h, id as u64);
            }
            WM_CAPTURECHANGED | WM_CANCELMODE | WM_NCDESTROY => finish_note_drag(h, id as u64),
            _ => {}
        }
        if msg == WM_NCDESTROY {
            TRAY_REVEALED.with_borrow_mut(|notes| notes.remove(&(h as isize)));
            NOTE_POINTERS.with_borrow_mut(|notes| notes.remove(&(h as isize)));
            stop_dock_pointer_watch(h);
            if NOTE_RESIZE.get() == h as isize {
                NOTE_RESIZE.set(0);
            }
            hide_tooltip(WindowRef(h as isize));
            TABS.with_borrow_mut(|tabs| {
                tabs.remove(&(h as isize));
            });
        }
        if msg == WM_EXITSIZEMOVE {
            if NOTE_RESIZE.get() == h as isize {
                NOTE_RESIZE.set(0);
            }
            send(Command::Resized(id as u64, rect(WindowRef(h as isize))));
        }
        if msg == WM_DISPLAYCHANGE {
            send(Command::Layout(id as u64))
        }
        if matches!(msg, WM_MOUSELEAVE | WM_NCMOUSELEAVE)
            && pointer_is_outside(WindowRef(h as isize))
        {
            NOTE_POINTERS.with_borrow_mut(|notes| notes.remove(&(h as isize)));
            send(Command::PointerLeft(id as u64));
        }
        DefSubclassProc(h, msg, wp, lp)
    }
}

fn is_resize_edge(hit: WPARAM) -> bool {
    matches!(
        hit as u32,
        HTLEFT | HTRIGHT | HTTOP | HTBOTTOM | HTTOPLEFT | HTTOPRIGHT | HTBOTTOMLEFT | HTBOTTOMRIGHT
    )
}

fn resize_edge_at(window: HWND, packed: LPARAM, mode: usize) -> Option<u32> {
    let [left, top, width, height] = rect(WindowRef(window as isize));
    // WM_NCHITTEST stores signed screen coordinates, including monitors on
    // the left of or above the primary monitor.
    let x = i32::from(packed as i16) - left;
    let y = i32::from((packed >> 16) as i16) - top;
    if !(0..width).contains(&x) || !(0..height).contains(&y) {
        return None;
    }
    let scale = unsafe { GetDpiForWindow(window).max(96) } as f32 / 96.;
    let grip = (6. * scale).round() as i32;
    let horizontal = if x < grip && mode != DOCKED_LEFT {
        Some(HTLEFT)
    } else if x >= width - grip && mode != DOCKED_RIGHT {
        Some(HTRIGHT)
    } else {
        None
    };
    let vertical = if y < grip && mode != DOCKED_TOP {
        Some(HTTOP)
    } else if y >= height - grip {
        Some(HTBOTTOM)
    } else {
        None
    };
    match (horizontal, vertical) {
        (Some(HTLEFT), Some(HTTOP)) => Some(HTTOPLEFT),
        (Some(HTRIGHT), Some(HTTOP)) => Some(HTTOPRIGHT),
        (Some(HTLEFT), Some(HTBOTTOM)) => Some(HTBOTTOMLEFT),
        (Some(HTRIGHT), Some(HTBOTTOM)) => Some(HTBOTTOMRIGHT),
        (horizontal, vertical) => horizontal.or(vertical),
    }
}
pub fn bind(WindowRef(h): WindowRef, id: u64) {
    unsafe {
        // Set shell visibility before the first show to avoid a taskbar flash.
        let style = GetWindowLongPtrW(h as _, GWL_EXSTYLE);
        let style = (style & !(WS_EX_APPWINDOW as isize)) | WS_EX_TOOLWINDOW as isize;
        SetWindowLongPtrW(h as _, GWL_EXSTYLE, style);
        SetWindowSubclass(h as _, Some(moves), id as _, 0);
        let large = app_icon_at(GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CYICON));
        let small = app_icon();
        if !large.is_null() {
            SendMessageW(h as _, WM_SETICON, ICON_BIG as WPARAM, large as LPARAM);
        }
        if !small.is_null() {
            SendMessageW(h as _, WM_SETICON, ICON_SMALL as WPARAM, small as LPARAM);
        }
    }
}
pub fn rect(WindowRef(h): WindowRef) -> [i32; 4] {
    unsafe {
        let mut r = zeroed();
        GetWindowRect(h as _, &mut r);
        [r.left, r.top, r.right - r.left, r.bottom - r.top]
    }
}

pub fn pointer_is_outside(key: WindowRef) -> bool {
    pointer_outside_bounds(key, None)
}

pub fn pointer_is_outside_dock(key: WindowRef, edge: Edge) -> bool {
    pointer_outside_bounds(key, Some(edge))
}

fn pointer_outside_bounds(WindowRef(h): WindowRef, edge: Option<Edge>) -> bool {
    if NOTE_RESIZE.get() == h
        || NOTE_DRAG.with_borrow(|drag| drag.as_ref().is_some_and(|drag| drag.window as isize == h))
    {
        return false;
    }
    unsafe {
        let mut point: POINT = zeroed();
        let mut bounds: RECT = zeroed();
        if GetCursorPos(&mut point) == 0 || GetWindowRect(h as _, &mut bounds) == 0 {
            return false;
        }
        if let Some(edge) = edge {
            let dpi = GetDpiForWindow(h as _).max(96) as i32;
            let margin = (docking::STAY_MARGIN * dpi + 48) / 96;
            if edge != Edge::Left {
                bounds.left -= margin;
            }
            if edge != Edge::Right {
                bounds.right += margin;
            }
            if edge != Edge::Top {
                bounds.top -= margin;
            }
            bounds.bottom += margin;
        }
        !contains(bounds, point)
    }
}

pub fn work_area(window: WindowRef) -> [i32; 4] {
    let a = work(rect(window));
    [a.left, a.top, a.right - a.left, a.bottom - a.top]
}

fn work([x, y, w, h]: [i32; 4]) -> RECT {
    unsafe {
        let r = RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        let mut m: MONITORINFO = zeroed();
        m.cbSize = size_of::<MONITORINFO>() as _;
        if GetMonitorInfoW(MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST), &mut m) == 0 {
            return RECT {
                left: 0,
                top: 0,
                right: GetSystemMetrics(SM_CXSCREEN),
                bottom: GetSystemMetrics(SM_CYSCREEN),
            };
        }
        m.rcWork
    }
}
pub fn snap_after_drag(n: &mut Note, r: [i32; 4]) {
    let a = work(r);

    n.edge = docking::snap(
        f64::from(r[0]) - f64::from(a.left),
        f64::from(a.right) - f64::from(r[0]) - f64::from(r[2]),
        f64::from(r[1]) - f64::from(a.top),
        Edge::from_saved(n.edge),
    )
    .map_or(0, |edge| edge as i32);
    n.rect = Some(r);
}
pub fn foreground_is_outside(WindowRef(hwnd): WindowRef) -> bool {
    unsafe {
        let foreground = GetForegroundWindow();
        foreground.is_null()
            || (foreground as isize != hwnd
                && GetAncestor(foreground, GA_ROOTOWNER) as isize != hwnd)
    }
}
pub fn resize(WindowRef(h): WindowRef) {
    unsafe {
        windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
        PostMessageW(h as _, WM_SYSCOMMAND, (SC_SIZE + 6) as usize, 0);
    }
}

pub fn scroll_editor(WindowRef(h): WindowRef, position: gpui::Point<gpui::Pixels>, lines: f32) {
    unsafe {
        let mut lines_per_notch = 0u32;
        if SystemParametersInfoW(
            SPI_GETWHEELSCROLLLINES,
            0,
            (&mut lines_per_notch as *mut u32).cast(),
            0,
        ) == 0
            || lines_per_notch == 0
        {
            return;
        }
        let dpi = GetDpiForWindow(h as _).max(96) as f32 / 96.;
        let mut point = POINT {
            x: (f32::from(position.x) * dpi).round() as i32,
            y: (f32::from(position.y) * dpi).round() as i32,
        };
        if ClientToScreen(h as _, &mut point) == 0 {
            return;
        }
        let delta = (lines * WHEEL_DELTA as f32 / lines_per_notch as f32)
            .round()
            .clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        let packed = (point.x as u16 as u32) | ((point.y as u16 as u32) << 16);
        PostMessageW(
            h as _,
            WM_MOUSEWHEEL,
            (delta as u16 as usize) << 16,
            packed as isize,
        );
    }
}
// The OS closes the mutex handle on process exit. Retain it for the lifetime
// of the application to prevent two processes writing the same index.
pub fn single_instance() -> std::io::Result<bool> {
    unsafe {
        let lock = windows_sys::Win32::System::Threading::CreateMutexW(
            null(),
            0,
            wide("Local\\Snownote.Desktop").as_ptr(),
        );
        if lock.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(lock);
            return Ok(false);
        }
        Ok(true)
    }
}
pub fn error(e: impl ToString) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(&e.to_string()).as_ptr(),
            wide(APP_NAME).as_ptr(),
            MB_ICONERROR,
        );
    }
}
