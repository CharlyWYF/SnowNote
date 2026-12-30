//! Signed distances to the usable screen edges, in the backend's native units.
//! Negative gaps mean the window extends past the work area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Edge {
    Left = -1,
    Right = 1,
    Top = 2,
}

impl Edge {
    pub fn from_saved(value: i32) -> Option<Self> {
        match value {
            -1 => Some(Self::Left),
            1 => Some(Self::Right),
            2 => Some(Self::Top),
            _ => None,
        }
    }
}

pub const TAB_WIDTH: i32 = 168;
pub const TAB_HEIGHT: i32 = 144;
pub const STAY_MARGIN: i32 = 20;

pub fn snap(left: f64, right: f64, top: f64, previous: Option<Edge>) -> Option<Edge> {
    let threshold = |edge| if previous == Some(edge) { 6. } else { 12. };
    if top <= threshold(Edge::Top) && top <= left.min(right) {
        Some(Edge::Top)
    } else if left <= threshold(Edge::Left) {
        Some(Edge::Left)
    } else if right <= threshold(Edge::Right) {
        Some(Edge::Right)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thresholds_preserve_windows_behavior() {
        assert_eq!(snap(12., 40., 30., None), Some(Edge::Left));
        assert_eq!(snap(12.5, 40., 30., None), None);
        assert_eq!(snap(7., 40., 30., Some(Edge::Left)), None);
        assert_eq!(snap(40., 6., 30., Some(Edge::Right)), Some(Edge::Right));
        assert_eq!(snap(40., 40., 7., Some(Edge::Top)), None);
        assert_eq!(snap(40., -3., 30., None), Some(Edge::Right));
    }
    #[test]
    fn corners_and_saved_codes() {
        assert_eq!(snap(4., 40., 4., None), Some(Edge::Top));
        assert_eq!(snap(4., 40., 5., None), Some(Edge::Left));
        assert_eq!(Edge::from_saved(0), None);
        for edge in [Edge::Left, Edge::Right, Edge::Top] {
            assert_eq!(Edge::from_saved(edge as i32), Some(edge));
        }
    }
}
