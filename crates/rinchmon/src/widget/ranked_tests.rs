//! Ranked bars: their order, the top ones shown, and how long each is.

use super::test_support::{Sampled, fixture, read};
use super::{Order, RankedModel, RankedOptions};

#[test]
fn bars_are_placed_by_value_each_in_a_place_of_its_own() {
    let widget = read(r#"{ type = "ranked", sensors = ["disk:*/read-rate"] }"#);
    for machine in ["desktop-32-threads", "server-lvm-raid-luks", "vm-2-threads"] {
        let (mut sampled, bound) = Sampled::new(&fixture(machine), &[&widget]);
        sampled.step();
        let readings = &sampled.frame.custom;
        for order in Order::ALL {
            let model = RankedModel {
                options: RankedOptions {
                    order,
                    ..RankedOptions::default()
                },
            };
            let mut placed: Vec<(usize, f64)> = bound[0]
                .sensors(readings)
                .map(|sensor| {
                    (
                        model.place(&bound[0], readings, sensor.index()).unwrap(),
                        sensor.value(),
                    )
                })
                .collect();
            let count = placed.len();
            placed.sort_by_key(|&(place, _)| place);
            let order_seen: Vec<usize> = placed.iter().map(|&(place, _)| place).collect();
            assert_eq!(
                order_seen,
                (0..count).collect::<Vec<_>>(),
                "{machine}: each place once"
            );
            let numbers = placed
                .iter()
                .take_while(|(_, value)| value.is_finite())
                .count();
            assert!(
                placed[numbers..]
                    .iter()
                    .all(|(_, value)| !value.is_finite()),
                "{machine}: no value last"
            );
            for pair in placed.windows(2) {
                let (a, b) = (pair[0].1, pair[1].1);
                if a.is_finite() && b.is_finite() {
                    match order {
                        Order::Highest => assert!(a >= b, "{machine}: {a} before {b}"),
                        Order::Lowest => assert!(a <= b, "{machine}: {a} before {b}"),
                    }
                }
            }
        }
    }
}

#[test]
fn only_the_top_bars_are_shown_and_the_longest_fills_its_track() {
    let top = RankedModel {
        options: RankedOptions {
            top: Some(2),
            ..RankedOptions::default()
        },
    };
    assert!(top.shown(0) && top.shown(1) && !top.shown(2));
    assert!(
        RankedModel {
            options: RankedOptions::default()
        }
        .shown(1000)
    );
    assert!((RankedModel::fill(5.0, 10.0) - 0.5).abs() < 1e-9);
    assert!((RankedModel::fill(10.0, 10.0) - 1.0).abs() < 1e-9);
    assert!(RankedModel::fill(f64::NAN, 10.0).abs() < 1e-9);
    assert!(
        RankedModel::fill(3.0, 0.0).abs() < 1e-9,
        "nothing to compare with"
    );
}

#[test]
fn a_bar_the_widget_does_not_have_has_no_place() {
    let widget = read(r#"{ type = "ranked", sensors = ["disk:*/busy"] }"#);
    let other = read(r#"{ type = "ranked", sensors = ["net:*/rx-rate"] }"#);
    let (sampled, bound) = Sampled::new(&fixture("desktop-32-threads"), &[&widget, &other]);
    let readings = &sampled.frame.custom;
    let interface = bound[1].sensors(readings).next().unwrap();
    let model = RankedModel {
        options: RankedOptions::default(),
    };
    assert_eq!(model.place(&bound[0], readings, interface.index()), None);
}
