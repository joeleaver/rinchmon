//! Names the app and renders its window icon.
//!
//! The app id is set here and nowhere else in the code: the crate reads it as
//! `env!("RINCHMON_APP_ID")`, and the icons under `assets/icons/hicolor` are
//! named after it, as the freedesktop icon theme spec asks. The window icon
//! is rendered from the scalable SVG on every build that changes it, so the
//! PNG the window carries can never drift from the logo.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::{env, fs};

use resvg::{tiny_skia, usvg};

/// The app's reverse-DNS id: its Wayland `app_id`, X11 `WM_CLASS`, and the
/// name its desktop entry and icons are installed under.
const APP_ID: &str = "io.github.joeleaver.rinchmon";

/// The window icon's side, in pixels: the size rinch scales the copy it
/// installs for Wayland to, so nothing is lost there, and sharp on a
/// high-DPI taskbar.
const WINDOW_ICON_SIZE: u32 = 256;

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo::rustc-env=RINCHMON_APP_ID={APP_ID}");

    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").ok_or("no CARGO_MANIFEST_DIR")?);
    // This crate sits at `crates/rinchmon` under the workspace root.
    let svg = manifest.join(format!(
        "../../assets/icons/hicolor/scalable/apps/{APP_ID}.svg"
    ));
    println!("cargo::rerun-if-changed={}", svg.display());

    let out = PathBuf::from(env::var_os("OUT_DIR").ok_or("no OUT_DIR")?);
    let png = render_png(&svg, WINDOW_ICON_SIZE)?;
    fs::write(out.join("window-icon.png"), png)?;
    Ok(())
}

/// The square SVG at `path`, drawn `size` pixels a side and encoded as an
/// RGBA PNG.
fn render_png(path: &Path, size: u32) -> Result<Vec<u8>, Box<dyn Error>> {
    let data = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let tree = usvg::Tree::from_data(&data, &usvg::Options::default())?;
    let view = tree.size();
    if (view.width() - view.height()).abs() > f32::EPSILON {
        return Err(format!("{} is not square", path.display()).into());
    }
    let mut pixmap = tiny_skia::Pixmap::new(size, size).ok_or("cannot make the icon's pixmap")?;
    #[expect(
        clippy::cast_precision_loss,
        reason = "an icon's side is a few hundred pixels, exact in f32"
    )]
    let scale = size as f32 / view.width();
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    Ok(pixmap.encode_png()?)
}
