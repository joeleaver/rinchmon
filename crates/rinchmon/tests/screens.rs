//! Screenshots of the window, to review a change to the overview side by
//! side with what it looked like before: run on both, and compare.
//!
//! ```text
//! RINCHMON_SCREENS=/some/dir cargo test --release -p rinchmon --test screens -- --ignored
//! ```
//!
//! Each machine is drawn at the size the window opens at, at a short window
//! that scrolls, and at a large one; the desktop is drawn once more, at its
//! opening size, with a layout file from a newer rinchmon, to show the
//! notice under the bar. The desktop and a server are drawn once more each,
//! tall enough to show every card, with a layout of every widget and the
//! ready-made Each disk and Each interface below the default's cards
//! ([`every_widget`]). It is ignored by plain `cargo test`:
//! it is a tool for review, not a check.

#[expect(
    dead_code,
    reason = "the layout of every widget is shared with steady_frame, which draws it by hand; this one mounts it"
)]
mod every_widget;
#[expect(
    dead_code,
    reason = "the window tests' shared support; this one draws fixtures as they are, never a copied tree"
)]
mod fixture;
#[expect(
    dead_code,
    reason = "the window tests' shared support; this one mounts at sizes of its own"
)]
mod support;

use std::path::{Path, PathBuf};

use fixture::DESKTOP;
use rinch::prelude::*;
use rinch::testing::TestApp;
use rinchmon::app::window_props;
use rinchmon::settings::Settings;
use rinchmon::ui::window;
use rinchmon_probe::Source;
use support::{QUICK, has_rates, wait_for};

/// A hand-built 2-thread virtual machine with no GPU.
const SMALL_VM: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../rinchmon-probe/tests/fixtures/vm-2-threads"
);

/// A server with two disks in RAID under LVM and LUKS.
const SERVER: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../rinchmon-probe/tests/fixtures/server-lvm-raid-luks"
);

/// The size the layout of every widget is drawn at: the large window's
/// width, tall enough for every card without scrolling.
const TALL: (u32, u32) = (1600, 2700);

/// The sizes drawn: the window's opening size, a short one and a large one.
const SIZES: [(&str, u32, u32); 3] = [
    ("opening", 1180, 1060),
    ("short", 1180, 760),
    ("large", 1600, 1400),
];

#[test]
#[ignore = "a tool for review: writes screenshots to RINCHMON_SCREENS"]
fn screens() {
    let folder = PathBuf::from(
        std::env::var_os("RINCHMON_SCREENS").expect("RINCHMON_SCREENS names a folder"),
    );
    std::fs::create_dir_all(&folder).unwrap();
    for (machine, root) in [("desktop", DESKTOP), ("no-gpu", SMALL_VM)] {
        for (size, width, height) in SIZES {
            draw(
                &folder.join(format!("{machine}-{size}.png")),
                root,
                None,
                (width, height),
            );
        }
    }
    let settings = tempfile::tempdir().unwrap();
    std::fs::write(settings.path().join("layout.toml"), "version = 2\n").unwrap();
    let (_, width, height) = SIZES[0];
    draw(
        &folder.join("desktop-notice.png"),
        DESKTOP,
        Some(settings.path().join("settings.toml")),
        (width, height),
    );
    let settings = tempfile::tempdir().unwrap();
    std::fs::write(settings.path().join("layout.toml"), every_widget::text()).unwrap();
    for (machine, root) in [("desktop", DESKTOP), ("server", SERVER)] {
        draw(
            &folder.join(format!("{machine}-cards.png")),
            root,
            Some(settings.path().join("settings.toml")),
            TALL,
        );
    }
}

/// Draws the window on the fixture at `root`, its settings in `settings`
/// when given, at `size`, to `path`.
fn draw(path: &Path, root: &str, settings: Option<PathBuf>, (width, height): (u32, u32)) {
    let source = Source::at(root);
    let mut app = TestApp::builder(move |scope| {
        window(
            scope,
            &source,
            Settings::default(),
            Some(QUICK),
            settings.clone(),
        )
    })
    .window_props(window_props(&Settings::default()))
    .theme(ThemeProviderProps::default())
    .size(width, height)
    .mount();
    wait_for(&mut app, "rates", has_rates);
    app.settle();
    let Some(frame) = app.frame() else {
        panic!("the window presented no frame for {}", path.display());
    };
    write(path, frame.width(), frame.height(), frame.pixels())
        .unwrap_or_else(|error| panic!("writing {}: {error}", path.display()));
}

/// Writes RGBA pixels as a PNG.
fn write(
    path: &Path,
    width: u32,
    height: u32,
    pixels: &[u8],
) -> Result<(), Box<dyn std::error::Error>> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(pixels)?;
    Ok(())
}
