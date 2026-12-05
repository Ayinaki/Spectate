use gpui::{App, Bounds, DisplayId, Pixels, Size, point, px, size};
use spectate_store::WindowSize;

const DEFAULT_WIDTH: f32 = 1600.0;
const DEFAULT_HEIGHT: f32 = 900.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlacementMode {
    /// Debug default: bottom half of the secondary display, full width.
    SecondaryBottom,
    /// Normal window behaviour: restore the saved size on the primary display.
    /// A first run opens at 1600x900 and clamps to a smaller display.
    Saved,
}

pub fn mode() -> PlacementMode {
    match std::env::var("SPECTATE_WINDOW_PLACEMENT").ok().as_deref() {
        Some("secondary-bottom") => PlacementMode::SecondaryBottom,
        Some("saved") => PlacementMode::Saved,
        _ if cfg!(debug_assertions) => PlacementMode::SecondaryBottom,
        _ => PlacementMode::Saved,
    }
}

pub fn initial_bounds(
    cx: &App,
    mode: PlacementMode,
    saved: Option<WindowSize>,
) -> Option<(Bounds<Pixels>, DisplayId)> {
    match mode {
        PlacementMode::SecondaryBottom => secondary_bottom(cx),
        PlacementMode::Saved => saved_bounds(cx, saved),
    }
}

fn secondary_bottom(cx: &App) -> Option<(Bounds<Pixels>, DisplayId)> {
    let displays = cx.displays();
    let primary = cx.primary_display().map(|display| display.id());
    let display = displays
        .iter()
        .find(|display| Some(display.id()) != primary)
        .or_else(|| displays.first())?;

    let area = display.bounds();
    let placed = match requested_size() {
        Some(wanted) => bottom_anchored(area, wanted),
        None => bottom_half(area),
    };
    tracing::info!(
        ?primary,
        x = f32::from(area.origin.x),
        y = f32::from(area.origin.y),
        width = f32::from(area.size.width),
        height = f32::from(area.size.height),
        placed_y = f32::from(placed.origin.y),
        placed_width = f32::from(placed.size.width),
        placed_height = f32::from(placed.size.height),
        "placing window on the secondary display"
    );

    Some((placed, display.id()))
}

fn saved_bounds(cx: &App, saved: Option<WindowSize>) -> Option<(Bounds<Pixels>, DisplayId)> {
    let display = match cx.primary_display() {
        Some(display) => display,
        None => cx.displays().into_iter().next()?,
    };

    let area = display.bounds();
    let wanted = saved
        .and_then(WindowSize::sane)
        .map(|saved| size(px(saved.width), px(saved.height)))
        .unwrap_or_else(default_size);

    Some((centered_in(area, wanted), display.id()))
}

fn default_size() -> Size<Pixels> {
    size(px(DEFAULT_WIDTH), px(DEFAULT_HEIGHT))
}

fn centered_in(area: Bounds<Pixels>, wanted: Size<Pixels>) -> Bounds<Pixels> {
    let window_size = wanted.min(&area.size);
    let origin = point(
        area.origin.x + (area.size.width - window_size.width) * 0.5,
        area.origin.y + (area.size.height - window_size.height) * 0.5,
    );
    Bounds::new(origin, window_size)
}

/// Full width, half height, anchored to the bottom edge of the display.
///
/// This GPUI version exposes only full display bounds, not a work area. The
/// platform layer aligns the client bottom to the monitor work area so the
/// title bar and taskbar cannot push the playback strip off screen.
pub fn bottom_half(area: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds::new(
        point(area.origin.x, area.origin.y + area.size.height * 0.5),
        size(area.size.width, area.size.height * 0.5),
    )
}

/// Debug-only size override for the three-size shell pass. The window still
/// lands on the secondary display and stays bottom-anchored.
fn requested_size() -> Option<Size<Pixels>> {
    if !cfg!(debug_assertions) {
        return None;
    }
    parse_window_size(&std::env::var("SPECTATE_WINDOW_SIZE").ok()?)
}

fn parse_window_size(raw: &str) -> Option<Size<Pixels>> {
    let (width, height) = raw
        .trim()
        .split_once('x')
        .or_else(|| raw.trim().split_once('X'))?;
    let width: f32 = width.trim().parse().ok()?;
    let height: f32 = height.trim().parse().ok()?;
    if !(640.0..=8192.0).contains(&width) || !(480.0..=8192.0).contains(&height) {
        return None;
    }
    Some(size(px(width), px(height)))
}

fn bottom_anchored(area: Bounds<Pixels>, wanted: Size<Pixels>) -> Bounds<Pixels> {
    let window_size = wanted.min(&area.size);
    Bounds::new(
        point(
            area.origin.x,
            area.origin.y + area.size.height - window_size.height,
        ),
        window_size,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_size_is_centred_on_the_display() {
        let area = Bounds::new(point(px(0.0), px(0.0)), size(px(1920.0), px(1080.0)));
        let placed = centered_in(area, size(px(1000.0), px(600.0)));

        assert_eq!(placed.origin, point(px(460.0), px(240.0)));
        assert_eq!(placed.size, size(px(1000.0), px(600.0)));
    }

    #[test]
    fn a_size_larger_than_the_display_is_clamped() {
        let area = Bounds::new(point(px(0.0), px(0.0)), size(px(1920.0), px(1080.0)));
        let placed = centered_in(area, size(px(4000.0), px(3000.0)));

        assert_eq!(placed.origin, point(px(0.0), px(0.0)));
        assert_eq!(placed.size, size(px(1920.0), px(1080.0)));
    }

    #[test]
    fn a_first_run_is_1600_by_900() {
        assert_eq!(default_size(), size(px(1600.0), px(900.0)));
    }

    #[test]
    fn a_first_run_fits_a_smaller_display() {
        let area = Bounds::new(point(px(0.0), px(0.0)), size(px(1536.0), px(864.0)));
        let placed = centered_in(area, default_size());

        assert_eq!(placed.origin, point(px(0.0), px(0.0)));
        assert_eq!(placed.size, size(px(1536.0), px(864.0)));
    }

    #[test]
    fn bottom_half_keeps_the_width_and_anchors_low() {
        let area = Bounds::new(point(px(1920.0), px(0.0)), size(px(2560.0), px(1440.0)));
        let placed = bottom_half(area);

        assert_eq!(placed.origin, point(px(1920.0), px(720.0)));
        assert_eq!(placed.size, size(px(2560.0), px(720.0)));
    }

    #[test]
    fn the_debug_size_override_is_bottom_anchored() {
        let area = Bounds::new(point(px(1920.0), px(0.0)), size(px(2560.0), px(1440.0)));
        let placed = bottom_anchored(area, size(px(640.0), px(480.0)));

        assert_eq!(placed.origin, point(px(1920.0), px(960.0)));
        assert_eq!(placed.size, size(px(640.0), px(480.0)));
    }

    #[test]
    fn parses_debug_window_sizes() {
        assert_eq!(
            parse_window_size("900x600"),
            Some(size(px(900.0), px(600.0)))
        );
        assert_eq!(parse_window_size("639x480"), None);
        assert_eq!(parse_window_size("nonsense"), None);
    }
}
