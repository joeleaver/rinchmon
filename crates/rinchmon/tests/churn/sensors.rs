//! The hardware's readings: GPU load and temperatures.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::files::replace;
use super::{Mover, Random};

/// Gives every GPU a new load and every temperature sensor a new reading,
/// each sample.
pub(crate) struct Sensors {
    gpus: Vec<PathBuf>,
    temperatures: Vec<PathBuf>,
}

impl Sensors {
    /// The GPUs and temperature sensors the copy at `root` has.
    pub(crate) fn find(root: &Path) -> io::Result<Self> {
        let mut gpus = Vec::new();
        for card in fs::read_dir(root.join("sys/class/drm"))? {
            let busy = card?.path().join("device/gpu_busy_percent");
            if busy.is_file() {
                gpus.push(busy);
            }
        }
        let mut temperatures = Vec::new();
        for chip in fs::read_dir(root.join("sys/class/hwmon"))? {
            for file in fs::read_dir(chip?.path())? {
                let path = file?.path();
                let name = path.file_name().and_then(|name| name.to_str());
                if name.is_some_and(|name| name.starts_with("temp") && name.ends_with("_input")) {
                    temperatures.push(path);
                }
            }
        }
        gpus.sort();
        temperatures.sort();
        Ok(Self { gpus, temperatures })
    }
}

impl Mover for Sensors {
    fn step(&mut self, _root: &Path, random: &mut Random) -> io::Result<()> {
        for busy in &self.gpus {
            replace(busy, &random.below(101).to_string())?;
        }
        for temperature in &self.temperatures {
            replace(temperature, &(30_000 + random.below(50_000)).to_string())?;
        }
        Ok(())
    }
}
