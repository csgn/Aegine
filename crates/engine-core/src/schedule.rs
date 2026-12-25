use crate::command::Commands;
use crate::world::World;

/// The last argument is the frame's `dt`.
pub type System = Box<dyn FnMut(&mut World, &mut Commands, f64)>;

/// Runs systems in the order they were added.
#[derive(Default)]
pub struct Schedule {
    groups: Vec<Group>,
}

struct Group {
    /// `None` for a system added on its own.
    name: Option<String>,
    systems: Vec<(String, System)>,
}

impl Schedule {
    pub fn add(&mut self, name: &str, s: impl FnMut(&mut World, &mut Commands, f64) + 'static) {
        self.groups.push(Group {
            name: None,
            systems: vec![(name.to_owned(), Box::new(s))],
        });
    }

    /// Replaces all systems of the group `name`, which keeps its place in the
    /// order. A new group goes to the end.
    pub fn set_group(&mut self, name: &str, systems: Vec<(String, System)>) {
        let mut groups = self.groups.iter_mut();
        if let Some(group) = groups.find(|g| g.name.as_deref() == Some(name)) {
            group.systems = systems;
        } else {
            let name = Some(name.to_owned());
            self.groups.push(Group { name, systems });
        }
    }

    /// System names in execution order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        let systems = self.groups.iter().flat_map(|g| &g.systems);
        systems.map(|(name, _)| name.as_str())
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
        for (name, system) in self.groups.iter_mut().flat_map(|g| &mut g.systems) {
            system(w, &mut commands, dt);
            commands.apply(w);
            after(name, w);
        }
    }
}
