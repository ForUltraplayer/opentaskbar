use crate::flyout::*;

/// `m:ss` caption for `FlyoutBlock::SeekSlider`.
pub fn slide_offset(edge: FlyoutEdge, n: i32) -> (i32, i32) {
    match edge {
        FlyoutEdge::Bottom => (0, n),
        FlyoutEdge::Top => (0, -n),
        FlyoutEdge::Left => (-n, 0),
        FlyoutEdge::Right => (n, 0),
    }
}

pub fn format_clock(secs: u32) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}
