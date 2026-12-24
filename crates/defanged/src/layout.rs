//! Page sizes on screen and in pixels.

use defanged_ipc::{Dimensions, MAX_PIXELS, MAX_SIDE};
use eframe::egui::Vec2;

/// Zoom levels. At 1 the page fits the window.
const ZOOM_LEVELS: [f32; 9] = [1.0, 1.25, 1.5, 2.0, 2.5, 3.0, 4.0, 6.0, 8.0];

/// Returns the next larger zoom level, or the largest one.
pub(crate) fn zoom_in(zoom: f32) -> f32 {
    let next = ZOOM_LEVELS.into_iter().find(|level| *level > zoom);
    next.unwrap_or(8.0)
}

/// Returns the next smaller zoom level, or the smallest one.
pub(crate) fn zoom_out(zoom: f32) -> f32 {
    let next = ZOOM_LEVELS.into_iter().rev().find(|level| *level < zoom);
    next.unwrap_or(1.0)
}

/// Returns the largest size in pixels for a page, given the space for it in
/// points. Stays within the protocol and graphics card limits.
#[expect(
    clippy::arithmetic_side_effects,
    reason = "`Vec2` uses floats, which cannot overflow"
)]
pub(crate) fn render_bounds(
    space: Vec2,
    pixels_per_point: f32,
    zoom: f32,
    max_texture_side: usize,
) -> Option<Dimensions> {
    let max_side = u32::try_from(max_texture_side).map_or(MAX_SIDE, |side| side.min(MAX_SIDE));
    let mut size = space * pixels_per_point * zoom;
    let excess = size.x * size.y / to_float(MAX_PIXELS);
    if excess > 1.0 {
        size /= excess.sqrt();
    }
    let side = |length: f32| to_pixels(length).clamp(1, max_side);
    Dimensions::new(side(size.x), side(size.y)).ok()
}

/// Returns the size in points to show an image rendered within `bounds`.
///
/// PDF pages already fill the bounds. Small images do not, because the worker
/// never enlarges them, so zooming enlarges them here.
#[expect(
    clippy::arithmetic_side_effects,
    reason = "`Vec2` uses floats, which cannot overflow"
)]
pub(crate) fn display_size(
    image: Dimensions,
    bounds: Dimensions,
    pixels_per_point: f32,
    zoom: f32,
) -> Vec2 {
    let size = Vec2::new(to_float(image.width()), to_float(image.height()));
    let bounds = Vec2::new(to_float(bounds.width()), to_float(bounds.height()));
    let scale = (bounds / size).min_elem().clamp(1.0, zoom.max(1.0));
    size * scale / pixels_per_point
}

#[expect(
    clippy::as_conversions,
    reason = "floats have no `TryFrom`, and this cast saturates and maps NaN to 0"
)]
fn to_pixels(length: f32) -> u32 {
    length.floor() as u32
}

#[expect(
    clippy::as_conversions,
    reason = "the loss of precision is far below one pixel for these sizes"
)]
fn to_float(length: u32) -> f32 {
    length as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(width: u32, height: u32) -> Dimensions {
        Dimensions::new(width, height).unwrap()
    }

    #[test]
    fn zoom_moves_through_the_levels() {
        assert!((zoom_in(1.0) - 1.25).abs() < f32::EPSILON);
        assert!((zoom_in(8.0) - 8.0).abs() < f32::EPSILON);
        assert!((zoom_out(1.25) - 1.0).abs() < f32::EPSILON);
        assert!((zoom_out(1.0) - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn bounds_follow_the_screen_and_zoom() {
        let bounds = render_bounds(Vec2::new(400.0, 300.0), 2.0, 1.5, 16_384);
        assert_eq!(bounds, Some(size(1200, 900)));
    }

    #[test]
    fn bounds_stay_within_the_limits() {
        let bounds = |x, y, texture| render_bounds(Vec2::new(x, y), 2.0, 8.0, texture).unwrap();
        let large = bounds(4000.0, 3000.0, 16_384);
        assert!(large.width() * large.height() <= MAX_PIXELS);
        assert!(large.width() > 6000);
        assert_eq!(bounds(4000.0, 1.0, 2048).width(), 2048);
        for odd in [0.0, -5.0, f32::NAN] {
            assert_eq!(bounds(odd, odd, 2048), size(1, 1));
        }
    }

    #[test]
    fn small_images_grow_only_with_zoom() {
        let bounds = size(800, 800);
        let shown = |image, zoom| display_size(image, bounds, 1.0, zoom);
        assert_eq!(shown(size(100, 50), 1.0), Vec2::new(100.0, 50.0));
        assert_eq!(shown(size(100, 50), 2.0), Vec2::new(200.0, 100.0));
        // A page that fills the bounds is already at its final size.
        assert_eq!(shown(size(800, 400), 2.0), Vec2::new(800.0, 400.0));
    }
}
