use gpui::{App, Bounds, DisplayId, Pixels, Size, WindowBounds, point, px, size};
use spectate_store::WindowSize;

const DEFAULT_WIDTH: f32 = 1600.0;
const DEFAULT_HEIGHT: f32 = 900.0;
/// A saved rectangle is reused only when at least this much of it sits on one
/// current monitor: enough title bar to grab and drag back into view.
const MIN_VISIBLE_WIDTH: f32 = 160.0;
const MIN_VISIBLE_HEIGHT: f32 = 60.0;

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

/// Whether the window is on screen while it is created.
///
/// A shipping launch creates it hidden. GPUI 0.2.2 shows a window before the
/// first frame exists, and a Windows window has no surface to paint until
/// then. GPUI draws one frame inside `open_window` before it returns, so the
/// show that follows puts the app's own background on screen first.
///
/// A development run opens on the secondary display without taking focus, and
/// this GPUI version has no show-without-activate call, so it keeps the
/// placement GPUI applies at creation and stays visible from creation.
pub fn visible_at_creation(mode: PlacementMode) -> bool {
    mode == PlacementMode::SecondaryBottom
}

pub fn initial_bounds(
    cx: &App,
    mode: PlacementMode,
    saved: Option<WindowSize>,
) -> Option<(WindowBounds, DisplayId)> {
    match mode {
        PlacementMode::SecondaryBottom => {
            secondary_bottom(cx).map(|(bounds, id)| (WindowBounds::Windowed(bounds), id))
        }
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

fn saved_bounds(cx: &App, saved: Option<WindowSize>) -> Option<(WindowBounds, DisplayId)> {
    let displays = cx.displays();
    if displays.is_empty() {
        return None;
    }

    let primary = cx.primary_display().map(|display| display.id());
    let primary_index = displays
        .iter()
        .position(|display| Some(display.id()) == primary)
        .unwrap_or(0);
    let areas: Vec<Bounds<Pixels>> = displays.iter().map(|display| display.bounds()).collect();

    let (bounds, index) = restore(saved, &areas, primary_index);
    Some((bounds, displays[index].id()))
}

/// Where the window opens for a saved rectangle.
///
/// The rectangle is reused when at least `MIN_VISIBLE_WIDTH` by
/// `MIN_VISIBLE_HEIGHT` logical pixels of it sit on a current monitor, and the
/// monitor with the most of it wins. Otherwise the window opens centred on the
/// primary monitor, at the saved size when it fits there and at the default
/// size when it does not. A monitor that is gone then costs the window its
/// corner, not its shape. A maximized window keeps the saved rectangle as the
/// size it returns to.
fn restore(
    saved: Option<WindowSize>,
    areas: &[Bounds<Pixels>],
    primary: usize,
) -> (WindowBounds, usize) {
    let maximized = saved.is_some_and(|saved| saved.maximized);
    let placed = saved
        .and_then(|saved| on_a_monitor(saved, areas))
        .map(|(index, rect)| {
            let bounds = if maximized {
                WindowBounds::Maximized(rect)
            } else {
                WindowBounds::Windowed(rect)
            };
            (bounds, index)
        });

    placed.unwrap_or_else(|| {
        let wanted = saved
            .and_then(WindowSize::sane)
            .map(|saved| size(px(saved.width), px(saved.height)))
            .filter(|wanted| fits(*wanted, areas[primary]))
            .unwrap_or_else(default_size);
        let rect = centered_in(areas[primary], wanted);
        let bounds = if maximized {
            WindowBounds::Maximized(rect)
        } else {
            WindowBounds::Windowed(rect)
        };
        (bounds, primary)
    })
}

/// The saved rectangle and the monitor it sits on, or None when too little of
/// it would show.
fn on_a_monitor(saved: WindowSize, areas: &[Bounds<Pixels>]) -> Option<(usize, Bounds<Pixels>)> {
    let saved = saved.sane()?;
    let (Some(x), Some(y)) = (saved.x, saved.y) else {
        return None;
    };
    let rect = Bounds::new(point(px(x), px(y)), size(px(saved.width), px(saved.height)));

    let mut best: Option<(usize, f32)> = None;
    for (index, area) in areas.iter().enumerate() {
        let width = (f32::from(area.origin.x) + f32::from(area.size.width))
            .min(f32::from(rect.origin.x) + f32::from(rect.size.width))
            - f32::from(area.origin.x).max(f32::from(rect.origin.x));
        let height = (f32::from(area.origin.y) + f32::from(area.size.height))
            .min(f32::from(rect.origin.y) + f32::from(rect.size.height))
            - f32::from(area.origin.y).max(f32::from(rect.origin.y));
        if width < MIN_VISIBLE_WIDTH || height < MIN_VISIBLE_HEIGHT {
            continue;
        }
        if best.is_none_or(|(_, most)| width * height > most) {
            best = Some((index, width * height));
        }
    }

    best.map(|(index, _)| (index, rect))
}

/// The saved form of a window's bounds. Fullscreen is left alone: the restore
/// rectangle is already what the window had before it went fullscreen.
pub fn geometry(bounds: WindowBounds) -> Option<WindowSize> {
    let (rect, maximized) = match bounds {
        WindowBounds::Windowed(rect) => (rect, false),
        WindowBounds::Maximized(rect) => (rect, true),
        WindowBounds::Fullscreen(_) => return None,
    };
    let saved = WindowSize {
        width: f32::from(rect.size.width),
        height: f32::from(rect.size.height),
        x: Some(f32::from(rect.origin.x)),
        y: Some(f32::from(rect.origin.y)),
        maximized,
    };
    saved.sane().map(|_| saved)
}

/// The rectangle with a size forced for this run. The place stays, and a
/// maximized window becomes windowed so the forced size is what shows.
pub fn force_size(bounds: WindowBounds, forced: Option<(f32, f32)>) -> WindowBounds {
    let Some((width, height)) = forced else {
        return bounds;
    };
    WindowBounds::Windowed(Bounds {
        origin: bounds.get_bounds().origin,
        size: size(px(width), px(height)),
    })
}

/// True when the window shows something the settings do not hold yet, so a
/// move or resize that lands where it already was queues no write.
pub fn saves_geometry(saved: Option<WindowSize>, next: WindowSize) -> bool {
    saved != Some(next)
}

/// The rectangle a closing window has to write, or None when the settings
/// already hold it. The shutdown save writes what this returns.
pub fn close_geometry(current: WindowBounds, saved: Option<WindowSize>) -> Option<WindowSize> {
    let next = geometry(current)?;
    saves_geometry(saved, next).then_some(next)
}

/// Whether a window of `wanted` fits inside `area`.
fn fits(wanted: Size<Pixels>, area: Bounds<Pixels>) -> bool {
    wanted.width <= area.size.width && wanted.height <= area.size.height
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

    fn saved(x: f32, y: f32, width: f32, height: f32, maximized: bool) -> WindowSize {
        WindowSize {
            width,
            height,
            x: Some(x),
            y: Some(y),
            maximized,
        }
    }

    fn two_monitors() -> [Bounds<Pixels>; 2] {
        [
            Bounds::new(point(px(0.0), px(0.0)), size(px(1920.0), px(1080.0))),
            Bounds::new(point(px(1920.0), px(0.0)), size(px(2560.0), px(1440.0))),
        ]
    }

    #[test]
    fn a_saved_rectangle_opens_where_it_was() {
        let monitors = two_monitors();
        let geometry = saved(2400.0, 200.0, 1200.0, 800.0, false);

        let (bounds, index) = restore(Some(geometry), &monitors, 0);

        assert_eq!(index, 1);
        assert_eq!(
            bounds,
            WindowBounds::Windowed(Bounds::new(
                point(px(2400.0), px(200.0)),
                size(px(1200.0), px(800.0)),
            ))
        );
    }

    #[test]
    fn a_rectangle_on_a_missing_monitor_opens_on_the_primary() {
        let monitors = two_monitors();
        let geometry = saved(6000.0, 300.0, 1200.0, 800.0, false);

        let (bounds, index) = restore(Some(geometry), &monitors[..1], 0);

        let primary = monitors[0];
        assert_eq!(index, 0);
        assert_eq!(
            bounds,
            WindowBounds::Windowed(centered_in(primary, size(px(1200.0), px(800.0))))
        );
    }

    #[test]
    fn a_rejected_position_keeps_a_size_that_fits() {
        let monitors = two_monitors();
        // The place is gone, but the shape fits the monitor that is left.
        let geometry = saved(6000.0, 300.0, 900.0, 700.0, false);

        let (bounds, index) = restore(Some(geometry), &monitors[..1], 0);

        assert_eq!(index, 0);
        assert_eq!(bounds.get_bounds().size, size(px(900.0), px(700.0)));
        assert_eq!(
            bounds,
            WindowBounds::Windowed(centered_in(monitors[0], size(px(900.0), px(700.0))))
        );
    }

    #[test]
    fn a_saved_size_larger_than_the_monitor_falls_back_to_the_default() {
        let monitors = two_monitors();
        let geometry = saved(6000.0, 300.0, 2400.0, 1600.0, false);

        let (bounds, index) = restore(Some(geometry), &monitors[..1], 0);

        assert_eq!(index, 0);
        assert_eq!(
            bounds,
            WindowBounds::Windowed(centered_in(monitors[0], default_size()))
        );
    }

    #[test]
    fn a_rectangle_with_too_little_showing_opens_on_the_primary() {
        let monitors = two_monitors();
        // Ten pixels of the right edge would show, less than the minimum.
        let geometry = saved(-790.0, 300.0, 800.0, 600.0, false);

        let (bounds, index) = restore(Some(geometry), &monitors, 0);

        assert_eq!(index, 0);
        assert_eq!(
            bounds,
            WindowBounds::Windowed(centered_in(monitors[0], size(px(800.0), px(600.0))))
        );
    }

    #[test]
    fn a_window_below_the_minimum_opens_at_the_default_size() {
        let monitors = two_monitors();

        let (bounds, index) = restore(Some(saved(100.0, 100.0, 500.0, 400.0, false)), &monitors, 1);

        assert_eq!(index, 1);
        assert_eq!(
            bounds,
            WindowBounds::Windowed(centered_in(monitors[1], default_size()))
        );
    }

    #[test]
    fn an_older_saved_size_without_a_place_opens_centred_on_the_primary() {
        let monitors = two_monitors();
        let geometry = WindowSize {
            width: 1000.0,
            height: 600.0,
            x: None,
            y: None,
            maximized: false,
        };

        let (bounds, index) = restore(Some(geometry), &monitors, 1);

        assert_eq!(index, 1);
        assert_eq!(
            bounds,
            WindowBounds::Windowed(centered_in(monitors[1], size(px(1000.0), px(600.0))))
        );
    }

    #[test]
    fn a_maximized_window_keeps_its_restore_rectangle() {
        let monitors = two_monitors();
        let geometry = saved(2000.0, 100.0, 1200.0, 800.0, true);

        let (bounds, index) = restore(Some(geometry), &monitors, 0);

        assert_eq!(index, 1);
        assert!(matches!(bounds, WindowBounds::Maximized(_)));
        // Unmaximizing returns the window to this rectangle.
        assert_eq!(
            bounds.get_bounds(),
            Bounds::new(point(px(2000.0), px(100.0)), size(px(1200.0), px(800.0)))
        );
    }

    #[test]
    fn a_maximized_window_on_a_missing_monitor_opens_maximized_on_the_primary() {
        let monitors = two_monitors();
        let geometry = saved(6000.0, 100.0, 1200.0, 800.0, true);

        let (bounds, index) = restore(Some(geometry), &monitors[..1], 0);

        assert_eq!(index, 0);
        assert!(matches!(bounds, WindowBounds::Maximized(_)));
        assert_eq!(bounds.get_bounds().size, size(px(1200.0), px(800.0)));
    }

    #[test]
    fn the_window_bounds_round_trip_with_the_maximized_state() {
        let rect = Bounds::new(point(px(-1920.0), px(40.0)), size(px(1400.0), px(900.0)));

        assert_eq!(
            geometry(WindowBounds::Windowed(rect)),
            Some(saved(-1920.0, 40.0, 1400.0, 900.0, false))
        );
        assert_eq!(
            geometry(WindowBounds::Maximized(rect)),
            Some(saved(-1920.0, 40.0, 1400.0, 900.0, true))
        );
        assert_eq!(geometry(WindowBounds::Fullscreen(rect)), None);
    }

    #[test]
    fn an_unchanged_rectangle_is_not_saved_again() {
        let geometry = saved(100.0, 100.0, 900.0, 700.0, false);

        assert!(saves_geometry(None, geometry));
        assert!(!saves_geometry(Some(geometry), geometry));
        assert!(saves_geometry(
            Some(geometry),
            saved(100.0, 100.0, 901.0, 700.0, false)
        ));
    }

    #[test]
    fn a_forced_size_keeps_the_place_and_leaves_maximized() {
        let rect = Bounds::new(point(px(100.0), px(200.0)), size(px(1600.0), px(900.0)));

        assert_eq!(
            force_size(WindowBounds::Maximized(rect), Some((1280.0, 720.0))),
            WindowBounds::Windowed(Bounds::new(
                point(px(100.0), px(200.0)),
                size(px(1280.0), px(720.0))
            ))
        );
        // No forced size leaves the saved rectangle alone.
        assert_eq!(
            force_size(WindowBounds::Windowed(rect), None),
            WindowBounds::Windowed(rect)
        );
    }

    #[test]
    fn the_close_rectangle_is_written_only_when_it_moved() {
        let start = saved(100.0, 100.0, 900.0, 700.0, false);
        let moved = Bounds::new(point(px(400.0), px(60.0)), size(px(1100.0), px(760.0)));

        assert_eq!(
            close_geometry(WindowBounds::Windowed(moved), Some(start)),
            Some(saved(400.0, 60.0, 1100.0, 760.0, false))
        );
        // A close that did not move the window queues no second write.
        assert_eq!(
            close_geometry(
                WindowBounds::Windowed(moved),
                Some(saved(400.0, 60.0, 1100.0, 760.0, false))
            ),
            None
        );
        // Fullscreen keeps the rectangle it had before, so it writes nothing.
        assert_eq!(
            close_geometry(WindowBounds::Fullscreen(moved), Some(start)),
            None
        );
    }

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

    #[test]
    fn a_restored_window_is_hidden_until_the_first_frame() {
        // The saved placement opens hidden, so no unpainted surface shows;
        // the development placement keeps its focus-free show at creation.
        assert!(!visible_at_creation(PlacementMode::Saved));
        assert!(visible_at_creation(PlacementMode::SecondaryBottom));
    }
}
