//! Rinchmon is never what keeps a GPU awake: a card under runtime PM, with
//! a 10 s autosuspend delay and sampled every second, has its reads that
//! take a runtime-PM reference made once every 15 s, and its
//! `power/runtime_status` read every sample.

use std::cell::Cell;
use std::time::{Duration, Instant};

use super::nvml::Library;
use super::nvml::tests::full;
use super::*;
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
