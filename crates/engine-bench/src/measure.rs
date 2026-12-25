use std::time::{Duration, Instant};

use crate::memory;
use crate::scenarios::{Scenario, Work};

pub const DT: f64 = 1.0 / 60.0;

/// Repetitions before measuring, so that buffers have grown and caches are warm.
const WARM_UP: usize = 30;
const REPETITIONS: usize = 300;
/// Slow scenarios stop early, but not before this many repetitions.
const MIN_REPETITIONS: usize = 30;
const TIME_LIMIT: Duration = Duration::from_secs(3);

pub struct Measurement {
    pub name: &'static str,
    pub what: &'static str,
    /// Whether a repetition is a frame.
    pub frames: bool,
    /// How long each repetition took, shortest first.
    pub times: Vec<Duration>,
    /// Allocations per repetition.
    pub allocations: usize,
    /// Bytes allocated per repetition, including freed ones.
    pub allocated: usize,
    /// The most memory the scenario used at once, in bytes.
    pub peak: usize,
    /// Change in used memory per repetition, in bytes.
    pub growth: f64,
    /// The systems and their total time, in the order they run.
    pub systems: Vec<(String, Duration)>,
}

impl Measurement {
    /// The time that `percent` of the repetitions did not exceed.
    pub fn percentile(&self, percent: usize) -> Duration {
        self.times[(self.times.len() - 1) * percent / 100]
    }
}

pub fn measure(scenario: &Scenario) -> Measurement {
    let unused = memory::usage().live;
    memory::reset_peak();
    let mut work = (scenario.setup)();
    let mut systems = Vec::new();
    if let Work::Frames(_, schedule) = &work {
        systems.extend(schedule.names().map(|n| (n.to_owned(), Duration::ZERO)));
    }
    // Reserved up front, so that measuring does not allocate.
    let mut times = Vec::with_capacity(REPETITIONS);
    for _ in 0..WARM_UP {
        repeat(&mut work, &mut systems);
    }
    for (_, total) in &mut systems {
        *total = Duration::ZERO;
    }
    let before = memory::usage();
    let start = Instant::now();
    while times.len() < REPETITIONS
        && (times.len() < MIN_REPETITIONS || start.elapsed() < TIME_LIMIT)
    {
        times.push(repeat(&mut work, &mut systems));
    }
    let after = memory::usage();
    let n = times.len();
    times.sort();
    Measurement {
        name: scenario.name,
        what: scenario.what,
        frames: matches!(work, Work::Frames(..)),
        times,
        allocations: (after.count - before.count) / n,
        allocated: (after.total - before.total) / n,
        peak: (after.peak - unused) as usize,
        growth: (after.live as f64 - before.live as f64) / n as f64,
        systems,
    }
}

fn repeat(work: &mut Work, systems: &mut [(String, Duration)]) -> Duration {
    let start = Instant::now();
    match work {
        Work::Calls(call) => call(),
        Work::Frames(world, schedule) => {
            let mut last = start;
            let mut systems = systems.iter_mut();
            schedule.step_with(world, DT, |_, _| {
                let now = Instant::now();
                let (_, total) = systems.next().expect("one entry per system");
                *total += now - last;
                last = now;
            });
        }
    }
    start.elapsed()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sleepy() -> Work {
        let mut kept = Vec::new();
        let mut s = engine_core::Schedule::default();
        s.add("fast", |_, _, _| {});
        s.add("slow", move |_, _, _| {
            std::thread::sleep(Duration::from_millis(1));
            kept.push(vec![0_u8; 10_000]);
        });
        Work::Frames(Box::default(), s)
    }

    #[test]
    fn measures_time_and_memory() {
        let m = measure(&Scenario {
            name: "test",
            what: "",
            setup: sleepy,
        });
        assert!(m.percentile(0) >= Duration::from_millis(1));
        assert!(m.percentile(50) <= m.percentile(100));
        let [(fast, a), (slow, b)] = &m.systems[..] else {
            panic!()
        };
        assert_eq!((fast.as_str(), slow.as_str()), ("fast", "slow"));
        assert!(*b > *a * 10, "{a:?} {b:?}");
        assert!(
            m.allocations >= 1 && m.allocated >= 10_000,
            "{}",
            m.allocated
        );
        assert!(m.peak >= 10_000 * m.times.len());
    }

    fn scenario(name: &str) -> Measurement {
        let mut all = crate::scenarios::SCENARIOS.iter();
        measure(all.find(|s| s.name == name).unwrap())
    }

    #[test]
    fn locals_do_not_allocate_one_by_one() {
        let m = scenario("script/each");
        // It visits 40,000 pairs of entities.
        assert!(m.allocations < 1_000, "{}", m.allocations);
    }

    #[test]
    fn waiting_fibers_cost_nothing() {
        let (waiting, waking) = (scenario("script/waiting"), scenario("script/waking"));
        assert_eq!(waiting.allocations, 0);
        let median = |m: &Measurement| m.times[m.times.len() / 2];
        let (waiting, waking) = (median(&waiting), median(&waking));
        assert!(waiting * 20 < waking, "{waiting:?} {waking:?}");
    }

    #[test]
    fn writing_the_world_takes_little_memory() {
        let (dump, write) = (scenario("core/dump"), scenario("core/write"));
        assert!(write.allocations < 100, "{}", write.allocations);
        assert!(write.allocated < 1 << 20, "{}", write.allocated);
        let (dump, write) = (dump.percentile(50), write.percentile(50));
        assert!(write * 5 < dump, "{write:?} {dump:?}");
    }
}
