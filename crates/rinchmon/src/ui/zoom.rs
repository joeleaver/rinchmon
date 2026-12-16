//! Zoom: Ctrl − and + step through a browser's zoom levels, Ctrl 0 goes
//! back to 100 %, and the zoom is remembered. On a screen too small for the
//! whole overview at 100 %, the window first opens at the largest 5 % step
//! that fits.

use rinch::prelude::*;
use rinch::reactive::Effect;
use rinch::window::{set_zoom, zoom};

use super::Choices;

/// The logical size the window opens at at 100 %, in pixels: room for every
/// card above its floor. A window shorter than the cards' floors scrolls
/// the overview (the stylesheet says how).
pub const SMALLEST: (u32, u32) = (1_180, 1_060);

/// What a screen's height loses to the panel and the window's title bar.
const DESKTOP_CHROME: f64 = 80.0;

/// The zoom levels Ctrl − and + step through, as a browser's.
const LEVELS: [f64; 17] = [
    0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0,
];

/// The zoom level after `now`, one step larger when `larger`, else one step
/// smaller; `now` itself at either end.
#[must_use]
pub fn next_zoom(now: f64, larger: bool) -> f64 {
    const CLOSE: f64 = 0.005;
    if larger {
        LEVELS
            .into_iter()
            .find(|&level| level > now + CLOSE)
            .unwrap_or(now)
    } else {
        LEVELS
            .into_iter()
            .rev()
            .find(|&level| level < now - CLOSE)
            .unwrap_or(now)
    }
}

/// The zoom at which the overview fits a screen of `width` by `height`
/// logical pixels: 1 when it fits at 100 %, else the largest 5 % step below
/// that does, and never less than a quarter.
#[must_use]
pub fn fitting_zoom(width: f64, height: f64) -> f64 {
    let room =
        (width / f64::from(SMALLEST.0)).min((height - DESKTOP_CHROME) / f64::from(SMALLEST.1));
    if room >= 1.0 {
        return 1.0;
    }
    ((room * 20.0).floor() / 20.0).max(0.25)
}

/// The logical size the window opens at, to show the whole overview at
/// `zoom`: [`SMALLEST`] at 100 %, scaled with it.
#[must_use]
pub fn opening_size(zoom: f64) -> (u32, u32) {
    let scaled = |side: u32| pixels((f64::from(side) * zoom.clamp(LEVELS[0], LEVELS[16])).round());
    (scaled(SMALLEST.0), scaled(SMALLEST.1))
}

/// A whole number of pixels as a window side.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a side is rounded, and between a quarter and five times the overview's, under 6000"
)]
fn pixels(side: f64) -> u32 {
    side as u32
}

/// Listens for Ctrl −, + and 0 anywhere in the window.
pub(super) fn keys(choices: Choices) {
    on_app_key(move |key| {
        if !key.ctrl || !key.is_down() {
            return false;
        }
        let now = zoom();
        let wanted = match key.key.as_str() {
            "+" | "=" => next_zoom(now, true),
            "-" | "_" => next_zoom(now, false),
            "0" => 1.0,
            _ => return false,
        };
        let set = set_zoom(wanted);
        choices.change(|settings| settings.zoom = Some(set));
        true
    });
}

/// Sets the remembered zoom (the window opened at its size, through
/// [`opening_size`]), or, on a first run, the zoom that fits the screen,
/// once rinch knows the screens, and the window's size to match.
pub(super) fn fit_screen(choices: Choices) {
    if let Some(remembered) = choices.settings.with(|settings| settings.zoom) {
        set_zoom(remembered);
        return;
    }
    let decided = Signal::new(false);
    Effect::new(move || {
        let screens = outputs();
        if decided.get() || screens.is_empty() {
            return;
        }
        decided.set(true);
        // Where the window opens is the compositor's choice, and a Wayland
        // client cannot learn it: fit the smallest screen, so it fits on
        // any.
        let fit = screens
            .iter()
            .map(|screen| fitting_zoom(screen.size.0, screen.size.1))
            .fold(1.0, f64::min);
        if fit < 1.0 {
            let set = set_zoom(fit);
            let (width, height) = opening_size(set);
            set_current_window_size(f64::from(width), f64::from(height));
            choices.change(|settings| settings.zoom = Some(set));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{fitting_zoom, next_zoom, opening_size};

    #[test]
    fn the_window_opens_at_the_size_of_its_zoom() {
        assert_eq!(opening_size(1.0), (1_180, 1_060));
        assert_eq!(opening_size(0.9), (1_062, 954));
        assert_eq!(opening_size(1.25), (1_475, 1_325));
        assert_eq!(opening_size(0.0), (295, 265), "never below a quarter");
    }

    #[test]
    fn a_1080p_screen_opens_at_90_percent() {
        assert!((fitting_zoom(1_920.0, 1_080.0) - 0.9).abs() < 1e-9);
    }

    #[test]
    fn a_large_screen_opens_at_actual_size() {
        assert!((fitting_zoom(3_840.0, 2_160.0) - 1.0).abs() < 1e-9);
        assert!((fitting_zoom(2_560.0, 1_440.0) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_narrow_screen_is_fitted_by_its_width() {
        assert!((fitting_zoom(1_024.0, 1_440.0) - 0.85).abs() < 1e-9);
    }

    #[test]
    fn zoom_steps_as_a_browser_does() {
        assert!((next_zoom(1.0, true) - 1.1).abs() < 1e-9);
        assert!((next_zoom(1.0, false) - 0.9).abs() < 1e-9);
        assert!((next_zoom(0.85, false) - 0.8).abs() < 1e-9);
        assert!((next_zoom(0.85, true) - 0.9).abs() < 1e-9);
        assert!((next_zoom(5.0, true) - 5.0).abs() < 1e-9);
        assert!((next_zoom(0.25, false) - 0.25).abs() < 1e-9);
    }
}
