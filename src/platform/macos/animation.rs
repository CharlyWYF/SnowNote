use crate::{design, docking::Edge};
use gpui::{Bounds, Pixels, point, px, size};
use objc2_foundation::{NSPoint, NSRect, NSSize};

/// Interpolate visible geometry only. Keep the right edge or top edge fixed
/// on rebound rather than allowing the strip to slide onto another display.
pub(super) fn interpolate(start: NSRect, target: NSRect, edge: Edge, t: f32) -> NSRect {
    if t <= 0. {
        return start;
    }
    if t >= 1. {
        return target;
    }
    let eased = f64::from(design::dock_easing(t));
    let mix = |a: f64, b: f64| (a + (b - a) * eased.min(1.)).round();
    let extent = |a: f64, b: f64| {
        let rebound =
            (a - b).abs().min(f64::from(design::DOCK_REBOUND_DISTANCE)) * (eased - 1.).max(0.);
        mix(a, b) + rebound.round()
    };
    let mut w = mix(start.size.width, target.size.width);
    let mut h = mix(start.size.height, target.size.height);
    // Only the perpendicular axis springs. On expansion the paper itself
    // moves a few points inward while the outer edge stays flush.
    match edge {
        Edge::Top => h = extent(start.size.height, target.size.height),
        _ => w = extent(start.size.width, target.size.width),
    }
    let x = match edge {
        Edge::Right => {
            mix(
                start.origin.x + start.size.width,
                target.origin.x + target.size.width,
            ) - w
        }
        _ => mix(start.origin.x, target.origin.x),
    };
    let y = mix(
        start.origin.y + start.size.height,
        target.origin.y + target.size.height,
    ) - h;
    NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
}

/// Extend the paper past the screen-facing edge. Only two rounded corners
/// are visible; the NSWindow itself remains exactly the size of the hit area.
pub(super) fn paper(visible: NSSize, full: NSSize, edge: Edge) -> Bounds<Pixels> {
    let full = NSSize::new(
        full.width.max(visible.width),
        full.height.max(visible.height),
    );
    let (x, y, w, h) = match edge {
        Edge::Left => (visible.width - full.width, 0., full.width, visible.height),
        Edge::Right => (0., 0., full.width, visible.height),
        Edge::Top => (0., visible.height - full.height, visible.width, full.height),
    };
    Bounds::new(
        point(px(x as f32), px(y as f32)),
        size(px(w as f32), px(h as f32)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::macos::{dock::place, frame};
    #[test]
    fn edges_stay_anchored_in_both_directions() {
        let area = frame([-1200, 40, 1200, 860]);
        let note = frame([-972, 150, 350, 350]);
        for edge in [Edge::Left, Edge::Right, Edge::Top] {
            let open = place(note, area, edge, false);
            let tab = place(note, area, edge, true);
            for (from, to) in [(open, tab), (tab, open)] {
                assert_eq!(interpolate(from, to, edge, 0.), from);
                assert_eq!(interpolate(from, to, edge, 1.), to);
                for tick in 1..100 {
                    let f = interpolate(from, to, edge, tick as f32 / 100.);
                    assert!(f.size.width >= 16. && f.size.height >= 16.);
                    match edge {
                        Edge::Left => assert_eq!(f.origin.x, -1200.),
                        Edge::Right => assert_eq!(f.origin.x + f.size.width, 0.),
                        Edge::Top => {
                            assert_eq!(f.origin.y + f.size.height, 900.);
                            assert!(
                                (f.origin.x + f.size.width / 2. - (open.origin.x + 175.)).abs()
                                    <= 1.
                            );
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn only_desktop_corners_are_exposed() {
        let full = NSSize::new(350., 350.);
        let side = NSSize::new(16., 144.);
        let left = paper(side, full, Edge::Left);
        let right = paper(side, full, Edge::Right);
        let top = paper(NSSize::new(168., 16.), full, Edge::Top);
        assert!(left.left() < px(-15.) && left.right() == px(16.));
        assert!(right.left() == px(0.) && right.right() > px(31.));
        assert!(top.top() < px(-15.) && top.bottom() == px(16.));
    }
}
