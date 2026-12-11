//! The soaks' measure of growth (`growth`) passes the heap a soak keeps
//! with no leak, and fails one with a leak, on window floors recorded from
//! the tree soak on CI's runners (2026-12-11, 80-round windows, 40 of them
//! as `tree_soak.rs` measures).

mod growth;

use growth::{MAX_GROWTH, WINDOW, slope};

/// The floors with the steepest slope in the recorded traces: the first
/// 3,200 rounds after the warm-up on one runner (49 bytes a round).
const STEEPEST: [usize; 40] = [
    28_288_071, 28_276_934, 28_453_541, 28_332_026, 28_374_268, 28_420_354, 28_423_605, 28_396_189,
    28_491_953, 28_353_016, 28_525_044, 28_460_994, 28_448_325, 28_357_305, 28_369_776, 28_464_450,
    28_369_270, 28_496_542, 28_495_148, 28_425_575, 28_473_382, 28_486_352, 28_542_798, 28_306_021,
    28_296_568, 28_469_186, 28_551_648, 28_497_809, 28_470_775, 28_423_985, 28_523_941, 28_571_258,
    28_493_169, 28_498_185, 28_509_873, 28_272_939, 28_518_820, 28_521_547, 28_536_718, 28_534_135,
];

/// Floors from another runner, 2,400 rounds after the warm-up: as
/// scattered, but level (17 bytes a round).
const LEVEL: [usize; 40] = [
    28_178_270, 28_118_413, 28_350_063, 28_366_532, 28_393_409, 28_353_093, 28_309_334, 28_152_631,
    28_432_933, 28_375_548, 28_197_060, 28_407_753, 28_351_764, 28_368_087, 28_373_716, 28_217_957,
    28_210_986, 28_283_164, 28_419_619, 28_418_385, 28_301_144, 28_421_386, 28_248_424, 28_337_414,
    28_234_302, 28_424_811, 28_182_158, 28_156_347, 28_435_848, 28_423_159, 28_357_522, 28_390_291,
    28_421_671, 28_236_482, 28_395_440, 28_300_481, 28_306_109, 28_415_652, 28_370_771, 28_263_937,
];

/// One app's history at the tree soak's 20 ms: 30,000 samples of RAM,
/// swap (8 bytes each) and use (4 bytes).
const HISTORY: usize = 30_000 * (8 + 8 + 4);

#[test]
fn the_recorded_floors_pass() {
    for floors in [STEEPEST, LEVEL] {
        let growth = slope(&floors);
        assert!(growth <= MAX_GROWTH, "{growth:.1} bytes a round");
    }
}

#[test]
fn a_history_kept_from_the_middle_half_on_fails() {
    for floors in [STEEPEST, LEVEL] {
        for from in 10..30 {
            let mut stepped = floors;
            for floor in &mut stepped[from..] {
                *floor += HISTORY;
            }
            let growth = slope(&stepped);
            assert!(
                growth > MAX_GROWTH,
                "a history kept from window {} on gave {growth:.1} bytes a round",
                from + 1
            );
        }
    }
}

#[test]
fn a_leak_of_200_bytes_a_round_is_measured_in_full_and_fails() {
    for floors in [STEEPEST, LEVEL] {
        let mut leaking = floors;
        for (window, floor) in leaking.iter_mut().enumerate() {
            *floor += 200 * WINDOW * window;
        }
        let growth = slope(&leaking);
        // A leak raises every pair's slope alike, so their median by
        // exactly the leak.
        let added = growth - slope(&floors);
        assert!(
            (added - 200.0).abs() < 0.5,
            "the leak measured as {added:.1} bytes a round"
        );
        assert!(growth > MAX_GROWTH, "{growth:.1} bytes a round");
    }
}

/// How far a dip drops a floor, in bytes: on CI's runners rinch now and
/// then lets go of its drawing layers and masks for a moment, and a window
/// that holds that moment has a floor about this much lower (8 floors in
/// 1,280 recorded).
const DIP: usize = 4_700_000;

#[test]
fn dips_crowding_the_start_do_not_tilt_it() {
    for floors in [STEEPEST, LEVEL] {
        let mut dipped = floors;
        for floor in &mut dipped[..4] {
            *floor -= DIP;
        }
        // Least squares would read these four as over 800 bytes a round.
        let growth = slope(&dipped);
        assert!(growth <= MAX_GROWTH, "{growth:.1} bytes a round");
    }
}
