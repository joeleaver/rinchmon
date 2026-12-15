use std::time::{Duration, Instant};

use super::*;

/// The `fdinfo` of an i915 client, as `drm-usage-stats.rst` lays it out.
fn i915(client: u64, render: u64, video: u64) -> String {
    format!(
        "pos:\t0\nflags:\t02100002\ndrm-driver:\ti915\ndrm-client-id:\t{client}\n\
         drm-pdev:\t0000:00:02.0\ndrm-total-system0:\t52 MiB\n\
         drm-engine-render:\t{render} ns\ndrm-engine-copy:\t0 ns\n\
         drm-engine-video:\t{video} ns\ndrm-engine-capacity-video:\t2\n\
         drm-engine-video-enhance:\t0 ns\n"
    )
}

fn engine<'a>(usage: &'a Usage, class: &str) -> &'a Engine {
    usage
        .engines
        .iter()
        .find(|e| e.class == class)
        .unwrap_or_else(|| panic!("no {class} engine"))
}

#[test]
fn an_i915_client_is_read_in_nanoseconds() {
    let mut usage = Usage::default();
    parse_fdinfo(&i915(41, 9_012_345_678, 120_000_000), &mut usage);

    assert_eq!(usage.client_id, Some(41));
    let classes: Vec<&str> = usage.engines.iter().map(|e| e.class.as_str()).collect();
    assert_eq!(classes, ["render", "copy", "video", "video-enhance"]);
    let render = engine(&usage, "render");
    assert_eq!(
        (render.time, render.cycles, render.capacity, render.total),
        (Some(9_012_345_678), None, 1, None)
    );
    let video = engine(&usage, "video");
    assert_eq!((video.time, video.capacity), (Some(120_000_000), 2));
}

#[test]
fn an_xe_client_is_read_in_cycles() {
    // xe writes cycles and the GPU's cycles, and a capacity only above 1
    // (`xe_drm_client.c`).
    let text = "drm-driver:\txe\ndrm-client-id:\t7\n\
                drm-cycles-rcs:\t1500\ndrm-total-cycles-rcs:\t10000\n\
                drm-cycles-ccs:\t800\ndrm-total-cycles-ccs:\t10000\n\
                drm-engine-capacity-ccs:\t4\n";
    let mut usage = Usage::default();
    parse_fdinfo(text, &mut usage);

    assert_eq!(usage.client_id, Some(7));
    let rcs = engine(&usage, "rcs");
    assert_eq!(
        (rcs.time, rcs.cycles, rcs.capacity, rcs.total),
        (None, Some(1500), 1, Some(10_000))
    );
    let ccs = engine(&usage, "ccs");
    assert_eq!(
        (ccs.cycles, ccs.capacity, ccs.total),
        (Some(800), 4, Some(10_000))
    );
}

#[test]
fn a_read_replaces_the_last() {
    let mut usage = Usage::default();
    parse_fdinfo(&i915(41, 5, 6), &mut usage);
    parse_fdinfo("drm-client-id:\t42\ndrm-engine-render:\t9 ns\n", &mut usage);

    assert_eq!(usage.client_id, Some(42));
    assert_eq!(
        usage.engines.len(),
        1,
        "classes no longer written are dropped"
    );
    assert_eq!(engine(&usage, "render").time, Some(9));

    parse_fdinfo("pos:\t0\n", &mut usage);
    assert_eq!(
        usage,
        Usage::default(),
        "a file with no usage keys has none"
    );
}

#[test]
fn values_that_are_not_numbers_are_skipped() {
    let text = "drm-client-id:\tsoon\ndrm-engine-render:\tbusy\n\
                drm-engine-capacity-copy:\t0\ndrm-engine-copy:\t3 ns\nno colon\n\
                drm-engine-capacity-video:\t99999999999\n";
    let mut usage = Usage::default();
    parse_fdinfo(text, &mut usage);

    assert_eq!(usage.client_id, None);
    assert_eq!(
        usage.engines.len(),
        1,
        "an absurd capacity is no engine of its own"
    );
    let copy = engine(&usage, "copy");
    assert_eq!(
        (copy.time, copy.capacity),
        (Some(3), 1),
        "a capacity of 0 is taken as 1"
    );
}

/// An engine's reading of busy time, in nanoseconds.
fn time(nanos: u64) -> Engine {
    Engine {
        class: "render".to_owned(),
        capacity: 1,
        time: Some(nanos),
        cycles: None,
        total: None,
        seen: true,
    }
}

/// An engine's reading of busy cycles, and of the GPU's.
fn cycles(busy: u64, total: Option<u64>) -> Engine {
    Engine {
        time: None,
        cycles: Some(busy),
        total,
        ..time(0)
    }
}

#[test]
fn a_share_is_busy_time_over_wall_time_or_cycles_over_cycles() {
    let then = Instant::now();
    let at = then + Duration::from_secs(2);

    let nanos = share(&time(1_000), then, &time(500_001_000), at);
    assert_eq!(nanos, Some(0.25));

    let both = share(
        &cycles(100, Some(1_000)),
        then,
        &cycles(400, Some(2_000)),
        at,
    );
    assert_eq!(both, Some(0.3), "cycles take no notice of wall time");
}

#[test]
fn cycles_without_their_total_leave_the_share_to_the_time() {
    // msm and panfrost write busy time and busy cycles, and no total.
    let text = |nanos: u64, cycles: u64| {
        format!(
            "drm-driver:\tmsm\ndrm-client-id:\t3\ndrm-engine-gpu:\t{nanos} ns\n\
             drm-cycles-gpu:\t{cycles}\ndrm-maxfreq-gpu:\t900000000 Hz\n"
        )
    };
    let (mut before, mut now) = (Usage::default(), Usage::default());
    parse_fdinfo(&text(1_000_000_000, 5_000_000), &mut before);
    parse_fdinfo(&text(1_500_000_000, 455_000_000), &mut now);
    let gpu = engine(&now, "gpu");
    assert_eq!(
        (gpu.time, gpu.cycles, gpu.total),
        (Some(1_500_000_000), Some(455_000_000), None)
    );

    let then = Instant::now();
    let at = then + Duration::from_secs(1);
    let share = share(engine(&before, "gpu"), then, gpu, at);
    assert_eq!(
        share,
        Some(0.5),
        "0.5 s busy in a second, not cycles over nanoseconds"
    );
}

#[test]
fn there_is_no_share_without_a_span_to_take_it_over() {
    let then = Instant::now();
    let at = then + Duration::from_secs(1);

    assert_eq!(share(&time(9), then, &time(8), at), None, "went back");
    assert_eq!(share(&time(1), then, &time(2), then), None, "no time");
    assert_eq!(share(&time(1), at, &time(2), then), None, "time went back");
    let still = share(&cycles(1, Some(5)), then, &cycles(2, Some(5)), at);
    assert_eq!(still, None, "no cycles passed");
    let mixed = share(&time(1), then, &cycles(2, Some(5)), at);
    assert_eq!(mixed, None, "no unit is in both reads");
    let alone = share(&cycles(1, None), then, &cycles(2, None), at);
    assert_eq!(alone, None, "cycles with no total and no time");
}

fn region<'a>(usage: &'a Usage, name: &str) -> &'a Region {
    usage
        .regions
        .iter()
        .find(|r| r.name == name)
        .unwrap_or_else(|| panic!("no {name} region"))
}

#[test]
fn an_amdgpu_clients_memory_is_read_from_its_capture() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/amd-desktop-drm-clients/proc/1112010/fdinfo/22"
    ))
    .expect("the capture");
    let mut usage = Usage::default();
    parse_fdinfo(&text, &mut usage);

    assert_eq!(usage.client_id, Some(737));
    let vram = region(&usage, "vram");
    assert_eq!(
        (vram.resident, vram.total, vram.shared),
        (Some(138_560 << 10), Some(138_560 << 10), Some(8_576 << 10))
    );
    let names: Vec<&str> = usage.regions.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "cpu",
            "gtt",
            "vram",
            "gds",
            "gws",
            "oa",
            "doorbell",
            "mmioremap"
        ],
        "`drm-total-cycles-` and the driver's own `amd-` keys are not regions"
    );
    assert_eq!(engine(&usage, "gfx").time, Some(7_807_896_029));
}

#[test]
fn the_new_resident_key_wins_over_its_old_alias_in_either_order() {
    for text in [
        "drm-resident-vram:\t2 MiB\ndrm-memory-vram:\t1 MiB\n",
        "drm-memory-vram:\t1 MiB\ndrm-resident-vram:\t2 MiB\n",
    ] {
        let mut usage = Usage::default();
        parse_fdinfo(text, &mut usage);
        assert_eq!(region(&usage, "vram").resident, Some(2 << 20), "{text}");
    }
}

#[test]
fn a_memory_value_in_an_undocumented_unit_is_skipped() {
    let text = "drm-resident-vram:\t3 GiB\ndrm-total-vram:\t4096\n\
                drm-shared-vram:\t7 KiB extra\n";
    let mut usage = Usage::default();
    parse_fdinfo(text, &mut usage);
    let vram = region(&usage, "vram");
    assert_eq!(
        (vram.resident, vram.total, vram.shared),
        (None, Some(4096), None),
        "bytes when no unit; nothing guessed of the rest"
    );
}

#[test]
fn a_region_no_longer_written_is_dropped_and_its_room_kept() {
    let mut usage = Usage::default();
    parse_fdinfo(
        "drm-resident-vram:\t1 KiB\ndrm-resident-gtt:\t2 KiB\n",
        &mut usage,
    );
    let room = usage.regions.capacity();
    parse_fdinfo("drm-resident-vram:\t5 KiB\n", &mut usage);
    assert_eq!(usage.regions.len(), 1);
    assert_eq!(region(&usage, "vram").resident, Some(5 << 10));
    assert_eq!(usage.regions.capacity(), room);
}
