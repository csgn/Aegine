use std::collections::BTreeMap;

use engine_core::{Commands, Entity, WatchId, World};

use crate::code::Op;
use crate::run::{Body, Failure, Frame, Outcome, RuleSystem, Usage};

/// What a rule remembers from one frame to the next.
#[derive(Default)]
pub(crate) struct Progress {
    /// Tells which entities no longer match. `None` before the first frame.
    pub(crate) watch: Option<WatchId>,
    /// How far a fiber is, for every entity that matches.
    states: BTreeMap<Entity, State>,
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
    Seconds {
        left: f64,
        total: f64,
    },
    /// Index of the `WaitUntil` op.
    Until(usize),
}

/// A wait this close to its end, in seconds, is over. Rounding errors from
/// repeatedly subtracting `dt` would otherwise make some waits one frame too
/// long. They grow with the length of the wait.
fn tolerance(total: f64) -> f64 {
    (total * 1e-9).clamp(1e-9, 1e-3)
}

impl Progress {
    pub(crate) fn restart_failed(&mut self) {
        self.states.retain(|_, s| !matches!(s, State::Failed));
    }

    /// Runs one frame. `matching` is sorted. Fails only if the rule must stop
    /// for this frame. Then time still passes for the remaining fibers, but
    /// none of them continues.
    pub(crate) fn step(
        &mut self,
        system: &RuleSystem,
        matching: &[Entity],
        world: &mut World,
        commands: &mut Commands,
        dt: f64,
        usage: &mut Usage,
    ) -> Result<(), Failure> {
        let mut result = Ok(());
        self.states.retain(|e, _| matching.binary_search(e).is_ok());
        for &entity in matching {
            let state = self
                .states
                .entry(entity)
                .or_insert_with(|| State::Paused(Paused::default()));
            let State::Paused(paused) = state else {
                continue;
            };
            if let Wait::Seconds { left, .. } = &mut paused.wait {
                *left -= dt;
            }
            if result.is_ok() {
                result = system.check_steps(usage);
            }
            if result.is_err() {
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
            match advance(&mut body, &mut paused.wait, system) {
                Ok(true) => {}
                Ok(false) => *state = State::Finished,
                Err(failure) => {
                    *state = State::Failed;
                    system.report(world, failure, Some(entity));
                }
            }
        }
        result
    }
}

/// Returns whether the fiber still has something to do.
fn advance(body: &mut Body, wait: &mut Wait, system: &RuleSystem) -> Result<bool, Failure> {
    // Time by which the last wait was overshot, as a negative number. The next
    // wait is shortened by it, so that waits in a loop do not drift.
    let carry = match wait {
        Wait::Start => 0.0,
        Wait::Seconds { left, total } => {
            if *left > tolerance(*total) {
                return Ok(true);
            }
            *left
        }
        Wait::Until(at) => {
            let Op::WaitUntil(condition) = &system.code[*at] else {
                unreachable!("the index is that of a `WaitUntil`");
            };
            body.usage.steps += system.costs[*at];
            if !body.condition(condition)? {
                return Ok(true);
            }
            0.0
        }
    };
    *wait = match body.run(system)? {
        Outcome::Finished => return Ok(false),
        Outcome::Seconds(seconds) => {
            // `max` also turns NaN into zero.
            let total = (seconds + carry).max(0.0);
            Wait::Seconds { left: total, total }
        }
        Outcome::Until(at) => Wait::Until(at),
    };
    Ok(true)
}
