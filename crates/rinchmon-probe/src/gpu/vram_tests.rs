use super::*;
use crate::gpu::fdinfo::{Usage, parse_fdinfo};

/// The regions of a client's `fdinfo` text.
fn regions(text: &str) -> Vec<Region> {
    let mut usage = Usage::default();
    parse_fdinfo(text, &mut usage);
    usage.regions
}

fn holding(resident: u64, total: u64, shared: u64) -> Holding {
    Holding {
        resident: Some(resident),
        total: Some(total),
        shared: Some(shared),
    }
}

#[test]
fn each_known_driver_names_its_own_vram() {
    let amdgpu = VramNames::of(Some("amdgpu")).unwrap();
    assert!(amdgpu.contains("vram"));
    assert!(!amdgpu.contains("gtt") && !amdgpu.contains("vram0"));
    let xe = VramNames::of(Some("xe")).unwrap();
    assert!(xe.contains("vram0") && xe.contains("vram1"));
    assert!(!xe.contains("vram") && !xe.contains("system") && !xe.contains("stolen"));
    let i915 = VramNames::of(Some("i915")).unwrap();
    assert!(i915.contains("local0"));
    assert!(!i915.contains("system0") && !i915.contains("stolen-local0"));
}

#[test]
fn a_driver_not_known_to_name_its_vram_has_none() {
    // The ARM drivers write only `memory`, system memory; nouveau and
    // virtio-gpu none.
    for driver in ["panfrost", "panthor", "msm", "v3d", "nouveau", "virtio_gpu"] {
        assert_eq!(VramNames::of(Some(driver)), None, "{driver}");
    }
    assert_eq!(VramNames::of(None), None);
}

#[test]
fn an_xe_client_sums_each_tiles_vram() {
    // Keys as `xe-drm-usage-stats.rst` shows them, on a two-tile part.
    let text = "drm-driver:\txe\ndrm-client-id:\t3\n\
                drm-total-system:\t4 MiB\ndrm-resident-system:\t4 MiB\n\
                drm-total-gtt:\t192 KiB\ndrm-resident-gtt:\t192 KiB\n\
                drm-total-vram0:\t23992 KiB\ndrm-shared-vram0:\t16 MiB\n\
                drm-active-vram0:\t0\ndrm-resident-vram0:\t23992 KiB\n\
                drm-total-vram1:\t8 MiB\ndrm-shared-vram1:\t0\n\
                drm-resident-vram1:\t2 MiB\n\
                drm-total-stolen:\t0\ndrm-resident-stolen:\t0\n";
    let xe = VramNames::of(Some("xe")).unwrap();
    assert_eq!(
        xe.sum(&regions(text)),
        Some(holding(
            (23_992 << 10) + (2 << 20),
            (23_992 << 10) + (8 << 20),
            16 << 20
        ))
    );
}

#[test]
fn an_i915_client_counts_its_local_memory() {
    // A discrete i915 part (DG2): `system0` and `local0`, by `uabi_name`.
    let text = "drm-driver:\ti915\ndrm-client-id:\t12\n\
                drm-total-system0:\t52 MiB\ndrm-shared-system0:\t0\n\
                drm-resident-system0:\t52 MiB\n\
                drm-total-local0:\t300 MiB\ndrm-shared-local0:\t12 MiB\n\
                drm-resident-local0:\t280 MiB\n";
    let i915 = VramNames::of(Some("i915")).unwrap();
    assert_eq!(
        i915.sum(&regions(text)),
        Some(holding(280 << 20, 300 << 20, 12 << 20))
    );
}

#[test]
fn an_integrated_i915_or_arm_client_holds_no_vram() {
    let i915 = "drm-driver:\ti915\ndrm-client-id:\t40\n\
                drm-total-system0:\t52 MiB\ndrm-resident-system0:\t52 MiB\n";
    let names = VramNames::of(Some("i915")).unwrap();
    assert_eq!(names.sum(&regions(i915)), None, "not 0: no VRAM region");
    // panfrost, as its documentation shows it: system memory alone.
    let panfrost = "drm-driver:\tpanfrost\ndrm-client-id:\t5\n\
                    drm-engine-fragment:\t1000 ns\n\
                    drm-total-memory:\t290 MiB\ndrm-shared-memory:\t0 MiB\n\
                    drm-active-memory:\t226 MiB\ndrm-resident-memory:\t36496 KiB\n\
                    drm-purgeable-memory:\t128 KiB\n";
    let parsed = regions(panfrost);
    assert_eq!(parsed.len(), 1, "read, but not VRAM: {parsed:?}");
    assert_eq!(parsed[0].resident, Some(36_496 << 10));
    assert_eq!(VramNames::of(Some("panfrost")), None);
}

#[test]
fn a_client_writing_only_the_old_key_is_read_from_it() {
    // An amdgpu of before `drm-resident-` (Linux 6.x): `drm-memory-` alone.
    let text = "drm-driver:\tamdgpu\ndrm-client-id:\t9\n\
                drm-memory-vram:\t150120 KiB\ndrm-memory-gtt: \t20508 KiB\n\
                drm-memory-cpu: \t0 KiB\n";
    let amdgpu = VramNames::of(Some("amdgpu")).unwrap();
    assert_eq!(
        amdgpu.sum(&regions(text)),
        Some(Holding {
            resident: Some(150_120 << 10),
            total: None,
            shared: None
        })
    );
}

#[test]
fn merging_adds_up_a_processs_clients_on_each_gpu() {
    let entry = |pid, gpu, resident| ProcessVram {
        pid,
        gpu,
        resident: Some(resident),
        total: None,
        shared: Some(1),
    };
    let mut list = vec![
        entry(30, 1, 100),
        entry(10, 0, 5),
        entry(30, 0, 7),
        entry(30, 1, 20),
    ];
    merge(&mut list);
    assert_eq!(
        list,
        [
            entry(10, 0, 5),
            entry(30, 0, 7),
            ProcessVram {
                shared: Some(2),
                ..entry(30, 1, 120)
            },
        ]
    );
}
