use std::time::Instant;

use super::*;
use crate::process::{ProcessReader, Reads};
use crate::test_support::{FakeProcess, desktop, fake_process, scratch, write};

fn named<'a>(args: &[&'a str]) -> (&'a str, Option<&'a str>) {
    program(args.iter().copied(), "comm")
}

#[test]
fn a_program_is_named_by_its_file() {
    assert_eq!(named(&["/usr/lib/firefox/firefox"]), ("firefox", None));
    assert_eq!(named(&["/usr/bin/pipewire"]), ("pipewire", None));
    assert_eq!(
        named(&[
            "/usr/lib/claude-desktop/claude-desktop",
            "--type=renderer",
            "--x"
        ]),
        ("claude-desktop", Some("renderer"))
    );
    assert_eq!(program(std::iter::empty(), "kthreadd"), ("kthreadd", None));
    assert_eq!(program([""].into_iter(), "zombie"), ("zombie", None));
}

#[test]
fn a_rewritten_command_line_is_named_by_its_first_word() {
    // `npm exec` and `sshd` rewrite their arguments into one line.
    assert_eq!(named(&["npm exec @playwright/mcp@latest"]), ("npm", None));
    assert_eq!(named(&["sshd: user@pts/0"]), ("sshd", None));
    assert_eq!(
        named(&["npm exec @playwright/mcp@latest", "", "", ""]),
        ("npm", None),
        "padded with NULs to the old length"
    );
}

#[test]
fn an_interpreter_is_named_by_its_script() {
    assert_eq!(
        named(&["node", "/x/bin/playwright-mcp", "--headless"]),
        ("playwright-mcp", None)
    );
    assert_eq!(
        named(&["/bin/sh", "-c", "kobayban-mcp --flag", "sh"]),
        ("kobayban-mcp", None)
    );
    assert_eq!(
        named(&["python3.12", "-u", "-m", "http.server", "8000"]),
        ("http.server", None)
    );
    assert_eq!(named(&["/usr/bin/python3", "-i"]), ("python3", None));
    assert_eq!(
        named(&["python3", "-X", "dev", "-W", "error", "/srv/app.py"]),
        ("app.py", None),
        "an option's value is not the script"
    );
    assert_eq!(
        named(&["node", "-r", "dotenv/config", "server.js"]),
        ("server.js", None)
    );
    assert_eq!(
        named(&["bash", "-e", "build.sh"]),
        ("build.sh", None),
        "a shell's -e is a flag"
    );
    for (args, name) in [
        (&["python3", "-I", "tool.py"][..], "tool.py"),
        (&["perl", "-W", "x.pl"][..], "x.pl"),
        (&["perl", "-X", "x.pl"][..], "x.pl"),
        (&["perl", "-c", "x.pl"][..], "x.pl"),
        (&["ruby", "-I", "lib", "app.rb"][..], "app.rb"),
        (&["perl", "-I", "lib", "x.pl"][..], "x.pl"),
        (
            &["node", "--env-file", ".env", "-C", "dev", "srv.js"][..],
            "srv.js",
        ),
        (&["bun", "--cwd", "/x", "run", "dev.ts"][..], "dev.ts"),
        (
            &["deno", "run", "--config", "deno.json", "main.ts"][..],
            "main.ts",
        ),
        (&["bash", "-o", "pipefail", "build.sh"][..], "build.sh"),
        (&["deno", "run", "--allow-net", "main.ts"][..], "main.ts"),
        (&["bun", "run", "dev.ts"][..], "dev.ts"),
        (&["bun", "dev.ts"][..], "dev.ts"),
    ] {
        assert_eq!(
            named(args).0,
            name,
            "{args:?}: each interpreter's own options"
        );
    }
    assert_eq!(named(&["/bin/bash"]), ("bash", None));
}

#[test]
fn a_shell_command_is_named_by_its_program_unless_it_starts_with_a_builtin() {
    for (command, name) in [
        ("exec cargo test --workspace", "cargo"),
        ("RUST_LOG=debug nohup /usr/bin/node x.js", "node"),
        ("D=$1; shift", "sh"),
        (
            "source ~/.snapshot.sh 2>/dev/null || true && eval 'cargo test'",
            "sh",
        ),
        ("cd /x && make", "sh"),
        ("{ make; } 2>&1", "sh"),
        ("\\builtin shopt -u extglob", "sh"),
        ("'quoted' x", "sh"),
        ("", "sh"),
    ] {
        assert_eq!(named(&["sh", "-c", command]).0, name, "{command:?}");
    }
    assert_eq!(
        named(&["python3", "-c", "import x; x.run()"]).0,
        "python3",
        "a Python `-c` is not a shell command"
    );
    for code in [
        ["node", "-e", "console.log(1)"],
        ["node", "--print", "process.pid"],
        ["perl", "-e", "print 1"],
        ["ruby", "-e", "puts 1"],
    ] {
        assert_eq!(named(&code).0, code[0], "{code:?}: code is not a script");
    }
}

#[test]
fn a_rewritten_electron_command_line_keeps_its_role() {
    assert_eq!(
        named(&["/usr/lib/claude-desktop/claude-desktop --type=utility --lang=en-US"]),
        ("claude-desktop", Some("utility"))
    );
}

#[test]
fn a_wrapper_is_named_by_the_command_after_its_options() {
    assert_eq!(
        named(&[
            "/usr/lib/claude-desktop/resources/disclaimer",
            "--pgroup",
            "--",
            "/home/user/.config/Claude/claude-code/2.1.341/x/claude",
            "--verbose",
        ]),
        ("claude", None)
    );
    assert_eq!(named(&["setsid", "--", "konsole"]), ("konsole", None));
    assert_eq!(
        named(&["cargo", "run", "--", "/tmp/file"]),
        ("cargo", None),
        "an argument that is not an option comes before `--`"
    );
    assert_eq!(named(&["wrapper", "--"]), ("wrapper", None));
}

#[test]
fn kworkers_are_tagged_by_their_work_queue() {
    for (comm, tag) in [
        ("kworker/u64:3-xfs-conv/nvme0n1p2", "kernel, file system"),
        ("kworker/u64:1-flush-259:0", "kernel, writing back"),
        ("kworker/0:0H-kblockd", "kernel, disk I/O"),
        ("kworker/u131:0-hci0", "kernel, network"),
        ("kworker/R-rcu_gp", "kernel, read-copy-update"),
        ("kworker/R-mm_percpu_wq", "kernel, memory"),
        ("kworker/3:2-events", "kernel, deferred work"),
        ("kworker/5:1-amdgpu-reset-dev", "kernel, graphics"),
        ("kworker/7:0-unknown_queue", "kernel, deferred work"),
        ("kworker/3:2", "kernel, idle worker"),
    ] {
        assert_eq!(kernel_tag(comm), tag, "{comm}");
    }
}

#[test]
fn kernel_threads_are_tagged_by_what_they_do() {
    for (comm, tag) in [
        ("kthreadd", "kernel, starting threads"),
        ("ksoftirqd/0", "kernel, deferred interrupts"),
        ("rcu_preempt", "kernel, read-copy-update"),
        ("migration/0", "kernel, balancing CPUs"),
        ("kswapd0", "kernel, reclaiming memory"),
        ("card1-crtc0", "kernel, graphics"),
        ("irq/135-rtw89_pci", "kernel, interrupts"),
        ("jbd2/nvme0n1p2-8", "kernel, file system"),
        ("scsi_eh_3", "kernel, disk I/O"),
        ("something_new", "kernel"),
    ] {
        assert_eq!(kernel_tag(comm), tag, "{comm}");
    }
}

#[test]
fn every_kernel_thread_captured_here_has_a_tag_that_says_something() {
    let path = desktop().host_path("/kernel-threads");
    let names = std::fs::read_to_string(path).expect("the captured names");
    assert!(names.lines().count() > 600);
    let plain: Vec<&str> = names
        .lines()
        .filter(|name| kernel_tag(name) == "kernel")
        .collect();
    assert!(plain.is_empty(), "tagged only \"kernel\": {plain:?}");
}

#[test]
fn units_and_desktop_ids() {
    assert_eq!(
        desktop_id("app-com.anthropic.Claude-1507891.scope"),
        Some(("com.anthropic.Claude".to_owned(), false))
    );
    assert_eq!(
        desktop_id("app-org.kde.konsole-2574662.scope"),
        Some(("org.kde.konsole".to_owned(), false))
    );
    assert_eq!(
        desktop_id("app-flatpak-org.mozilla.firefox-12345.scope"),
        Some(("org.mozilla.firefox".to_owned(), true))
    );
    assert_eq!(
        desktop_id("app-gnome\\x2dterminal@a1b2.service"),
        Some(("gnome-terminal".to_owned(), false))
    );
    assert_eq!(
        desktop_id("app-gnome-org.gnome.Nautilus-2345.scope"),
        Some(("org.gnome.Nautilus".to_owned(), false)),
        "a launcher before the id"
    );
    assert_eq!(
        desktop_id("app-flatpak-org.example.My\\x2dApp-12.scope"),
        Some(("org.example.My-App".to_owned(), true)),
        "escapes are undone after the launcher is split off"
    );
    assert_eq!(
        desktop_id("app-gnome-firefox-99.scope"),
        Some(("firefox".to_owned(), false))
    );
    assert_eq!(
        desktop_id("app-org.kde.spectacle.service"),
        Some(("org.kde.spectacle".to_owned(), false)),
        "a service with no random part"
    );
    assert_eq!(
        desktop_id("app-x.scope"),
        None,
        "a scope with no random part"
    );
    assert_eq!(desktop_id("pipewire.service"), None);
    assert_eq!(desktop_id("app-.scope"), None);
    assert_eq!(
        unit_name("plasma-kwin_wayland.service"),
        "plasma-kwin_wayland"
    );
    assert_eq!(unit_name("postrinch-runner@1.service"), "postrinch-runner");
    assert_eq!(unit_name("init.scope"), "init");
    assert_eq!(unit_name("a\\x2db\\xzz.service"), "a-b\\xzz");
    assert_eq!(fallback_name("com.anthropic.Claude"), "Claude");
    assert_eq!(fallback_name("firefox"), "firefox");
    assert_eq!(fallback_name("org.kde"), "org.kde");
}

#[test]
fn labels_of_captured_processes() {
    let mut reader = ProcessReader::new(&desktop());
    let processes = reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    let find = |pid: u32| {
        processes
            .iter()
            .find(|process| process.pid() == pid)
            .expect("captured")
    };
    assert_eq!(
        label(find(246), None),
        Label::Kernel {
            name: "kworker/u131:0-hci0",
            tag: "kernel, network"
        }
    );
    assert_eq!(
        label(find(2_537_082), Some(find(1_507_891))),
        Label::Program {
            name: "claude",
            role: None
        },
        "no repository in the fixture, so no session"
    );
    assert_eq!(
        label(find(2_524_743), None),
        Label::Program {
            name: "timeout",
            role: None
        }
    );
}

#[test]
fn a_session_is_named_by_its_project() {
    let (dir, source) = scratch();
    write(
        &dir,
        "home/user/dev/rinchmon/.git/HEAD",
        "ref: refs/heads/main\n",
    );
    write(
        &dir,
        "home/user/dev/rinch/.git/HEAD",
        "ref: refs/heads/main\n",
    );
    let worktree = "/home/user/dev/rinchmon/.claude/worktrees/probe";
    write(
        &dir,
        "home/user/dev/rinchmon/.claude/worktrees/probe/.git",
        "gitdir: /home/user/dev/rinchmon/.git/worktrees/probe\n",
    );
    let claude: &[&str] = &["/opt/claude", "--verbose"];
    for (pid, ppid, args, cwd) in [
        (
            10,
            1,
            &["/usr/lib/claude-desktop/claude-desktop"][..],
            "/home/user",
        ),
        (
            11,
            10,
            &["/x/disclaimer", "--pgroup", "--", "/opt/claude"][..],
            worktree,
        ),
        (12, 11, claude, worktree),
        // A helper it starts in the project's main checkout.
        (
            13,
            12,
            &["/home/user/bin/rinch-mcp-server"][..],
            "/home/user/dev/rinchmon",
        ),
        // A build it starts in another project.
        (14, 12, &["cargo", "build"][..], "/home/user/dev/rinch"),
    ] {
        fake_process(
            &dir,
            &FakeProcess {
                pid,
                ppid,
                args,
                cwd: Some(cwd),
                ..FakeProcess::default()
            },
        );
    }
    let mut reader = ProcessReader::new(&source);
    let processes = reader
        .sample(Instant::now(), &Reads::default())
        .expect("lists");
    let labels: Vec<Label<'_>> = (0..processes.len())
        .map(|at| {
            label(
                &processes[at],
                at.checked_sub(1).map(|parent| &*processes[parent]),
            )
        })
        .collect();
    let Label::Session { project, runs } = labels[1] else {
        panic!("the wrapper is the session: {:?}", labels[1]);
    };
    assert_eq!(project.name, "rinchmon");
    assert_eq!(project.worktree.as_deref(), Some("probe"));
    assert_eq!(runs, "claude");
    assert_eq!(
        labels[2],
        Label::Program {
            name: "claude",
            role: None
        }
    );
    // Process 13's parent here is 12 (the sample's order).
    assert_eq!(
        labels[3],
        Label::Program {
            name: "rinch-mcp-server",
            role: None
        }
    );
    let Label::Session { project, runs } = label(&processes[4], Some(&processes[2])) else {
        panic!("another project is another session");
    };
    assert_eq!((project.name.as_str(), runs), ("rinch", "cargo"));
}
