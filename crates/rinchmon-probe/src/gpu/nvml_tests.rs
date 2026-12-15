use std::cell::Cell;
use std::collections::HashMap;
use std::io::ErrorKind;
use std::sync::Mutex;

use super::*;

/// A stand-in for NVML: the answers to each query of one GPU, and how many
/// times each was asked.
#[derive(Debug, Default)]
pub(crate) struct Fake {
    pub(crate) slot: &'static str,
    pub(crate) answers: HashMap<Query, Result<u64, Failure>>,
    /// The processes it lists, as the library would; `None`: it does not
    /// support listing them.
    pub(crate) processes: Option<Result<Vec<LibraryProcess>, Failure>>,
    asked: Mutex<HashMap<Query, u32>>,
    listed: Mutex<u32>,
}

impl Library for Fake {
    fn index_of(&self, pci_slot: &str) -> Result<u32, Unavailable> {
        if pci_slot == self.slot {
            Ok(0)
        } else {
            Err(Unavailable::Unreadable(ErrorKind::NotFound))
        }
    }

    fn query(&self, index: u32, query: Query) -> Result<u64, Failure> {
        assert_eq!(index, 0);
        *self.asked.lock().unwrap().entry(query).or_default() += 1;
        self.answers
            .get(&query)
            .copied()
            .unwrap_or(Err(Failure::NotSupported))
    }

    fn processes(&self, index: u32, into: &mut Vec<LibraryProcess>) -> Result<(), Failure> {
        assert_eq!(index, 0);
        *self.listed.lock().unwrap() += 1;
        into.clear();
        match &self.processes {
            None => Err(Failure::NotSupported),
            Some(Err(failure)) => Err(*failure),
            Some(Ok(list)) => {
                into.extend_from_slice(list);
                Ok(())
            }
        }
    }
}

impl Fake {
    pub(crate) fn asked(&self, query: Query) -> u32 {
        self.asked.lock().unwrap().get(&query).copied().unwrap_or(0)
    }

    /// How many times its processes were listed.
    pub(crate) fn listed(&self) -> u32 {
        *self.listed.lock().unwrap()
    }
}

pub(crate) const SLOT: &str = "0000:01:00.0";

/// A desktop card that reports everything NVML can say of it.
pub(crate) fn full() -> Fake {
    Fake {
        slot: SLOT,
        answers: HashMap::from([
            (Query::Busy, Ok(37)),
            (Query::VramUsed, Ok(3_221_225_472)),
            (Query::VramTotal, Ok(25_757_220_864)),
            (Query::Power, Ok(61_250)),
            (Query::PowerLimit, Ok(450_000)),
            (Query::PowerLimitMax, Ok(600_000)),
            (Query::Clock, Ok(2_520)),
            (Query::Temperature, Ok(44)),
            (Query::TemperatureSlowdown, Ok(90)),
        ]),
        ..Fake::default()
    }
}

#[test]
fn every_reading_is_converted_to_the_probes_units() {
    let fake = full();
    let mut card = LibraryCard::new(Ok(SLOT.to_owned()));
    let readings = card.read(&fake).unwrap();
    assert_eq!(readings.busy, Some(Ok(0.37)));
    assert_eq!(
        readings.vram,
        Some(Ok(MemoryUse {
            used: 3_221_225_472,
            total: 25_757_220_864
        }))
    );
    assert_eq!(readings.gtt, None, "NVML has no GTT");
    assert_eq!(readings.power, Some(Ok(61.25)));
    assert_eq!(readings.power_limit, Some(Ok(450.0)));
    assert_eq!(readings.power_limit_max, Some(Ok(600.0)));
    assert_eq!(readings.clock, Some(Ok(2_520_000_000.0)));
    let [temperature] = card.sensors() else {
        panic!("one temperature: {:?}", card.sensors());
    };
    assert_eq!(temperature.kind, SensorKind::Temperature);
    assert_eq!(temperature.label, None);
    assert_eq!(temperature.value(), Some(Ok(44.0)));
    assert_eq!(temperature.limit_value(), Some(Ok(90.0)));
}

#[test]
fn what_the_gpu_does_not_support_is_none_and_not_asked_again() {
    let mut fake = full();
    fake.answers
        .insert(Query::Power, Err(Failure::NotSupported));
    fake.answers
        .insert(Query::PowerLimitMax, Err(Failure::NotSupported));
    fake.answers
        .insert(Query::Temperature, Err(Failure::NotSupported));
    let mut card = LibraryCard::new(Ok(SLOT.to_owned()));
    for _ in 0..3 {
        let readings = card.read(&fake).unwrap();
        assert_eq!(readings.power, None);
        assert_eq!(readings.power_limit_max, None);
        assert_eq!(readings.busy, Some(Ok(0.37)));
    }
    assert_eq!(card.sensors(), &[], "no temperature: no sensor");
    assert_eq!(fake.asked(Query::Power), 1);
    assert_eq!(fake.asked(Query::Temperature), 1);
    assert_eq!(fake.asked(Query::Busy), 3);
}

#[test]
fn a_failed_query_is_unavailable_and_asked_again() {
    let lost = Unavailable::Unreadable(ErrorKind::NotFound);
    let mut fake = full();
    fake.answers.insert(Query::Busy, Err(Failure::Failed(lost)));
    fake.answers
        .insert(Query::VramTotal, Err(Failure::Failed(lost)));
    let mut card = LibraryCard::new(Ok(SLOT.to_owned()));
    for _ in 0..2 {
        let readings = card.read(&fake).unwrap();
        assert_eq!(readings.busy, Some(Err(lost)));
        assert_eq!(readings.vram, Some(Err(lost)), "one of its two failed");
        assert_eq!(readings.power, Some(Ok(61.25)), "the rest are read");
    }
    assert_eq!(fake.asked(Query::Busy), 2);
}

#[test]
fn memory_with_one_half_unsupported_is_unavailable() {
    let mut fake = full();
    fake.answers
        .insert(Query::VramTotal, Err(Failure::NotSupported));
    let mut card = LibraryCard::new(Ok(SLOT.to_owned()));
    let readings = card.read(&fake).unwrap();
    assert_eq!(readings.vram, Some(Err(Unavailable::NotProvided)));
}

#[test]
fn the_throttle_point_is_read_until_it_is_known() {
    let mut fake = full();
    let busy = Unavailable::Unreadable(ErrorKind::Other);
    fake.answers
        .insert(Query::TemperatureSlowdown, Err(Failure::Failed(busy)));
    let mut card = LibraryCard::new(Ok(SLOT.to_owned()));
    card.read(&fake).unwrap();
    assert_eq!(card.sensors()[0].limit_value(), Some(Err(busy)));
    fake.answers.insert(Query::TemperatureSlowdown, Ok(87));
    card.read(&fake).unwrap();
    card.read(&fake).unwrap();
    assert_eq!(card.sensors()[0].limit_value(), Some(Ok(87.0)));
    assert_eq!(fake.asked(Query::TemperatureSlowdown), 2);
}

#[test]
fn a_card_the_library_does_not_know_is_unavailable() {
    let fake = full();
    let mut card = LibraryCard::new(Ok("0000:02:00.0".to_owned()));
    assert_eq!(
        card.read(&fake).err(),
        Some(Unavailable::Unreadable(ErrorKind::NotFound))
    );
    let mut card = LibraryCard::new(Err(Unavailable::NotProvided));
    assert_eq!(card.read(&fake).err(), Some(Unavailable::NotProvided));
}

#[test]
fn a_cleared_card_has_no_temperature() {
    let fake = full();
    let mut card = LibraryCard::new(Ok(SLOT.to_owned()));
    card.read(&fake).unwrap();
    card.clear();
    assert_eq!(card.sensors(), &[]);
}

thread_local! {
    static OPENED: Cell<u32> = const { Cell::new(0) };
}

fn not_installed() -> Result<Box<dyn Library>, Unavailable> {
    OPENED.set(OPENED.get() + 1);
    Err(Unavailable::NoLibrary(NVML))
}

fn fails_to_start() -> Result<Box<dyn Library>, Unavailable> {
    OPENED.set(OPENED.get() + 1);
    Err(Unavailable::Unreadable(ErrorKind::Other))
}

#[expect(clippy::unnecessary_wraps, reason = "an `Opener`'s signature")]
fn opens() -> Result<Box<dyn Library>, Unavailable> {
    OPENED.set(OPENED.get() + 1);
    Ok(Box::new(Fake::default()))
}

#[test]
fn a_library_that_is_not_installed_is_not_looked_for_again() {
    OPENED.set(0);
    let mut state = LibraryState::default();
    let at = Instant::now();
    assert_eq!(
        state.get(at, not_installed).err(),
        Some(Unavailable::NoLibrary(NVML))
    );
    state.close();
    let later = at + RETRY_AFTER * 100;
    assert_eq!(
        state.get(later, not_installed).err(),
        Some(Unavailable::NoLibrary(NVML))
    );
    assert_eq!(OPENED.get(), 1);
}

#[test]
fn a_library_that_failed_to_start_is_tried_again_after_a_while() {
    OPENED.set(0);
    let mut state = LibraryState::default();
    let at = Instant::now();
    let failed = Some(Unavailable::Unreadable(ErrorKind::Other));
    assert_eq!(state.get(at, fails_to_start).err(), failed, "its own error");
    assert_eq!(
        state.get(at + Duration::from_secs(1), fails_to_start).err(),
        failed
    );
    assert_eq!(OPENED.get(), 1);
    assert_eq!(state.get(at + RETRY_AFTER, fails_to_start).err(), failed);
    assert_eq!(OPENED.get(), 2);
}

#[test]
fn a_closed_library_is_opened_again_for_the_next_read() {
    OPENED.set(0);
    let mut state = LibraryState::default();
    let at = Instant::now();
    assert!(state.get(at, opens).is_ok());
    assert!(state.get(at, opens).is_ok());
    assert_eq!(OPENED.get(), 1, "kept while open");
    state.close();
    assert!(!state.is_open());
    assert!(state.get(at, opens).is_ok());
    assert_eq!(OPENED.get(), 2);
}

#[test]
fn library_errors_map_to_what_a_person_can_act_on() {
    assert_eq!(failure(&NvmlError::NotSupported), Failure::NotSupported);
    assert_eq!(failure(&NvmlError::FunctionNotFound), Failure::NotSupported);
    assert_eq!(
        failure(&NvmlError::NoPermission),
        Failure::Failed(Unavailable::Unreadable(ErrorKind::PermissionDenied))
    );
    assert_eq!(
        failure(&NvmlError::GpuLost),
        Failure::Failed(Unavailable::Unreadable(ErrorKind::NotFound))
    );
    assert_eq!(
        unavailable(&NvmlError::DriverNotLoaded),
        Unavailable::Unreadable(ErrorKind::Other)
    );
}
