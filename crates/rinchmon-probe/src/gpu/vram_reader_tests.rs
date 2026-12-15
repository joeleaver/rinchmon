//! Per-process VRAM, from DRM clients captured on an amdgpu desktop and
//! from NVML through its stand-in.

use std::time::Instant;

use super::clients::Want::{self, Hold, Read, Skip};
use super::clients::{Clients, SCAN_EVERY};
use super::nvml::tests::{Fake, SLOT, full};
use super::nvml::{Failure, Library, LibraryCard};
use super::nvml_processes::LibraryProcess;
use super::vram::{ProcessVram, VramNames, merge};
use super::*;
use crate::error::Unavailable;
use crate::source::Source;
use crate::test_support::{copy_fixture, fixture, nvidia_desktop, write};

/// The captured desktop's cards: the iGPU is card 0, the dGPU card 1.
fn card_of(node: &str) -> Option<usize> {
    match node {
        "card0" | "renderD129" => Some(0),
        "card1" | "renderD128" => Some(1),
        _ => None,
    }
}

fn amdgpu(_card: usize) -> Option<VramNames> {
    VramNames::of(Some("amdgpu"))
}

/// The VRAM the clients of `source` hold, after one sample with `wants`.
fn listed(clients: &mut Clients, wants: &[Want]) -> Vec<ProcessVram> {
    clients.sample(Instant::now(), wants, card_of);
    let mut list = Vec::new();
    clients.vram(amdgpu, &mut list);
    merge(&mut list);
    list
}

fn kib(pid: u32, gpu: usize, resident: u64, shared: u64) -> ProcessVram {
    ProcessVram {
        pid,
        gpu,
        resident: Some(resident << 10),
        total: Some(resident << 10),
        shared: Some(shared << 10),
    }
}

#[test]
fn each_process_is_listed_once_per_gpu_its_clients_each_counted_once() {
    let mut clients = Clients::new(&fixture("amd-desktop-drm-clients"));
    clients.reset(2);
    let list = listed(&mut clients, &[Read, Read]);
    assert_eq!(
        list,
        [
            // Xwayland: its render node's client and its card node's.
            kib(3113, 1, 50_348 + 12, 12_800),
            // chrome, on both GPUs.
            kib(4308, 0, 12, 0),
            kib(4308, 1, 12_828, 0),
            // Discord: two clients, each on three descriptors.
            kib(1_112_010, 1, 138_560 + 12, 8_576),
        ]
    );
    assert!(clients.writes_vram(0) && clients.writes_vram(1));
}

#[test]
fn a_client_two_processes_share_is_counted_with_the_lower_pid() {
    let (dir, source) = copy_fixture("amd-desktop-drm-clients");
    // A child Xwayland forked holding its client 45: pid 9000, fd 3.
    let text = std::fs::read_to_string(dir.path().join("proc/3113/fdinfo/4")).expect("text");
    write(&dir, "proc/9000/fdinfo/3", &text);
    std::fs::create_dir_all(dir.path().join("proc/9000/fd")).expect("a directory");
    std::os::unix::fs::symlink("/dev/dri/renderD128", dir.path().join("proc/9000/fd/3"))
        .expect("a link");

    let mut clients = Clients::new(&source);
    clients.reset(2);
    let list = listed(&mut clients, &[Read, Read]);
    assert!(list.iter().all(|entry| entry.pid != 9000), "{list:?}");
    assert_eq!(list[0], kib(3113, 1, 50_348 + 12, 12_800));
}

#[test]
fn a_held_card_keeps_its_last_figures_and_a_skipped_one_has_none() {
    let mut clients = Clients::new(&fixture("amd-desktop-drm-clients"));
    clients.reset(2);
    listed(&mut clients, &[Read, Read]);
    let held = listed(&mut clients, &[Skip, Hold]);
    assert_eq!(
        held.iter().map(|e| (e.pid, e.gpu)).collect::<Vec<_>>(),
        [(3113, 1), (4308, 1), (1_112_010, 1)],
        "the integrated GPU sleeps"
    );
}

#[test]
fn a_driver_without_known_vram_lists_nothing() {
    let mut clients = Clients::new(&fixture("amd-desktop-drm-clients"));
    clients.reset(2);
    clients.sample(Instant::now(), &[Read, Read], card_of);
    let mut list = Vec::new();
    clients.vram(|_| None, &mut list);
    assert_eq!(list, []);
    assert!(!clients.writes_vram(1));
}

/// NVML with a game and a CUDA job on the card, and one process whose
/// memory it does not know.
#[expect(clippy::unnecessary_wraps, reason = "an `Opener`'s signature")]
fn opens_with_processes() -> Result<Box<dyn Library>, Unavailable> {
    let process = |pid, used| LibraryProcess {
        pid,
        instance: (None, None),
        used,
    };
    let mut fake: Fake = full();
    fake.processes = Some(Ok(vec![
        process(4100, Some(2_147_483_648)),
        process(2200, Some(536_870_912)),
        process(4100, Some(2_147_483_648)),
        process(3000, None),
    ]));
    Ok(Box::new(fake))
}

#[test]
fn an_nvidia_gpus_processes_come_from_nvml() {
    let mut reader = GpuReader::with_opener(&nvidia_desktop(), opens_with_processes);
    let gpus = reader.sample(Instant::now()).unwrap();
    assert_eq!(gpus[0].process_vram(), Some(ProcessVramSource::Library));
    let entry = |pid, resident| ProcessVram {
        pid,
        gpu: 0,
        resident,
        total: None,
        shared: None,
    };
    assert_eq!(
        reader.process_vram(),
        [
            entry(2200, Some(536_870_912)),
            entry(3000, None),
            entry(4100, Some(2_147_483_648)),
        ]
    );
}

#[expect(clippy::unnecessary_wraps, reason = "an `Opener`'s signature")]
fn opens_without_processes() -> Result<Box<dyn Library>, Unavailable> {
    Ok(Box::new(full()))
}

#[expect(clippy::unnecessary_wraps, reason = "an `Opener`'s signature")]
fn opens_failing_processes() -> Result<Box<dyn Library>, Unavailable> {
    let mut fake: Fake = full();
    fake.processes = Some(Err(Failure::Failed(Unavailable::NotProvided)));
    Ok(Box::new(fake))
}

#[test]
fn an_nvml_that_lists_no_processes_gives_none() {
    for open in [opens_without_processes, opens_failing_processes] {
        let mut reader = GpuReader::with_opener(&nvidia_desktop(), open);
        let gpus = reader.sample(Instant::now()).unwrap();
        assert_eq!(gpus[0].process_vram(), None);
        assert_eq!(reader.process_vram(), []);
    }
}

#[test]
fn an_unsupported_process_list_is_not_asked_again() {
    let fake = full();
    let mut card = LibraryCard::new(Ok(SLOT.to_owned()));
    card.read(&fake).unwrap();
    card.read(&fake).unwrap();
    assert_eq!(fake.listed(), 1);
    assert_eq!(card.processes(), None);
}

/// The captured desktop, with its amdgpu clients' files from the
/// captured clients.
fn amd_desktop_with_clients() -> (tempfile::TempDir, Source) {
    let (dir, source) = copy_fixture("desktop-32-threads");
    // The captured desktop's render nodes, and its clients.
    for (card, node) in [("card0", "renderD129"), ("card1", "renderD128")] {
        let path = format!("sys/class/drm/{card}/device/drm/{node}");
        std::fs::create_dir_all(dir.path().join(path)).expect("a directory");
    }
    let clients = fixture("amd-desktop-drm-clients").proc_path("");
    for pid in ["3113", "4308", "1112010"] {
        let to = dir.path().join("proc").join(pid);
        for kind in ["fd", "fdinfo"] {
            std::fs::create_dir_all(to.join(kind)).expect("a directory");
            for entry in std::fs::read_dir(clients.join(pid).join(kind)).expect("a listing") {
                let entry = entry.expect("an entry");
                let target = to.join(kind).join(entry.file_name());
                if kind == "fd" {
                    let link = std::fs::read_link(entry.path()).expect("a link");
                    std::os::unix::fs::symlink(link, target).expect("a link");
                } else {
                    std::fs::copy(entry.path(), target).expect("a copy");
                }
            }
        }
    }
    (dir, source)
}

#[test]
fn an_amdgpu_keeps_its_own_busy_share_while_its_clients_give_vram() {
    let (_dir, source) = amd_desktop_with_clients();
    let mut reader = reader_as_another_user(&source);
    let gpus = reader.sample(Instant::now()).unwrap();
    for gpu in gpus {
        assert_eq!(
            gpu.busy_source(),
            Some(BusySource::Device),
            "{}",
            gpu.card()
        );
        // Every process's descriptors could be read, another user's
        // among them.
        assert_eq!(gpu.process_vram(), Some(ProcessVramSource::AllClients));
    }
    let chrome: Vec<(usize, Option<u64>)> = reader
        .process_vram()
        .iter()
        .filter(|entry| entry.pid == 4308)
        .map(|entry| (entry.gpu, entry.resident))
        .collect();
    assert_eq!(chrome, [(0, Some(12 << 10)), (1, Some(12_828 << 10))]);
}

/// A reader of `source` run as a user other than the one whose files
/// the fixture's processes are, so they read as another user's.
fn reader_as_another_user(source: &Source) -> GpuReader {
    let mut reader = GpuReader::new(source);
    reader.run_as(rustix::process::geteuid().as_raw().wrapping_add(1));
    reader
}

/// Where each GPU's process VRAM came from, at a sample at `at`.
fn sources(reader: &mut GpuReader, at: Instant) -> Vec<Option<ProcessVramSource>> {
    let gpus = reader.sample(at).expect("the GPUs");
    gpus.iter().map(Gpu::process_vram).collect()
}

#[test]
fn only_your_own_processes_seen_is_not_everyone_read() {
    // `/proc` mounted `hidepid=invisible`: no other user's process is
    // listed, and every one listed reads without an error.
    let (_dir, source) = amd_desktop_with_clients();
    let mut reader = GpuReader::new(&source);
    assert_eq!(
        sources(&mut reader, Instant::now()),
        [Some(ProcessVramSource::YourClients); 2]
    );
}

#[test]
fn a_process_whose_descriptors_cannot_be_listed_leaves_out_others() {
    let (dir, source) = amd_desktop_with_clients();
    // A process whose descriptors cannot be listed, as another user's
    // cannot without privilege: its `fd` is no directory to list.
    let other = dir.path().join("proc/4242");
    std::fs::create_dir_all(&other).expect("a directory");
    std::fs::write(other.join("fd"), "").expect("a file");
    // And one that has ended since the processes were listed: that is
    // not a process that could not be read.
    std::fs::create_dir_all(dir.path().join("proc/4243")).expect("a directory");
    let mut reader = reader_as_another_user(&source);
    let start = Instant::now();
    assert_eq!(
        sources(&mut reader, start),
        [Some(ProcessVramSource::YourClients); 2]
    );
    // Gone by the next scan: every process is read again.
    std::fs::remove_file(other.join("fd")).expect("removed");
    std::fs::remove_dir(&other).expect("removed");
    assert_eq!(
        sources(&mut reader, start + SCAN_EVERY),
        [Some(ProcessVramSource::AllClients); 2]
    );
}

#[test]
fn a_descriptor_that_cannot_be_followed_leaves_out_others() {
    use std::os::unix::fs::PermissionsExt as _;

    let (dir, source) = amd_desktop_with_clients();
    // Chrome's descriptors can be listed but not followed, as another
    // user's cannot without the privilege to trace it: its `fd` can be
    // read but not searched.
    let fd = dir.path().join("proc/4308/fd");
    let mode = |mode| std::fs::set_permissions(&fd, std::fs::Permissions::from_mode(mode));
    mode(0o444).expect("read-only");
    let mut reader = reader_as_another_user(&source);
    let start = Instant::now();
    let first = sources(&mut reader, start);
    mode(0o755).expect("searchable");
    // card0's only client is Chrome's, so it has none to list (and its
    // clients are left alone a while, having written nothing); card1's
    // are the other processes'.
    assert_eq!(first, [None, Some(ProcessVramSource::YourClients)]);
    // Followed at the next scan: every process is read again.
    assert_eq!(
        sources(&mut reader, start + SCAN_EVERY)[1],
        Some(ProcessVramSource::AllClients)
    );
}
