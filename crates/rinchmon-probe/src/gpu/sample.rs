//! One sample of a [`Gpu`]: whether it sleeps, and, as its pace allows
//! (`gpu/pace.rs`), its values.

use std::time::{Duration, Instant};

use super::clients::Want;
use super::nvml::{LibraryState, Opener};
use super::readings::Readings;
use super::vram::{Holding, ProcessVram, ProcessVramSource, VramNames};
use super::{BusySource, Gpu, LibraryPace};
use crate::sysfs;

impl Gpu {
    /// When its own values (all but a busy share from its clients) were
    /// read: they are held, with this age, between reads of a card under
    /// runtime PM. `None` while it sleeps, or before it has been read.
    #[must_use]
    pub fn read_at(&self) -> Option<Instant> {
        self.read_at
    }

    /// How often its own values are read while it is awake, when not every
    /// sample: reading them takes the card's runtime-PM reference, which
    /// would keep it awake if done every sample.
    #[must_use]
    pub fn read_every(&self) -> Option<Duration> {
        if self.library.is_some() {
            self.library_pace.every
        } else {
            self.pace.every().filter(|_| self.takes.device)
        }
    }

    /// When its [`busy`](Self::busy) share was read: with its own values
    /// ([`read_at`](Self::read_at)), or, for a share from its clients, when
    /// they were. `None` while it sleeps, or before it has one.
    #[must_use]
    pub fn busy_read_at(&self) -> Option<Instant> {
        match self.busy_source? {
            BusySource::Device => self.read_at,
            BusySource::Clients => self.clients_read_at,
        }
    }

    /// How often its [`busy`](Self::busy) share is read while it is awake,
    /// when not every sample, as for [`read_every`](Self::read_every).
    #[must_use]
    pub fn busy_read_every(&self) -> Option<Duration> {
        match self.busy_source? {
            BusySource::Device => self.read_every(),
            BusySource::Clients => self.pace.every().filter(|_| self.takes.clients),
        }
    }

    /// Whether it is awake but its values are held because another GPU its
    /// library (NVML) serves is asleep: opening the library attaches every
    /// card it serves, so it would wake that one. Its values are read
    /// again when that card wakes.
    #[must_use]
    pub fn waits_for_another_gpu(&self) -> bool {
        self.library_pace.waits
    }

    /// Whether it was awake at this sample's check.
    pub(super) fn is_awake(&self) -> bool {
        self.suspended == Ok(false)
    }

    /// Whether it is read through a library (NVML).
    pub(super) fn has_library(&self) -> bool {
        self.library.is_some()
    }

    /// Whether NVML may be opened for it this sample, as far as it alone
    /// goes: it is awake, and its paced reads are due or not paced.
    pub(super) fn may_open_library(&self) -> bool {
        self.is_awake() && self.due
    }

    /// The least time between its paced reads, when they are paced.
    pub(super) fn pace_every(&self) -> Option<Duration> {
        self.pace.every()
    }

    /// Sets how often NVML is opened for the cards it serves, and whether
    /// one of them is asleep, which keeps it closed.
    pub(super) fn set_library_pace(&mut self, every: Option<Duration>, one_asleep: bool) {
        self.library_pace = LibraryPace {
            every,
            waits: one_asleep && self.is_awake(),
        };
    }

    /// Its `power/runtime_status` attribute.
    pub(super) fn runtime_status(&self) -> &std::path::Path {
        &self.paths.runtime_status
    }

    /// Reads, `at`, whether the card sleeps, and its runtime-PM policy when
    /// due: neither takes a runtime-PM reference.
    pub(super) fn check(&mut self, at: Instant, buf: &mut String) {
        self.suspended = sysfs::is_suspended(&self.paths.runtime_status, buf);
        self.pace.update(at, buf);
        self.due = self.pace.due(at);
        self.device_read = false;
    }

    /// Reads the card's own values `at`, unless it sleeps, cannot say
    /// whether it does, or its pace holds them. Its hwmon chip's device is
    /// the card, so the chip is told the card's state rather than reading
    /// it again. A card read through NVML opens it with `open`, only when
    /// `may_open` says, just before, that every card it serves is awake and
    /// due: opening it attaches them all, so it would wake one that fell
    /// asleep since this sample's check, and restart the timer of one whose
    /// pace holds it.
    pub(super) fn read(
        &mut self,
        at: Instant,
        library: &mut LibraryState,
        open: Opener,
        may_open: &mut dyn FnMut() -> bool,
        buf: &mut String,
    ) {
        if !self.is_awake() {
            self.paths.sleep();
            if let Some((card, why)) = &mut self.library {
                card.clear();
                *why = None;
            }
            self.readings = Readings::default();
            self.busy_source = None;
            self.process_vram = None;
            self.device_busy = false;
            self.read_at = None;
            self.clients_read_at = None;
            self.hwmon.sample_awake(self.suspended, buf);
            return;
        }
        if self.takes.device && !self.due {
            return;
        }
        // A busy share from its clients outlives this read of the card's
        // own values: its clients are read on their own pace.
        let from_clients = self.busy_source == Some(BusySource::Clients);
        let client_busy = self.readings.busy.filter(|_| from_clients);
        self.readings = match &mut self.library {
            None => self.paths.read(at, buf),
            // Opening it would wake a sleeping card it serves: the last
            // values are held.
            Some(_) if !library.is_open() && !may_open() => return,
            Some((card, why)) => {
                let read = library.get(at, open).and_then(|library| card.read(library));
                *why = read.as_ref().err().copied();
                if why.is_some() {
                    card.clear();
                }
                read.unwrap_or_else(Readings::all)
            }
        };
        self.device_busy = self.readings.busy.is_some();
        self.busy_source = if self.device_busy {
            matches!(self.readings.busy, Some(Ok(_))).then_some(BusySource::Device)
        } else {
            self.readings.busy = client_busy;
            client_busy.map(|_| BusySource::Clients)
        };
        self.hwmon.sample_awake(self.suspended, buf);
        self.device_read = true;
        self.read_at = Some(at);
    }

    /// What this sample does with its DRM clients: nothing when it sleeps
    /// or is read through its library; otherwise read them, for their
    /// memory and, when its driver gives no busy share of its own, their
    /// engine time, unless reading them takes its runtime-PM reference and
    /// is not due.
    pub(super) fn clients_want(&self) -> Want {
        if !self.is_awake() || self.library.is_some() {
            Want::Skip
        } else if self.takes.clients && !self.due {
            Want::Hold
        } else {
            Want::Read
        }
    }

    /// Whether its busy share is taken from its clients: its driver gives
    /// none of its own.
    pub(super) fn takes_client_busy(&self) -> bool {
        !self.device_busy
    }

    /// Takes its busy share from its clients, read in this sample.
    pub(super) fn set_client_busy(&mut self, busy: Option<f32>) {
        self.readings.busy = busy.map(Ok);
        self.busy_source = busy.is_some().then_some(BusySource::Clients);
    }

    /// Ends the sample `at`, in which its clients were read or not
    /// (`clients_read`): when a read that takes its runtime-PM reference
    /// was made, the next waits out its pace.
    pub(super) fn finish(&mut self, at: Instant, clients_read: bool) {
        if clients_read {
            self.clients_read_at = Some(at);
        }
        let paced = (self.takes.device && self.device_read) || (self.takes.clients && clients_read);
        if paced {
            self.pace.made(at);
        }
    }

    /// Whether its library may be kept open after this sample: it is awake
    /// and cannot runtime suspend, so holding NVML keeps nothing awake that
    /// would sleep.
    pub(super) fn may_hold_library(&self) -> bool {
        self.is_awake() && !self.pace.may_suspend()
    }

    /// Adds to `into` the processes its library listed at its last read,
    /// as card `index` of the reader, and says where its processes' VRAM
    /// came from: its library, or else its DRM clients when one of them
    /// has written its VRAM (`clients_vram`), every process's when
    /// `everyone`'s could be read.
    pub(super) fn list_process_vram(
        &mut self,
        index: usize,
        (clients_vram, everyone): (bool, bool),
        into: &mut Vec<ProcessVram>,
    ) {
        self.process_vram = match &self.library {
            Some((card, _)) => card.processes().map(|processes| {
                into.extend(processes.iter().map(|process| {
                    ProcessVram::new(process.pid, index, Holding::resident(process.used))
                }));
                ProcessVramSource::Library
            }),
            None => (self.is_awake() && clients_vram).then_some(if everyone {
                ProcessVramSource::AllClients
            } else {
                ProcessVramSource::YourClients
            }),
        };
    }

    /// Which of its clients' memory regions are its VRAM.
    pub(super) fn vram_names(&self) -> Option<VramNames> {
        self.vram_names
    }

    /// Forgets its library's numbering: the library was closed.
    pub(super) fn library_closed(&mut self) {
        if let Some((card, _)) = &mut self.library {
            card.closed();
        }
    }
}
