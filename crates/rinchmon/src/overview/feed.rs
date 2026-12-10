//! Which of a [`Frame`]'s rows feeds a graph.

use rinchmon_probe::Unavailable;

use super::frame::{Frame, GpuItem, Item, Row};

/// The row of a [`Frame`] one graph draws.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Feed {
    /// CPU time by state.
    #[default]
    Cpu,
    /// Memory's bands.
    Memory,
    /// Swap and zram.
    Swap,
    /// Pressure.
    Pressure,
    /// The disk of this name.
    Disk(String),
    /// The network interface of this name.
    Interface(String),
    /// How busy the GPU of this card is.
    GpuBusy(String),
    /// The VRAM of the GPU of this card.
    GpuVram(String),
    /// The temperatures of the GPU of this card.
    GpuTemperatures(String),
    /// The power the GPU of this card draws.
    GpuPower(String),
    /// The temperatures of the sensor chip of this id.
    Sensor(String),
}

/// What a graph gets from one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pick<'a> {
    /// Nothing: the frame did not read what it draws, which is not a gap
    /// (the sensors, between their reads).
    Skip,
    /// Its values.
    Row(&'a Row),
    /// A gap: what it draws is not in the frame, for this reason if known.
    Missing(Option<Unavailable>),
}

impl Feed {
    /// What the graph this feeds gets from `frame`.
    #[must_use]
    pub fn pick<'a>(&self, frame: &'a Frame) -> Pick<'a> {
        match self {
            Self::Cpu => Pick::Row(&frame.cpu),
            Self::Memory => Pick::Row(&frame.memory),
            Self::Swap => Pick::Row(&frame.swap),
            Self::Pressure => Pick::Row(&frame.pressure),
            Self::Disk(key) => item(&frame.disks, key),
            Self::Interface(key) => item(&frame.interfaces, key),
            Self::GpuBusy(key) => gpu(&frame.gpus, key, |gpu| &gpu.busy),
            Self::GpuVram(key) => gpu(&frame.gpus, key, |gpu| &gpu.vram),
            Self::GpuTemperatures(key) => gpu(&frame.gpus, key, |gpu| &gpu.temperatures),
            Self::GpuPower(key) => gpu(&frame.gpus, key, |gpu| &gpu.power),
            Self::Sensor(key) => match &frame.sensors {
                Some(sensors) => item(sensors, key),
                None => Pick::Skip,
            },
        }
    }
}

/// The row of the item called `key`.
fn item<'a>(items: &'a Result<Vec<Item>, Unavailable>, key: &str) -> Pick<'a> {
    match items {
        Ok(items) => items
            .iter()
            .find(|item| item.head.key == key)
            .map_or(Pick::Missing(None), |item| Pick::Row(&item.row)),
        Err(reason) => Pick::Missing(Some(*reason)),
    }
}

/// One row of the GPU of card `key`.
fn gpu<'a>(
    gpus: &'a Result<Vec<GpuItem>, Unavailable>,
    key: &str,
    row: impl FnOnce(&'a GpuItem) -> &'a Row,
) -> Pick<'a> {
    match gpus {
        Ok(gpus) => gpus
            .iter()
            .find(|gpu| gpu.head.key == key)
            .map_or(Pick::Missing(None), |found| Pick::Row(row(found))),
        Err(reason) => Pick::Missing(Some(*reason)),
    }
}
