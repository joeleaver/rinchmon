use super::*;

fn name(text: &str) -> SensorName {
    text.parse().unwrap()
}

#[test]
fn every_kind_of_name_reads_back_as_it_was_written() {
    for text in [
        "disk:wwid=eui.0025385b71b0a1c2/read-rate",
        "disk:wwid=t10.ATA%20%20%20%20%20Samsung%20SSD%20870%20EVO%201TB%20%20S6PTNM0R123456A/busy",
        "disk:serial=0x1a2b3c4d,model=SC32G/write-rate",
        "disk:serial=build-cache/reads",
        "disk:dev=pci-0000:00:14.0/usbv2-2.3:1.0/scsi-0:0:0/busy",
        "disk:name=loop0/queue",
        "net:mac=a0:36:9f:12:34:56/rx-rate",
        "net:dev=pci-0000:00:1f.6/port-1/tx-packets",
        "net:name=wg0/rx-rate",
        "gpu:pci=0000:03:00.0/vram-used",
        "gpu:name=card0/busy",
        "disk:total/read-rate",
        "net:total/tx-rate",
        "disk:*/busy",
        "gpu:*/power-limit",
    ] {
        assert_eq!(name(text).to_string(), text);
    }
}

#[test]
fn a_name_says_what_it_is() {
    let wwid = name("disk:wwid=eui.0025385b71b0a1c2/read-rate");
    assert_eq!(wwid.class(), Class::Disk);
    assert_eq!(wwid.quantity(), Quantity::DiskReadRate);
    assert_eq!(
        wwid.device(),
        &Device::One(DeviceKey::Wwid("eui.0025385b71b0a1c2".to_owned()))
    );
    assert!(!wwid.is_selector());
    assert!(name("net:*/rx-rate").is_selector());
    let place = name("net:dev=pci-0000:00:1f.6/port-1/rx-rate");
    assert_eq!(
        place.device(),
        &Device::One(DeviceKey::Dev("pci-0000:00:1f.6/port-1".to_owned())),
        "the quantity follows the last /"
    );
}

#[test]
fn a_name_that_is_not_one_says_why() {
    for (text, why) in [
        ("disk", NameError::Form),
        ("disk/busy", NameError::Form),
        ("disk:*", NameError::Form),
        ("fan:*/speed", NameError::Class),
        ("Disk:*/busy", NameError::Class),
        ("disk:*/rx-rate", NameError::Quantity),
        ("disk:*/", NameError::Quantity),
        ("disk:uuid=1234/busy", NameError::Device),
        ("disk:wwid=/busy", NameError::Device),
        ("disk:serial=,model=x/busy", NameError::Device),
        ("disk:/busy", NameError::Device),
        ("disk:wwid=a%2/busy", NameError::Device),
        ("disk:total/busy", NameError::NoTotal),
        ("gpu:total/busy", NameError::NoTotal),
    ] {
        assert_eq!(text.parse::<SensorName>(), Err(why), "{text}");
    }
}

#[test]
fn a_total_is_only_of_what_adds_up() {
    for quantity in Quantity::ALL {
        let total = SensorName::new(Device::Total, quantity);
        assert_eq!(total.is_some(), quantity.has_total(), "{quantity:?}");
        assert!(SensorName::new(Device::Each, quantity).is_some());
    }
}

#[test]
fn every_quantity_is_found_by_its_id_in_its_own_class_alone() {
    for quantity in Quantity::ALL {
        assert_eq!(
            Quantity::of(quantity.class(), quantity.id()),
            Some(quantity)
        );
        for class in Class::ALL {
            if class != quantity.class() && Quantity::of(class, quantity.id()).is_some() {
                // Both a disk and a GPU are busy; each class has its own.
                assert_eq!(quantity.id(), "busy");
            }
        }
    }
    for class in Class::ALL {
        assert_eq!(Class::from_id(class.id()), Some(class));
    }
}

#[test]
fn a_total_sums_the_devices_backed_by_hardware() {
    for quantity in Quantity::ALL.into_iter().filter(|q| q.has_total()) {
        let filter = quantity.class().totals();
        assert!(
            filter.is_some(),
            "{quantity:?} has a total, so its class says what it sums"
        );
        assert!(filter.is_some_and(|filter| filter.fits(quantity.class())));
    }
    assert_eq!(Class::Disk.totals(), Some(Filter::WholeDisks));
    assert_eq!(Class::Net.totals(), Some(Filter::Physical));
    assert_eq!(Class::Gpu.totals(), None);
    for left_out in [Kind::OtherDisk, Kind::OtherInterface, Kind::Unknown] {
        assert!(!Filter::WholeDisks.admits(left_out) && !Filter::Physical.admits(left_out));
    }
}
