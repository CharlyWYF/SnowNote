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

pub const NOTE_CORNER_RADIUS: f32 = 15.;
const FLOATING: usize = 0;
const FOLDED: usize = 1;
const ANIMATING: usize = 2;
const DOCKED_LEFT: usize = 3;
const DOCKED_RIGHT: usize = 4;
const DOCKED_TOP: usize = 5;
pub const TOP_EDGE: i32 = 2;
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

struct Tooltip {
    owner: isize,
    window: HWND,
    _text: Vec<u16>,
}

pub fn hide_tooltip(owner: isize) {
    let tip = TOOLTIP.with_borrow_mut(|tip| {
        if tip.as_ref().is_some_and(|tip| tip.owner == owner) {
            tip.take()
        } else {
            None
        }
    });
    if let Some(tip) = tip {
        unsafe {
            DestroyWindow(tip.window);
        }
    }
}

pub fn show_tooltip(owner: isize, label: &str) {
    show_tooltip_at(owner, label, false);
}

pub fn show_tooltip_above_pointer(owner: isize, label: &str) {
    show_tooltip_at(owner, label, true);
}

fn show_tooltip_at(owner: isize, label: &str, above_pointer: bool) {
    if let Some(previous) = TOOLTIP.with_borrow_mut(Option::take) {
        unsafe {
            DestroyWindow(previous.window);
        }
    }
    unsafe {
        let mut mouse = POINT { x: 0, y: 0 };
        if IsWindow(owner as _) == 0 || GetCursorPos(&mut mouse) == 0 {
            return;
        }
        InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_WIN95_CLASSES,
        });
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TRANSPARENT,
            TOOLTIPS_CLASSW,
            null(),
            WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
            0,
            0,
            0,
            0,
            owner as _,
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        if window.is_null() {
            return;
        }
        let mut text = wide(label);
        let mut tool: TTTOOLINFOW = zeroed();
        tool.cbSize = size_of::<TTTOOLINFOW>() as u32;
        tool.uFlags = TTF_TRACK | TTF_ABSOLUTE;
        tool.hwnd = owner as _;
        tool.uId = 1;
        tool.lpszText = text.as_mut_ptr();
        let tool_ptr = (&mut tool as *mut TTTOOLINFOW) as LPARAM;
        if SendMessageW(window, TTM_ADDTOOLW, 0, tool_ptr) == 0 {
            DestroyWindow(window);
            return;
        }
        let size = SendMessageW(window, TTM_GETBUBBLESIZE, 0, tool_ptr) as u32;
        let width = (size & 0xffff).max(28) as i32;
        let height = (size >> 16).max(18) as i32;
        let area = work([mouse.x, mouse.y, 1, 1]);
        let x = (mouse.x - width / 2).clamp(area.left, (area.right - width).max(area.left));
        let [owner_x, owner_y, owner_width, owner_height] = rect(owner);
        let above = if above_pointer {
            mouse.y - height - 16
        } else {
            owner_y - height - 4
        };
        let left = owner_x - width - 4;
        let right = owner_x + owner_width + 4;
        let below = owner_y + owner_height + 4;
        let side_y = (mouse.y - height / 2).clamp(area.top, (area.bottom - height).max(area.top));
        let (x, y) = if above >= area.top {
            (x, above)
        } else if right + width <= area.right {
            (right, side_y)
        } else if left >= area.left {
            (left, side_y)
        } else if below + height <= area.bottom {
            (x, below)
        } else {
            DestroyWindow(window);
            return;
        };
        let position = (u32::from(x as u16) | (u32::from(y as u16) << 16)) as LPARAM;
        SendMessageW(window, TTM_TRACKPOSITION, 0, position);
        SendMessageW(window, TTM_TRACKACTIVATE, 1, tool_ptr);
        TOOLTIP.replace(Some(Tooltip {
            owner,
            window,
            _text: text,
        }));
    }
}

pub fn begin_note_drag(window: isize) {
    hide_tooltip(window);
    let mut cursor_start = POINT { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut cursor_start) } == 0 {
        return;
    }
    // GPUI already captures the mouse when it dispatches the button press.
    NOTE_DRAG.replace(Some(NoteDrag {
        window: window as HWND,
        cursor_start,
        bounds: rect(window),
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
        send(Command::Dragged(id, rect(window as isize)));
    }
}
pub fn send(c: Command) {
    BUS.with_borrow(|b| {
        if let Some(tx) = b {
            let _ = tx.try_send(c);
        }
    })
}
pub fn hwnd(w: &gpui::Window) -> isize {
    match HasWindowHandle::window_handle(w).unwrap().as_raw() {
        RawWindowHandle::Win32(h) => h.hwnd.get(),
        _ => unreachable!(),
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
const TRAY: u32 = WM_APP + 19;
unsafe fn app_icon() -> HICON {
    unsafe { app_icon_at(GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON)) }
}

unsafe fn app_icon_at(width: i32, height: i32) -> HICON {
    unsafe {
        LoadImageW(
            GetModuleHandleW(null()),
            1usize as *const u16,
            IMAGE_ICON,
            width,
            height,
            LR_SHARED,
        ) as HICON
    }
}
unsafe fn icon(h: HWND, op: u32) -> bool {
    unsafe {
        let mut data: NOTIFYICONDATAW = zeroed();
        data.cbSize = size_of::<NOTIFYICONDATAW>() as _;
        data.hWnd = h;
        data.uID = 1;
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        data.uCallbackMessage = TRAY;
        data.hIcon = app_icon();
        if data.hIcon.is_null() {
            data.hIcon = LoadIconW(null_mut(), IDI_APPLICATION);
        }
        let name = wide(APP_NAME);
        data.szTip[..name.len()].copy_from_slice(&name);
        Shell_NotifyIconW(op, &data) != 0
    }
}
unsafe extern "system" fn proc(
    h: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        if msg == TRAY && lp as u32 == WM_LBUTTONUP {
            SetForegroundWindow(h);
            send(Command::RevealNotes);
            return 0;
        }
        if msg == TRAY && lp as u32 == WM_RBUTTONUP {
            let mut point = POINT { x: 0, y: 0 };
            if GetCursorPos(&mut point) != 0 {
                SetForegroundWindow(h);
                send(Command::TrayMenu(point.x, point.y));
            }
            return 0;
        }
        if msg == WM_COPYDATA {
            if let Some(path) = crate::shell_files::received(lp) {
                send(Command::OpenPath(path));
                return 1;
            }
            return 0;
        }
        if msg == WM_ENDSESSION && wp != 0 {
            send(Command::Quit)
        }
        DefSubclassProc(h, msg, wp, lp)
    }
}
fn contains(r: RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}
pub fn tray(tx: async_channel::Sender<Command>) -> isize {
    unsafe {
        BUS.replace(Some(tx));
        let h = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            wide("SnowNote.Tray").as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        if h.is_null() || SetWindowSubclass(h, Some(proc), 1, 0) == 0 || !icon(h, NIM_ADD) {
            return 0;
        }
        h as _
    }
}
pub fn shutdown(h: isize) {
    unsafe {
        icon(h as _, NIM_DELETE);
        DestroyWindow(h as _);
    }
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
        let expanded_dock = matches!(mode, DOCKED_LEFT | DOCKED_RIGHT | DOCKED_TOP);
        // Report deactivation straight from Win32 instead of relying only on
        // GPUI's async activation observers and foreground-window checks.
        if (msg == WM_ACTIVATE && (wp as u32 & 0xffff) == WA_INACTIVE)
            || (msg == WM_ACTIVATEAPP && wp == 0)
        {
            send(Command::Blur(id as u64));
        }
        if msg == WM_TIMER && wp == DOCK_POINTER_TIMER {
            if expanded_dock && dock_pointer_is_watched(h) && pointer_is_outside(h as isize) {
                send(Command::PointerLeft(id as u64));
            }
            return 0;
        }
        if !matches!(mode, FOLDED | ANIMATING)
            && matches!(msg, WM_MOUSEMOVE | WM_NCMOUSEMOVE)
            && !pointer_is_outside(h as isize)
        {
            track_pointer_leave(h, msg == WM_NCMOUSEMOVE);
            if NOTE_POINTERS.with_borrow_mut(|notes| notes.insert(h as isize)) {
                send(Command::PointerEntered(id as u64));
            }
            if expanded_dock {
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
            hide_tooltip(h as isize);
            TABS.with_borrow_mut(|tabs| {
                tabs.remove(&(h as isize));
            });
        }
        if msg == WM_EXITSIZEMOVE {
            if NOTE_RESIZE.get() == h as isize {
                NOTE_RESIZE.set(0);
            }
            send(Command::Resized(id as u64, rect(h as isize)));
        }
        if msg == WM_DISPLAYCHANGE {
            send(Command::Display(id as u64))
        }
        if matches!(msg, WM_MOUSELEAVE | WM_NCMOUSELEAVE) && pointer_is_outside(h as isize) {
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
    let [left, top, width, height] = rect(window as isize);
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
pub fn bind(h: isize, id: u64) {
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
pub fn rect(h: isize) -> [i32; 4] {
    unsafe {
        let mut r = zeroed();
        GetWindowRect(h as _, &mut r);
        [r.left, r.top, r.right - r.left, r.bottom - r.top]
    }
}

pub fn pointer_is_outside(h: isize) -> bool {
    if NOTE_RESIZE.get() == h
        || NOTE_DRAG.with_borrow(|drag| drag.as_ref().is_some_and(|drag| drag.window as isize == h))
    {
        return false;
    }
    unsafe {
        let mut point: POINT = zeroed();
        let mut bounds: RECT = zeroed();
        GetCursorPos(&mut point) != 0
            && GetWindowRect(h as _, &mut bounds) != 0
            && !contains(bounds, point)
    }
}

fn round_window(h: HWND, width: i32, height: i32, radius: i32) {
    if width <= 0 || height <= 0 {
        return;
    }
    unsafe {
        let diameter = (radius * 2).min(width).min(height).max(1);
        let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, diameter, diameter);
        if !region.is_null() && SetWindowRgn(h, region, 1) == 0 {
            DeleteObject(region as _);
        }
    }
}

fn clip_to_screen_edge(hwnd: HWND, width: i32, height: i32, [left, top, right, bottom]: [i32; 4]) {
    unsafe {
        if left == 0 && top == 0 && right == width && bottom == height {
            let mut current: RECT = zeroed();
            if GetWindowRgnBox(hwnd, &mut current) != ERROR {
                SetWindowRgn(hwnd, null_mut(), 0);
            }
        } else {
            let clip = CreateRectRgn(left, top, right, bottom);
            if !clip.is_null() && SetWindowRgn(hwnd, clip, 0) == 0 {
                DeleteObject(clip as _);
            }
        }
    }
}

fn tray_menu_rect(x: i32, y: i32, width: f32, height: f32, frame: [i32; 2]) -> ([i32; 4], f32) {
    unsafe {
        let anchor = POINT { x, y };
        let monitor = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
        let mut dpi = 0;
        let mut dpi_y = 0;
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y) < 0 || dpi == 0 {
            dpi = 96;
        }
        let scale = dpi as f32 / 96.;
        let area = work([x, y, 1, 1]);
        let width = ((width * scale).ceil() as i32 + frame[0])
            .clamp(1, (area.right - area.left).max(1));
        let left = (x - width + 10).clamp(area.left, (area.right - width).max(area.left));
        let gap = (8. * scale).round() as i32;
        let above = (y - gap).clamp(area.top, area.bottom);
        let below = (y + gap).clamp(area.top, area.bottom);
        let space_above = above - area.top;
        let space_below = area.bottom - below;
        let height = ((height * scale).ceil() as i32 + frame[1])
            .clamp(1, space_above.max(space_below).max(1));
        let top = if space_above >= space_below {
            above - height
        } else {
            below
        }
        .clamp(area.top, (area.bottom - height).max(area.top));
        ([left, top, width, height], scale)
    }
}
unsafe extern "system" fn monitor_enum(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _clip: *mut RECT,
    data: LPARAM,
) -> BOOL {
    unsafe {
        let monitors = &mut *(data as *mut Vec<HMONITOR>);
        monitors.push(hmonitor);
        1
    }
}
/// Enumeration index of the monitor nearest the anchor point. GPUI assigns
/// `DisplayId` by this same `EnumDisplayMonitors` order, so passing the
/// matching `display_id` keeps its bounds check on the correct DPI space.
pub fn monitor_index(x: i32, y: i32) -> usize {
    unsafe {
        let mut monitors: Vec<HMONITOR> = Vec::new();
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(monitor_enum),
            &mut monitors as *mut Vec<HMONITOR> as isize,
        );
        let nearest = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        monitors.iter().position(|m| *m == nearest).unwrap_or(0)
    }
}
/// Initial logical bounds for the popup window, so GPUI's placement at
/// creation already matches the final physical position and size.
pub fn tray_menu_bounds(x: i32, y: i32, width: f32, height: f32) -> [f32; 4] {
    let ([left, top, width, height], scale) = tray_menu_rect(x, y, width, height, [0, 0]);
    [
        left as f32 / scale,
        top as f32 / scale,
        width as f32 / scale,
        height as f32 / scale,
    ]
}
pub fn show_tray_menu(h: isize, x: i32, y: i32, width: f32, height: f32) {
    resize_tray_menu(h, x, y, width, height);
    unsafe { SetForegroundWindow(h as _); }
}

pub fn resize_tray_menu(h: isize, x: i32, y: i32, width: f32, height: f32) {
    unsafe {
        if IsWindow(h as _) == 0 {
            return;
        }
        // GPUI applies non-client insets even to a titlebar-less popup.
        // The requested dimensions describe the client; SetWindowPos sizes the outer window.
        let [_, _, outer_width, outer_height] = rect(h);
        let mut client: RECT = zeroed();
        let frame = if GetClientRect(h as _, &mut client) != 0 {
            [
                (outer_width - (client.right - client.left)).max(0),
                (outer_height - (client.bottom - client.top)).max(0),
            ]
        } else {
            [0, 0]
        };
        let ([left, top, width, height], scale) = tray_menu_rect(x, y, width, height, frame);
        if SetWindowPos(
            h as _,
            HWND_TOPMOST,
            left,
            top,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        ) == 0 {
            return;
        }
        let [_, _, actual_width, actual_height] = rect(h);
        round_window(
            h as _,
            actual_width,
            actual_height,
            (12. * scale).round() as i32,
        );
    }
}
pub fn work([x, y, w, h]: [i32; 4]) -> RECT {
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
    let left_gap = if n.edge == -1 { 6 } else { 12 };
    let right_gap = if n.edge == 1 { 6 } else { 12 };
    let top_gap = if n.edge == TOP_EDGE { 6 } else { 12 };
    n.edge = if r[1] <= a.top + top_gap && r[1] - a.top <= (r[0] - a.left).min(a.right - r[0] - r[2]) {
        TOP_EDGE
    } else if r[0] <= a.left + left_gap {
        -1
    } else if r[0] + r[2] >= a.right - right_gap {
        1
    } else {
        0
    };
    n.rect = Some(r);
}

pub fn foreground_is_outside(hwnd: isize) -> bool {
    unsafe {
        let foreground = GetForegroundWindow();
        foreground.is_null()
            || (foreground as isize != hwnd
                && GetAncestor(foreground, GA_ROOTOWNER) as isize != hwnd)
    }
}
const FOLDED_WIDTH: i32 = 168;
const FOLDED_HEIGHT: i32 = 144;
const EXPOSED_STRIP: i32 = 16;

pub struct Placement {
    bounds: [i32; 4],
    work_area: RECT,
}

pub fn placement(n: &Note, h: isize, fold: bool) -> Placement {
    let r = n.rect.unwrap_or_else(|| rect(h));
    let a = work(r);
    let full_width = r[2].max(MIN_NOTE_WIDTH).min(a.right - a.left);
    let w = if fold { FOLDED_WIDTH.min(a.right - a.left) } else { full_width };
    let height = if fold {
        FOLDED_HEIGHT
    } else {
        r[3].max(MIN_NOTE_HEIGHT).min(a.bottom - a.top)
    };
    let edge_x = match n.edge {
        1 if fold => a.right - EXPOSED_STRIP,
        -1 => a.left,
        1 => a.right - w,
        _ => r[0].clamp(a.left, a.right - w),
    };
    let top_dock = n.edge == TOP_EDGE;
    let (edge_line, start, end, preferred, span) = if top_dock {
        let full_left = r[0].clamp(a.left, a.right - full_width);
        (a.top, a.left, a.right, full_left + (full_width - w) / 2, w)
    } else {
        (edge_x, a.top, a.bottom, r[1], height)
    };
    let along_edge = TABS.with_borrow_mut(|tabs| {
        let prior_tab = tabs.remove(&h);
        let limit = (end - span).max(start);
        let preferred = preferred.clamp(start, limit);
        if !fold {
            return prior_tab.map_or(preferred, |(_, _, position)| {
                let centered = if top_dock { position - (w - FOLDED_WIDTH.min(end - start)) / 2 } else { position };
                centered.clamp(start, limit)
            });
        }
        let occupied: Vec<i32> = tabs
            .values()
            .filter(|(edge, line, _)| *edge == n.edge && *line == edge_line)
            .map(|(_, _, position)| *position)
            .collect();
        let y = std::iter::once(preferred)
            .chain(
                occupied
                    .iter()
                    .flat_map(|position| [position - span - 6, position + span + 6]),
            )
            .filter(|candidate| (start..=limit).contains(candidate))
            .filter(|candidate| {
                occupied
                    .iter()
                    .all(|position| (position - candidate).abs() >= span + 6)
            })
            .min_by_key(|candidate| (candidate - preferred).abs())
            .unwrap_or(preferred);
        tabs.insert(h, (n.edge, edge_line, y));
        y
    });
    let (x, y) = if top_dock {
        (along_edge, if fold { a.top - height + EXPOSED_STRIP } else { a.top })
    } else {
        (if fold && n.edge == -1 { edge_x - w + EXPOSED_STRIP } else { edge_x }, along_edge)
    };
    Placement {
        bounds: [x, y, w, height],
        work_area: a,
    }
}

pub fn animations_enabled() -> bool {
    let mut enabled: BOOL = 0;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut BOOL).cast(),
            0,
        ) != 0
            && enabled != 0
    }
}

impl Placement {
    pub fn apply(&self, n: &Note, h: isize, fold: bool, start: [i32; 4], progress: f32) {
        let done = progress >= 1.0;
        let [x, y, w, height] = if done {
            self.bounds
        } else {
            std::array::from_fn(|i| {
                start[i] + ((self.bounds[i] - start[i]) as f32 * progress).round() as i32
            })
        };
        unsafe {
            if IsWindow(h as _) == 0 {
                return;
            }
            // Updating the existing subclass changes its reference data before
            // Windows recalculates the non-client area for the new bounds.
            let subclass_mode = if !done {
                ANIMATING
            } else if fold {
                FOLDED
            } else if n.edge < 0 {
                DOCKED_LEFT
            } else if n.edge == TOP_EDGE {
                DOCKED_TOP
            } else if n.edge == 1 {
                DOCKED_RIGHT
            } else {
                FLOATING
            };
            SetWindowSubclass(h as _, Some(moves), n.id as usize, subclass_mode);
            if matches!(subclass_mode, FOLDED | ANIMATING) {
                NOTE_POINTERS.with_borrow_mut(|notes| notes.remove(&h));
            }
            if !matches!(subclass_mode, DOCKED_LEFT | DOCKED_RIGHT | DOCKED_TOP) {
                stop_dock_pointer_watch(h as _);
            }
            let left = (self.work_area.left - x).clamp(0, w);
            let right = (self.work_area.right - x).clamp(left, w);
            let top = (self.work_area.top - y).clamp(0, height);
            let bottom = (self.work_area.bottom - y).clamp(top, height);
            let clip = if fold || !done { [left, top, right, bottom] } else { [0, 0, w, height] };
            // Clip only the portion outside the display. GPUI paints the
            // rounded silhouette with alpha rather than a hard GDI region.
            clip_to_screen_edge(h as _, w, height, clip);
            let temporary_top = TRAY_REVEALED.with_borrow(|notes| notes.contains(&h));
            let top = if fold || n.pin || temporary_top || !done {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            SetWindowPos(
                h as _,
                top,
                x,
                y,
                w,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_FRAMECHANGED,
            );
            if done && !fold && !n.pin && !temporary_top {
                SetWindowPos(
                    h as _,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                );
            }
            if done && !fold && n.edge != 0 && !pointer_is_outside(h) {
                track_pointer_leave(h as _, false);
                watch_dock_pointer(h as _);
            }
            RedrawWindow(h as _, null(), null_mut(), RDW_INVALIDATE | RDW_FRAME);
        }
    }
}

pub fn set_tray_reveal(h: isize, revealed: bool, stays_topmost: bool) {
    TRAY_REVEALED.with_borrow_mut(|notes| {
        if revealed {
            notes.insert(h);
        } else {
            notes.remove(&h);
        }
    });
    unsafe {
        SetWindowPos(h as _, if revealed || stays_topmost { HWND_TOPMOST } else { HWND_NOTOPMOST },
            0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE);
    }
}
pub fn resize(h: isize) {
    unsafe {
        windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
        PostMessageW(h as _, WM_SYSCOMMAND, (SC_SIZE + 6) as usize, 0);
    }
}

pub fn scroll_editor(h: isize, position: gpui::Point<gpui::Pixels>, lines: f32) {
    unsafe {
        let mut lines_per_notch = 0u32;
        if SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, (&mut lines_per_notch as *mut u32).cast(), 0) == 0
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
            .round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        let packed = (point.x as u16 as u32) | ((point.y as u16 as u32) << 16);
        PostMessageW(h as _, WM_MOUSEWHEEL, (delta as u16 as usize) << 16, packed as isize);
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
