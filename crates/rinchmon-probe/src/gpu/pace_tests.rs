//! Rinchmon is never what keeps a GPU awake: a card under runtime PM, with
//! a 10 s autosuspend delay and sampled every second, has its reads that
//! take a runtime-PM reference made once every 15 s, and its
//! `power/runtime_status` read every sample.

use std::cell::Cell;
use std::time::{Duration, Instant};

use super::nvml::Library;
use super::nvml::tests::full;
use super::*;
use crate::Source;
use crate::test_support::{copy_fixture, write};

const SECOND: Duration = Duration::from_secs(1);

/// Puts card `card` of the fixture in `dir` under runtime PM, `control`,
/// with a 10 s autosuspend delay, and awake.
fn under_runtime_pm(dir: &tempfile::TempDir, card: &str, control: &str) {
    let power = format!("sys/class/drm/{card}/device/power");
    write(dir, &format!("{power}/control"), control);
    write(dir, &format!("{power}/autosuspend_delay_ms"), "10000\n");
    write(dir, &format!("{power}/runtime_status"), "active\n");
}

#[test]
fn an_amdgpu_card_under_runtime_pm_is_read_once_per_window() {
    let (dir, source) = copy_fixture("desktop-32-threads");
    under_runtime_pm(&dir, "card0", "auto\n");
    let busy = "sys/class/drm/card0/device/gpu_busy_percent";
    let status = "sys/class/drm/card0/device/power/runtime_status";
    let mut reader = GpuReader::new(&source);
    let start = Instant::now();
    let mut read = Vec::new();
    for second in 0..31_u32 {
        let at = start + SECOND * second;
        // A new busy figure every second: which of them are shown says
        // when the attribute was read.
        write(&dir, busy, &format!("{second}\n"));
        let gpu = &reader.sample(at).unwrap()[0];
        assert_eq!(gpu.read_every(), Some(Duration::from_secs(15)));
        let shown = gpu.busy().unwrap().unwrap() * 100.0;
        assert!((shown - shown.round()).abs() < 1e-3);
        read.push(shown.round());
        let last = gpu.read_at().unwrap();
        assert_eq!(
            last,
            start + SECOND * (second / 15 * 15),
            "held with its age"
        );
        assert_eq!(gpu.busy_read_every(), Some(Duration::from_secs(15)));
    }
    let expected: Vec<f32> = (0..31_u16).map(|s| f32::from(s / 15 * 15)).collect();
    assert_eq!(read, expected, "read at 0, 15 and 30 s only");

    // Its runtime status is read every sample: it is seen asleep at once.
    write(&dir, status, "suspended\n");
    let gpu = &reader.sample(start + SECOND * 31).unwrap()[0];
    assert_eq!(gpu.is_suspended(), Ok(true));
    assert_eq!(
        gpu.busy(),
        None,
        "a sleeping card shows nothing, not stale numbers"
    );
    assert_eq!(gpu.read_at(), None);
}

#[test]
fn a_card_with_runtime_pm_off_is_read_every_sample() {
    let (dir, source) = copy_fixture("desktop-32-threads");
    under_runtime_pm(&dir, "card0", "on\n");
    let mut reader = GpuReader::new(&source);
    let start = Instant::now();
    for second in 0..3_u32 {
        write(
            &dir,
            "sys/class/drm/card0/device/gpu_busy_percent",
            &format!("{second}0\n"),
        );
        let at = start + SECOND * second;
        let gpu = &reader.sample(at).unwrap()[0];
        assert_eq!(gpu.read_every(), None);
        assert_eq!(gpu.read_at(), Some(at));
        #[expect(clippy::cast_precision_loss, reason = "small numbers")]
        let expected = second as f32 / 10.0;
        assert_eq!(gpu.busy(), Some(Ok(expected)));
    }
}

#[test]
fn an_intel_igpu_under_runtime_pm_has_its_clients_read_every_sample() {
    let (dir, source) = copy_fixture("doc-intel-laptop");
    under_runtime_pm(&dir, "card0", "auto\n");
    let clock = "sys/class/drm/card0/gt_act_freq_mhz";
    let fdinfo = "proc/2100/fdinfo/40";
    let mut reader = GpuReader::new(&source);
    let start = Instant::now();
    for second in 0..17_u32 {
        write(&dir, clock, &format!("{}\n", 100 + second));
        // Firefox's client renders 0.5 s of every second.
        let busy_ns = 3_500_000_000 + u64::from(second) * 500_000_000;
        let text =
            format!("drm-driver:\ti915\ndrm-client-id:\t57\ndrm-engine-render:\t{busy_ns} ns\n");
        write(&dir, fdinfo, &text);
        let gpu = &reader.sample(start + SECOND * second).unwrap()[0];
        let mhz = gpu.core_clock().unwrap().unwrap() / 1e6;
        let read = if second < 15 { 100.0 } else { 115.0 };
        assert!((mhz - read).abs() < 1e-6, "{second} s: {mhz} MHz");
        if second > 0 {
            assert_eq!(
                gpu.busy(),
                Some(Ok(0.5)),
                "i915's fdinfo takes no reference"
            );
            assert_eq!(gpu.busy_read_every(), None);
        }
    }
}

#[test]
fn an_xe_cards_clients_are_read_with_its_attributes() {
    let (dir, source) = copy_fixture("doc-intel-laptop");
    under_runtime_pm(&dir, "card0", "auto\n");
    write(
        &dir,
        "sys/class/drm/card0/device/uevent",
        "DRIVER=xe\nPCI_ID=8086:A7A0\n",
    );
    let fdinfo = "proc/2100/fdinfo/40";
    let mut reader = GpuReader::new(&source);
    let start = Instant::now();
    let mut shown = Vec::new();
    for second in 0..31_u32 {
        let busy_ns = 3_500_000_000 + u64::from(second) * 500_000_000;
        let text = format!("drm-driver:\txe\ndrm-client-id:\t57\ndrm-engine-rcs:\t{busy_ns} ns\n");
        write(&dir, fdinfo, &text);
        let gpu = &reader.sample(start + SECOND * second).unwrap()[0];
        shown.push(gpu.busy());
    }
    assert!(
        shown[..15].iter().all(Option::is_none),
        "nothing to take a share against"
    );
    assert!(
        shown[15..].iter().all(|busy| *busy == Some(Ok(0.5))),
        "{shown:?}"
    );
}

thread_local! {
    static OPENED: Cell<u32> = const { Cell::new(0) };
}

#[expect(clippy::unnecessary_wraps, reason = "an `Opener`'s signature")]
fn counts_opens() -> Result<Box<dyn Library>, Unavailable> {
    OPENED.set(OPENED.get() + 1);
    Ok(Box::new(full()))
}

#[test]
fn nvml_is_opened_for_each_read_of_a_card_under_runtime_pm_and_closed_after() {
    OPENED.set(0);
    let (dir, source) = copy_fixture("doc-nvidia-desktop");
    under_runtime_pm(&dir, "card0", "auto\n");
    let mut reader = GpuReader::with_opener(&source, counts_opens);
    let start = Instant::now();
    for second in 0..31_u32 {
        let gpu = &reader.sample(start + SECOND * second).unwrap()[0];
        assert!(
            gpu.busy().is_some_and(|busy| busy.is_ok()),
            "held between reads"
        );
        assert!(!reader.library_is_open(), "closed after each read");
    }
    assert_eq!(OPENED.get(), 3, "at 0, 15 and 30 s");
}

#[test]
fn nvml_is_kept_open_for_a_card_that_cannot_runtime_suspend() {
    OPENED.set(0);
    let (dir, source) = copy_fixture("doc-nvidia-desktop");
    under_runtime_pm(&dir, "card0", "on\n");
    let mut reader = GpuReader::with_opener(&source, counts_opens);
    let start = Instant::now();
    for second in 0..5_u32 {
        reader.sample(start + SECOND * second).unwrap();
    }
    assert!(reader.library_is_open());
    assert_eq!(OPENED.get(), 1);
}

#[test]
fn nvml_is_not_opened_when_a_card_fell_asleep_since_the_check() {
    OPENED.set(0);
    let (dir, source) = copy_fixture("doc-nvidia-desktop");
    under_runtime_pm(&dir, "card0", "auto\n");
    let mut reader = GpuReader::with_opener(&source, counts_opens);
    reader.rescan().unwrap();
    let at = Instant::now();
    reader.check(at);
    write(
        &dir,
        "sys/class/drm/card0/device/power/runtime_status",
        "suspended\n",
    );
    reader.read(at);
    assert_eq!(OPENED.get(), 0, "its status is read again just before");

    // Awake again: the next sample opens it.
    write(
        &dir,
        "sys/class/drm/card0/device/power/runtime_status",
        "active\n",
    );
    reader.sample(at + SECOND).unwrap();
    assert_eq!(OPENED.get(), 1);
}

/// A second NVIDIA card in the fixture in `dir`, `card1`, under runtime PM
/// as `control` with an autosuspend delay of `delay_ms`.
fn second_nvidia_card(dir: &tempfile::TempDir, control: &str, delay_ms: &str) {
    let device = "sys/class/drm/card1/device";
    write(
        dir,
        &format!("{device}/uevent"),
        "DRIVER=nvidia\nPCI_CLASS=30000\nPCI_ID=10DE:2684\nPCI_SUBSYS_ID=10DE:167C\n\
         PCI_SLOT_NAME=0000:02:00.0\n",
    );
    write(dir, &format!("{device}/power/control"), control);
    write(
        dir,
        &format!("{device}/power/autosuspend_delay_ms"),
        delay_ms,
    );
    write(dir, &format!("{device}/power/runtime_status"), "active\n");
}

/// How many times NVML is opened over the first 31 s of a reader of
/// `source` sampled every second, and the cards' `read_every` after.
fn opens_over_31_s(source: &Source) -> (u32, Vec<Option<Duration>>) {
    OPENED.set(0);
    let mut reader = GpuReader::with_opener(source, counts_opens);
    let start = Instant::now();
    let mut every = Vec::new();
    for second in 0..31_u32 {
        let gpus = reader.sample(start + SECOND * second).unwrap();
        every = gpus.iter().map(Gpu::read_every).collect();
        assert!(!reader.library_is_open(), "closed after each read");
    }
    (OPENED.get(), every)
}

#[test]
fn nvml_waits_for_a_card_under_runtime_pm_beside_one_that_is_not() {
    // Opening NVML attaches both cards: the one kept on is read only when
    // the other may be.
    let (dir, source) = copy_fixture("doc-nvidia-desktop");
    under_runtime_pm(&dir, "card0", "on\n");
    second_nvidia_card(&dir, "auto\n", "10000\n");
    let (opened, every) = opens_over_31_s(&source);
    assert_eq!(opened, 3, "at 0, 15 and 30 s");
    let window = Some(Duration::from_secs(15));
    assert_eq!(every, [window, window]);
}

#[test]
fn nvml_waits_for_the_slowest_pace_of_the_cards_it_serves() {
    // A 4 s delay alone would open it every 6 s, which would keep the card
    // with a 10 s delay from ever sleeping.
    let (dir, source) = copy_fixture("doc-nvidia-desktop");
    under_runtime_pm(&dir, "card0", "auto\n");
    write(
        &dir,
        "sys/class/drm/card0/device/power/autosuspend_delay_ms",
        "4000\n",
    );
    second_nvidia_card(&dir, "auto\n", "10000\n");
    let (opened, _) = opens_over_31_s(&source);
    assert_eq!(opened, 3, "at 0, 15 and 30 s");
}

#[test]
fn nvml_is_not_held_open_on_a_card_that_suspends_with_no_delay() {
    // No autosuspend delay: the card suspends as soon as it is idle, so it
    // is read every sample, but NVML is closed after each.
    let (dir, source) = copy_fixture("doc-nvidia-desktop");
    under_runtime_pm(&dir, "card0", "auto\n");
    std::fs::remove_file(
        dir.path()
            .join("sys/class/drm/card0/device/power/autosuspend_delay_ms"),
    )
    .unwrap();
    let (opened, every) = opens_over_31_s(&source);
    assert_eq!(opened, 31);
    assert_eq!(every, [None]);
}

#[test]
fn a_busy_share_from_clients_is_held_between_their_reads() {
    // nouveau's own values take no reference and are read every sample;
    // its clients' are presumed to, and are read every 15 s. The share
    // they give lasts until the next.
    let (dir, source) = copy_fixture("doc-intel-laptop");
    under_runtime_pm(&dir, "card1", "auto\n");
    std::os::unix::fs::symlink("/dev/dri/renderD129", dir.path().join("proc/2100/fd/41")).unwrap();
    let fdinfo = "proc/2100/fdinfo/41";
    let mut reader = GpuReader::new(&source);
    let start = Instant::now();
    for second in 0..17_u32 {
        // The client draws 0.25 s of every second.
        let busy_ns = u64::from(second) * 250_000_000;
        let text =
            format!("drm-driver:\tnouveau\ndrm-client-id:\t80\ndrm-engine-gr:\t{busy_ns} ns\n");
        write(&dir, fdinfo, &text);
        let gpu = &reader.sample(start + SECOND * second).unwrap()[1];
        assert_eq!(gpu.driver(), Ok(Some("nouveau")));
        let expected = (second >= 15).then_some(Ok(0.25));
        assert_eq!(gpu.busy(), expected, "at {second} s");
        // Its own values are read every second, its share when its
        // clients were.
        let at = start + SECOND * second;
        assert_eq!(gpu.read_at(), Some(at));
        let read = if second >= 15 { 15 } else { 0 };
        let busy_read_at = (second >= 15).then(|| start + SECOND * read);
        assert_eq!(gpu.busy_read_at(), busy_read_at, "at {second} s");
    }
}

#[test]
fn a_card_whose_sibling_sleeps_says_it_waits() {
    let (dir, source) = copy_fixture("doc-nvidia-desktop");
    under_runtime_pm(&dir, "card0", "auto\n");
    second_nvidia_card(&dir, "auto\n", "10000\n");
    let status = "sys/class/drm/card1/device/power/runtime_status";
    write(&dir, status, "suspended\n");
    let mut reader = GpuReader::with_opener(&source, counts_opens);
    OPENED.set(0);
    let start = Instant::now();
    let gpus = reader.sample(start).unwrap();
    assert!(gpus[0].waits_for_another_gpu());
    assert!(!gpus[1].waits_for_another_gpu(), "it is the one asleep");
    assert_eq!(OPENED.get(), 0);

    write(&dir, status, "active\n");
    let gpus = reader.sample(start + SECOND).unwrap();
    assert!(!gpus[0].waits_for_another_gpu());
    assert_eq!(OPENED.get(), 1, "read as soon as both are awake");
}

#[test]
fn a_card_whose_clients_were_not_read_is_not_held_by_its_pace() {
    // nouveau, with a 7 s delay: its clients are read at most every
    // 10.5 s. It has none at first, so it falls silent for a minute and
    // none is read; its first client is read as soon as it is found, at
    // the scan of 60 s, rather than at the pace's next slot after it.
    let (dir, source) = copy_fixture("doc-intel-laptop");
    under_runtime_pm(&dir, "card1", "auto\n");
    write(
        &dir,
        "sys/class/drm/card1/device/power/autosuspend_delay_ms",
        "7000\n",
    );
    std::fs::remove_dir_all(dir.path().join("proc/3300")).unwrap();
    let mut reader = GpuReader::new(&source);
    let start = Instant::now();
    let mut first_share = None;
    for second in 0..90_u32 {
        if second == 5 {
            std::os::unix::fs::symlink("/dev/dri/renderD129", dir.path().join("proc/2100/fd/41"))
                .unwrap();
        }
        let busy_ns = u64::from(second) * 250_000_000;
        let text =
            format!("drm-driver:\tnouveau\ndrm-client-id:\t80\ndrm-engine-gr:\t{busy_ns} ns\n");
        write(&dir, "proc/2100/fdinfo/41", &text);
        let gpu = &reader.sample(start + SECOND * second).unwrap()[1];
        if first_share.is_none() && gpu.busy().is_some() {
            first_share = Some(second);
        }
    }
    // Read at 60 s, and again 10.5 s on: at 71 s.
    assert_eq!(first_share, Some(71));
}
