use super::*;

#[test]
fn shlibdeps_output_is_read() {
    let output = "shlibs:Depends=libc6 (>= 2.34), libfontconfig1 (>= 2.12.6)\n";
    assert_eq!(
        parse_shlibdeps(output).as_deref(),
        Some("libc6 (>= 2.34), libfontconfig1 (>= 2.12.6)")
    );
    assert_eq!(parse_shlibdeps("shlibs:Depends=\n"), None);
    assert_eq!(parse_shlibdeps("misc:Depends=x\n"), None);
}

#[test]
fn the_control_file_depends_on_what_is_always_opened_and_recommends_the_rest() {
    let text = control(&Fields {
        arch: "amd64",
        installed_kib: 1234,
        depends: "libc6 (>= 2.34)",
    });
    assert!(
        text.contains("\nDepends: libc6 (>= 2.34), libxkbcommon0, hicolor-icon-theme\n"),
        "{text}"
    );
    let recommends = text
        .lines()
        .find_map(|l| l.strip_prefix("Recommends: "))
        .unwrap();
    assert!(recommends.contains("libvulkan1") && recommends.contains("libwayland-client0"));
    assert!(text.contains("\nArchitecture: amd64\n") && text.contains("\nInstalled-Size: 1234\n"));
    // The long description: every line indented, paragraphs parted by " .".
    let description: Vec<_> = text
        .lines()
        .skip_while(|l| !l.starts_with("Description: "))
        .skip(1)
        .collect();
    assert!(
        description
            .iter()
            .all(|l| l.starts_with(' ') && l.len() <= 80)
    );
    assert!(description.contains(&" ."));
    assert!(text.ends_with('\n'));
}

#[test]
fn the_copyright_file_carries_the_mit_licence_whole() {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.."));
    let text = copyright(root).unwrap();
    assert!(text.starts_with(
        "Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/\n"
    ));
    assert!(text.contains("\nCopyright: 2026 Joe Leaver\n"));
    assert!(text.contains("\n Permission is hereby granted"));
    assert!(text.contains("\n .\n"), "blank lines are written as ' .'");
    assert!(text.contains("/usr/share/common-licenses/Apache-2.0"));
}

#[test]
fn the_changelog_is_dated_in_rfc_2822() {
    let entry = changelog_entry(1_765_000_000).unwrap();
    assert!(entry.starts_with(&format!(
        "rinchmon ({}-1) unstable; urgency=medium\n",
        package_version(VERSION)
    )));
    assert!(
        entry.ends_with("  Sat, 06 Dec 2025 05:46:40 +0000\n"),
        "{entry}"
    );
}

#[test]
fn the_installed_size_counts_kib_per_file_and_one_per_directory() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("a/b")).unwrap();
    fs::write(dir.path().join("a/one"), [0; 1]).unwrap();
    fs::write(dir.path().join("a/b/two"), [0; 1025]).unwrap();
    assert_eq!(installed_size(dir.path()).unwrap(), 1 + 2 + 2);
}

#[test]
fn conffiles_are_listed_and_kept_out_of_the_md5sums() {
    let dir = tempfile::tempdir().unwrap();
    let conffile = "/etc/apt/sources.list.d/rinchmon.sources";
    let staged = under(dir.path(), conffile);
    fs::create_dir_all(staged.parent().unwrap()).unwrap();
    fs::write(&staged, "Types: deb\n").unwrap();
    fs::create_dir_all(dir.path().join("usr/bin")).unwrap();
    fs::write(dir.path().join("usr/bin/rinchmon"), "binary").unwrap();
    fs::create_dir_all(dir.path().join("DEBIAN")).unwrap();
    fs::write(dir.path().join("DEBIAN/control"), "Package: x\n").unwrap();

    assert_eq!(listed(&[conffile]), format!("{conffile}\n"));
    let sums = md5sums(dir.path(), &[conffile]).unwrap();
    assert!(sums.contains("  usr/bin/rinchmon\n"), "{sums}");
    assert!(!sums.contains("etc/") && !sums.contains("DEBIAN"), "{sums}");
}

#[test]
fn the_lintian_override_names_each_apt_source_without_its_slash() {
    let text = lintian_overrides(&["/etc/apt/sources.list.d/rinchmon.sources"]);
    assert!(text.starts_with('#'));
    assert!(text.ends_with(
        "\nrinchmon: package-installs-apt-sources [etc/apt/sources.list.d/rinchmon.sources]\n"
    ));
}
