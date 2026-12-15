//! What holds each GPU's VRAM, from tables whose apps hold some.

use rinchmon_probe::gpu::ProcessVramSource;

use super::{SHOWN, VramUsers, fill};
use crate::apptable::AppTable;
use crate::frame::{GpuValues, Head, Item, Items};

/// One GPU, `card0`, `used` bytes of its VRAM in use, its processes' VRAM
/// read from `source`.
fn gpu(used: Option<u64>, source: Option<ProcessVramSource>) -> Items<GpuValues> {
    let mut values = GpuValues {
        vram: used.map(|used| (used, 1 << 40)).ok_or(None),
        ..GpuValues::default()
    };
    values.users.source = source;
    Items {
        list: vec![Item {
            head: Head {
                key: "card0".into(),
                ..Head::default()
            },
            values,
        }],
        ..Items::default()
    }
}

/// A table of apps `1`, `2`, … each holding what `held` says on `card0`,
/// and an app holding a lot on `card1` only.
fn apps(held: &[Option<u64>]) -> AppTable {
    let mut table = AppTable::default();
    for (at, &bytes) in (1..).zip(held) {
        table.add_row(at, None, 0, 0.0);
        table.add_vram(at, "card0", bytes);
    }
    table.add_row(99, None, 0, 0.0);
    table.add_vram(99, "card1", Some(1 << 30));
    table
}

/// What holds `card0`'s VRAM, `used` of it in use, in a table of `held`.
fn users(used: Option<u64>, held: &[Option<u64>]) -> VramUsers {
    let mut gpus = gpu(used, Some(ProcessVramSource::YourClients));
    fill(&mut gpus, &apps(held));
    gpus.list.remove(0).values.users
}

/// The top apps' identities and figures.
fn top(users: &VramUsers) -> Vec<(u64, Option<u64>)> {
    users.top.iter().map(|user| (user.id, user.bytes)).collect()
}

#[test]
fn the_biggest_apps_come_first_and_the_rest_and_what_is_left_are_summed() {
    let held = [10, 50, 30, 20, 40, 5].map(Some);
    let users = users(Some(200), &held);
    assert_eq!(SHOWN, 4);
    assert_eq!(
        top(&users),
        [(2, Some(50)), (5, Some(40)), (3, Some(30)), (4, Some(20))]
    );
    assert_eq!(users.others, 2);
    assert_eq!(users.rest, Some(15));
    assert_eq!(
        users.unaccounted,
        Some(200 - 155),
        "card1's app is not on it"
    );
}

#[test]
fn a_few_apps_are_all_named() {
    let users = users(Some(100), &[Some(7), Some(9)]);
    assert_eq!(top(&users), [(2, Some(9)), (1, Some(7))]);
    assert_eq!(users.others, 0);
    assert_eq!(users.rest, Some(0));
    assert_eq!(users.unaccounted, Some(84));
}

#[test]
fn a_figure_not_reported_ranks_last_and_leaves_the_sums_unknown() {
    let held = [Some(10), None, Some(30), Some(20), Some(40), Some(50)];
    let users = users(Some(200), &held);
    assert_eq!(
        top(&users),
        [(6, Some(50)), (5, Some(40)), (3, Some(30)), (4, Some(20))]
    );
    assert_eq!(users.others, 2);
    assert_eq!(users.rest, None);
    assert_eq!(users.unaccounted, None);
    let named = self::users(Some(100), &[None, Some(5)]);
    assert_eq!(top(&named), [(2, Some(5)), (1, None)]);
}

#[test]
fn more_held_than_the_card_uses_leaves_what_is_left_unknown() {
    // Shared buffers are counted in each process holding them.
    let users = users(Some(100), &[Some(80), Some(60)]);
    assert_eq!(users.unaccounted, None);
    let users = self::users(None, &[Some(80)]);
    assert_eq!(users.unaccounted, None, "the card's use is not known");
}

#[test]
fn a_gpu_whose_processes_are_not_read_lists_none() {
    let mut gpus = gpu(Some(200), None);
    fill(&mut gpus, &apps(&[Some(10)]));
    let users = &gpus.list[0].values.users;
    assert_eq!(users.top, []);
    assert_eq!(users.others, 0);
    assert_eq!(users.unaccounted, None);
}

#[test]
fn a_copy_is_the_same() {
    let users = users(Some(200), &[Some(10), Some(20)]);
    let mut copy = VramUsers::default();
    copy.clone_from(&users);
    assert_eq!(copy, users);
    assert_eq!(users.clone(), users);
}
