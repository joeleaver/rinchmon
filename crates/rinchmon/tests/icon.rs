//! The app's icon: the window carries the logo, drawn from the SVG named
//! after the app id, and the icon theme files packaging installs are there.

use std::path::{Path, PathBuf};

use resvg::usvg;
use rinchmon::app::{APP_ID, WINDOW_ICON, window_props};
use rinchmon::settings::Settings;

/// The icon theme directory in the repository, laid out as `hicolor`.
fn hicolor() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icons/hicolor")
}

#[test]
fn the_window_carries_the_icon() {
    let props = window_props(&Settings::default());
    assert_eq!(props.icon, Some(WINDOW_ICON));
}

#[test]
fn the_window_icon_is_the_logo_drawn_256_pixels_a_side() {
    let decoder = png::Decoder::new(std::io::Cursor::new(WINDOW_ICON));
    let mut reader = decoder.read_info().expect("the window icon is a PNG");
    let mut pixels = vec![0; reader.output_buffer_size().expect("a sane size")];
    let frame = reader.next_frame(&mut pixels).expect("the PNG decodes");
    assert_eq!((frame.width, frame.height), (256, 256));
    assert_eq!(frame.color_type, png::ColorType::Rgba);
    assert_eq!(frame.bit_depth, png::BitDepth::Eight);

    let at = |x: usize, y: usize| &pixels[(y * 256 + x) * 4..][..4];
    // The corners are clear, around the flame.
    for (x, y) in [(0, 0), (255, 0), (0, 255), (255, 255)] {
        assert_eq!(at(x, y)[3], 0, "corner ({x}, {y}) is transparent");
    }
    // Low in the middle is the flame's pale core: opaque, and warm (more red
    // than blue), so the logo was really drawn, in its colours.
    let core = at(128, 200);
    assert_eq!(core[3], 255);
    assert!(core[0] > core[2], "the core is warm: {core:?}");
}

#[test]
fn the_icon_theme_files_are_named_after_the_app_id() {
    for path in [
        hicolor().join(format!("scalable/apps/{APP_ID}.svg")),
        hicolor().join(format!("symbolic/apps/{APP_ID}-symbolic.svg")),
    ] {
        let svg = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let tree = usvg::Tree::from_data(&svg, &usvg::Options::default())
            .unwrap_or_else(|e| panic!("{} is an SVG: {e}", path.display()));
        let size = tree.size();
        assert_eq!(size.width(), size.height(), "{} is square", path.display());
        assert!(
            tree.root().has_children(),
            "{} draws something",
            path.display()
        );
    }
}
