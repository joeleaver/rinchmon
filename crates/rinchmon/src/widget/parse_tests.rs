//! Reading widgets from a layout file's tables: each type with its
//! options, and what a later build's or a wrong widget shows instead.

use rinchmon_probe::names::{DeviceKey, Filter};

use super::test_support::read;
use super::{
    Columns, GraphOptions, GraphScale, Height, Kind, MultiplesOptions, MultiplesScale, Named,
    Order, RankedOptions, ShowName, Style, Unsupported,
};
use crate::custom::SeenAs;

/// Whether `text` reads as a widget this build can't show, for `why`.
fn refused(text: &str) -> Option<Unsupported> {
    match read(text).kind {
        Kind::Unsupported(why) => Some(why),
        _ => None,
    }
}

#[test]
fn the_designs_each_disk_widgets_read_as_written() {
    let busy = read(
        r#"{ type = "multiples", sensors = ["disk:*/busy"], filter = "whole-disk", scale = "shared" }"#,
    );
    assert_eq!(
        busy.kind,
        Kind::Multiples(MultiplesOptions {
            scale: MultiplesScale::Shared,
            columns: Columns::Fit,
        })
    );
    let [Named::Each(selector)] = busy.sensors.as_slice() else {
        panic!("one selector: {:?}", busy.sensors);
    };
    assert_eq!(selector.filter(), Filter::WholeDisks);
    let ranked =
        read(r#"{ type = "ranked", sensors = ["disk:*/read-rate"], filter = "whole-disk" }"#);
    assert_eq!(ranked.kind, Kind::Ranked(RankedOptions::default()));
}

#[test]
fn every_option_of_each_type_is_read() {
    assert_eq!(
        read(r#"{ type = "graph", sensors = ["disk:total/read-rate"], kind = "stacked", scale = [0, 50], height = "l" }"#).kind,
        Kind::Graph(GraphOptions {
            style: Style::Stacked,
            scale: GraphScale::Fixed { min: 0.0, max: 50.0 },
            height: Height::L,
        })
    );
    assert_eq!(
        read(r#"{ type = "graph", sensors = ["disk:total/read-rate"], scale = "range" }"#).kind,
        Kind::Graph(GraphOptions {
            scale: GraphScale::Range,
            ..GraphOptions::default()
        })
    );
    assert_eq!(
        read(r#"{ type = "multiples", sensors = ["net:*/rx-rate"], scale = "own", columns = 3 }"#)
            .kind,
        Kind::Multiples(MultiplesOptions {
            scale: MultiplesScale::Own,
            columns: Columns::Count(3),
        })
    );
    assert_eq!(
        read(r#"{ type = "ranked", sensors = ["disk:*/busy"], top = 5, order = "lowest", show = "model" }"#).kind,
        Kind::Ranked(RankedOptions {
            top: Some(5),
            order: Order::Lowest,
            show: ShowName::Model,
        })
    );
    assert_eq!(
        read(r#"{ type = "text", sensors = ["disk:total/read-rate", "net:total/rx-rate"] }"#).kind,
        Kind::Text
    );
}

#[test]
fn a_named_sensor_keeps_how_it_was_last_seen() {
    let text = read(
        r#"{ type = "text", sensors = ["disk:wwid=eui.1/busy", "disk:total/read-rate"], seen = ["nvme1n1 · Samsung SSD 980 1TB", ""] }"#,
    );
    let seen: Vec<Option<SeenAs>> = text
        .sensors
        .iter()
        .map(|named| match named {
            Named::One { seen, .. } => seen.clone(),
            Named::Each(_) => panic!("no selector"),
        })
        .collect();
    assert_eq!(
        seen,
        [
            Some(SeenAs {
                name: "nvme1n1".to_owned(),
                label: "Samsung SSD 980 1TB".to_owned(),
            }),
            None,
        ]
    );
    let one = read(
        r#"{ type = "graph", sensors = ["net:mac=02:00:00:00:00:01/rx-rate"], seen = "eth0" }"#,
    );
    assert!(matches!(&one.sensors[0], Named::One { seen: Some(seen), .. } if seen.name == "eth0"));
}

#[test]
fn a_selector_leaves_out_the_devices_it_excludes() {
    let multiples =
        read(r#"{ type = "multiples", sensors = ["disk:*/busy"], exclude = ["wwid=eui.1"] }"#);
    let [Named::Each(selector)] = multiples.sensors.as_slice() else {
        panic!("one selector");
    };
    assert_eq!(selector.excluded(), [DeviceKey::Wwid("eui.1".to_owned())]);
}

#[test]
fn what_a_later_build_writes_is_not_supported_by_this_version() {
    for later in [
        r#"{ type = "dial", sensors = ["disk:total/read-rate"] }"#,
        r#"{ type = "graph", sensors = ["fan:*/speed"] }"#,
        r#"{ type = "graph", sensors = ["disk:total/read-rate"], colours = ["red"] }"#,
        r#"{ type = "graph", sensors = ["disk:total/read-rate"], kind = "bars" }"#,
        r#"{ type = "multiples", sensors = ["disk:*/busy"], filter = "rotating" }"#,
        r#"{ type = "ranked", sensors = ["disk:*/busy"], exclude = ["uuid=1"] }"#,
        r#"{ type = "graph", sensors = ["disk:*/temperature"] }"#,
    ] {
        assert_eq!(refused(later), Some(Unsupported::ByThisVersion), "{later}");
    }
}

#[test]
fn a_widget_that_cannot_be_one_says_why() {
    for wrong in [
        r#"{ sensors = ["disk:total/read-rate"] }"#,
        r#"{ type = "graph" }"#,
        r#"{ type = "graph", sensors = [] }"#,
        r#"{ type = "graph", sensors = ["disk busy"] }"#,
        r#"{ type = "multiples", sensors = ["disk:total/read-rate"] }"#,
        r#"{ type = "ranked", sensors = ["disk:wwid=eui.1/busy"] }"#,
        r#"{ type = "graph", sensors = ["disk:total/read-rate"], scale = [5, 1] }"#,
        r#"{ type = "text", sensors = ["disk:total/read-rate", "disk:total/queue"], seen = "sda" }"#,
        r#"{ type = "ranked", sensors = ["disk:*/busy"], top = 0 }"#,
        r#"{ type = "graph", sensors = ["disk:total/busy"] }"#,
    ] {
        assert!(
            matches!(refused(wrong), Some(Unsupported::Invalid(_))),
            "{wrong}: {:?}",
            read(wrong)
        );
    }
    let nine = format!(
        "{{ type = \"graph\", sensors = [{}] }}",
        ["\"disk:total/read-rate\""; super::MAX_GRAPHED + 1].join(", ")
    );
    assert!(
        matches!(refused(&nine), Some(Unsupported::Invalid(_))),
        "a graph names at most 8"
    );
}

#[test]
fn a_widget_that_cannot_be_shown_wants_nothing() {
    let mut wanted = crate::custom::Wanted::new();
    let declared =
        read(r#"{ type = "dial", sensors = ["disk:total/read-rate"] }"#).declare(&mut wanted);
    assert!(wanted.is_empty());
    assert_eq!(declared, super::Declared::default());
}
