//! Each driver's GPUs, on fixture machines built from its documentation:
//! Intel's i915 and xe, nouveau, and NVIDIA's proprietary driver through
//! NVML.

use std::time::{Duration, Instant};

use super::nvml::tests::{Fake, SLOT, full};
use super::nvml::{Failure, Library, NVML, Query};
use super::*;
use crate::test_support::{
    copy_fixture, intel_desktop, intel_laptop, nvidia_desktop, scratch, write,
};

const NO_NVML: Unavailable = Unavailable::NoLibrary(NVML);

fn ghz(value: Option<Result<f64, Unavailable>>) -> f64 {
    value.unwrap().unwrap() / 1e9
}

#[test]
fn an_intel_integrated_gpu_reports_its_clock_and_nothing_it_lacks() {
    let mut reader = GpuReader::new(&intel_laptop());
    let gpus = reader.sample(Instant::now()).unwrap();
    assert_eq!(gpus.len(), 2);
    let igpu = &gpus[0];
    assert_eq!(igpu.driver(), Ok(Some("i915")));
    assert_eq!(
        igpu.name().unwrap().unwrap().name,
        "Alder Lake-P GT2 [Iris Xe Graphics]"
    );
    assert!((ghz(igpu.core_clock()) - 0.65).abs() < 1e-9);
    assert_eq!(
        igpu.hwmon_chip(),
        None,
        "i915 registers hwmon on dGPUs only"
    );
    assert_eq!(igpu.power(), None);
    assert_eq!(igpu.power_limit(), None);
    assert_eq!(igpu.vram(), None);
    assert_eq!(igpu.sensors(), Ok(&[][..]));
}

#[test]
fn an_intel_gpus_busy_share_comes_from_its_clients() {
    let (root, source) = copy_fixture("doc-intel-laptop");
    let mut reader = GpuReader::new(&source);
    let start = Instant::now();
    let gpus = reader.sample(start).unwrap();
    assert_eq!(
        gpus[0].busy(),
        Some(Ok(0.0)),
        "nothing to take a share against yet"
    );
    assert_eq!(gpus[0].busy_source(), Some(BusySource::Clients));
    assert_eq!(gpus[1].busy_source(), None, "asleep");

    // Firefox's client rendered 0.4 s in the second since.
    let fdinfo = "drm-driver:\ti915\ndrm-client-id:\t57\n\
                  drm-engine-render:\t3900000000 ns\ndrm-engine-copy:\t1000000 ns\n";
    write(&root, "proc/2100/fdinfo/40", fdinfo);
    let gpus = reader.sample(start + Duration::from_secs(1)).unwrap();
    assert_eq!(gpus[0].busy(), Some(Ok(0.4)));
    assert_eq!(gpus[0].busy_source(), Some(BusySource::Clients));
}

#[test]
fn a_gpu_whose_clients_write_no_usage_has_no_busy_share() {
    let (root, source) = copy_fixture("doc-intel-laptop");
    write(
        &root,
        "sys/class/drm/card1/device/power/runtime_status",
        "active\n",
    );
    let mut reader = GpuReader::new(&source);
    let start = Instant::now();
    reader.sample(start).unwrap();
    let dgpu = &reader.sample(start + Duration::from_secs(1)).unwrap()[1];
    assert_eq!(dgpu.busy(), None, "nouveau's fdinfo has no engine keys");
    assert_eq!(dgpu.busy_source(), None);
}

#[test]
fn a_sleeping_nouveau_gpu_is_left_alone() {
    let mut reader = GpuReader::new(&intel_laptop());
    let dgpu = &reader.sample(Instant::now()).unwrap()[1];
    assert_eq!(dgpu.driver(), Ok(Some("nouveau")));
    assert_eq!(dgpu.is_suspended(), Ok(true));
    assert_eq!(dgpu.hwmon_chip(), Some("hwmon2"));
    assert!(dgpu.sensors().unwrap().iter().all(|s| s.raw.is_none()));
    assert_eq!(dgpu.core_clock(), None);
    assert_eq!(dgpu.busy(), None);
}

#[test]
fn an_awake_nouveau_gpu_reports_what_its_hwmon_chip_has() {
    let (root, source) = copy_fixture("doc-intel-laptop");
    write(
        &root,
        "sys/class/drm/card1/device/power/runtime_status",
        "active\n",
    );
    let mut reader = GpuReader::new(&source);
    let dgpu = &reader.sample(Instant::now()).unwrap()[1];
    assert_eq!(dgpu.is_suspended(), Ok(false));
    let temperature = dgpu.temperatures().next().unwrap();
    assert_eq!(temperature.value(), Some(Ok(41.0)));
    assert_eq!(temperature.limit_value(), Some(Ok(105.0)), "temp1_crit");
    assert_eq!(dgpu.power(), None, "no power1_input without iccsense");
    assert_eq!(dgpu.busy(), None, "nouveau writes no busy share");
    assert_eq!(dgpu.vram(), None);
    assert_eq!(dgpu.core_clock(), None);
}

#[test]
fn an_intel_discrete_gpu_takes_its_power_from_its_energy_counter() {
    let (root, source) = copy_fixture("doc-intel-desktop");
    let energy = "sys/class/drm/card0/device/hwmon/hwmon2/energy1_input";
    let mut reader = GpuReader::new(&source);
    let start = Instant::now();
    let gpu = &reader.sample(start).unwrap()[0];
    assert!(
        (ghz(gpu.core_clock()) - 2.4).abs() < 1e-9,
        "gt_act_freq_mhz"
    );
    assert_eq!(gpu.power(), None, "nothing yet to take it against");
    let before: u64 = std::fs::read_to_string(root.path().join(energy))
        .unwrap()
        .trim()
        .parse()
        .unwrap();

    // 90 J in two seconds: 45 W.
    write(&root, energy, &format!("{}\n", before + 90_000_000));
    let later = start + Duration::from_secs(2);
    let gpu = &reader.sample(later).unwrap()[0];
    assert_eq!(gpu.power(), Some(Ok(45.0)));

    // The counter went back: the driver was reloaded.
    write(&root, energy, "5\n");
    let gpu = &reader.sample(later + Duration::from_secs(1)).unwrap()[0];
    assert_eq!(gpu.power(), None);
}

#[test]
fn a_card_that_slept_takes_its_power_afresh() {
    let (root, mut reader) = {
        let (root, source) = scratch();
        for (path, contents) in [
            ("card0/device/uevent", "DRIVER=xe\n"),
            ("card0/device/power/runtime_status", "active\n"),
            ("card0/device/hwmon/hwmon1/energy1_input", "1000000\n"),
        ] {
            write(&root, &format!("sys/class/drm/{path}"), contents);
        }
        (root, GpuReader::new(&source))
    };
    let status = "sys/class/drm/card0/device/power/runtime_status";
    let energy = "sys/class/drm/card0/device/hwmon/hwmon1/energy1_input";
    let start = Instant::now();
    reader.sample(start).unwrap();
    write(&root, status, "suspended\n");
    let gpu = &reader.sample(start + Duration::from_secs(1)).unwrap()[0];
    assert_eq!(gpu.power(), None);
    write(&root, status, "active\n");
    write(&root, energy, "9000000\n");
    let gpu = &reader.sample(start + Duration::from_secs(10)).unwrap()[0];
    assert_eq!(
        gpu.power(),
        None,
        "not taken against the reading before sleep"
    );
}

#[test]
fn an_xe_gpu_reports_its_first_gts_clock_and_its_cards_energy() {
    let (root, source) = scratch();
    for (path, contents) in [
        ("card1/device/uevent", "DRIVER=xe\nPCI_ID=8086:E20B\n"),
        ("card1/device/power/runtime_status", "active\n"),
        ("card1/device/tile0/gt0/freq0/act_freq", "2850\n"),
        ("card1/device/tile0/gt1/freq0/act_freq", "1100\n"),
        ("card1/device/hwmon/hwmon4/power1_max", "190000000\n"),
        ("card1/device/hwmon/hwmon4/energy2_input", "7000000\n"),
        ("card1/device/hwmon/hwmon4/energy1_input", "1000000\n"),
        ("card1/device/hwmon/hwmon4/temp2_input", "52000\n"),
    ] {
        write(&root, &format!("sys/class/drm/{path}"), contents);
    }
    let mut reader = GpuReader::new(&source);
    let start = Instant::now();
    let gpu = &reader.sample(start).unwrap()[0];
    assert!((ghz(gpu.core_clock()) - 2.85).abs() < 1e-9, "gt0's");
    assert_eq!(gpu.power_limit(), Some(Ok(190.0)));
    assert_eq!(gpu.temperatures().count(), 1);
    write(
        &root,
        "sys/class/drm/card1/device/hwmon/hwmon4/energy1_input",
        "151000000\n",
    );
    let gpu = &reader.sample(start + Duration::from_secs(1)).unwrap()[0];
    assert_eq!(gpu.power(), Some(Ok(150.0)), "the card's, energy1");
}

#[test]
fn a_chip_with_a_power_input_is_not_read_for_energy() {
    let (root, source) = scratch();
    for (path, contents) in [
        ("card0/device/uevent", "DRIVER=amdgpu\n"),
        ("card0/device/hwmon/hwmon1/power1_average", "30000000\n"),
        ("card0/device/hwmon/hwmon1/energy1_input", "1000000\n"),
    ] {
        write(&root, &format!("sys/class/drm/{path}"), contents);
    }
    let mut reader = GpuReader::new(&source);
    let start = Instant::now();
    reader.sample(start).unwrap();
    write(
        &root,
        "sys/class/drm/card0/device/hwmon/hwmon1/energy1_input",
        "999000000\n",
    );
    let gpu = &reader.sample(start + Duration::from_secs(1)).unwrap()[0];
    assert_eq!(gpu.power(), Some(Ok(30.0)));
}

#[test]
fn an_nvidia_gpu_without_nvml_says_it_needs_it() {
    let mut reader = GpuReader::new(&nvidia_desktop());
    let gpu = &reader.sample(Instant::now()).unwrap()[0];
    assert_eq!(gpu.driver(), Ok(Some("nvidia")));
    assert_eq!(
        gpu.name().unwrap().unwrap().name,
        "AD102 [GeForce RTX 4090]"
    );
    assert_eq!(gpu.busy(), Some(Err(NO_NVML)));
    assert_eq!(gpu.vram(), Some(Err(NO_NVML)));
    assert_eq!(gpu.power(), Some(Err(NO_NVML)));
    assert_eq!(gpu.power_limit(), Some(Err(NO_NVML)));
    assert_eq!(gpu.core_clock(), Some(Err(NO_NVML)));
    assert_eq!(gpu.sensors(), Err(NO_NVML));
    assert_eq!(gpu.gtt(), None);
}

#[expect(clippy::unnecessary_wraps, reason = "an `Opener`'s signature")]
fn opens_full() -> Result<Box<dyn Library>, Unavailable> {
    Ok(Box::new(full()))
}

#[test]
fn an_nvidia_gpu_is_read_through_nvml() {
    let mut reader = GpuReader::with_opener(&nvidia_desktop(), opens_full);
    let gpu = &reader.sample(Instant::now()).unwrap()[0];
    assert_eq!(gpu.pci_slot(), Ok(Some(SLOT)));
    assert_eq!(gpu.busy(), Some(Ok(0.37)));
    assert_eq!(gpu.busy_source(), Some(BusySource::Device));
    assert_eq!(gpu.vram().unwrap().unwrap().total, 25_757_220_864);
    assert_eq!(gpu.power(), Some(Ok(61.25)));
    assert_eq!(gpu.power_limit(), Some(Ok(450.0)));
    assert_eq!(gpu.power_limit_max(), Some(Ok(600.0)));
    assert!((ghz(gpu.core_clock()) - 2.52).abs() < 1e-9);
    let temperatures: Vec<_> = gpu.temperatures().map(Sensor::value).collect();
    assert_eq!(temperatures, [Some(Ok(44.0))]);
    assert_eq!(gpu.hwmon_chip(), None);
}

#[expect(clippy::unnecessary_wraps, reason = "an `Opener`'s signature")]
fn opens_without_busy() -> Result<Box<dyn Library>, Unavailable> {
    let mut fake: Fake = full();
    fake.answers.insert(Query::Busy, Err(Failure::NotSupported));
    Ok(Box::new(fake))
}

#[test]
fn what_nvml_does_not_report_is_none() {
    let mut reader = GpuReader::with_opener(&nvidia_desktop(), opens_without_busy);
    let gpu = &reader.sample(Instant::now()).unwrap()[0];
    assert_eq!(gpu.busy(), None);
    assert_eq!(gpu.power(), Some(Ok(61.25)));
}

fn must_not_open() -> Result<Box<dyn Library>, Unavailable> {
    panic!("NVML opened for a card that was not awake, or not nvidia's");
}

#[test]
fn nvml_is_not_opened_for_a_sleeping_card_or_other_drivers() {
    let (root, source) = copy_fixture("doc-nvidia-desktop");
    write(
        &root,
        "sys/class/drm/card0/device/power/runtime_status",
        "suspended\n",
    );
    let mut reader = GpuReader::with_opener(&source, must_not_open);
    let gpu = &reader.sample(Instant::now()).unwrap()[0];
    assert_eq!(gpu.is_suspended(), Ok(true));
    assert_eq!(gpu.busy(), None);
    assert_eq!(gpu.sensors(), Ok(&[][..]));

    let mut reader = GpuReader::with_opener(&intel_desktop(), must_not_open);
    reader.sample(Instant::now()).unwrap();
}
