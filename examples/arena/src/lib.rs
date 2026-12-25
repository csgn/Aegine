//! A small game whose rules are all in a script, made for a web page.

mod web;

use engine_core::{Entity, Reflect, Schedule, World};
use engine_script::{load, runtime_errors, RuntimeErrorKind};

/// The rules of the game.
pub const RULES: &str = include_str!("../arena.script");

/// The name under which the rules are loaded.
const SCRIPT: &str = "rules";

const FRAME: f64 = 1.0 / 60.0;

// The page reads or writes these components. They are defined here and not in
// the script, so that no edit can remove them.

/// The center of something, in a world where y points down.
#[derive(Reflect, Default)]
pub struct Position {
    pub x: f64,
    pub y: f64,
}

/// What something looks like.
#[derive(Reflect, Default)]
pub struct Body {
    pub kind: i64,
    pub radius: f64,
}

#[derive(Reflect)]
pub struct Health {
    pub value: i64,
    pub max: i64,
}

impl Default for Health {
    fn default() -> Health {
        Health { value: 1, max: 1 }
    }
}

/// Where the player wants to go. The direction is at most 1 long.
#[derive(Reflect, Default)]
pub struct Player {
    pub move_x: f64,
    pub move_y: f64,
}

/// The first entity of a new game. The rules create everything else.
#[derive(Reflect, Default)]
pub struct Game {
    pub seed: i64,
    pub score: i64,
    pub wave: i64,
    pub over: bool,
}

/// A running game.
pub struct Arena {
    pub world: World,
    schedule: Schedule,
}

impl Arena {
    /// Starts a game. The same seed and the same input always give the same game.
    /// Returns the errors in the script, one per line, if it has any.
    pub fn new(script: &str, seed: u32) -> Result<Arena, String> {
        const NEW: &str = "the world is new";
        let mut world = World::new();
        world.registry.register::<Position>().expect(NEW);
        world.registry.register::<Body>().expect(NEW);
        world.registry.register::<Health>().expect(NEW);
        world.registry.register::<Player>().expect(NEW);
        let game = world.registry.register::<Game>().expect(NEW);
        let schedule = Schedule::default();
        let mut arena = Arena { world, schedule };
        arena.load(script)?;
        let e = arena.world.spawn();
        arena.world.add(e, game).expect(NEW);
        let state = arena.world.get_mut::<Game>(e).expect(NEW);
        state.seed = seed.into();
        Ok(arena)
    }

    /// Replaces the rules while the game goes on. If the script has errors, it
    /// returns them, one per line, and the rules stay as they were.
    pub fn load(&mut self, script: &str) -> Result<(), String> {
        let loaded = load(SCRIPT, script, &mut self.world, &mut self.schedule);
        loaded.map_err(|errors| {
            let lines = errors.iter().map(|e| e.diagnostic.to_string());
            lines.collect::<Vec<_>>().join("\n")
        })
    }

    /// Runs one frame, a 60th of a second.
    pub fn step(&mut self, move_x: f64, move_y: f64) {
        let length = move_x.hypot(move_y);
        // Also stops the player if a number is not finite.
        let scale = if length <= 1.0 {
            1.0
        } else if length.is_finite() {
            1.0 / length
        } else {
            0.0
        };
        let direction = |v: f64| if v.is_finite() { v * scale } else { 0.0 };
        for e in self.all("Player") {
            if let Some(player) = self.world.get_mut::<Player>(e) {
                player.move_x = direction(move_x);
                player.move_y = direction(move_y);
            }
        }
        self.schedule.step(&mut self.world, FRAME);
    }

    /// Lists what to draw: the kind, x, y, the radius, and the health from 0 to 1.
    /// Leaves out what has no finite place.
    pub fn draw(&self, out: &mut Vec<f32>) {
        out.clear();
        for e in self.all("Body") {
            let (Some(at), Some(body)) = (self.world.get::<Position>(e), self.world.get::<Body>(e))
            else {
                continue;
            };
            let health = self.world.get::<Health>(e).filter(|h| h.max > 0);
            let health = health.map_or(1.0, |h| h.value as f32 / h.max as f32);
            let place = [at.x as f32, at.y as f32, body.radius as f32];
            if place.iter().all(|v| v.is_finite()) {
                let [x, y, radius] = place;
                out.extend([body.kind as f32, x, y, radius, health]);
            }
        }
    }

    /// Errors that rules had while they ran, one per line.
    pub fn errors(&self) -> String {
        let line = |e: &engine_script::RuntimeError| {
            let kind = match &e.kind {
                RuntimeErrorKind::DivisionByZero => "division by zero".into(),
                RuntimeErrorKind::IntOverflow => "the number is too large".into(),
                RuntimeErrorKind::TooManySteps | RuntimeErrorKind::TooManyFrameSteps => {
                    "takes too many steps".into()
                }
                RuntimeErrorKind::TooManyEntities => "too many entities".into(),
                RuntimeErrorKind::TooManyEvents => "too many events".into(),
                RuntimeErrorKind::TooManyEnds => "too many entities ended at once".into(),
                RuntimeErrorKind::TooManyCommands => "too many changes in one frame".into(),
                RuntimeErrorKind::BadEventArgs => "the event has other fields".into(),
                RuntimeErrorKind::Ecs(e) => format!("the engine refused it ({e:?})"),
            };
            format!(
                "{}:{}: '{}' stopped: {kind}",
                e.pos.line, e.pos.column, e.rule
            )
        };
        let lines = runtime_errors(&self.world).iter().map(line);
        lines.collect::<Vec<_>>().join("\n")
    }

    /// Whether rules broke this game so much that correct rules cannot repair it.
    pub fn needs_restart(&self) -> bool {
        let there = |e: &Entity| {
            let at = self.world.get::<Position>(*e);
            at.is_some_and(|at| at.x.is_finite() && at.y.is_finite())
        };
        let full = |e: &engine_script::RuntimeError| e.kind == RuntimeErrorKind::TooManyEntities;
        self.game().is_none()
            || !self.all("Player").iter().any(there)
            || runtime_errors(&self.world).iter().any(full)
    }

    /// `None` if the rules removed it.
    pub fn game(&self) -> Option<&Game> {
        let e = *self.all("Game").first()?;
        self.world.get(e)
    }

    /// The health of the player, or 0 if there is none.
    pub fn health(&self) -> i64 {
        let e = self.all("Player").first().copied();
        let health = e.and_then(|e| self.world.get::<Health>(e));
        health.map_or(0, |h| h.value)
    }

    fn all(&self, component: &str) -> Vec<Entity> {
        let id = self.world.registry.id(component);
        id.map_or(Vec::new(), |id| self.world.query(&[id], &[]))
    }
}
