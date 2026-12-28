use super::*;
const TRAY: u32 = WM_APP + 19;
pub(super) unsafe fn app_icon() -> HICON {
    unsafe { app_icon_at(GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON)) }
}

pub(super) unsafe fn app_icon_at(width: i32, height: i32) -> HICON {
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
            if let Some(path) = super::shell_files::received(lp) {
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
#[derive(Clone, Copy)]
pub struct TrayRef(isize);

pub fn tray(tx: async_channel::Sender<Command>) -> Option<TrayRef> {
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
            return None;
        }
        Some(TrayRef(h as isize))
    }
}
pub fn shutdown(TrayRef(h): TrayRef) {
    unsafe {
        icon(h as _, NIM_DELETE);
        DestroyWindow(h as _);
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
    WindowRef(h): WindowRef,
    x: i32,
    y: i32,
    width: f32,
    height: f32,
    submenu_height: f32,
) -> Option<TrayColumns> {
    let columns = layout_tray_menu(h, x, y, width, height, submenu_height)?;
    clip_tray_menu(WindowRef(h), columns, None);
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
        let [_, _, outer_width, outer_height] = rect(WindowRef(h));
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

pub fn clip_tray_menu(WindowRef(h): WindowRef, columns: TrayColumns, submenu: Option<f32>) {
    unsafe {
        let [window_x, window_y, _, _] = rect(WindowRef(h));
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
