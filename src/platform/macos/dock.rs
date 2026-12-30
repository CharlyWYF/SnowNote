// AppKit screen coordinates are logical points with a bottom-left origin.
use objc2_foundation::{NSPoint, NSRect, NSSize};

pub use crate::docking::Edge;
use crate::docking::{self, TAB_HEIGHT, TAB_WIDTH};

pub fn snap(frame: NSRect, area: NSRect) -> Option<Edge> {
    let l = frame.origin.x - area.origin.x;
    let r = area.size.width - l - frame.size.width;
    let t = area.origin.y + area.size.height - frame.origin.y - frame.size.height;
    docking::snap(l, r, t, None)
}

pub const STRIP: f64 = 16.;

pub fn place(original: NSRect, area: NSRect, edge: Edge, folded: bool) -> NSRect {
    // Clamp the expanded paper first so both states share one anchor.
    let mut f = original;
    let left = area.origin.x;
    let bottom = area.origin.y;
    let right = left + (area.size.width - f.size.width).max(0.);
    let top = bottom + (area.size.height - f.size.height).max(0.);
    f.origin.x = match edge {
        Edge::Left => left,
        Edge::Right => right,
        Edge::Top => f.origin.x.clamp(left, right),
    };
    f.origin.y = if edge == Edge::Top {
        top
    } else {
        f.origin.y.clamp(bottom, top)
    };
    if folded {
        match edge {
            Edge::Top => {
                let width = f.size.width.min(f64::from(TAB_WIDTH));
                f.origin.x += ((f.size.width - width) / 2.).round();
                f.origin.y += f.size.height - STRIP;
                f.size = NSSize::new(width, STRIP);
            }
            Edge::Left | Edge::Right => {
                let height = f.size.height.min(f64::from(TAB_HEIGHT));
                if edge == Edge::Right {
                    f.origin.x += f.size.width - STRIP;
                }
                f.origin.y += f.size.height - height;
                f.size = NSSize::new(STRIP, height);
            }
        }
    }
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
        NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
    }
    #[test]
    fn negative_display_and_insets() {
        let a = rect(-1440., 60., 1440., 810.);
        assert_eq!(snap(rect(-1428., 200., 320., 240.), a), Some(Edge::Left));
        assert_eq!(snap(rect(-1427., 200., 320., 240.), a), None);
        assert_eq!(snap(rect(-320., 200., 320., 240.), a), Some(Edge::Right));
        assert_eq!(snap(rect(-800., 630., 320., 240.), a), Some(Edge::Top));
        assert_eq!(snap(rect(-800., 60., 320., 240.), a), None);
    }
    #[test]
    fn strip_stays_inside_work_area() {
        let a = rect(0., 40., 1000., 760.);
        let w = rect(680., 400., 320., 240.);
        assert_eq!(
            place(w, a, Edge::Right, true),
            rect(984., 496., 16., f64::from(TAB_HEIGHT))
        );
        assert_eq!(place(w, a, Edge::Right, false), w);
        assert_eq!(
            place(w, a, Edge::Top, true),
            rect(756., 784., f64::from(TAB_WIDTH), 16.)
        );
    }
}

pub fn contains(frame: NSRect, p: NSPoint) -> bool {
    (frame.origin.x..frame.origin.x + frame.size.width).contains(&p.x)
        && (frame.origin.y..frame.origin.y + frame.size.height).contains(&p.y)
}

pub(super) fn stay_bounds(mut frame: NSRect, edge: Edge) -> NSRect {
    let margin = f64::from(docking::STAY_MARGIN);
    if edge != Edge::Left {
        frame.origin.x -= margin;
        frame.size.width += margin;
    }
    if edge != Edge::Right {
        frame.size.width += margin;
    }
    frame.origin.y -= margin;
    frame.size.height += margin;
    if edge != Edge::Top {
        frame.size.height += margin;
    }
    frame
}

#[test]
fn folded_hit_area_excludes_previous_content() {
    let area = NSRect::new(NSPoint::new(-1000., 30.), NSSize::new(1000., 800.));
    let original = NSRect::new(NSPoint::new(-700., 200.), NSSize::new(332., 232.));
    for edge in [Edge::Left, Edge::Right, Edge::Top] {
        let paper = place(original, area, edge, false);
        let strip = place(original, area, edge, true);
        let body = NSPoint::new(paper.origin.x + 100., paper.origin.y + 100.);
        assert!(contains(paper, body));
        assert!(!contains(strip, body));
        assert!(contains(
            strip,
            NSPoint::new(strip.origin.x + 5., strip.origin.y + 5.)
        ));
    }
}
