//! A made-up source of samples, so the graphs can be seen before the probe's
//! collectors are wired in.
//!
//! It is deterministic: the `n`th sample is always the same, so a test or a
//! screenshot shows the same graphs every time.

/// One moment's made-up statistics.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DemoSample {
    /// Four CPUs' busy time, in percent.
    pub cpu: [f64; 4],
    /// Memory used by programs, by the page cache, and free, in bytes; they
    /// add up to [`DEMO_MEMORY_TOTAL`].
    pub memory: [f64; 3],
    /// Bytes received and sent per second.
    pub network: [f64; 2],
}

/// The made-up machine's memory.
pub const DEMO_MEMORY_TOTAL: f64 = 32.0 * GIB;

/// A gibibyte.
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

/// A mebibyte.
const MIB: f64 = 1024.0 * 1024.0;

/// Makes made-up samples, one per [`sample`](DemoSource::sample).
#[derive(Debug, Clone, Default)]
pub struct DemoSource {
    /// How many samples it has made.
    tick: u32,
}

impl DemoSource {
    /// A source at its first sample.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The next sample.
    pub fn sample(&mut self) -> DemoSample {
        let sample = demo_sample(self.tick);
        self.tick = self.tick.wrapping_add(1);
        sample
    }
}

/// The `tick`th made-up sample: slow waves with faster ripples on them, each
/// series out of phase with the others.
#[must_use]
pub fn demo_sample(tick: u32) -> DemoSample {
    let t = f64::from(tick);
    let wave = |period: f64, phase: f64| (t / period * std::f64::consts::TAU + phase).sin();
    let cpu = |n: f64| {
        let busy = 35.0 + 25.0 * wave(40.0, n) + 12.0 * wave(7.0, 2.0 * n) + 6.0 * wave(3.0, n);
        busy.clamp(0.0, 100.0)
    };
    let used = (12.0 + 4.0 * wave(90.0, 0.0) + 0.5 * wave(11.0, 1.0)) * GIB;
    let cache = (9.0 + 2.0 * wave(70.0, 2.0)) * GIB;
    let received = (2.0 + 1.8 * wave(25.0, 0.5) + 0.8 * wave(5.0, 0.0)).max(0.0) * MIB;
    let sent = (0.6 + 0.5 * wave(33.0, 1.5) + 0.2 * wave(4.0, 1.0)).max(0.0) * MIB;
    DemoSample {
        cpu: [cpu(0.0), cpu(1.3), cpu(2.6), cpu(3.9)],
        memory: [used, cache, DEMO_MEMORY_TOTAL - used - cache],
        network: [received, sent],
    }
}

#[cfg(test)]
mod tests {
    use super::{DEMO_MEMORY_TOTAL, DemoSource, demo_sample};

    #[test]
    fn samples_are_plausible() {
        for tick in 0..1000 {
            let sample = demo_sample(tick);
            assert!(sample.cpu.iter().all(|cpu| (0.0..=100.0).contains(cpu)));
            assert!(sample.memory.iter().all(|&bytes| bytes > 0.0));
            let total: f64 = sample.memory.iter().sum();
            assert!((total - DEMO_MEMORY_TOTAL).abs() < 1.0);
            assert!(sample.network.iter().all(|&rate| rate >= 0.0));
        }
    }

    #[test]
    fn the_source_steps_through_the_samples() {
        let mut source = DemoSource::new();
        assert_eq!(source.sample(), demo_sample(0));
        assert_eq!(source.sample(), demo_sample(1));
        assert_ne!(demo_sample(0), demo_sample(1));
    }
}
