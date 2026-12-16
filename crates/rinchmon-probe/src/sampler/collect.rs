//! Every collector, read together into one [`Sample`].

use std::time::Instant;

use crate::cpu::{CpuTimes, CpuUsage, StatReader};
use crate::cpu_online::OnlineCpusReader;
use crate::disk::{Disk, DiskCounters, DiskRates, DiskReader};
use crate::error::Unavailable;
use crate::gpu::{Gpu, GpuReader, ProcessVram};
use crate::host::HostnameReader;
use crate::load::{LoadAvgReader, UptimeReader};
use crate::memory::MemInfoReader;
use crate::mounts::MountsReader;
use crate::net::{Interface, NetCounters, NetRates, NetReader};
use crate::pressure::PressureReader;
use crate::sensors::SensorsReader;
use crate::source::Source;
use crate::swap::SwapsReader;
use crate::thermal::ThermalReader;
use crate::vmstat::{VmStat, VmStatReader};
use crate::zram::ZramReader;

use super::previous::{Last, Previous};
use super::processes::{ProcessCollector, ProcessPlan, SharedDemand};
use super::sample::{Cpu, Generations, Paging, Sample, WithRates};

/// Every collector, and the readings kept to take rates against.
///
/// [`take`](Self::take) reads them all into a [`Sample`]. A
/// [`Sampler`](super::Sampler) calls it on a thread of its own; call it
/// directly to sample on a schedule of your own. Like the collectors it
/// holds, it reuses its buffers: once the system is steady, a sample
/// allocates nothing.
#[derive(Debug)]
pub struct Collectors {
    stat: StatReader,
    meminfo: MemInfoReader,
    vmstat: VmStatReader,
    pressure: PressureReader,
    load: LoadAvgReader,
    swaps: SwapsReader,
    zram: ZramReader,
    disks: DiskReader,
    net: NetReader,
    gpus: GpuReader,
    sensors: SensorsReader,
    thermal: ThermalReader,
    online: OnlineCpusReader,
    hostname: HostnameReader,
    uptime: UptimeReader,
    mounts: MountsReader,
    /// Every process, when asked for with
    /// [`with_processes`](Self::with_processes).
    processes: Option<ProcessCollector>,
    /// All CPUs' times at the last sample.
    cpu_total: Last<CpuTimes>,
    /// Each core's times, by its number.
    cores: Previous<u32, CpuTimes, CpuUsage>,
    /// The paging counters at the last sample.
    paging: Last<VmStat>,
    /// Each block device's counters, by its device numbers.
    disk_counters: Previous<(u32, u32), DiskCounters, DiskRates>,
    /// Each interface's counters, by its index.
    net_counters: Previous<u32, NetCounters, NetRates>,
}

impl Collectors {
    /// Every collector, reading `source`.
    #[must_use]
    pub fn new(source: &Source) -> Self {
        Self {
            stat: StatReader::new(source),
            meminfo: MemInfoReader::new(source),
            vmstat: VmStatReader::new(source),
            pressure: PressureReader::new(source),
            load: LoadAvgReader::new(source),
            swaps: SwapsReader::new(source),
            zram: ZramReader::new(source),
            disks: DiskReader::new(source),
            net: NetReader::new(source),
            gpus: GpuReader::new(source),
            sensors: SensorsReader::new(source),
            thermal: ThermalReader::new(source),
            online: OnlineCpusReader::new(source),
            hostname: HostnameReader::new(source),
            uptime: UptimeReader::new(source),
            mounts: MountsReader::new(source),
            processes: None,
            cpu_total: Last::new(),
            cores: Previous::new(),
            paging: Last::new(),
            disk_counters: Previous::new(),
            net_counters: Previous::new(),
        }
    }

    /// Reads every process too on each sample, by `plan`, and the costly
    /// figures of those `demand` asks for.
    #[must_use]
    pub fn with_processes(
        mut self,
        source: &Source,
        plan: ProcessPlan,
        demand: SharedDemand,
    ) -> Self {
        self.processes = Some(ProcessCollector::new(source, plan, demand));
        self
    }

    /// Reads every collector now, the sensors and thermal zones too when
    /// `read_sensors` is set, and takes the rates against the last sample.
    ///
    /// `at` is when the sample is taken, from the caller's clock: the rates
    /// are over the time between one sample's `at` and the next one's, so
    /// it should be read just before the call.
    pub fn take(&mut self, at: Instant, read_sensors: bool) -> Sample<'_> {
        let cpu = match self.stat.sample() {
            Ok(stat) => {
                let usage = self
                    .cpu_total
                    .advance(stat.total, at, |now, earlier, _| now.usage_since(earlier));
                self.cores.advance(
                    &stat.cores,
                    at,
                    |core| Some(core.id),
                    |core| core.times,
                    |now, earlier, _| now.usage_since(earlier),
                );
                Ok(Cpu {
                    stat,
                    usage,
                    cores: WithRates::new(&stat.cores, self.cores.rates()),
                })
            }
            Err(error) => {
                self.cpu_total.forget();
                self.cores.forget();
                Err(Unavailable::from(&error))
            }
        };

        let paging = match self.vmstat.sample() {
            Ok(counters) => Ok(Paging {
                counters,
                rates: self.paging.advance(*counters, at, VmStat::rates_since),
            }),
            Err(error) => {
                self.paging.forget();
                Err(Unavailable::from(&error))
            }
        };

        let (disks, disks_generation) = disks(&mut self.disks, &mut self.disk_counters, at);
        let (interfaces, interfaces_generation) =
            interfaces(&mut self.net, &mut self.net_counters, at);

        let processes = self.processes.as_mut().map(|processes| processes.take(at));
        let (gpus, process_vram, gpus_generation) = gpus(&mut self.gpus, at);
        let generations = Generations {
            disks: disks_generation,
            interfaces: interfaces_generation,
            gpus: gpus_generation,
        };
        // A GPU's chip is read by the GPU reader, at its card's pace.
        let owned = gpus.as_deref().unwrap_or_default();
        let sensors = read_sensors.then(|| {
            self.sensors
                .sample_leaving(|id| owned.iter().any(|gpu| gpu.hwmon_chip() == Some(id)))
                .map_err(|e| Unavailable::from(&e))
        });
        Sample {
            taken: at,
            processes,
            cpu,
            memory: self.meminfo.sample().map_err(|e| Unavailable::from(&e)),
            paging,
            pressure: self.pressure.sample(),
            load: self.load.sample().map_err(|e| Unavailable::from(&e)),
            online_cpus: self.online.sample().map_err(|e| Unavailable::from(&e)),
            hostname: self.hostname.sample().map_err(|e| Unavailable::from(&e)),
            uptime: self.uptime.sample().map_err(|e| Unavailable::from(&e)),
            mounts: self.mounts.sample().map_err(|e| Unavailable::from(&e)),
            swaps: self.swaps.sample().map_err(|e| Unavailable::from(&e)),
            zram: self.zram.sample().map_err(|e| Unavailable::from(&e)),
            disks,
            interfaces,
            gpus,
            process_vram,
            sensors,
            thermal_zones: read_sensors
                .then(|| self.thermal.sample().map_err(|e| Unavailable::from(&e))),
            generations,
        }
    }
}

/// The disks, read now, with their rates against the last sample, and
/// how many times their list changed.
fn disks<'a>(
    reader: &'a mut DiskReader,
    counters: &'a mut Previous<(u32, u32), DiskCounters, DiskRates>,
    at: Instant,
) -> (Result<WithRates<'a, Disk, DiskRates>, Unavailable>, u64) {
    // Read, then borrowed again shared, so its generation can be read
    // beside the list the sample lends.
    let read = reader.sample().map(|_| ());
    let reader: &DiskReader = reader;
    let disks = match read {
        Ok(()) => {
            let disks = reader.disks();
            counters.advance(
                disks,
                at,
                |disk| Some((disk.stat.major, disk.stat.minor)),
                |disk| disk.stat.counters,
                DiskCounters::rates_since,
            );
            Ok(WithRates::new(disks, counters.rates()))
        }
        Err(error) => {
            counters.forget();
            Err(Unavailable::from(&error))
        }
    };
    (disks, reader.generation())
}

/// The network interfaces, read now, with their rates against the last
/// sample, and how many times their list changed.
fn interfaces<'a>(
    reader: &'a mut NetReader,
    counters: &'a mut Previous<u32, NetCounters, NetRates>,
    at: Instant,
) -> (Result<WithRates<'a, Interface, NetRates>, Unavailable>, u64) {
    let read = reader.sample().map(|_| ());
    let reader: &NetReader = reader;
    let interfaces = match read {
        Ok(()) => {
            let interfaces = reader.interfaces();
            counters.advance(
                interfaces,
                at,
                |interface| interface.ifindex.ok(),
                |interface| interface.stat.counters,
                NetCounters::rates_since,
            );
            Ok(WithRates::new(interfaces, counters.rates()))
        }
        Err(error) => {
            counters.forget();
            Err(Unavailable::from(&error))
        }
    };
    (interfaces, reader.generation())
}

/// The GPUs, read now, what their processes hold in VRAM (none when they
/// could not be listed), and how many times the cards were found.
fn gpus(reader: &mut GpuReader, at: Instant) -> (Result<&[Gpu], Unavailable>, &[ProcessVram], u64) {
    let read = reader
        .sample(at)
        .map(|_| ())
        .map_err(|error| Unavailable::from(&error));
    let reader: &GpuReader = reader;
    let generation = reader.generation();
    match read {
        Ok(()) => (Ok(reader.gpus()), reader.process_vram(), generation),
        Err(why) => (Err(why), &[], generation),
    }
}

#[cfg(test)]
#[path = "collect_tests.rs"]
mod tests;
