//! Helpers the collectors' tests share.

use std::path::{Path, PathBuf};

use crate::source::Source;

/// The captured files of the machine `name`, under `tests/fixtures/`.
pub(crate) fn fixture(name: &str) -> Source {
    Source::at(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
}

/// The captured files of the dev machine: 32 threads, 32 GB, zram and a
/// swap file.
pub(crate) fn desktop() -> Source {
    fixture("desktop-32-threads")
}

/// A desktop built from kernel documentation: an Intel Arc GPU on i915,
/// `coretemp` and a Super I/O chip, and wired Ethernet (see its README).
pub(crate) fn intel_desktop() -> Source {
    fixture("doc-intel-desktop")
}

/// A virtual machine built from kernel documentation: a virtio GPU with no
/// hwmon chip, and a virtio NIC that reports no speed (see its README).
pub(crate) fn vm() -> Source {
    fixture("doc-vm")
}

/// A laptop built from kernel documentation: an Intel iGPU on i915 and an
/// NVIDIA dGPU on nouveau, asleep (see its README).
pub(crate) fn intel_laptop() -> Source {
    fixture("doc-intel-laptop")
}

/// A desktop built from documentation: an NVIDIA GPU on NVIDIA's
/// proprietary driver, which writes no hwmon chip (see its README).
pub(crate) fn nvidia_desktop() -> Source {
    fixture("doc-nvidia-desktop")
}

/// A copy of the fixture `name` in a fresh directory, to change files in.
/// Symbolic links are copied as links.
pub(crate) fn copy_fixture(name: &str) -> (tempfile::TempDir, Source) {
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).expect("a directory");
        for entry in std::fs::read_dir(from).expect("a listing") {
            let entry = entry.expect("an entry");
            let target = to.join(entry.file_name());
            let kind = entry.file_type().expect("a file type");
            if kind.is_symlink() {
                let link = std::fs::read_link(entry.path()).expect("a link");
                std::os::unix::fs::symlink(link, target).expect("a copied link");
            } else if kind.is_dir() {
                copy(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).expect("a copied file");
            }
        }
    }
    let (dir, source) = scratch();
    copy(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
        dir.path(),
    );
    (dir, source)
}

/// A fresh directory laid out as a `Source` root, for files written by hand.
pub(crate) fn scratch() -> (tempfile::TempDir, Source) {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let source = Source::at(dir.path());
    (dir, source)
}

/// Writes `contents` at `relative` under `dir`, making its directories.
pub(crate) fn write(dir: &tempfile::TempDir, relative: &str, contents: &str) {
    let path = dir.path().join(relative);
    std::fs::create_dir_all(path.parent().expect("a parent")).expect("directories");
    std::fs::write(path, contents).expect("a written file");
}

/// A process whose files [`fake_process`] writes, for the tests of the
/// process reader and of the apps built from it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FakeProcess<'a> {
    pub(crate) pid: u32,
    pub(crate) ppid: u32,
    pub(crate) comm: &'a str,
    /// Its command line, one argument each.
    pub(crate) args: &'a [&'a str],
    /// The target of its `cwd` link; `None` writes no link.
    pub(crate) cwd: Option<&'a str>,
    /// Its cgroup v2 path.
    pub(crate) cgroup: &'a str,
    pub(crate) start_ticks: u64,
    /// CPU time, all of it in user mode.
    pub(crate) cpu_ticks: u64,
    pub(crate) threads: u32,
    pub(crate) rss_kib: u64,
    pub(crate) kernel_thread: bool,
}

impl Default for FakeProcess<'_> {
    fn default() -> Self {
        Self {
            pid: 100,
            ppid: 1,
            comm: "sh",
            args: &[],
            cwd: None,
            cgroup: "/",
            start_ticks: 1_000,
            cpu_ticks: 0,
            threads: 1,
            rss_kib: 1_024,
            kernel_thread: false,
        }
    }
}

/// Writes `process`'s `stat`, `status`, `cmdline`, `cgroup` and `cwd`
/// under `dir`'s `proc/<pid>/`, as the kernel writes them.
pub(crate) fn fake_process(dir: &tempfile::TempDir, process: &FakeProcess<'_>) {
    let FakeProcess {
        pid, ppid, comm, ..
    } = *process;
    // Fields 3 to 52 of `proc(5)`.
    let mut fields = vec![String::from("0"); 50];
    let mut set = |number: usize, value: String| fields[number - 3] = value;
    set(3, "S".into());
    set(4, ppid.to_string());
    set(8, "-1".into());
    let flags: u64 = if process.kernel_thread {
        0x0020_8040
    } else {
        0x0040_0000
    };
    set(9, flags.to_string());
    set(14, process.cpu_ticks.to_string());
    set(18, "20".into());
    set(20, process.threads.to_string());
    set(22, process.start_ticks.to_string());
    let page_kib = rustix::param::page_size() as u64 / 1024;
    set(24, (process.rss_kib / page_kib).to_string());
    write(
        dir,
        &format!("proc/{pid}/stat"),
        &format!("{pid} ({comm}) {}\n", fields.join(" ")),
    );
    let memory = if process.kernel_thread {
        String::new()
    } else {
        format!("VmRSS:\t{} kB\nVmSwap:\t0 kB\n", process.rss_kib)
    };
    write(
        dir,
        &format!("proc/{pid}/status"),
        &format!("Name:\t{comm}\nUid:\t1000\t1000\t1000\t1000\n{memory}"),
    );
    let cmdline: String = process.args.iter().flat_map(|arg| [*arg, "\0"]).collect();
    write(dir, &format!("proc/{pid}/cmdline"), &cmdline);
    write(
        dir,
        &format!("proc/{pid}/cgroup"),
        &format!("0::{}\n", process.cgroup),
    );
    write(dir, &format!("proc/{pid}/schedstat"), "1000 2000 3\n");
    if let Some(cwd) = process.cwd {
        relink(dir.path().join(format!("proc/{pid}/cwd")), Path::new(cwd));
        // Its root is the scratch directory, standing for `/`: a cwd given
        // as a path from `/` does not start with the scratch directory's
        // path, so it is looked up below that root as it is.
        relink(dir.path().join(format!("proc/{pid}/root")), dir.path());
    }
}

/// Makes `link` a symbolic link to `target`, replacing one already there.
fn relink(link: PathBuf, target: &Path) {
    match std::fs::remove_file(&link) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            panic!("the old link could not be removed: {error}")
        }
        _ => {}
    }
    std::os::unix::fs::symlink(target, link).expect("a link");
}
