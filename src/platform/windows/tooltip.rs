use super::*;
pub(super) struct Tooltip {
    owner: isize,
    window: HWND,
}

pub fn hide_tooltip(WindowRef(owner): WindowRef) {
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

pub fn show_tooltip(WindowRef(owner): WindowRef, label: &str, surface: crate::design::Surface) {
    show_tooltip_at(owner, label, false, surface);
}

pub fn show_tooltip_above_pointer(
    WindowRef(owner): WindowRef,
    label: &str,
    surface: crate::design::Surface,
) {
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
        let [owner_x, owner_y, owner_width, owner_height] = rect(WindowRef(owner));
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
