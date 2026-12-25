use crate::command::Commands;
use crate::world::World;

/// The last argument is the frame's `dt`.
pub type System = Box<dyn FnMut(&mut World, &mut Commands, f64)>;

/// Runs systems in the order they were added.
#[derive(Default)]
pub struct Schedule {
    systems: Vec<(String, System)>,
}

impl Schedule {
    pub fn add(&mut self, name: &str, s: impl FnMut(&mut World, &mut Commands, f64) + 'static) {
        self.systems.push((name.to_owned(), Box::new(s)));
    }

    /// System names in execution order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.systems.iter().map(|(name, _)| name.as_str())
    }

    /// Runs one frame. `dt` always comes from the caller, never from a clock.
    pub fn step(&mut self, w: &mut World, dt: f64) {
        self.step_with(w, dt, |_, _| {});
    }

    /// Like `step`, but calls `after` with the name of each system once the
    /// system has run and its commands are applied. Use it to measure systems.
    pub fn step_with(&mut self, w: &mut World, dt: f64, mut after: impl FnMut(&str, &World)) {
        w.swap_events();
        let mut commands = Commands::default();
        for (name, system) in &mut self.systems {
            system(w, &mut commands, dt);
            commands.apply(w);
            after(name, w);
        }
    }
}
