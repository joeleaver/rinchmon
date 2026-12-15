//! The app trees on machines unlike the one they were written on: a small
//! two-thread virtual machine with no systemd, whose services `OpenRC` puts
//! in cgroups of its own, a handful of processes, and the kernel's delay
//! accounting off; and a systemd desktop, whose apps are its scopes.
//!
//! On the desktop, too, a tree stays inside its panel: what sits above it
//! in the Load or Memory card takes its height from the tree, which
//! scrolls, and never pushes the tree's last rows past the panel's body,
//! where the panel cuts them off and the next row of cards lies over them.

mod fixture;
mod support;

use std::path::Path;

use fixture::{DESKTOP, copy_tree};
use rinch::testing::TestApp;
use support::{attributes, has_rates, mount, texts, wait_for};

/// The 2-thread virtual machine's fixture.
const SMALL_VM: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../rinchmon-probe/tests/fixtures/vm-2-threads"
);

/// The probe's fixture of an `OpenRC` machine: init, two kernel threads,
/// sshd with a login under it, and crond.
const OPENRC: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../rinchmon-probe/tests/fixtures/openrc-no-systemd"
);

/// Load's rows' names.
const LOAD_LABELS: &str = "[data-area=load] .rinchmon-apptree-label";

/// Load's figures' headers.
const LOAD_HEADERS: &str = "[data-area=load] .rinchmon-apptree-header .rinchmon-apptree-num";

/// The small machine, with the `OpenRC` machine's processes.
fn openrc_machine() -> std::io::Result<tempfile::TempDir> {
    let machine = tempfile::tempdir()?;
    copy_tree(Path::new(SMALL_VM), machine.path())?;
    for entry in std::fs::read_dir(Path::new(OPENRC).join("proc"))? {
        let entry = entry?;
        let name = entry.file_name();
        if name
            .to_str()
            .is_some_and(|name| name.bytes().all(|b| b.is_ascii_digit()))
        {
            let to = machine.path().join("proc").join(&name);
            std::fs::create_dir(&to)?;
            copy_tree(&entry.path(), &to)?;
        }
    }
    Ok(machine)
}

/// Adds `count` processes to `machine` from `first` on, each a copy of the
/// desktop's process 2537082: a child of the Claude app's first process,
/// in its scope. Each appears at once, as a whole.
fn add_claude_children(machine: &Path, first: u32, count: u32) -> std::io::Result<()> {
    let template = Path::new(DESKTOP).join("proc/2537082");
    let stat = std::fs::read_to_string(template.join("stat"))?;
    for pid in first..first + count {
        let building = machine.join(format!("proc/.{pid}"));
        std::fs::create_dir(&building)?;
        copy_tree(&template, &building)?;
        std::fs::write(
            building.join("stat"),
            stat.replacen("2537082", &pid.to_string(), 1),
        )?;
        std::fs::rename(&building, machine.join(format!("proc/{pid}")))?;
    }
    Ok(())
}

/// The number on Load's "N more" line, if it shows one.
fn more(app: &TestApp) -> Option<u32> {
    texts(app, LOAD_LABELS)
        .iter()
        .find_map(|label| label.strip_suffix(" more")?.parse().ok())
}

/// `source`'s window, once Load's tree shows its apps with their rates.
fn mounted(source: &Path) -> TestApp {
    let mut app = mount(&source.to_string_lossy());
    wait_for(&mut app, "rates", has_rates);
    wait_for(&mut app, "the app trees' rows", |app| {
        !texts(app, LOAD_LABELS).is_empty()
    });
    app
}

/// Switches Load's tree to Advanced.
fn advanced(app: &mut TestApp) {
    app.click_on("[data-area=load] .rinchmon-mode-option:last-child");
    wait_for(app, "Advanced", |app| {
        attributes(app, "[data-area=load] .rinchmon-apptree", "data-mode")
            == [Some("advanced".to_owned())]
    });
}

/// The index of the first of Load's rows whose name holds `name`, if one
/// does.
fn row(app: &TestApp, name: &str) -> Option<usize> {
    texts(app, LOAD_LABELS)
        .iter()
        .position(|label| label.contains(name))
}

#[test]
fn a_machine_without_systemd_lists_its_services_and_their_processes() {
    let machine = openrc_machine().expect("the machine");
    let mut app = mounted(machine.path());

    // Simple: the apps alone, the services by their OpenRC names.
    for name in ["sshd", "crond", "Kernel"] {
        assert!(
            row(&app, name).is_some(),
            "{name} in {:?}",
            texts(&app, LOAD_LABELS)
        );
    }
    assert!(
        texts(&app, "[data-area=load] .rinchmon-apptree-procs").is_empty(),
        "Simple has no process column"
    );
    assert_eq!(texts(&app, LOAD_HEADERS), ["Threads"]);

    // Advanced shows the tree. Without delay accounting there is no I/O
    // column, and the Waiting header says why.
    advanced(&mut app);
    assert_eq!(
        attributes(&app, "[data-area=load] .rinchmon-apptree", "data-io"),
        [Some("false".to_owned())]
    );
    assert_eq!(texts(&app, LOAD_HEADERS), ["Using", "Waiting"]);
    let notes = attributes(&app, LOAD_HEADERS, "title");
    assert!(
        notes[1]
            .as_deref()
            .is_some_and(|note| note.contains("delay accounting")),
        "{notes:?}"
    );

    // Opening sshd shows its processes, each with its pid.
    let sshd = row(&app, "sshd").expect("sshd's row");
    let names = app.query_all("[data-area=load] .rinchmon-apptree-name");
    app.click_on(&names[sshd]);
    wait_for(&mut app, "sshd's processes", |app| {
        texts(app, "[data-area=load] .rinchmon-apptree-procs")
            .iter()
            .any(|procs| procs == "pid 410")
    });
}

#[test]
fn a_name_card_opens_beside_its_row_never_on_it() {
    let mut app = mounted(Path::new(DESKTOP));
    advanced(&mut app);
    let names = app.query_all("[data-area=load] .rinchmon-apptree-name");
    // An app: the kernel's threads have no command or cgroup to show.
    let at = row(&app, "Claude").unwrap_or_else(|| panic!("{:?}", texts(&app, LOAD_LABELS)));
    let claude = &names[at];
    let name = app.bounds(claude);
    app.hover(claude);
    wait_for(&mut app, "the name card", |app| {
        !app.query_all("[data-area=load] .rinchmon-name-card")
            .is_empty()
    });
    let card = app.query_all("[data-area=load] .rinchmon-name-card");
    let card = app.bounds(&card[0]);
    assert!(
        card.y >= name.y + name.height || card.y + card.height <= name.y,
        "the card {card:?} is clear of its row's name {name:?}"
    );
    let keys = texts(&app, "[data-area=load] .rinchmon-name-card-key");
    for key in ["Command", "Started", "Processes", "Priority", "cgroup"] {
        assert!(keys.iter().any(|k| k == key), "{key} in {keys:?}");
    }
    assert_eq!(
        attributes(
            &app,
            "[data-area=load] .rinchmon-apptree-row[data-active=true]",
            "data-depth"
        ),
        [Some("0".to_owned())],
        "its row is marked"
    );

    // Leaving the name closes it.
    app.mouse_move(1.0, 1.0);
    wait_for(&mut app, "the card to close", |app| {
        app.query_all("[data-area=load] .rinchmon-name-card")
            .is_empty()
    });
}

#[test]
fn a_long_group_counts_the_rest_as_processes_come() {
    let machine = tempfile::tempdir().expect("a directory");
    copy_tree(Path::new(DESKTOP), machine.path()).expect("the desktop");
    add_claude_children(machine.path(), 3_000_000, 12).expect("twelve processes");
    let mut app = mounted(machine.path());
    advanced(&mut app);
    let claude = row(&app, "Claude").expect("Claude's row");
    let names = app.query_all("[data-area=load] .rinchmon-apptree-name");
    app.click_on(&names[claude]);
    // Its first process, the parent of the new ones, opens too.
    wait_for(&mut app, "Claude's processes", |app| {
        row(app, "claude-desktop").is_some()
    });
    let parent = row(&app, "claude-desktop").expect("its row");
    let names = app.query_all("[data-area=load] .rinchmon-apptree-name");
    app.click_on(&names[parent]);
    // The line is past the tree's end: scroll to it.
    app.wheel_on("[data-area=load] .rinchmon-apptree-body", 0.0, 2000.0);
    wait_for(&mut app, "a line counting the rest", |app| {
        more(app).is_some()
    });
    let before = more(&app).expect("a count");

    // Three more start: the same line counts them.
    add_claude_children(machine.path(), 3_000_100, 3).expect("three processes");
    wait_for(&mut app, "the count to follow", |app| {
        more(app) == Some(before + 3)
    });
}

/// How much shorter than its opening size the window is made, step by
/// step: each panel loses height, and its tree with it.
const SHORTER: [u32; 3] = [0, 60, 120];

/// The tree of `area` (`load` or `mem`) lies inside its panel's body.
fn fits(app: &TestApp, area: &str, height: u32) {
    let body = app.bounds(format!("[data-area={area}] .rinchmon-panel-body").as_str());
    let tree = app.bounds(format!("[data-area={area}] .rinchmon-apptree").as_str());
    assert!(
        tree.y >= body.y && tree.y + tree.height <= body.y + body.height + 0.5,
        "at a window {height} high, {area}'s tree ({} to {}) runs past its panel's \
         body ({} to {})",
        tree.y,
        tree.y + tree.height,
        body.y,
        body.y + body.height
    );
}

#[test]
fn a_tree_gives_up_height_and_stays_inside_its_panel() {
    // The desktop has two swap devices, whose legend entries keep room for
    // their widest figures and so take a second line in Memory's summary.
    let mut app = mounted(Path::new(DESKTOP));
    wait_for(&mut app, "both swap devices", |app| {
        texts(app, "[data-area=mem] .rinchmon-legend-value")
            .iter()
            .filter(|value| value.contains(" of "))
            .count()
            == 2
    });
    let (width, opening) = app.size();
    let mut heights = Vec::new();
    for shorter in SHORTER {
        let height = opening - shorter;
        app.resize(width, height);
        app.settle();
        fits(&app, "load", height);
        fits(&app, "mem", height);
        heights.push(app.bounds("[data-area=mem] .rinchmon-apptree").height);
    }
    assert!(
        heights.windows(2).all(|pair| pair[1] < pair[0]) && heights[SHORTER.len() - 1] > 0.0,
        "Memory's tree did not give up height as the window grew shorter: {heights:?}"
    );
}
