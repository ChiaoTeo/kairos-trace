#![cfg_attr(not(feature = "std"), no_std)]

use core::time::Duration;

/// Abstraction over architecture-specific high resolution counters.
pub trait CycleCounter {
    /// Reads the underlying counter.
    fn read() -> u64;

    /// Returns the counter frequency if known at compile/runtime.
    fn frequency() -> Option<u64> {
        None
    }
}

#[cfg(target_arch = "x86_64")]
mod arch {
    use super::CycleCounter;

    /// x86_64 timestamp counter implementation.
    pub struct TimeStampCounter;

    impl CycleCounter for TimeStampCounter {
        #[inline]
        fn read() -> u64 {
            // SAFETY: `_rdtsc` is safe to invoke on x86_64 and returns the
            // current time-stamp counter without touching memory.
            unsafe { core::arch::x86_64::_rdtsc() }
        }

        #[inline]
        fn frequency() -> Option<u64> {
            // The TSC frequency is model specific and not trivially available
            // without privileged instructions. Callers can calibrate externally
            // if required.
            None
        }
    }

    pub use TimeStampCounter as DefaultCounter;
}

#[cfg(target_arch = "aarch64")]
mod arch {
    use super::CycleCounter;

    #[inline]
    fn read_virtual_counter() -> u64 {
        let value: u64;
        // SAFETY: Reading the virtual counter is safe in EL0 on supported
        // hardware. The instruction does not clobber memory and simply returns
        // the current counter value.
        unsafe {
            core::arch::asm!("mrs {value}, cntvct_el0", value = out(reg) value);
        }
        value
    }

    #[inline]
    fn read_virtual_frequency() -> u64 {
        let value: u64;
        unsafe {
            core::arch::asm!("mrs {value}, cntfrq_el0", value = out(reg) value);
        }
        value
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn test_read_virtual_counter() {
            let counter = read_virtual_frequency();
            println!("counter: {}", counter);
        }
    }

    /// ARMv8 virtual counter implementation.
    pub struct VirtualCounter;

    impl CycleCounter for VirtualCounter {
        #[inline]
        fn read() -> u64 {
            read_virtual_counter()
        }

        #[inline]
        fn frequency() -> Option<u64> {
            Some(read_virtual_frequency())
        }
    }

    pub use VirtualCounter as DefaultCounter;
}

pub use arch::DefaultCounter;

/// Reads the default high resolution counter for the current architecture.
#[inline]
pub fn counter() -> u64 {
    DefaultCounter::read()
}

/// Returns the counter frequency when it can be determined.
#[inline]
pub fn counter_frequency() -> Option<u64> {
    DefaultCounter::frequency()
}

/// Converts counter ticks to a [`Duration`] if the underlying frequency is
/// known.
#[inline]
pub fn cycles_to_duration(cycles: u64) -> Option<Duration> {
    let freq = counter_frequency()?;
    if freq == 0 {
        return None;
    }
    let nanos = (cycles as u128).saturating_mul(1_000_000_000u128) / freq as u128;
    let nanos: u64 = nanos.try_into().ok()?;
    Some(Duration::from_nanos(nanos))
}

/// A convenience instant backed by the architecture counter.
#[derive(Clone, Copy, Debug)]
pub struct CycleInstant {
    start: u64,
}

impl CycleInstant {
    /// Captures the current counter value.
    #[inline]
    pub fn now() -> Self {
        Self { start: counter() }
    }

    /// Returns the number of cycles elapsed since the instant was captured.
    #[inline]
    pub fn elapsed_cycles(&self) -> u64 {
        counter().wrapping_sub(self.start)
    }

    /// Returns the elapsed time as a [`Duration`] when the counter frequency is
    /// known.
    #[inline]
    pub fn elapsed(&self) -> Option<Duration> {
        cycles_to_duration(self.elapsed_cycles())
    }
}

/// A single trace point captured during a link-tracking session.
#[derive(Clone, Copy, Debug)]
pub struct TracePoint {
    pub label: &'static str,
    pub cycles: u64,
}

impl TracePoint {
    pub const EMPTY: Self = TracePoint {
        label: "",
        cycles: 0,
    };

    #[inline]
    pub const fn new(label: &'static str, cycles: u64) -> Self {
        TracePoint { label, cycles }
    }
}

#[derive(Clone, Debug)]
pub struct Trace {
    id: u64,
    len: u8,
    points: [TracePoint; Trace::MAX_POINTS],
}

pub const TRACE_SIZE: usize = std::mem::size_of::<Trace>();

impl Trace {
    /// Maximum number of trace points captured per trace instance.
    pub const MAX_POINTS: usize = 16;

    /// Creates a new trace instance with an initial `TracePoint`.
    #[inline]
    pub fn start(label: &'static str) -> Self {
        let mut trace = Self::new();
        trace.record(label);
        trace
    }

    /// Creates an empty trace. The caller is expected to invoke [`record`]
    /// to attach meaningful milestones.
    #[inline]
    pub fn new() -> Self {
        Trace {
            id: counter(),
            len: 0,
            points: [TracePoint::EMPTY; Trace::MAX_POINTS],
        }
    }

    /// Returns the trace identifier. This is the counter value captured when
    /// the trace was created and can be used to correlate logs across threads.
    #[inline]
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Records a new trace point using the current counter value.
    ///
    /// If the trace already reached `MAX_POINTS`, additional points are
    /// silently ignored to avoid panics inside hot paths.
    #[inline]
    pub fn record(&mut self, label: &'static str) {
        if (self.len as usize) >= Self::MAX_POINTS {
            return;
        }
        self.points[self.len as usize] = TracePoint::new(label, counter());
        self.len += 1;
    }

    /// Records a trace point using an externally captured counter value. This
    /// is handy when a component already owns the timestamp and wants to avoid
    /// an extra counter read.
    #[inline]
    pub fn record_at(&mut self, label: &'static str, cycles: u64) {
        if (self.len as usize) >= Self::MAX_POINTS {
            return;
        }
        self.points[self.len as usize] = TracePoint::new(label, cycles);
        self.len += 1;
    }

    /// Returns a slice of the recorded trace points.
    #[inline]
    pub fn points(&self) -> &[TracePoint] {
        &self.points[..self.len as usize]
    }

    /// Finds the first trace point with the provided label.
    #[inline]
    pub fn find(&self, label: &'static str) -> Option<TracePoint> {
        self.points()
            .iter()
            .copied()
            .find(|point| point.label == label)
    }

    /// Computes the elapsed cycles between two labelled points, when both are
    /// present and the second occurs after the first.
    #[inline]
    pub fn delta_cycles(&self, from: &'static str, to: &'static str) -> Option<u64> {
        let mut from_cycles = None;
        for point in self.points() {
            if from_cycles.is_none() && point.label == from {
                from_cycles = Some(point.cycles);
            }
            if let Some(start) = from_cycles {
                if point.label == to {
                    return Some(point.cycles.wrapping_sub(start));
                }
            }
        }
        None
    }

    /// Computes a duration (when the counter frequency is known) between two
    /// labelled trace points.
    #[inline]
    pub fn delta_duration(&self, from: &'static str, to: &'static str) -> Option<Duration> {
        let cycles = self.delta_cycles(from, to)?;
        cycles_to_duration(cycles)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_trace_size() {
        assert_eq!(TRACE_SIZE, 400);
    }

    #[test]
    fn counter_monotonicity() {
        let a = counter();
        let b = counter();
        println!("a: {}, b: {}", a, b);
        assert!(b.wrapping_sub(a) < u64::MAX / 2);
    }

    #[test]
    fn cycle_instant_elapsed_cycles_non_zero() {
        let instant = CycleInstant::now();
        let mut observed = 0;
        for _ in 0..128 {
            observed = instant.elapsed_cycles();
            if observed > 0 {
                break;
            }
        }
        assert!(observed > 0, "counter did not progress within 128 reads");
    }

    #[test]
    fn cycle_instant_elapsed_non_zero() {
        let instant = CycleInstant::now();
        std::thread::sleep(std::time::Duration::from_secs(1));
        let elapsed = instant.elapsed().unwrap();
        println!("elapsed: {:?}", elapsed);
        assert!(elapsed.as_secs() > 0, "elapsed time is zero");
    }

    #[test]
    fn trace_records_points_in_order() {
        let mut trace = Trace::start("init");
        trace.record("after_init");
        assert_eq!(trace.points().len(), 2);
        assert_eq!(trace.points()[0].label, "init");
        assert_eq!(trace.points()[1].label, "after_init");
    }
}
