//! What kind of device a hwmon chip measures, decided from what the kernel
//! says about it, never from what one machine happens to have:
//!
//! 1. its parent device, where that tells: an NVM Express controller or a
//!    SCSI disk is a drive, a PCI display controller a GPU;
//! 2. otherwise its driver's documented role, from [`DRIVERS`];
//! 3. otherwise [`Device::Other`], listed under its own name.
//!
//! A thermal zone, and the hwmon chip the kernel makes of a zone, is
//! classed by the zone's `type` ([`Device::of_zone`]).

use rinchmon_probe::sensors::ChipParent;

/// A kind of device whose temperatures the Temperatures card groups, and
/// whose hottest its graph draws.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Device {
    /// The processor.
    Cpu,
    /// The graphics cards.
    Gpu,
    /// The drives.
    Drive,
    /// The memory modules.
    Memory,
    /// Anything else: a board's Super I/O chip, an ACPI thermal zone, a
    /// driver whose role is not documented. Not guessed at.
    #[default]
    Other,
}

/// Drivers whose role their own documentation states, for chips whose
/// parent device does not say: the hwmon name each registers, the kind of
/// device it measures, where that is documented, and the sentence there
/// that says so. `Documentation/` and `drivers/` paths are in the Linux
/// source tree.
pub const DRIVERS: [(&str, Device, &str, &str); 9] = [
    (
        "coretemp",
        Device::Cpu,
        "Documentation/hwmon/coretemp.rst",
        "the DTS (Digital Temperature Sensor) embedded inside Intel CPUs",
    ),
    (
        "k8temp",
        Device::Cpu,
        "Documentation/hwmon/k8temp.rst",
        "temperature sensor(s) embedded inside AMD K8 family CPUs",
    ),
    (
        "k10temp",
        Device::Cpu,
        "Documentation/hwmon/k10temp.rst",
        "the internal temperature sensor of AMD Family 10h/11h/12h/14h/15h/16h processors",
    ),
    (
        "via_cputemp",
        Device::Cpu,
        "drivers/hwmon/via-cputemp.c",
        "VIA CPU temperature monitor",
    ),
    (
        "zenpower",
        Device::Cpu,
        "github.com/ocerman/zenpower, an out-of-tree driver",
        "AMD ZEN family CPU Sensors Driver",
    ),
    (
        "jc42",
        Device::Memory,
        "Documentation/hwmon/jc42.rst",
        "temperature sensors, which are used on many DDR3 memory modules",
    ),
    (
        "spd5118",
        Device::Memory,
        "Documentation/hwmon/spd5118.rst",
        "temperature sensors, which are used on many DDR5 memory modules",
    ),
    (
        "nvme",
        Device::Drive,
        "drivers/nvme/host/hwmon.c",
        "NVM Express hardware monitoring support",
    ),
    (
        "drivetemp",
        Device::Drive,
        "Documentation/hwmon/drivetemp.rst",
        "the temperature of disk and solid state drives",
    ),
];

/// Thermal zone types whose role the kernel documents: the type, the kind
/// of device it measures, where that is documented, and the sentence there
/// that says so.
pub const ZONE_TYPES: [(&str, Device, &str, &str); 1] = [(
    "x86_pkg_temp",
    Device::Cpu,
    "Documentation/driver-api/thermal/x86_pkg_temperature_thermal.rst",
    "This driver register CPU digital temperature package level sensor as a thermal zone",
)];

/// The suffix the device tree binding requires of a thermal zone's node
/// name, which is the zone's type.
const DT_ZONE_SUFFIX: &str = "-thermal";

/// The SCSI peripheral device type of a disk (`TYPE_DISK`).
const SCSI_DISK: u8 = 0;

/// The PCI base class of display controllers.
const PCI_DISPLAY: u32 = 0x03;

impl Device {
    /// Every kind, in the graph's series order.
    pub const ALL: [Self; 5] = [Self::Cpu, Self::Gpu, Self::Drive, Self::Memory, Self::Other];

    /// What the chip of driver `name` on `parent` measures.
    #[must_use]
    pub fn of_chip(name: &str, parent: &ChipParent) -> Self {
        match parent {
            ChipParent::Nvme
            | ChipParent::Scsi {
                kind: Some(SCSI_DISK),
            } => Self::Drive,
            ChipParent::Pci { class: Some(class) } if class >> 16 == PCI_DISPLAY => Self::Gpu,
            ChipParent::ThermalZone { kind: Some(kind) } => Self::of_zone(kind),
            _ => DRIVERS
                .iter()
                .find(|(driver, ..)| *driver == name)
                .map_or(Self::Other, |&(_, device, ..)| device),
        }
    }

    /// What the thermal zone of type `kind` measures: the role
    /// [`ZONE_TYPES`] documents, or a processor's, for a zone from a device
    /// tree named for one; anything else is [`Device::Other`].
    ///
    /// A zone from a device tree is named after its node there
    /// (`thermal_zone_device_register_with_trips(np->name, ...)` in
    /// `drivers/thermal/thermal_of.c`), a name the binding requires to end
    /// in `-thermal`, and whose own example names a CPU's zone
    /// `cpu0-thermal` (`Documentation/devicetree/bindings/thermal/
    /// thermal-zones.yaml`). Such a zone is a CPU's when the first word of
    /// its name is `cpu`, alone or numbered: `cpu-thermal`,
    /// `cpu0-thermal`, `cpu-big0-thermal`. Any other name (`soc-thermal`,
    /// `cluster0-thermal`, `cpuss0-thermal`) says nothing the binding
    /// defines, and is not guessed at.
    #[must_use]
    pub fn of_zone(kind: &str) -> Self {
        if let Some(&(_, device, ..)) = ZONE_TYPES.iter().find(|(zone, ..)| *zone == kind) {
            return device;
        }
        let first_word = kind
            .strip_suffix(DT_ZONE_SUFFIX)
            .and_then(|name| name.split('-').next());
        let is_cpu = first_word
            .and_then(|word| word.strip_prefix("cpu"))
            .is_some_and(|number| number.bytes().all(|byte| byte.is_ascii_digit()));
        if is_cpu { Self::Cpu } else { Self::Other }
    }

    /// Its series index in the graph.
    #[must_use]
    pub fn index(self) -> usize {
        match self {
            Self::Cpu => 0,
            Self::Gpu => 1,
            Self::Drive => 2,
            Self::Memory => 3,
            Self::Other => 4,
        }
    }

    /// Its name, as the Temperatures card groups its sensors under.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Gpu => "GPU",
            Self::Drive => "Drive",
            Self::Memory => "Memory",
            Self::Other => "Other",
        }
    }
}

#[cfg(test)]
mod tests {
    use rinchmon_probe::Unavailable;

    use super::*;

    #[test]
    fn each_driver_s_role_is_the_one_its_documentation_states() {
        for (driver, device, source, says) in DRIVERS {
            let says = says.to_lowercase();
            let words: &[&str] = match device {
                Device::Cpu => &["cpu", "processor"],
                Device::Memory => &["memory module"],
                Device::Drive => &["drive", "nvm express"],
                Device::Gpu | Device::Other => &[],
            };
            assert!(
                words.iter().any(|word| says.contains(word)),
                "{driver}: {source} does not say it measures a {}",
                device.name()
            );
        }
    }

    #[test]
    fn each_driver_is_listed_once() {
        for (index, (driver, ..)) in DRIVERS.iter().enumerate() {
            assert!(
                DRIVERS[index + 1..]
                    .iter()
                    .all(|(other, ..)| other != driver),
                "{driver} twice"
            );
        }
    }

    #[test]
    fn a_parent_device_that_says_what_it_is_wins_over_the_driver() {
        assert_eq!(
            Device::of_chip("anything", &ChipParent::Nvme),
            Device::Drive
        );
        let disk = ChipParent::Scsi { kind: Some(0) };
        assert_eq!(Device::of_chip("drivetemp", &disk), Device::Drive);
        let display = ChipParent::Pci {
            class: Some(0x03_80_00),
        };
        assert_eq!(Device::of_chip("k10temp", &display), Device::Gpu);
    }

    #[test]
    fn otherwise_the_driver_s_documented_role_decides() {
        let host_bridge = ChipParent::Pci {
            class: Some(0x06_00_00),
        };
        assert_eq!(Device::of_chip("k10temp", &host_bridge), Device::Cpu);
        let i2c = ChipParent::Other("i2c".to_owned());
        assert_eq!(Device::of_chip("spd5118", &i2c), Device::Memory);
        assert_eq!(Device::of_chip("jc42", &i2c), Device::Memory);
        assert_eq!(Device::of_chip("coretemp", &ChipParent::None), Device::Cpu);
        let unread = ChipParent::Unavailable(Unavailable::Malformed { line: 1 });
        assert_eq!(Device::of_chip("nvme", &unread), Device::Drive);
        let tape = ChipParent::Scsi { kind: Some(1) };
        assert_eq!(Device::of_chip("drivetemp", &tape), Device::Drive);
    }

    #[test]
    fn each_zone_type_s_role_is_the_one_its_documentation_states() {
        for (kind, device, source, says) in ZONE_TYPES {
            assert_eq!(device, Device::Cpu, "{kind}");
            assert!(says.contains("CPU"), "{kind}: {source}");
            assert_eq!(Device::of_zone(kind), device);
        }
    }

    #[test]
    fn a_device_tree_zone_named_for_a_cpu_is_the_cpu_s() {
        for kind in [
            "cpu-thermal",
            "cpu0-thermal",
            "cpu12-thermal",
            "cpu-big0-thermal",
        ] {
            assert_eq!(Device::of_zone(kind), Device::Cpu, "{kind}");
        }
        for kind in [
            "gpu-thermal",
            "soc-thermal",
            "cluster0-thermal",
            "cpuss0-thermal",
            "cpu_thermal",
            "cpu",
            "acpitz",
            "x86_pkg_temp_x",
            "-thermal",
        ] {
            assert_eq!(Device::of_zone(kind), Device::Other, "{kind}");
        }
    }

    #[test]
    fn the_hwmon_chip_of_a_zone_is_classed_by_the_zone_s_type() {
        let zone = |kind: &str| ChipParent::ThermalZone {
            kind: Some(kind.to_owned()),
        };
        assert_eq!(
            Device::of_chip("cpu_thermal", &zone("cpu-thermal")),
            Device::Cpu
        );
        assert_eq!(
            Device::of_chip("gpu_thermal", &zone("gpu-thermal")),
            Device::Other
        );
        let unread = ChipParent::ThermalZone { kind: None };
        assert_eq!(Device::of_chip("cpu_thermal", &unread), Device::Other);
    }

    #[test]
    fn anything_else_is_other_never_guessed() {
        let platform = ChipParent::Other("platform".to_owned());
        for name in ["nct6775", "acpitz", "asus", "it8628", "cpu_thermal", ""] {
            assert_eq!(Device::of_chip(name, &platform), Device::Other, "{name}");
        }
        let tape = ChipParent::Scsi { kind: Some(1) };
        assert_eq!(Device::of_chip("some_tape", &tape), Device::Other);
    }
}
