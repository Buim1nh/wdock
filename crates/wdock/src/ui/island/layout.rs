//! Pure geometry of the island: pill and panel sizes, the window frame, hit
//! rectangles and the easing between them.

use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;

use crate::services::privacy::Sensors;
use crate::ui::gfx::rect;

const HOVER_MARGIN: f32 = 8.0;
/// Fraction of the remaining distance covered per animation frame.
const EASE: f32 = 0.28;

const IDLE: (f32, f32) = (92.0, 26.0);
const WIDTH_MEDIA: f32 = 24.0;
const WIDTH_TIMER: f32 = 64.0;
/// Extra pill width per active privacy dot (microphone, camera).
pub(super) const WIDTH_DOT: f32 = 14.0;
pub(super) const NOTICE: (f32, f32) = (280.0, 46.0);
pub(super) const EXPANDED: (f32, f32) = (680.0, 240.0);
pub(super) const EXPANDED_RADIUS: f32 = 24.0;

/// What the pill shows when nothing is pointing at it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Content {
    Idle,
    Media { timer: bool },
    Timer,
}

pub(super) fn dots_width(sensors: Sensors) -> f32 {
    WIDTH_DOT * (u8::from(sensors.mic) + u8::from(sensors.camera)) as f32
}

pub(super) fn compact_size(content: Content) -> (f32, f32) {
    let extra = match content {
        Content::Idle => 0.0,
        Content::Media { timer: false } => WIDTH_MEDIA,
        Content::Timer => WIDTH_TIMER,
        Content::Media { timer: true } => WIDTH_MEDIA + WIDTH_TIMER,
    };
    (IDLE.0 + extra, IDLE.1)
}

/// The window rectangle for a pill of `size` pixels, hanging from the top of
/// `monitor` and centred on it.
pub(super) fn frame_rect(monitor: RECT, size: (f32, f32), scale: f32, bar_height: f32) -> RECT {
    let centre = (monitor.left + monitor.right) as f32 / 2.0;
    let (w, h) = (size.0.round() as i32, size.1.round() as i32);
    let left = (centre - w as f32 / 2.0).round() as i32;
    // Centre the compact pill in the bar; expanded panels keep the same top.
    let bar_px = (bar_height * scale).round();
    let content_px = crate::ui::topbar::content_height(bar_px, scale);
    let compact_px = (IDLE.1.min(bar_height.max(0.0)) * scale).round().min(content_px);
    // If the remaining space is odd, put the extra pixel below the pill.
    let top = monitor.top + ((content_px - compact_px).max(0.0) / 2.0).floor() as i32;
    RECT { left, top, right: left + w, bottom: top + h }
}

/// Keep the panel open while crossing its growing footprint and nearby edges.
pub(super) fn in_hover_area(monitor: RECT, scale: f32, bar_height: f32, point: POINT) -> bool {
    let bounds = frame_rect(monitor, (EXPANDED.0 * scale, EXPANDED.1 * scale), scale, bar_height);
    let margin = (HOVER_MARGIN * scale).ceil() as i32;
    point.x >= bounds.left - margin && point.x < bounds.right + margin
        && point.y >= bounds.top - margin && point.y < bounds.bottom + margin
}

/// Moves `current` towards `target`, snapping when close. Returns whether it arrived.
pub(super) fn approach(current: &mut f32, target: f32) -> bool {
    *current += (target - *current) * EASE;
    if (target - *current).abs() < 0.5 {
        *current = target;
    }
    *current == target
}

/// How far a pill of width `w` has grown from the idle capsule to the
/// expanded panel, 0.0 ..= 1.0.
#[cfg(test)]
fn expansion(w: f32, scale: f32) -> f32 {
    expansion_from(w, IDLE.0, scale)
}

/// How far a pill `w` pixels wide is from its compact width `compact` (DIPs)
/// to fully expanded: 0 at rest, 1 open.
pub(super) fn expansion_from(w: f32, compact: f32, scale: f32) -> f32 {
    // `w` is the integer client width; use the same pixel rounding as the
    // window frame so fractional-DPI compact widths really reach zero.
    let compact_px = (compact * scale).round();
    let span = ((EXPANDED.0 * scale).round() - compact_px).max(1.0);
    ((w - compact_px) / span).clamp(0.0, 1.0)
}

pub(super) fn ramp(value: f32, from: f32, to: f32) -> f32 {
    ((value - from) / (to - from)).clamp(0.0, 1.0)
}

/// Rectangles of the expanded panel, in pixels.
#[derive(Default, Clone, Copy)]
pub(super) struct PanelLayout {
    pub(super) art: D2D_RECT_F,
    pub(super) title: D2D_RECT_F,
    pub(super) artist: D2D_RECT_F,
    pub(super) bar: D2D_RECT_F,
    pub(super) elapsed: D2D_RECT_F,
    pub(super) length: D2D_RECT_F,
    pub(super) prev: D2D_RECT_F,
    pub(super) play: D2D_RECT_F,
    pub(super) next: D2D_RECT_F,
    pub(super) phase: D2D_RECT_F,
    pub(super) dec: D2D_RECT_F,
    pub(super) inc: D2D_RECT_F,
    pub(super) time: D2D_RECT_F,
    pub(super) toggle: D2D_RECT_F,
    pub(super) reset: D2D_RECT_F,
}

impl PanelLayout {
    pub(super) fn new(s: f32) -> Self {
        let r = |l: f32, t: f32, rr: f32, b: f32| rect(l * s, (t + 36.0) * s, rr * s, (b + 36.0) * s);
        Self {
            art: r(16.0, 20.0, 106.0, 110.0),
            title: r(118.0, 22.0, 380.0, 46.0),
            artist: r(118.0, 46.0, 380.0, 66.0),
            bar: r(156.0, 76.0, 380.0, 80.0),
            elapsed: r(156.0, 82.0, 220.0, 98.0),
            length: r(310.0, 82.0, 380.0, 98.0),
            prev: r(132.0, 116.0, 170.0, 150.0),
            play: r(181.0, 116.0, 219.0, 150.0),
            next: r(230.0, 116.0, 268.0, 150.0),
            phase: r(28.0, 158.0, 106.0, 192.0),
            dec: r(133.0, 158.0, 165.0, 192.0),
            time: r(166.0, 158.0, 224.0, 192.0),
            inc: r(225.0, 158.0, 257.0, 192.0),
            toggle: r(298.0, 158.0, 332.0, 192.0),
            reset: r(338.0, 158.0, 372.0, 192.0),
        }
    }
}

pub(super) fn contains(r: D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

/// Trackpads can deliver fractional wheel steps across several messages.
pub(super) fn wheel_step(remainder: &mut i32, delta: i16) -> i32 {
    *remainder += i32::from(delta);
    let steps = *remainder / 120;
    *remainder %= 120;
    steps
}

pub(super) fn tab_rect(index: usize, scale: f32) -> D2D_RECT_F {
    let left = (16.0 + index as f32 * 92.0) * scale;
    rect(left, 9.0 * scale, left + 86.0 * scale, 33.0 * scale)
}

pub(super) fn file_rect(index: usize, scale: f32) -> D2D_RECT_F {
    let top = (43.0 + index as f32 * 35.0) * scale;
    rect(16.0 * scale, top, (EXPANDED.0 - 16.0) * scale, top + 32.0 * scale)
}

pub(super) fn files_action_rect(index: usize, scale: f32) -> D2D_RECT_F {
    let left = if index == 0 { 16.0 } else { 346.0 };
    rect(left * scale, 204.0 * scale, (left + 318.0) * scale, 232.0 * scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn horizontal_trackpad_steps_accumulate_and_change_direction() {
        let mut remainder = 0;
        assert_eq!(wheel_step(&mut remainder, 40), 0);
        assert_eq!(wheel_step(&mut remainder, 80), 1);
        assert_eq!(wheel_step(&mut remainder, -60), 0);
        assert_eq!(wheel_step(&mut remainder, -60), -1);
    }

    fn monitor() -> RECT {
        RECT { left: 0, top: 0, right: 1920, bottom: 1080 }
    }

    #[test]
    fn frame_is_centred_and_hangs_from_the_top() {
        let r = frame_rect(monitor(), (400.0, 158.0), 1.0, 30.0);
        assert_eq!((r.left, r.right), (760, 1160));
        assert_eq!((r.top, r.bottom), (1, 159));
        let second = RECT { left: 1920, top: 0, right: 3840, bottom: 1080 };
        assert_eq!(frame_rect(second, (92.0, 26.0), 1.0, 30.0).left, 1920 + 960 - 46);
        // The gap scales with DPI.
        assert_eq!(frame_rect(monitor(), (92.0, 26.0), 2.0, 30.0).top, 3);
        assert_eq!(frame_rect(monitor(), (92.0, 26.0), 1.0, 40.0).top, 6);
        assert_eq!(frame_rect(monitor(), (115.0, 32.5), 1.25, 30.0).top, 1);
    }

    #[test]
    fn compact_widths_add_up() {
        assert_eq!(compact_size(Content::Idle).0, IDLE.0);
        assert_eq!(compact_size(Content::Media { timer: true }).0, IDLE.0 + WIDTH_MEDIA + WIDTH_TIMER);
        assert!(compact_size(Content::Timer).0 > compact_size(Content::Idle).0);
    }

    #[test]
    fn hover_area_covers_panel_and_scaled_margin() {
        assert!(in_hover_area(monitor(), 1.0, 30.0, POINT { x: 960, y: 100 }));
        assert!(in_hover_area(monitor(), 1.0, 30.0, POINT { x: 615, y: 4 }));
        assert!(!in_hover_area(monitor(), 1.0, 30.0, POINT { x: 610, y: 4 }));
        assert!(!in_hover_area(monitor(), 1.0, 30.0, POINT { x: 960, y: 260 }));
        assert!(in_hover_area(monitor(), 2.0, 30.0, POINT { x: 550, y: 100 }));
    }

    #[test]
    fn animation_converges_and_snaps() {
        let mut v = 92.0;
        let mut steps = 0;
        while !approach(&mut v, 400.0) {
            steps += 1;
            assert!(steps < 100, "never arrived");
        }
        assert_eq!(v, 400.0);
    }

    #[test]
    fn expansion_spans_idle_to_expanded() {
        assert_eq!(expansion(IDLE.0, 1.0), 0.0);
        assert_eq!(expansion(EXPANDED.0, 1.0), 1.0);
        assert_eq!(expansion(EXPANDED.0 * 2.0, 2.0), 1.0);
        let mid = expansion((IDLE.0 + EXPANDED.0) / 2.0, 1.0);
        assert!((mid - 0.5).abs() < 1e-5);
    }

    #[test]
    fn compact_fractional_dpi_is_fully_opaque() {
        for (width, scale) in [(201.0_f32, 1.25_f32), (203.0, 1.5), (92.0, 1.25)] {
            let actual_client_width = (width * scale).round();
            assert_eq!(expansion_from(actual_client_width, width, scale), 0.0);
            assert_eq!(1.0 - ramp(expansion_from(actual_client_width, width, scale), 0.0, 0.45), 1.0);
        }
    }

    #[test]
    fn panel_buttons_do_not_overlap() {
        let p = PanelLayout::new(1.0);
        let rects = [p.prev, p.play, p.next, p.phase, p.dec, p.time, p.inc, p.toggle, p.reset];
        for (i, a) in rects.iter().enumerate() {
            assert!(a.right <= EXPANDED.0 && a.bottom <= EXPANDED.1);
            for b in &rects[i + 1..] {
                assert!(a.right <= b.left || b.right <= a.left || a.bottom <= b.top || b.bottom <= a.top);
            }
        }
    }

    #[test]
    fn tabs_and_file_rows_stay_inside_expanded_panel() {
        for scale in [1.0, 1.25, 2.0] {
            for index in 0..3 {
                let r = tab_rect(index, scale);
                assert!(r.left >= 0.0 && r.right <= EXPANDED.0 * scale);
                assert!(r.top >= 0.0 && r.bottom <= file_rect(0, scale).top);
            }
            for index in 0..4 {
                let r = file_rect(index, scale);
                assert!(r.bottom <= EXPANDED.1 * scale);
            }
        }
    }
}
