//! The app trees on machines unlike the one they were written on: a small
//! two-thread virtual machine with no systemd, whose services `OpenRC` puts
//! in cgroups of its own, a handful of processes, and the kernel's delay
//! accounting off; and a systemd desktop, whose apps are its scopes.
//!
//! On the desktop, too, a tree stays inside its panel: what sits above it
//! in the Load or Memory card takes its height from the tree, which
//! scrolls, down to a floor of its header and three rows, and never pushes
//! the tree's last rows past the panel's body, where the panel cuts them
//! off and the next row of cards lies over them. A window shorter than the
//! cards' floors scrolls the overview, under the bar, rather than squeeze
//! a card.

mod fixture;
mod support;

use std::path::Path;

use fixture::{DESKTOP, copy_tree};
use rinch::testing::{ElementBounds, TestApp};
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

/// The window's heights the trees are tried at, tallest first: its opening
/// height, one a little shorter where every card still fits it, and two
/// shorter than the cards' floors, where the overview scrolls.
fn heights(opening: u32) -> [u32; 4] {
    [opening, opening - 60, 880, 700]
}

/// The tree of `area` (`load` or `mem`) lies inside its panel's body, and
/// shows at least its header and three rows: its floor.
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
    let header = app.bounds(format!("[data-area={area}] .rinchmon-apptree-header").as_str());
    let row = app.bounds(
        format!("[data-area={area}] .rinchmon-apptree-body .rinchmon-apptree-row").as_str(),
    );
    let floor = header.height + 3.0 * row.height;
    assert!(
        row.height > 0.0 && tree.height + 0.5 >= floor,
        "at a window {height} high, {area}'s tree is {} high, under its header and three \
         rows ({floor})",
        tree.height
    );
}

/// The desktop's window, once Memory's summary shows both its swap devices:
/// their legend entries keep room for their widest figures and so take a
/// second line in the summary.
fn desktop() -> TestApp {
    let mut app = mounted(Path::new(DESKTOP));
    wait_for(&mut app, "both swap devices", |app| {
        texts(app, "[data-area=mem] .rinchmon-legend-value")
            .iter()
            .filter(|value| value.contains(" of "))
            .count()
            == 2
    });
    app
}

/// A narrow window's width: Memory's summary takes more lines in it, so its
/// tree's floor, rather than the cards beside it, sets the row's.
const NARROW: u32 = 800;

#[test]
fn a_tree_gives_up_height_down_to_its_floor_and_stays_inside_its_panel() {
    let mut app = desktop();
    let (opening_width, opening) = app.size();
    for width in [opening_width, NARROW] {
        let mut trees = Vec::new();
        for height in heights(opening) {
            app.resize(width, height);
            app.settle();
            fits(&app, "load", height);
            fits(&app, "mem", height);
            trees.push(app.bounds("[data-area=mem] .rinchmon-apptree").height);
        }
        assert!(
            trees.windows(2).all(|pair| pair[1] <= pair[0] + 0.5),
            "{width} wide, Memory's tree grew as the window grew shorter: {trees:?}"
        );
        if width == opening_width {
            assert!(
                trees[1] < trees[0],
                "Memory's tree did not give up height as the window grew shorter: {trees:?}"
            );
        }
    }
}

/// Whether two boxes share any area (more than half a pixel each way).
fn overlap(a: &ElementBounds, b: &ElementBounds) -> bool {
    a.x + 0.5 < b.x + b.width
        && b.x + 0.5 < a.x + a.width
        && a.y + 0.5 < b.y + b.height
        && b.y + 0.5 < a.y + a.height
}

/// No two of the overview's cards (the glance strip is one) overlap.
fn apart(app: &TestApp, height: u32) {
    let cards: Vec<_> = app
        .query_all(".rinchmon-overview .rinchmon-panel")
        .iter()
        .map(|card| (app.attribute(card, "data-area"), app.bounds(card)))
        .collect();
    assert!(cards.len() >= 8, "the cards: {cards:?}");
    for (at, (area, card)) in cards.iter().enumerate() {
        for (other_area, other) in &cards[at + 1..] {
            assert!(
                !overlap(card, other),
                "at a window {height} high, {area:?} ({card:?}) overlaps {other_area:?} ({other:?})"
            );
        }
    }
}

/// The cards beside and below the trees, each of whose content must fit it.
const CARDS: [&str; 6] = ["load", "temps", "psi", "mem", "net", "disk"];

/// Everything in `area`'s card lies inside it: the card is at least its
/// floor, and cuts nothing off.
fn whole(app: &TestApp, area: &str, height: u32) {
    let card = app.bounds(format!("[data-area={area}]").as_str());
    let body = app.bounds(format!("[data-area={area}] .rinchmon-panel-body").as_str());
    let mut parts = vec![body];
    parts.extend(
        app.query_all(format!("[data-area={area}] .rinchmon-panel-body > *").as_str())
            .iter()
            .map(|part| app.bounds(part)),
    );
    for part in parts {
        assert!(
            part.y + part.height <= card.y + card.height + 0.5,
            "at a window {height} high, {area}'s card ({card:?}) cuts off {part:?}"
        );
    }
}

#[test]
fn a_window_shorter_than_the_cards_scrolls_the_overview_under_the_bar() {
    let mut app = desktop();
    let (width, opening) = app.size();
    let overview = app.query_all(".rinchmon-overview").remove(0);

    // Every card fits the opening size: nothing scrolls.
    assert!(
        overview.scroll_height() <= overview.client_height() + 0.5,
        "the overview scrolls at its opening size: {} of {}",
        overview.scroll_height(),
        overview.client_height()
    );
    apart(&app, opening);
    for area in CARDS {
        whole(&app, area, opening);
    }

    // 700 is shorter than the cards' floors: the overview scrolls, its rows
    // at their floors, and the bar stays where it is.
    app.resize(width, 700);
    app.settle();
    let needs = overview.scroll_height();
    assert!(
        needs > overview.client_height() + 0.5,
        "the overview does not scroll at 700 high: {needs} of {}",
        overview.client_height()
    );
    apart(&app, 700);
    // The disks' mounts give up height down to one mount, and scroll,
    // rather than hold the row up.
    let mounts = app.query_all("[data-area=disk] .rinchmon-meters").remove(0);
    let mount = app.bounds("[data-area=disk] .rinchmon-meter");
    assert!(
        mounts.client_height() + 0.5 >= f64::from(mount.height)
            && mounts.scroll_height() > mounts.client_height() + 0.5,
        "at 700 high, the mounts show {} of {} (one is {})",
        mounts.client_height(),
        mounts.scroll_height(),
        mount.height
    );
    let bar = app.bounds(".rinchmon-bar");
    let load = app.bounds("[data-area=load]");
    app.wheel_on(".rinchmon-overview", 0.0, 2000.0);
    app.settle();
    let scrolled = overview.scroll_top();
    assert!(
        (scrolled - (needs - overview.client_height())).abs() < 1.0,
        "the overview scrolls to its end: {scrolled} of {needs}"
    );
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a scroll offset of a few hundred pixels"
    )]
    let moved = scrolled as f32;
    assert!(
        (app.bounds("[data-area=load]").y - (load.y - moved)).abs() < 1.0,
        "Load moved with the overview"
    );
    assert_eq!(app.bounds(".rinchmon-bar"), bar, "the bar stays");
    apart(&app, 700);
    for area in CARDS {
        whole(&app, area, 700);
    }
    fits(&app, "load", 700);
    fits(&app, "mem", 700);
    let last = app.bounds(".rinchmon-gpus");
    let view = app.bounds(".rinchmon-overview");
    assert!(
        last.y + last.height <= view.y + view.height + 0.5,
        "scrolled to its end, the GPU row ({last:?}) is in view ({view:?})"
    );
}

/// The Disks card's mounts grow with the window up to all of them and no
/// further: the room past them goes to the graph, never to a blank between
/// the last mount and the disks' facts. At 1,100 high on the desktop the
/// mounts still share the room with the graph and scroll; at 1,365 and
/// taller every mount shows. (Temperatures' floor holds its four rows above
/// the even share there, so the other rows, Disks' among them, share what
/// is left: all of the mounts show from 1,363.)
#[test]
fn the_mounts_grow_up_to_all_of_them_and_leave_no_blank_below() {
    let mut app = desktop();
    let (width, _) = app.size();
    for (height, all) in [(1_100, false), (1_365, true), (1_800, true)] {
        app.resize(width, height);
        app.settle();
        let scroller = app.query_all("[data-area=disk] .rinchmon-meters").remove(0);
        let mounts = app.bounds(&scroller);
        let shown = app.query_all("[data-area=disk] .rinchmon-meter");
        let last = app.bounds(shown.last().expect("the desktop has mounts"));
        let bottom = mounts.y + mounts.height;
        if all {
            assert!(
                scroller.scroll_height() <= scroller.client_height() + 0.5,
                "at a window {height} high, the mounts show {} of {}",
                scroller.client_height(),
                scroller.scroll_height()
            );
        }
        let blank = bottom - (last.y + last.height);
        assert!(
            blank <= 0.5,
            "at a window {height} high, the mounts ({mounts:?}) leave {blank} px blank below the last ({last:?})"
        );
        let legend = app.bounds("[data-area=disk] .rinchmon-legend");
        let facts = app.bounds("[data-area=disk] .rinchmon-facts");
        let gap = mounts.y - (legend.y + legend.height);
        assert!(
            (facts.y - bottom - gap).abs() <= 0.5,
            "at a window {height} high, the disks' facts sit {} px below the mounts, not one gap ({gap})",
            facts.y - bottom
        );
    }
}
