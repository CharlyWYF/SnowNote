// AppKit screen coordinates are logical points with a bottom-left origin.
use objc2_foundation::{NSPoint, NSRect, NSSize};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edge {
    Left,
    Right,
    Top,
}

pub fn snap(frame: NSRect, area: NSRect) -> Option<Edge> {
    let l = frame.origin.x - area.origin.x;
    let r = area.size.width - l - frame.size.width;
    let t = area.origin.y + area.size.height - frame.origin.y - frame.size.height;
    [(t, Edge::Top), (l, Edge::Left), (r, Edge::Right)]
        .into_iter()
        .filter(|(gap, _)| *gap <= 12.)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, edge)| edge)
}

pub fn place(original: NSRect, area: NSRect, edge: Edge, folded: bool) -> NSRect {
    let mut size = original.size;
    if folded {
        size = match edge {
            Edge::Top => NSSize::new(168., 20.),
            _ => NSSize::new(20., 144.),
        };
    }
    let left = area.origin.x;
    let bottom = area.origin.y;
    let right = left + (area.size.width - size.width).max(0.);
    let top = bottom + (area.size.height - size.height).max(0.);
    let x = match edge {
        Edge::Left => left,
        Edge::Right => right,
        Edge::Top => original.origin.x.clamp(left, right),
    };
    let y = match edge {
        Edge::Top => top,
        _ => (original.origin.y + original.size.height - size.height).clamp(bottom, top),
    };
    NSRect::new(NSPoint::new(x, y), size)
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
        assert_eq!(place(w, a, Edge::Right, true), rect(980., 496., 20., 144.));
        assert_eq!(place(w, a, Edge::Right, false), w);
        assert_eq!(place(w, a, Edge::Top, true), rect(680., 780., 168., 20.));
    }
}

pub fn contains(frame: NSRect, p: NSPoint) -> bool {
    (frame.origin.x..frame.origin.x + frame.size.width).contains(&p.x)
        && (frame.origin.y..frame.origin.y + frame.size.height).contains(&p.y)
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
