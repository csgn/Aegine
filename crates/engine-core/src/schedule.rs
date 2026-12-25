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
        w.swap_events();
        let mut commands = Commands::default();
        for (_, system) in &mut self.systems {
            system(w, &mut commands, dt);
            commands.apply(w);
        }
    }
}
