use std::os::unix::fs::MetadataExt;

use super::*;

fn repository() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.."))
}

/// What `build` makes, faked: a binary and a notices file in `dir`.
fn fake_built(dir: &Path) -> Built {
    let binary = dir.join("rinchmon-binary");
    let notices = dir.join("notices");
    fs::write(&binary, "#!/bin/sh\n").unwrap();
    fs::write(&notices, "notices\n").unwrap();
    // Modes the install must not carry over.
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(&notices, fs::Permissions::from_mode(0o600)).unwrap();
    Built { binary, notices }
}

#[test]
fn the_layout_holds_the_binary_the_assets_and_the_licences() {
    let scratch = tempfile::tempdir().unwrap();
    let built = fake_built(scratch.path());
    let destdir = scratch.path().join("stage");
    let layout = Layout {
        prefix: Path::new("/usr/local"),
        destdir: &destdir,
    };
    let installed = install(repository(), &built, layout).unwrap();

    let expected: Vec<PathBuf> = [
        "/usr/local/bin/rinchmon",
        "/usr/local/share/applications/io.github.joeleaver.rinchmon.desktop",
        "/usr/local/share/icons/hicolor/scalable/apps/io.github.joeleaver.rinchmon.svg",
        "/usr/local/share/icons/hicolor/symbolic/apps/io.github.joeleaver.rinchmon-symbolic.svg",
        "/usr/local/share/licenses/rinchmon/LICENSE-APACHE",
        "/usr/local/share/licenses/rinchmon/LICENSE-MIT",
        "/usr/local/share/licenses/rinchmon/THIRD-PARTY-LICENSES",
        "/usr/local/share/man/man1/rinchmon.1.gz",
        "/usr/local/share/metainfo/io.github.joeleaver.rinchmon.metainfo.xml",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    assert_eq!(installed, expected);

    let staged: Vec<PathBuf> = files_under(&destdir)
        .unwrap()
        .into_iter()
        .map(|p| Path::new("/").join(p))
        .collect();
    assert_eq!(staged, expected, "nothing else is staged");

    let mode = |path: &str| fs::metadata(destdir.join(path)).unwrap().mode() & 0o7777;
    assert_eq!(mode("usr/local/bin/rinchmon"), 0o755);
    assert_eq!(
        mode("usr/local/share/licenses/rinchmon/THIRD-PARTY-LICENSES"),
        0o644
    );
    assert_eq!(mode("usr/local/share/applications"), 0o755);
    assert_eq!(mode("usr/local"), 0o755);
    assert_eq!(mode("usr/local/share/man/man1/rinchmon.1.gz"), 0o644);
}

#[test]
fn the_prefix_must_be_absolute() {
    let scratch = tempfile::tempdir().unwrap();
    let built = fake_built(scratch.path());
    let layout = Layout {
        prefix: Path::new("usr"),
        destdir: scratch.path(),
    };
    assert!(matches!(
        install(repository(), &built, layout),
        Err(Error::NotAbsolute(_))
    ));
}

#[test]
fn a_link_among_the_files_is_refused() {
    let scratch = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink("/etc/hostname", scratch.path().join("link")).unwrap();
    assert!(files_under(scratch.path()).is_err());
}

/// The app id is defined in `crates/rinchmon/build.rs`; this crate's copy,
/// and every file named after it, must agree.
#[test]
fn the_app_id_is_the_one_build_rs_defines() {
    let build_rs = fs::read_to_string(repository().join("crates/rinchmon/build.rs")).unwrap();
    assert!(
        build_rs.contains(&format!("const APP_ID: &str = \"{APP_ID}\";")),
        "crates/rinchmon/build.rs defines another app id"
    );
}

#[test]
fn the_desktop_entry_names_the_app_id_and_the_binary() {
    let path = repository().join(format!("{ASSETS}/applications/{APP_ID}.desktop"));
    let entry = fs::read_to_string(path).unwrap();
    let value = |key: &str| {
        entry
            .lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
            .unwrap_or_else(|| panic!("no {key}"))
    };
    assert_eq!(value("Icon"), APP_ID);
    assert_eq!(value("StartupWMClass"), APP_ID);
    assert_eq!(value("Exec"), PACKAGE);
    assert_eq!(value("Categories"), "System;Monitor;");
    assert!(value("Keywords").split(';').any(|k| k == "task manager"));
}

#[test]
fn the_metainfo_names_the_app_id_and_the_binary() {
    let path = repository().join(format!("{ASSETS}/metainfo/{APP_ID}.metainfo.xml"));
    let xml = fs::read_to_string(path).unwrap();
    assert!(xml.contains(&format!("<id>{APP_ID}</id>")));
    assert!(xml.contains(&format!(
        "<launchable type=\"desktop-id\">{APP_ID}.desktop</launchable>"
    )));
    assert!(xml.contains(&format!("<binary>{PACKAGE}</binary>")));
}

/// `build` turns on no features; rinchmon must have no default ones, or
/// `debug` (which opens a local port) could reach a package.
#[test]
fn rinchmon_has_no_default_features() {
    let manifest = fs::read_to_string(repository().join("crates/rinchmon/Cargo.toml")).unwrap();
    let features = manifest.split("[features]").nth(1).unwrap_or("");
    let features = features.split("\n[").next().unwrap_or("");
    assert!(
        !features
            .lines()
            .any(|l| l.trim_start().starts_with("default")),
        "crates/rinchmon/Cargo.toml has default features"
    );
}

#[test]
fn the_binary_is_where_cargo_says_it_built_it() {
    // Abridged from `cargo build --message-format=json-render-diagnostics`:
    // a library of the same name and the build script come first, and only
    // the binary target's artifact has an executable.
    let messages = [
        r#"{"reason":"compiler-artifact","target":{"name":"rinchmon","kind":["custom-build"]},"executable":null}"#,
        r#"{"reason":"build-script-executed","package_id":"rinchmon"}"#,
        r#"{"reason":"compiler-artifact","target":{"name":"rinchmon-probe","kind":["lib"]},"executable":null}"#,
        r#"{"reason":"compiler-artifact","target":{"name":"rinchmon","kind":["bin"]},"executable":"/elsewhere/x86_64-unknown-linux-gnu/dist/rinchmon"}"#,
        r#"{"reason":"build-finished","success":true}"#,
    ]
    .join("\n");
    assert_eq!(
        built_binary(&messages).unwrap(),
        Path::new("/elsewhere/x86_64-unknown-linux-gnu/dist/rinchmon")
    );
}

#[test]
fn no_binary_in_cargos_messages_is_an_error() {
    let messages = r#"{"reason":"build-finished","success":true}"#;
    assert!(
        built_binary(messages)
            .unwrap_err()
            .contains("no executable")
    );
    assert!(built_binary("not json").is_err());
}

#[test]
fn the_target_directory_is_cargos() {
    let dir = target_dir(repository()).unwrap();
    assert!(dir.is_absolute(), "{}", dir.display());
}
