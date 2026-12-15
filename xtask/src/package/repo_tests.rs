use super::*;

/// The key in the source tree.
fn key() -> String {
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.."));
    read_key(&root.join(KEY)).unwrap()
}

#[test]
fn the_key_in_the_tree_is_one_public_key() {
    let key = key();
    assert!(key.starts_with("-----BEGIN PGP PUBLIC KEY BLOCK-----\n"));
    assert!(!key.contains("PRIVATE"));
}

#[test]
fn anything_but_one_public_key_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("key.asc");
    let block =
        "-----BEGIN PGP PUBLIC KEY BLOCK-----\n\nmQINB\n-----END PGP PUBLIC KEY BLOCK-----\n";
    for bad in [
        "",
        "mQINB\n",
        &block.replace("PUBLIC", "PRIVATE"),
        &format!("{block}{block}"),
        block.trim_end(),
    ] {
        fs::write(&path, bad).unwrap();
        assert!(
            matches!(read_key(&path), Err(Error::NotAPublicKey(_))),
            "{bad:?}"
        );
    }
    fs::write(&path, block).unwrap();
    assert_eq!(read_key(&path).unwrap(), block);
}

#[test]
fn the_apt_source_carries_its_key_as_continuation_lines() {
    let key = key();
    let text = apt_sources(&key);
    assert!(text.contains(&format!("\nURIs: {SITE}/apt\n")));
    assert!(text.contains("\nSuites: stable\nComponents: main\n"));
    let (fields, signed_by) = text.split_once("Signed-By:\n").unwrap();
    assert!(
        fields
            .lines()
            .all(|l| l.starts_with('#') || l.contains(": "))
    );
    // Every line of the field is indented, a blank one is " .", and
    // undoing that gives the key back.
    assert!(signed_by.lines().all(|l| l.starts_with(' ')));
    assert!(signed_by.lines().any(|l| l == " ."));
    let undone: String = signed_by
        .lines()
        .map(|l| match &l[1..] {
            "." => "\n".to_owned(),
            rest => format!("{rest}\n"),
        })
        .collect();
    assert_eq!(undone, key);
}

#[test]
fn the_rpm_repositories_check_signatures_with_the_installed_key() {
    let key = key();
    let files = rpm_files(&key);
    let installed_key = files.iter().find(|f| f.site_name == "key.asc").unwrap();
    assert_eq!(installed_key.text, key);
    assert!(
        !installed_key.keep_edits,
        "a new key must arrive on upgrade"
    );
    for repo in files.iter().filter(|f| f.site_name != "key.asc") {
        assert!(repo.keep_edits);
        let lines: Vec<&str> = repo.text.lines().collect();
        for line in [
            "[rinchmon]",
            "gpgcheck=1",
            "repo_gpgcheck=1",
            "enabled=1",
            &format!("baseurl={SITE}/rpm/$basearch"),
            &format!("gpgkey=file://{}", installed_key.path),
        ] {
            assert!(lines.contains(&line), "{} lacks {line}", repo.path);
        }
    }
}

#[test]
fn the_site_gets_every_file_by_a_name_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/.."));
    let written = write_site_files(&root.join(KEY), dir.path()).unwrap();
    let names: Vec<_> = written
        .iter()
        .map(|p| p.file_name().unwrap().to_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "rinchmon.sources",
            "rinchmon.repo",
            "rinchmon-zypper.repo",
            "key.asc"
        ]
    );
    let key = key();
    let sources = fs::read_to_string(dir.path().join("rinchmon.sources")).unwrap();
    assert_eq!(sources, deb_files(&key)[0].text);
}
