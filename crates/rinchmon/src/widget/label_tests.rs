//! How widgets name sensors and write their values, and what they say of
//! a device that is not present.

use rinchmon_probe::names::Quantity;

use super::test_support::{Sampled, fixture, read};
use super::{Described, Presence, Reading, ShowName, caption, describe, noun, unit};
use crate::graph::Unit;

#[test]
fn each_quantity_has_its_unit_and_noun() {
    assert_eq!(unit(Quantity::DiskBusy), Unit::Percent);
    assert_eq!(unit(Quantity::DiskReadRate), Unit::BytesPerSecond);
    assert_eq!(unit(Quantity::DiskReads), Unit::PerSecond);
    assert_eq!(unit(Quantity::NetLinkSpeed), Unit::Megabits);
    assert_eq!(unit(Quantity::GpuClock), Unit::Hertz);
    assert_eq!(unit(Quantity::GpuVramUsed), Unit::Bytes);
    assert_eq!(unit(Quantity::GpuPower), Unit::Watts);
    assert_eq!(noun(Quantity::NetRxRate), "received");
    assert_eq!(caption(Quantity::DiskWriteRate), "Write");
    assert_eq!(caption(Quantity::GpuVramUsed), "VRAM used");
}

#[test]
fn a_device_is_named_as_it_was_seen_and_a_total_as_its_class() {
    let widget = read(r#"{ type = "text", sensors = ["disk:*/busy", "disk:total/read-rate"] }"#);
    let (sampled, bound) = Sampled::new(&fixture("desktop-32-threads"), &[&widget]);
    let described: Vec<Described> = bound[0]
        .sensors(&sampled.frame.custom)
        .map(|sensor| describe(sensor, ShowName::Name, true))
        .collect();
    let (total, disks) = described.split_last().unwrap();
    assert_eq!(total.name, "All disks read");
    assert_eq!(total.presence, Presence::Here);
    assert_ne!(disks.len(), 0, "the desktop has disks");
    for (disk, sensor) in disks.iter().zip(bound[0].sensors(&sampled.frame.custom)) {
        let seen = sensor.seen().expect("a present disk was seen");
        assert_eq!(disk.name, format!("{} busy", seen.name));
        assert_eq!(disk.presence, Presence::Here);
        let by_model = describe(sensor, ShowName::Model, false);
        let model = if seen.label.is_empty() {
            &seen.name
        } else {
            &seen.label
        };
        assert_eq!(&by_model.name, model);
    }
}

#[test]
fn a_device_that_is_gone_is_not_present_as_it_was_last_seen() {
    let widget = read(
        r#"{ type = "text", sensors = ["disk:wwid=eui.ffffffffffffffff/busy", "net:mac=02:00:00:00:00:99/rx-rate"], seen = ["nvme1n1 · Samsung SSD 980 1TB", "eth9"] }"#,
    );
    for machine in ["desktop-32-threads", "server-lvm-raid-luks"] {
        let (sampled, bound) = Sampled::new(&fixture(machine), &[&widget]);
        let notes: Vec<Presence> = bound[0]
            .sensors(&sampled.frame.custom)
            .map(|sensor| describe(sensor, ShowName::Name, false).presence)
            .collect();
        assert_eq!(
            notes,
            [
                Presence::Gone("Samsung SSD 980 1TB (was nvme1n1): not present".to_owned()),
                Presence::Gone("eth9: not present".to_owned()),
            ],
            "{machine}"
        );
        let values: Vec<String> = bound[0]
            .sensors(&sampled.frame.custom)
            .map(|sensor| Reading::of(sensor).to_string())
            .collect();
        assert_eq!(values, ["–", "–"], "{machine}: no value");
    }
}
