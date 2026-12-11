//! A copy of a machine fixture whose readings move: each [`Churn::step`]
//! rewrites the files the overview samples as a busy machine's would read a
//! moment later. Counters grow by a varying amount, gauges wander, and
//! temperatures and GPU load take new values, so every graph moves and
//! every figure changes text, as on a live machine. A test that ran on the
//! still fixture would never see a cost that follows changing values: a new
//! string kept per value, a cache keyed by text.
//!
//! Each kind of reading is moved by a [`Mover`] of its own: [`Counters`]
//! for the system's counters, [`Memory`] for its memory gauges and
//! [`Sensors`] for the hardware's readings, and [`Processes`] for processes
//! starting, ending and using CPU time. A kind the fixture lacks (no GPU,
//! no pressure stall information, no processes) has nothing to move, so
//! any fixture machine can churn. Another kind of churn is another
//! `Mover`, added to the list in [`Churn::new`].
//!
//! Each file is written whole to a temporary name and renamed over the old
//! one ([`files::replace`]), so the sampler, reading on its own thread,
//! sees the old file or the new one and never half of either. The numbers
//! come from a fixed seed ([`Random`]), so every run moves the same way.

mod counters;
pub(crate) mod files;
mod memory;
pub(crate) mod processes;
mod random;
mod sensors;

use std::io;
use std::path::Path;

pub(crate) use counters::Counters;
pub(crate) use memory::Memory;
pub(crate) use processes::Processes;
pub(crate) use random::Random;
pub(crate) use sensors::Sensors;

/// One kind of reading in the copy, moved on a sample at a time.
pub(crate) trait Mover {
    /// Rewrites this kind's files under `root` as they would read a sample
    /// later, drawing any numbers from `random`.
    fn step(&mut self, root: &Path, random: &mut Random) -> io::Result<()>;
}

/// A fixture copied to a temporary directory, with readings that move.
pub(crate) struct Churn {
    dir: tempfile::TempDir,
    random: Random,
    movers: Vec<Box<dyn Mover>>,
}

impl Churn {
    /// A moving copy of the fixture at `fixture`, with
    /// [`processes::RUNNING`] processes of its own running beside the
    /// fixture's.
    pub(crate) fn new(fixture: &str) -> io::Result<Self> {
        Self::crowded(fixture, processes::RUNNING)
    }

    /// A moving copy of the fixture at `fixture`, with `running`
    /// processes of its own running beside the fixture's once it has
    /// started them ([`Processes`]).
    pub(crate) fn crowded(fixture: &str, running: usize) -> io::Result<Self> {
        Self::moving(fixture, |root| Processes::capture(root, running))
    }

    /// A moving copy of the fixture at `fixture`, its processes started
    /// and ended by the mover `processes` makes from the copy's root.
    pub(crate) fn moving<M: Mover + 'static>(
        fixture: &str,
        processes: impl FnOnce(&Path) -> io::Result<M>,
    ) -> io::Result<Self> {
        let dir = tempfile::tempdir()?;
        crate::fixture::copy_tree(Path::new(fixture), dir.path())?;
        let movers: Vec<Box<dyn Mover>> = vec![
            Box::new(Counters),
            Box::new(Memory::capture(dir.path())?),
            Box::new(Sensors::find(dir.path())?),
            Box::new(processes(dir.path())?),
        ];
        Ok(Self {
            dir,
            random: Random::new(),
            movers,
        })
    }

    /// The copy, for the window to sample.
    pub(crate) fn path(&self) -> &Path {
        self.dir.path()
    }

    /// Moves every reading on by one sample.
    pub(crate) fn step(&mut self) -> io::Result<()> {
        for mover in &mut self.movers {
            mover.step(self.dir.path(), &mut self.random)?;
        }
        Ok(())
    }
}
