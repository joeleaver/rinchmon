//! The `check-release` task: before a tag is packaged, everything that
//! names the version must name the tag's.

use std::path::Path;

use crate::dist::APP_ID;
use crate::error::Error;
use crate::package::{VERSION, libs, read};

/// The Arch packages, whose `pkgver` must be the version.
pub(crate) const PKGBUILDS: &[&str] = &[
    "packaging/arch/rinchmon/PKGBUILD",
    "packaging/arch/rinchmon-bin/PKGBUILD",
];

/// Fails unless `tag` is `v` and the workspace's version, the metainfo
/// lists a release of that version, and each PKGBUILD's `pkgver` is it and
/// its dependencies are the ones [`libs::OPENED`] names.
pub(crate) fn check(root: &Path, tag: &str) -> Result<(), Error> {
    let expected = format!("v{VERSION}");
    if tag != expected {
        return Err(Error::Mismatch {
            what: "the tag, against the workspace's version in Cargo.toml".to_owned(),
            expected,
            found: tag.to_owned(),
        });
    }
    let metainfo = root.join(format!("assets/metainfo/{APP_ID}.metainfo.xml"));
    let releases = metainfo_releases(&read(&metainfo)?);
    if releases.first().map(String::as_str) != Some(VERSION) {
        return Err(Error::Mismatch {
            what: format!("the newest <release> in {}", metainfo.display()),
            expected: VERSION.to_owned(),
            found: releases
                .first()
                .cloned()
                .unwrap_or_else(|| "none".to_owned()),
        });
    }
    for pkgbuild in PKGBUILDS {
        let text = read(&root.join(pkgbuild))?;
        check_pkgbuild_version(pkgbuild, &text, VERSION)?;
        check_pkgbuild_libraries(pkgbuild, &text)?;
    }
    Ok(())
}

/// Fails unless the PKGBUILD's `_version` is `version` and its `pkgver` is
/// [`arch_pkgver`] of it, or if pacman would order `version` wrongly.
fn check_pkgbuild_version(pkgbuild: &str, text: &str, version: &str) -> Result<(), Error> {
    // Dropping the `-` orders a pre-release before its release only when
    // what follows starts with a letter: `1.0.0-1` would be `1.0.01`.
    if let Some((_, pre)) = version.split_once('-')
        && !pre.starts_with(|c: char| c.is_ascii_alphabetic())
    {
        return Err(Error::Mismatch {
            what: "a pre-release, which pacman orders by its first letter".to_owned(),
            expected: "one that starts with a letter (rc.1, beta.2)".to_owned(),
            found: pre.to_owned(),
        });
    }
    for (field, expected) in [
        ("_version", version.to_owned()),
        ("pkgver", arch_pkgver(version)),
    ] {
        let found = pkgbuild_field(text, field).unwrap_or_default();
        if found != expected {
            return Err(Error::Mismatch {
                what: format!("{field} in {pkgbuild}"),
                expected,
                found,
            });
        }
    }
    Ok(())
}

/// Fails unless the PKGBUILD's `depends` has every package of a library
/// opened in every session, and its `optdepends` are exactly the packages
/// of the libraries only recommended.
pub(crate) fn check_pkgbuild_libraries(name: &str, text: &str) -> Result<(), Error> {
    let depends = pkgbuild_array(text, "depends");
    let missing: Vec<_> = libs::packages(true, |l| l.arch)
        .into_iter()
        .filter(|package| !depends.iter().any(|d| d == package))
        .collect();
    if !missing.is_empty() {
        return Err(Error::Mismatch {
            what: format!("depends in {name}, against xtask/src/package/libs.rs"),
            expected: format!("also {}", missing.join(" ")),
            found: depends.join(" "),
        });
    }
    let mut optional: Vec<String> = pkgbuild_array(text, "optdepends")
        .iter()
        .map(|entry| {
            entry
                .split(':')
                .next()
                .unwrap_or_default()
                .trim()
                .to_owned()
        })
        .collect();
    let mut expected: Vec<String> = libs::packages(false, |l| l.arch)
        .into_iter()
        .map(str::to_owned)
        .collect();
    optional.sort();
    expected.sort();
    if optional != expected {
        return Err(Error::Mismatch {
            what: format!("optdepends in {name}, against xtask/src/package/libs.rs"),
            expected: expected.join(" "),
            found: optional.join(" "),
        });
    }
    Ok(())
}

/// The quoted words of a PKGBUILD's `name=( ... )` array, which may span
/// lines; comments and unquoted words are not read.
pub(crate) fn pkgbuild_array(text: &str, name: &str) -> Vec<String> {
    let opening = format!("{name}=(");
    let Some(start) = text
        .match_indices(&opening)
        .find(|&(at, _)| at == 0 || text[..at].ends_with('\n'))
        .map(|(at, _)| at + opening.len())
    else {
        return Vec::new();
    };
    let mut words = Vec::new();
    let mut quote = None;
    let mut word = String::new();
    let mut comment = false;
    for c in text[start..].chars() {
        match (quote, c) {
            (Some(open), c) if c == open => {
                words.push(std::mem::take(&mut word));
                quote = None;
            }
            (Some(_), c) => word.push(c),
            (None, '\n') => comment = false,
            (None, _) if comment => {}
            (None, '#') => comment = true,
            (None, '\'' | '"') => quote = Some(c),
            (None, ')') => break,
            (None, _) => {}
        }
    }
    words
}

/// The `version` of each `<release>` in a metainfo file, in order.
fn metainfo_releases(xml: &str) -> Vec<String> {
    xml.split("<release ")
        .skip(1)
        .filter_map(|element| {
            let start = element.find("version=\"")? + "version=\"".len();
            let rest = &element[start..];
            Some(rest[..rest.find('"')?].to_owned())
        })
        .collect()
}

/// The value of a PKGBUILD's plain `name=value` line, unquoted.
pub(crate) fn pkgbuild_field(text: &str, name: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let value = line.strip_prefix(name)?.strip_prefix('=')?;
        Some(value.trim().trim_matches(['\'', '"']).to_owned())
    })
}

/// `version` as a PKGBUILD's `pkgver`, which allows no `-`. The `-` of a
/// `SemVer` pre-release (`1.0.0-rc.1`) is dropped (`1.0.0rc.1`): pacman
/// orders a version whose next part starts with a letter before the one
/// that ends there, so a pre-release comes before its release, as `_rc.1`
/// would not. The PKGBUILDs name the tag and tarball by `_version`.
pub(crate) fn arch_pkgver(version: &str) -> String {
    version.replace('-', "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn releases_are_read_in_order() {
        let xml = r#"<releases>
            <release version="0.2.0" date="2027-01-02"/>
            <release date="2026-12-20" version="0.1.0"><description/></release>
        </releases>"#;
        assert_eq!(metainfo_releases(xml), ["0.2.0", "0.1.0"]);
        assert_eq!(
            metainfo_releases("<releases>\n</releases>"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn pkgbuild_fields_are_unquoted() {
        let text = "pkgname=rinchmon\npkgver=0.1.0\npkgdesc='A monitor'\n";
        assert_eq!(pkgbuild_field(text, "pkgver").as_deref(), Some("0.1.0"));
        assert_eq!(
            pkgbuild_field(text, "pkgdesc").as_deref(),
            Some("A monitor")
        );
        assert_eq!(pkgbuild_field(text, "pkgrel"), None);
    }

    #[test]
    fn pkgbuild_arrays_span_lines_and_keep_quoted_spaces() {
        let text = "depends=(\n  'glibc'\n  \"wayland\" # a comment\n)\n\
                    optdepends=('libx11: open (on X11) the window' 'libxi')\nother=('x')\n";
        assert_eq!(pkgbuild_array(text, "depends"), ["glibc", "wayland"]);
        assert_eq!(
            pkgbuild_array(text, "optdepends"),
            ["libx11: open (on X11) the window", "libxi"]
        );
        assert_eq!(pkgbuild_array(text, "makedepends"), Vec::<String>::new());
    }

    #[test]
    fn both_version_fields_are_checked() {
        let good = "_version=1.0.0-rc.1\npkgver=1.0.0rc.1\n";
        check_pkgbuild_version("p", good, "1.0.0-rc.1").unwrap();
        for drifted in [
            "_version=1.0.0-rc.2\npkgver=1.0.0rc.1\n",
            "_version=1.0.0-rc.1\npkgver=1.0.0_rc.1\n",
            "pkgver=1.0.0rc.1\n",
        ] {
            assert!(
                check_pkgbuild_version("p", drifted, "1.0.0-rc.1").is_err(),
                "{drifted}"
            );
        }
        let numeric = "_version=1.0.0-1\npkgver=1.0.01\n";
        assert!(check_pkgbuild_version("p", numeric, "1.0.0-1").is_err());
    }

    #[test]
    fn a_pre_release_pkgver_has_no_hyphen() {
        assert_eq!(arch_pkgver("0.1.0"), "0.1.0");
        assert_eq!(arch_pkgver("1.0.0-rc.1"), "1.0.0rc.1");
    }

    #[test]
    fn the_pkgbuilds_name_the_libraries_libs_rs_names() {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.."));
        for pkgbuild in PKGBUILDS {
            let text = read(&root.join(pkgbuild)).unwrap();
            check_pkgbuild_libraries(pkgbuild, &text).unwrap();
            assert_eq!(pkgbuild_field(&text, "_version").as_deref(), Some(VERSION));
            assert_eq!(pkgbuild_field(&text, "pkgver"), Some(arch_pkgver(VERSION)));
        }
        let missing = "depends=('glibc')\noptdepends=()\n";
        assert!(check_pkgbuild_libraries("x", missing).is_err());
    }

    #[test]
    fn a_tag_of_another_version_is_refused() {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.."));
        assert!(matches!(
            check(root, "v0.0.0-not"),
            Err(Error::Mismatch { .. })
        ));
        assert!(
            matches!(check(root, VERSION), Err(Error::Mismatch { .. })),
            "the tag starts with v"
        );
    }
}
