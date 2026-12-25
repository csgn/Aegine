use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use engine_core::{Commands, Entity, WatchId, World};

use crate::code::Op;
use crate::run::{Body, Failure, Frame, Outcome, RuleSystem, Usage};

/// What a rule remembers from one frame to the next.
#[derive(Default)]
pub(crate) struct Progress {
    /// Tells which entities match. `None` before the first frame.
    pub(crate) watch: Option<WatchId>,
    /// How far a fiber is, for every entity that matches.
    states: BTreeMap<Entity, State>,
    clock: Clock,
    /// Every fiber that waits for a time, the next one first.
    timers: BTreeSet<(Timer, Entity)>,
    /// Fibers to look at in the next frame. Entities that stopped matching can
    /// still be listed.
    ready: Vec<Entity>,
    /// Empty between frames; kept to reuse its memory.
    running: Vec<Entity>,
}

enum State {
    Paused(Paused),
    Finished,
    Failed,
}

#[derive(Default)]
struct Paused {
    frame: Frame,
    wait: Wait,
}

#[derive(Default)]
enum Wait {
    /// The body has not started yet.
    #[default]
    Start,
    Timer(Timer),
    /// Index of the `WaitUntil` op.
    Until(usize),
}

/// Seconds that have passed for a rule.
#[derive(Default)]
struct Clock {
    now: f64,
    /// What rounding has added to `now` by mistake. Without it, errors would add
    /// up in a long game.
    excess: f64,
}

impl Clock {
    fn advance(&mut self, dt: f64) {
        if !dt.is_finite() {
            return;
        }
        let dt = dt - self.excess;
        let now = self.now + dt;
        self.excess = (now - self.now) - dt;
        self.now = now;
    }
}

/// The end of a wait.
#[derive(Clone, Copy)]
struct Timer {
    /// When the fiber may continue. This is slightly before `due`, because
    /// rounding errors would otherwise make some waits one frame too long.
    wake: f64,
    due: f64,
}

impl Timer {
    fn new(clock: &Clock, seconds: f64) -> Timer {
        // `max` also turns NaN into zero.
        let seconds = seconds.max(0.0);
        let due = clock.now + seconds;
        // The errors grow with the length of the wait, and with the clock.
        let mut tolerance = (seconds * 1e-9).clamp(1e-9, 1e-3);
        if due.is_finite() {
            tolerance = tolerance.max(due * 4.0 * f64::EPSILON);
        }
        let wake = due - tolerance;
        Timer { wake, due }
    }

    fn is_over(&self, clock: &Clock) -> bool {
        clock.now >= self.wake
    }

    /// Time by which the wait was overshot, as a negative number.
    fn overshoot(&self, clock: &Clock) -> f64 {
        self.due - clock.now
    }
}

impl Ord for Timer {
    fn cmp(&self, other: &Self) -> Ordering {
        let wake = self.wake.total_cmp(&other.wake);
        wake.then(self.due.total_cmp(&other.due))
    }
}

impl PartialOrd for Timer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Timer {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Timer {}

impl Progress {
    pub(crate) fn restart_failed(&mut self) {
        for (&entity, state) in &mut self.states {
            if let State::Failed = state {
                *state = State::Paused(Paused::default());
                self.ready.push(entity);
            }
        }
    }

    /// Runs one frame of a fiber. Fails only if the rule must stop for this
    /// frame. Then time still passes for the remaining fibers, but none of them
    /// continues.
    pub(crate) fn step(
        &mut self,
        system: &RuleSystem,
        world: &mut World,
        commands: &mut Commands,
        dt: f64,
        usage: &mut Usage,
    ) -> Result<(), Failure> {
        self.clock.advance(dt);
        self.update_matching(system, world);
        while let Some((timer, _)) = self.timers.first() {
            if !timer.is_over(&self.clock) {
                break;
            }
            self.ready.extend(self.timers.pop_first().map(|(_, e)| e));
        }
        let mut running = std::mem::replace(&mut self.ready, std::mem::take(&mut self.running));
        // Entities always run in id order.
        running.sort_unstable();
        running.dedup();
        let mut result = Ok(());
        for entity in running.drain(..) {
            let Some(State::Paused(paused)) = self.states.get_mut(&entity) else {
                continue;
            };
            if result.is_ok() {
                result = system.check_steps(usage);
            }
            if result.is_err() {
                self.ready.push(entity);
                continue;
            }
            let mut body = Body {
                world,
                commands,
                event: None,
                last: None,
                dt,
                entity,
                frame: &mut paused.frame,
                usage,
            };
            let ended = match advance(&mut body, &paused.wait, system, &self.clock) {
                Ok(Some(wait)) => {
                    match wait {
                        Wait::Timer(timer) if !timer.is_over(&self.clock) => {
                            self.timers.insert((timer, entity));
                        }
                        _ => self.ready.push(entity),
                    }
                    paused.wait = wait;
                    continue;
                }
                Ok(None) => State::Finished,
                Err(failure) => {
                    system.report(world, failure, Some(entity));
                    State::Failed
                }
            };
            self.states.insert(entity, ended);
        }
        self.running = running;
        result
    }

    /// Starts fibers for entities that began to match, and drops those of
    /// entities that no longer do.
    fn update_matching(&mut self, system: &RuleSystem, world: &mut World) {
        let watch = *self.watch.get_or_insert_with(|| system.watch(world, false));
        while let Some(left) = world.pop_left(watch) {
            if let Some(State::Paused(paused)) = self.states.remove(&left.entity) {
                if let Wait::Timer(timer) = paused.wait {
                    self.timers.remove(&(timer, left.entity));
                }
            }
        }
        for entity in world.take_entered(watch) {
            self.states.insert(entity, State::Paused(Paused::default()));
            self.ready.push(entity);
        }
    }
}

/// Returns what the fiber waits for next, or `None` if it has finished.
fn advance(
    body: &mut Body,
    wait: &Wait,
    system: &RuleSystem,
    clock: &Clock,
) -> Result<Option<Wait>, Failure> {
    // The next wait is shortened by what the last one was too long, so that
    // waits in a loop do not drift.
    let carry = match wait {
        Wait::Start => 0.0,
        Wait::Timer(timer) => timer.overshoot(clock),
        Wait::Until(at) => {
            let Op::WaitUntil(condition) = &system.code.ops[*at] else {
                unreachable!("the index is that of a `WaitUntil`");
            };
            body.usage.steps += system.costs[*at];
            if !body.condition(condition)? {
                return Ok(Some(Wait::Until(*at)));
            }
            0.0
        }
    };
    Ok(match body.run(system)? {
        Outcome::Finished => None,
        Outcome::Seconds(seconds) => Some(Wait::Timer(Timer::new(clock, seconds + carry))),
        Outcome::Until(at) => Some(Wait::Until(at)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_waits_stay_exact_after_a_long_time() {
        let mut clock = Clock::default();
        clock.advance(10_000_000.0);
        // As in `while true { wait 0.5 }`.
        let mut timer = Timer::new(&clock, 0.5);
        let mut frames = 0;
        for _ in 0..1_000 {
            while !timer.is_over(&clock) {
                clock.advance(1.0 / 60.0);
                frames += 1;
            }
            timer = Timer::new(&clock, 0.5 + timer.overshoot(&clock));
        }
        assert_eq!(frames, 30_000);
    }

    #[test]
    fn waits_stay_exact_for_years() {
        for start in [1e7, 2e7, 1e9] {
            for (wait, dt, frames) in [(0.3, 0.1, 3), (0.1, 0.1, 1), (0.1, 1.0 / 60.0, 6)] {
                let mut clock = Clock::default();
                clock.advance(start);
                for _ in 0..1_000 {
                    let timer = Timer::new(&clock, wait);
                    let mut waited = 0;
                    while !timer.is_over(&clock) {
                        clock.advance(dt);
                        waited += 1;
                    }
                    assert_eq!(waited, frames, "{start} {wait} {dt}");
                }
            }
        }
        assert!(!Timer::new(&Clock::default(), f64::INFINITY).is_over(&Clock::default()));
    }

    #[test]
    fn a_strange_dt_does_not_break_the_clock() {
        let mut clock = Clock::default();
        clock.advance(1.0);
        clock.advance(f64::NAN);
        clock.advance(f64::INFINITY);
        let timer = Timer::new(&clock, 0.5);
        assert!(!timer.is_over(&clock));
        clock.advance(0.5);
        assert!(timer.is_over(&clock));
    }
}
