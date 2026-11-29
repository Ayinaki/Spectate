use gpui::{App, Bounds, DisplayId, Pixels, Size, point, px, size};
use spectate_store::WindowSize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlacementMode {
    /// Debug default: bottom half of the secondary display, full width.
    SecondaryBottom,
    /// Normal window behaviour: restore the saved size on the primary display.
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
    let placed = bottom_half(area);
    tracing::info!(
        ?primary,
        x = f32::from(area.origin.x),
        y = f32::from(area.origin.y),
        width = f32::from(area.size.width),
        height = f32::from(area.size.height),
        placed_y = f32::from(placed.origin.y),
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
        .unwrap_or_else(|| size(px(1280.0), px(720.0)));

    Some((centered_in(area, wanted), display.id()))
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
/// GPUI treats these as client bounds and places the frame at the requested
/// origin, so the title bar pushes the client one bar height lower and the
/// frame bottom ends slightly below the display edge. The difference is a
/// dozen pixels at 100% scaling.
pub fn bottom_half(area: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds::new(
        point(area.origin.x, area.origin.y + area.size.height * 0.5),
        size(area.size.width, area.size.height * 0.5),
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
    fn bottom_half_keeps_the_width_and_anchors_low() {
        let area = Bounds::new(point(px(1920.0), px(0.0)), size(px(2560.0), px(1440.0)));
        let placed = bottom_half(area);

        assert_eq!(placed.origin, point(px(1920.0), px(720.0)));
        assert_eq!(placed.size, size(px(2560.0), px(720.0)));
    }
}
