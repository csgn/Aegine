use std::collections::BTreeMap;

use engine_core::{Commands, Entity, World};

use crate::code::Op;
use crate::run::{Body, Failure, Frame, Outcome, RuleSystem};

/// A wait this close to its end is over. Repeatedly subtracting `dt` would
/// otherwise make some waits one frame too long.
const EPSILON: f64 = 1e-9;

/// One fiber's progress for every entity that matches its filter.
#[derive(Default)]
pub(crate) struct Fibers {
    /// `None` once the body has finished or failed.
    states: BTreeMap<Entity, Option<Paused>>,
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
    /// Seconds left.
    Seconds(f64),
    /// Index of the `WaitUntil` op.
    Until(usize),
}

impl Fibers {
    /// Runs one frame. `matching` is sorted. Fails only if the rule must stop
    /// for this frame; the remaining fibers then stay as they are.
    pub(crate) fn step(
        &mut self,
        system: &RuleSystem,
        matching: &[Entity],
        world: &mut World,
        commands: &mut Commands,
        dt: f64,
    ) -> Result<(), Failure> {
        let mut steps = 0;
        self.states.retain(|e, _| matching.binary_search(e).is_ok());
        for &entity in matching {
            let state = self
                .states
                .entry(entity)
                .or_insert_with(|| Some(Paused::default()));
            let Some(paused) = state else {
                continue;
            };
            system.check_steps(steps)?;
            let mut body = Body {
                world,
                commands,
                events: &system.events,
                event: None,
                dt,
                entity,
                frame: &mut paused.frame,
                steps: &mut steps,
            };
            match advance(&mut body, &mut paused.wait, &system.code) {
                Ok(true) => {}
                Ok(false) => *state = None,
                Err(failure) => {
                    *state = None;
                    system.report(world, failure, Some(entity));
                }
            }
        }
        Ok(())
    }
}

/// Returns whether the fiber still has something to do.
fn advance(body: &mut Body, wait: &mut Wait, code: &[Op]) -> Result<bool, Failure> {
    // Time by which the last wait was overshot, as a negative number. The next
    // wait is shortened by it, so that waits in a loop do not drift.
    let carry = match wait {
        Wait::Start => 0.0,
        Wait::Seconds(left) => {
            *left -= body.dt;
            if *left > EPSILON {
                return Ok(true);
            }
            *left
        }
        Wait::Until(at) => {
            let Op::WaitUntil(condition) = &code[*at] else {
                unreachable!("the index is that of a `WaitUntil`");
            };
            if !body.condition(condition)? {
                return Ok(true);
            }
            0.0
        }
    };
    *wait = match body.run(code)? {
        Outcome::Finished => return Ok(false),
        // `max` also turns NaN into zero.
        Outcome::Seconds(seconds) => Wait::Seconds((seconds + carry).max(0.0)),
        Outcome::Until(at) => Wait::Until(at),
    };
    Ok(true)
}
