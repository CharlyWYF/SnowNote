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

pub fn clipboard_has_image() -> bool {
    use windows_sys::Win32::System::{DataExchange::IsClipboardFormatAvailable, Ole::CF_BITMAP};
    unsafe { IsClipboardFormatAvailable(CF_BITMAP.into()) != 0 }
}

pub fn open_image(path: &std::path::Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            wide("open").as_ptr(),
            path.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        return Err(std::io::Error::other("Windows 无法用默认应用打开此图片。"));
    }
    Ok(())
}

pub fn copy_image_to_clipboard(owner: isize, path: &std::path::Path) -> std::io::Result<()> {
    use image::{
        ExtendedColorType, ImageEncoder,
        codecs::{bmp::BmpEncoder, png::PngEncoder},
    };
    use windows_sys::Win32::System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW,
            SetClipboardData,
        },
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
        Ole::CF_DIB,
    };
    let image = image::open(path).map_err(std::io::Error::other)?;
    let (width, height) = (image.width(), image.height());
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(
            image.to_rgba8().as_raw(),
            width,
            height,
            ExtendedColorType::Rgba8,
        )
        .map_err(std::io::Error::other)?;
    let mut bmp = Vec::new();
    BmpEncoder::new(&mut bmp)
        .encode(
            image.to_rgb8().as_raw(),
            width,
            height,
            ExtendedColorType::Rgb8,
        )
        .map_err(std::io::Error::other)?;
    // PNG retains transparency. The DIB copy also pastes into older Windows applications.
    unsafe {
        let png_format = RegisterClipboardFormatW(wide("PNG").as_ptr());
        let formats = [(png_format, png.as_slice()), (CF_DIB.into(), &bmp[14..])];
        let mut data = Vec::new();
        let result = (|| {
            for (format, bytes) in formats {
                if format == 0 {
                    continue;
                }
                let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
                if handle.is_null() {
                    return Err(std::io::Error::last_os_error());
                }
                data.push((format, handle));
                let memory = GlobalLock(handle);
                if memory.is_null() {
                    return Err(std::io::Error::last_os_error());
                }
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), memory.cast(), bytes.len());
                GlobalUnlock(handle);
            }
            if OpenClipboard(owner as _) == 0 {
                return Err(std::io::Error::last_os_error());
            }
            let result = if EmptyClipboard() == 0 {
                Err(std::io::Error::last_os_error())
            } else {
                let before = data.len();
                data.retain(|(format, handle)| SetClipboardData(*format, *handle).is_null());
                if data.len() < before {
                    Ok(())
                } else {
                    Err(std::io::Error::last_os_error())
                }
            };
            CloseClipboard();
            result
        })();
        for (_, handle) in data {
            GlobalFree(handle);
        }
        result
    }
}

pub fn clipboard_image_files() -> Vec<std::path::PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
    use windows_sys::Win32::System::{
        DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard},
        Ole::CF_HDROP,
    };
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return Vec::new();
        }
        let handle = GetClipboardData(CF_HDROP.into()) as HDROP;
        let paths = if handle.is_null() {
            Vec::new()
        } else {
            let count = DragQueryFileW(handle, u32::MAX, null_mut(), 0);
            (0..count)
                .filter_map(|index| {
                    let len = DragQueryFileW(handle, index, null_mut(), 0);
                    let mut path = vec![0; len as usize + 1];
                    let length = DragQueryFileW(handle, index, path.as_mut_ptr(), len + 1);
                    (length > 0)
                        .then(|| PathBuf::from(OsString::from_wide(&path[..length as usize])))
                })
                .collect()
        };
        CloseClipboard();
        paths
            .into_iter()
            .filter(|path| crate::attachments::is_image_file(path))
            .collect()
    }
}

pub fn clipboard_bitmap() -> std::io::Result<Option<Vec<u8>>> {
    use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
    use windows_sys::Win32::System::{
        DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard},
        Ole::CF_BITMAP,
    };
    let bitmap = unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return Ok(None);
        }
        let handle = GetClipboardData(CF_BITMAP.into()) as HBITMAP;
        let result = if handle.is_null() {
            Ok(None)
        } else {
            read_clipboard_bitmap(handle).map(Some)
        };
        CloseClipboard();
        result?
    };
    let Some((width, height, mut pixels)) = bitmap else {
        return Ok(None);
    };
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(&pixels, width, height, ExtendedColorType::Rgba8)
        .map_err(std::io::Error::other)?;
    Ok(Some(png))
}

fn read_clipboard_bitmap(handle: HBITMAP) -> std::io::Result<(u32, u32, Vec<u8>)> {
    unsafe {
        let mut bitmap: BITMAP = zeroed();
        if GetObjectW(
            handle as _,
            size_of::<BITMAP>() as i32,
            (&mut bitmap as *mut BITMAP).cast(),
        ) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        let (width, height) = (bitmap.bmWidth, bitmap.bmHeight);
        if width <= 0 || height <= 0 || i64::from(width) * i64::from(height) > 40_000_000 {
            return Err(std::io::Error::other("剪贴板图片的尺寸不受支持。"));
        }
        let mut info: BITMAPINFO = zeroed();
        info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = width;
        info.bmiHeader.biHeight = -height;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut pixels = vec![0; width as usize * height as usize * 4];
        let dc = GetDC(null_mut());
        if dc.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let lines = GetDIBits(
            dc,
            handle,
            0,
            height as u32,
            pixels.as_mut_ptr().cast(),
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(null_mut(), dc);
        if lines != height {
            return Err(std::io::Error::other("无法读取剪贴板图片。"));
        }
        Ok((width as u32, height as u32, pixels))
    }
}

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

pub fn show_tooltip(owner: isize, label: &str, surface: crate::design::Surface) {
    show_tooltip_at(owner, label, false, surface);
}

pub fn show_tooltip_above_pointer(owner: isize, label: &str, surface: crate::design::Surface) {
    show_tooltip_at(owner, label, true, surface);
}

unsafe extern "system" fn tooltip_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if message == WM_NCHITTEST {
        return HTTRANSPARENT as LRESULT;
    }
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

fn show_tooltip_at(
    owner: isize,
    label: &str,
    above_pointer: bool,
    surface: crate::design::Surface,
) {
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
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_LAYERED,
            wide("STATIC").as_ptr(),
            null(),
            WS_POPUP,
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
        SetWindowSubclass(window, Some(tooltip_proc), 1, 0);
        let scale = GetDpiForWindow(owner as _).max(96) as f32 / 96.;
        let area = work([mouse.x, mouse.y, 1, 1]);
        let [owner_x, owner_y, owner_width, owner_height] = rect(owner);
        let gap = (crate::design::TOOLTIP_WINDOW_GAP * scale).round() as i32;
        let pointer_gap = (crate::design::TOOLTIP_POINTER_GAP * scale).round() as i32;
        let place = |width: i32, height: i32| {
            let x = (mouse.x - width / 2).clamp(area.left, (area.right - width).max(area.left));
            let above = if above_pointer {
                mouse.y - height - pointer_gap
            } else {
                owner_y - height - gap
            };
            let left = owner_x - width - gap;
            let right = owner_x + owner_width + gap;
            let below = owner_y + owner_height + gap;
            let side_y =
                (mouse.y - height / 2).clamp(area.top, (area.bottom - height).max(area.top));
            if above >= area.top {
                Some((x, above))
            } else if right + width <= area.right {
                Some((right, side_y))
            } else if left >= area.left {
                Some((left, side_y))
            } else if below + height <= area.bottom {
                Some((x, below))
            } else {
                None
            }
        };
        if !paint_tooltip(window, label, surface, scale, place) {
            DestroyWindow(window);
            return;
        }
        ShowWindow(window, SW_SHOWNOACTIVATE);
        TOOLTIP.replace(Some(Tooltip { owner, window }));
    }
}

fn paint_tooltip(
    window: HWND,
    label: &str,
    surface: crate::design::Surface,
    scale: f32,
    place: impl FnOnce(i32, i32) -> Option<(i32, i32)>,
) -> bool {
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return false;
        }
        let font = CreateFontW(
            -(13. * scale).round() as i32,
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            ANTIALIASED_QUALITY as u32,
            0,
            wide("Segoe UI").as_ptr(),
        );
        let old_font = if font.is_null() {
            null_mut()
        } else {
            SelectObject(dc, font as _)
        };
        let text = wide(label);
        let format = DT_SINGLELINE | DT_NOPREFIX;
        let mut bounds: RECT = zeroed();
        DrawTextW(dc, text.as_ptr(), -1, &mut bounds, format | DT_CALCRECT);
        let pad_x = (8. * scale).round() as i32;
        let pad_y = (4. * scale).round() as i32;
        let width = bounds.right + 2 * pad_x;
        let height = bounds.bottom + 2 * pad_y;
        let painted = place(width, height).is_some_and(|(x, y)| {
            let mut info: BITMAPINFO = zeroed();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width;
            info.bmiHeader.biHeight = -height;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut data = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut data, null_mut(), 0);
            if bitmap.is_null() {
                return false;
            }
            let old_bitmap = SelectObject(dc, bitmap as _);
            let count = (width * height) as usize;
            std::slice::from_raw_parts_mut(data.cast::<u32>(), count).fill(surface.background);
            let color = surface.foreground;
            SetTextColor(dc, ((color & 255) << 16) | (color & 0xff00) | (color >> 16));
            SetBkMode(dc, TRANSPARENT as i32);
            let mut text_bounds = RECT {
                left: pad_x,
                top: pad_y,
                right: width - pad_x,
                bottom: height - pad_y,
            };
            DrawTextW(dc, text.as_ptr(), -1, &mut text_bounds, format);
            GdiFlush();
            let radius = (crate::design::TOOLTIP_RADIUS * scale).min(width.min(height) as f32 / 2.);
            // Premultiplied alpha gives each corner a smooth edge.
            for (index, pixel) in std::slice::from_raw_parts_mut(data.cast::<u32>(), count)
                .iter_mut()
                .enumerate()
            {
                let x = (index as i32 % width) as f32 + 0.5;
                let y = (index as i32 / width) as f32 + 0.5;
                let dx = (radius - x.min(width as f32 - x)).max(0.);
                let dy = (radius - y.min(height as f32 - y)).max(0.);
                let alpha = ((radius + 0.5 - dx.hypot(dy)).clamp(0., 1.) * 255.).round() as u32;
                let channel = |shift: u32| (((*pixel >> shift) & 255) * alpha / 255) << shift;
                *pixel = (alpha << 24) | channel(16) | channel(8) | channel(0);
            }
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let result = UpdateLayeredWindow(
                window,
                null_mut(),
                &POINT { x, y },
                &SIZE {
                    cx: width,
                    cy: height,
                },
                dc,
                &POINT { x: 0, y: 0 },
                0,
                &blend,
                ULW_ALPHA,
            ) != 0;
            SelectObject(dc, old_bitmap);
            DeleteObject(bitmap as _);
            result
        });
        if !font.is_null() {
            SelectObject(dc, old_font);
            DeleteObject(font as _);
        }
        DeleteDC(dc);
        painted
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

fn clip_to_screen_edge(hwnd: HWND, width: i32, height: i32, [left, top, right, bottom]: [i32; 4]) {
    unsafe {
        if left == 0 && top == 0 && right == width && bottom == height {
            let mut current: RECT = zeroed();
            if GetWindowRgnBox(hwnd, &mut current) != ERROR {
                SetWindowRgn(hwnd, null_mut(), 1);
            }
        } else {
            let clip = CreateRectRgn(left, top, right, bottom);
            if !clip.is_null() && SetWindowRgn(hwnd, clip, 1) == 0 {
                DeleteObject(clip as _);
            }
        }
    }
}

fn dock_surface(
    [left, top, right, bottom]: [i32; 4],
    width: i32,
    edge: i32,
    scale: f32,
) -> gpui::Bounds<gpui::Pixels> {
    // Keep the screen-facing side of the paper at its original window edge.
    // The work-area clip hides it naturally as the window moves offscreen.
    let left = if edge == -1 { 0 } else { left };
    let right = if edge == 1 { width } else { right };
    let top = if edge == TOP_EDGE { 0 } else { top };
    gpui::Bounds::from_corners(
        gpui::point(gpui::px(left as f32 / scale), gpui::px(top as f32 / scale)),
        gpui::point(
            gpui::px(right as f32 / scale),
            gpui::px(bottom as f32 / scale),
        ),
    )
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
        let width =
            ((width * scale).ceil() as i32 + frame[0]).clamp(1, (area.right - area.left).max(1));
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
pub fn show_tray_menu(
    h: isize,
    x: i32,
    y: i32,
    width: f32,
    height: f32,
    submenu_height: f32,
) -> Option<TrayColumns> {
    let columns = layout_tray_menu(h, x, y, width, height, submenu_height)?;
    clip_tray_menu(h, columns, None);
    unsafe {
        SetForegroundWindow(h as _);
    }
    Some(columns)
}

#[derive(Clone, Copy, Default)]
pub struct TrayColumns {
    pub main_top: f32,
    pub main_width: f32,
    pub main_height: f32,
    pub submenu_width: f32,
    pub submenu_left: bool,
}

fn layout_tray_menu(
    h: isize,
    x: i32,
    y: i32,
    width: f32,
    height: f32,
    submenu_height: f32,
) -> Option<TrayColumns> {
    unsafe {
        if IsWindow(h as _) == 0 {
            return None;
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
        let ([main_left, main_top, main_width, main_height], scale) =
            tray_menu_rect(x, y, width, height, frame);
        let area = work([x, y, 1, 1]);
        let mut columns = TrayColumns {
            main_width: (main_width - frame[0]).max(1) as f32 / scale,
            main_height: (main_height - frame[1]).max(1) as f32 / scale,
            ..Default::default()
        };
        let (mut left, mut top, mut width, mut height) =
            (main_left, main_top, main_width, main_height);
        {
            let available_right = area.right - (main_left + main_width);
            let available_left = main_left - area.left;
            let desired_width = (columns.main_width * scale).round() as i32;
            columns.submenu_left =
                available_right < desired_width && available_left > available_right;
            let available = if columns.submenu_left {
                available_left
            } else {
                available_right
            };
            let submenu_width = desired_width.min(available.max(0));
            columns.submenu_width = submenu_width as f32 / scale;
            width += submenu_width;
            if columns.submenu_left {
                left -= submenu_width;
            }
            height = height
                .max((submenu_height * scale).ceil() as i32 + frame[1])
                .min(area.bottom - area.top);
            top = top.min(area.bottom - height);
            columns.main_top = (main_top - top) as f32 / scale;
        }
        if SetWindowPos(
            h as _,
            HWND_TOPMOST,
            left,
            top,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        ) == 0
        {
            return None;
        }
        Some(columns)
    }
}

pub fn clip_tray_menu(h: isize, columns: TrayColumns, submenu: Option<f32>) {
    unsafe {
        let [window_x, window_y, _, _] = rect(h);
        let scale = GetDpiForWindow(h as _).max(96) as f32 / 96.;
        let mut client: RECT = zeroed();
        {
            let mut origin = POINT { x: 0, y: 0 };
            if ClientToScreen(h as _, &mut origin) != 0 && GetClientRect(h as _, &mut client) != 0 {
                let client_x = origin.x - window_x;
                let client_y = origin.y - window_y;
                let main_width = (columns.main_width * scale).round() as i32;
                let submenu_width = (columns.submenu_width * scale).round() as i32;
                let (main_x, submenu_x) = if columns.submenu_left {
                    (client_x + submenu_width, client_x)
                } else {
                    (client_x, client_x + main_width)
                };
                let main_y = client_y + (columns.main_top * scale).round() as i32;
                let main_height = ((columns.main_height * scale).round() as i32).min(client.bottom);
                let submenu_height =
                    ((submenu.unwrap_or(0.) * scale).ceil() as i32).min(client.bottom);
                // Clip only the unused space around the panels. GPUI draws the
                // rounded corners with alpha inside these rectangular regions.
                let region =
                    CreateRectRgn(main_x, main_y, main_x + main_width, main_y + main_height);
                if !region.is_null() {
                    if submenu_width > 0 && submenu_height > 0 {
                        let child = CreateRectRgn(
                            submenu_x,
                            client_y,
                            submenu_x + submenu_width,
                            client_y + submenu_height,
                        );
                        if !child.is_null() {
                            CombineRgn(region, region, child, RGN_OR);
                            DeleteObject(child as _);
                        }
                    }
                    if SetWindowRgn(h as _, region, 0) == 0 {
                        DeleteObject(region as _);
                    }
                }
            }
        }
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
    n.edge =
        if r[1] <= a.top + top_gap && r[1] - a.top <= (r[0] - a.left).min(a.right - r[0] - r[2]) {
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
const EXPOSED_STRIP: f32 = 16.;

pub struct Placement {
    bounds: [i32; 4],
    work_area: RECT,
}

pub fn placement(n: &Note, h: isize, fold: bool) -> Placement {
    let r = n.rect.unwrap_or_else(|| rect(h));
    let a = work(r);
    let scale = unsafe { GetDpiForWindow(h as _) }.max(96) as f32 / 96.;
    let exposed_strip = (EXPOSED_STRIP * scale).round() as i32;
    let full_width = r[2].max(MIN_NOTE_WIDTH).min(a.right - a.left);
    let w = full_width;
    let height = r[3].max(MIN_NOTE_HEIGHT).min(a.bottom - a.top);
    let tab_width = FOLDED_WIDTH.min(w);
    let tab_height = FOLDED_HEIGHT.min(height);
    let edge_x = match n.edge {
        1 if fold => a.right - exposed_strip,
        -1 => a.left,
        1 => a.right - w,
        _ => r[0].clamp(a.left, a.right - w),
    };
    let top_dock = n.edge == TOP_EDGE;
    let (edge_line, start, end, preferred, span) = if top_dock {
        let full_left = r[0].clamp(a.left, a.right - full_width);
        let span = if fold { tab_width } else { w };
        (a.top, a.left, a.right, full_left + (w - span) / 2, span)
    } else {
        (
            edge_x,
            a.top,
            a.bottom,
            r[1],
            if fold { tab_height } else { height },
        )
    };
    let along_edge = TABS.with_borrow_mut(|tabs| {
        let prior_tab = tabs.remove(&h);
        let limit = (end - span).max(start);
        let preferred = preferred.clamp(start, limit);
        if !fold {
            return prior_tab.map_or(preferred, |(_, _, position)| {
                let centered = if top_dock {
                    position - (w - tab_width) / 2
                } else {
                    position
                };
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
        (
            along_edge - if fold { (w - tab_width) / 2 } else { 0 },
            if fold {
                a.top - height + exposed_strip
            } else {
                a.top
            },
        )
    } else {
        (
            if fold && n.edge == -1 {
                edge_x - w + exposed_strip
            } else {
                edge_x
            },
            along_edge,
        )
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
    pub fn apply(
        &self,
        n: &Note,
        h: isize,
        fold: bool,
        start: [i32; 4],
        progress: f32,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        let done = progress >= 1.0;
        let [target_x, target_y, w, height] = self.bounds;
        let eased = if done {
            1.
        } else {
            crate::design::dock_easing(progress)
        };
        let overshoot = (eased - 1.).max(0.);
        let position = |from: i32, to: i32| {
            let distance = (to - from) as f32;
            // Bound the rebound independently of the note's travel distance.
            let rebound = crate::design::DOCK_REBOUND_DISTANCE;
            let outward = if fold { -distance } else { distance };
            let offset = distance * eased.min(1.) + outward.clamp(-rebound, rebound) * overshoot;
            from + offset.round() as i32
        };
        let x = position(start[0], target_x);
        let y = position(start[1], target_y);
        unsafe {
            if IsWindow(h as _) == 0 {
                return None;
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
            let collapse = if fold {
                eased.min(1.)
            } else {
                (1. - eased).max(0.)
            };
            let (inset, clip_height) = if n.edge == TOP_EDGE {
                (
                    (((w - FOLDED_WIDTH.min(w)) as f32 * collapse) / 2.).round() as i32,
                    height,
                )
            } else {
                (
                    0,
                    height
                        - ((height - FOLDED_HEIGHT.min(height)) as f32 * collapse).round() as i32,
                )
            };
            let left = (self.work_area.left - x).clamp(inset, w - inset);
            let right = (self.work_area.right - x).clamp(left, w - inset);
            let top = (self.work_area.top - y).clamp(0, clip_height);
            let bottom = (self.work_area.bottom - y).clamp(top, clip_height);
            // Reveal more of the silhouette on rebound, within the fixed
            // client and the current monitor's work area.
            let edge_rebound =
                (overshoot * crate::design::DOCK_EDGE_REBOUND_DISTANCE).round() as i32;
            let clip = if fold || !done {
                [
                    (left - edge_rebound).max((self.work_area.left - x).clamp(0, w)),
                    (top - edge_rebound).max((self.work_area.top - y).clamp(0, height)),
                    (right + edge_rebound).min((self.work_area.right - x).clamp(0, w)),
                    (bottom + edge_rebound).min((self.work_area.bottom - y).clamp(0, height)),
                ]
            } else {
                [0, 0, w, height]
            };
            // Resize the visible region while keeping GPUI's layout size fixed.
            clip_to_screen_edge(h as _, w, height, clip);
            let temporary_top = TRAY_REVEALED.with_borrow(|notes| notes.contains(&h));
            let top = if fold || n.pin || temporary_top || !done {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            let [_, _, current_width, current_height] = rect(h);
            let flags = SWP_NOACTIVATE
                | SWP_SHOWWINDOW
                | if (current_width, current_height) == (w, height) {
                    SWP_NOSIZE
                } else {
                    0
                };
            SetWindowPos(h as _, top, x, y, w, height, flags);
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
            (fold || !done).then(|| {
                let scale = GetDpiForWindow(h as _).max(96) as f32 / 96.;
                dock_surface(clip, w, n.edge, scale)
            })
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
        SetWindowPos(
            h as _,
            if revealed || stays_topmost {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            },
            0,
            0,
            0,
            0,
            SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        );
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
