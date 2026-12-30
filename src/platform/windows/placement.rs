use super::*;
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

use snownote::docking::{TAB_HEIGHT as FOLDED_HEIGHT, TAB_WIDTH as FOLDED_WIDTH};

const EXPOSED_STRIP: f32 = 16.;

pub struct Placement {
    bounds: [i32; 4],
    work_area: RECT,
}

pub fn placement(n: &Note, WindowRef(h): WindowRef, fold: bool) -> Placement {
    let r = n.rect.unwrap_or_else(|| rect(WindowRef(h)));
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
        WindowRef(h): WindowRef,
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
            let [_, _, current_width, current_height] = rect(WindowRef(h));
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
            if done && !fold && n.edge != 0 {
                if !pointer_is_outside(WindowRef(h)) {
                    track_pointer_leave(h as _, false);
                }
                watch_dock_pointer(h as _);
            }
            (fold || !done).then(|| {
                let scale = GetDpiForWindow(h as _).max(96) as f32 / 96.;
                dock_surface(clip, w, n.edge, scale)
            })
        }
    }
}

pub fn set_tray_reveal(WindowRef(h): WindowRef, revealed: bool, stays_topmost: bool) {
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
