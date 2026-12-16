//! The classes of device a name can name, and what each reports.

use super::Filter;

/// A class of device that sensors are named under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Class {
    /// Block devices.
    Disk,
    /// Network interfaces.
    Net,
    /// GPUs.
    Gpu,
}

impl Class {
    /// Every class, in the order the catalogue lists them.
    pub const ALL: [Self; 3] = [Self::Disk, Self::Net, Self::Gpu];

    /// How a name writes it.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Disk => "disk",
            Self::Net => "net",
            Self::Gpu => "gpu",
        }
    }

    /// The class a name writes as `id`.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|class| class.id() == id)
    }

    /// Which of its devices a total of it sums
    /// ([`Device::Total`](super::Device::Total)): the whole disks, the
    /// physical interfaces. `None` for the GPUs, which have no totals.
    #[must_use]
    pub const fn totals(self) -> Option<Filter> {
        match self {
            Self::Disk => Some(Filter::WholeDisks),
            Self::Net => Some(Filter::Physical),
            Self::Gpu => None,
        }
    }
}

/// One thing a device reports, which a sensor follows over time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Quantity {
    /// A disk's bytes read a second.
    DiskReadRate,
    /// A disk's bytes written a second.
    DiskWriteRate,
    /// A disk's reads a second.
    DiskReads,
    /// A disk's writes a second.
    DiskWrites,
    /// The share of the time a disk was busy, in percent.
    DiskBusy,
    /// A disk's average queue depth.
    DiskQueue,
    /// An interface's bytes received a second.
    NetRxRate,
    /// An interface's bytes sent a second.
    NetTxRate,
    /// An interface's packets received a second.
    NetRxPackets,
    /// An interface's packets sent a second.
    NetTxPackets,
    /// An interface's errors since the last sample.
    NetErrors,
    /// An interface's dropped packets since the last sample.
    NetDrops,
    /// An interface's link speed, in megabits a second.
    NetLinkSpeed,
    /// A GPU's busy share, in percent.
    GpuBusy,
    /// A GPU's core clock.
    GpuClock,
    /// A GPU's VRAM in use.
    GpuVramUsed,
    /// A GPU's VRAM in all.
    GpuVramTotal,
    /// A GPU's power draw.
    GpuPower,
    /// A GPU's power limit.
    GpuPowerLimit,
}

impl Quantity {
    /// Every quantity, by class.
    pub const ALL: [Self; 19] = [
        Self::DiskReadRate,
        Self::DiskWriteRate,
        Self::DiskReads,
        Self::DiskWrites,
        Self::DiskBusy,
        Self::DiskQueue,
        Self::NetRxRate,
        Self::NetTxRate,
        Self::NetRxPackets,
        Self::NetTxPackets,
        Self::NetErrors,
        Self::NetDrops,
        Self::NetLinkSpeed,
        Self::GpuBusy,
        Self::GpuClock,
        Self::GpuVramUsed,
        Self::GpuVramTotal,
        Self::GpuPower,
        Self::GpuPowerLimit,
    ];

    /// The class of device that reports it.
    #[must_use]
    pub const fn class(self) -> Class {
        match self {
            Self::DiskReadRate
            | Self::DiskWriteRate
            | Self::DiskReads
            | Self::DiskWrites
            | Self::DiskBusy
            | Self::DiskQueue => Class::Disk,
            Self::NetRxRate
            | Self::NetTxRate
            | Self::NetRxPackets
            | Self::NetTxPackets
            | Self::NetErrors
            | Self::NetDrops
            | Self::NetLinkSpeed => Class::Net,
            Self::GpuBusy
            | Self::GpuClock
            | Self::GpuVramUsed
            | Self::GpuVramTotal
            | Self::GpuPower
            | Self::GpuPowerLimit => Class::Gpu,
        }
    }

    /// How a name writes it, after its device.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::DiskReadRate => "read-rate",
            Self::DiskWriteRate => "write-rate",
            Self::DiskReads => "reads",
            Self::DiskWrites => "writes",
            Self::DiskBusy | Self::GpuBusy => "busy",
            Self::DiskQueue => "queue",
            Self::NetRxRate => "rx-rate",
            Self::NetTxRate => "tx-rate",
            Self::NetRxPackets => "rx-packets",
            Self::NetTxPackets => "tx-packets",
            Self::NetErrors => "errors",
            Self::NetDrops => "drops",
            Self::NetLinkSpeed => "link-speed",
            Self::GpuClock => "clock",
            Self::GpuVramUsed => "vram-used",
            Self::GpuVramTotal => "vram-total",
            Self::GpuPower => "power",
            Self::GpuPowerLimit => "power-limit",
        }
    }

    /// The quantity of `class` a name writes as `id`.
    #[must_use]
    pub fn of(class: Class, id: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|quantity| quantity.class() == class && quantity.id() == id)
    }

    /// Whether it adds up across devices, so the class has a total of it
    /// (`disk:total/read-rate`): the byte, operation and packet rates. A
    /// busy share, a queue or a speed doesn't add up.
    #[must_use]
    pub const fn has_total(self) -> bool {
        matches!(
            self,
            Self::DiskReadRate
                | Self::DiskWriteRate
                | Self::DiskReads
                | Self::DiskWrites
                | Self::NetRxRate
                | Self::NetTxRate
                | Self::NetRxPackets
                | Self::NetTxPackets
        )
    }
}
