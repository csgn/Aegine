use crate::component::ComponentId;
use crate::entity::Entity;
use crate::value::{EcsError, Value};
use crate::world::World;

/// A component to add and the fields that differ from its defaults.
pub type ComponentInit = (ComponentId, Vec<(String, Value)>);

enum Command {
    Despawn(Entity),
    Add(Entity, ComponentInit),
    Remove(Entity, ComponentId),
    Spawn(Vec<ComponentInit>),
}

/// Structural changes queued by a system and applied, in order, after it ran.
#[derive(Default)]
pub struct Commands {
    queue: Vec<Command>,
    pending_spawns: usize,
}

impl Commands {
    pub fn despawn(&mut self, e: Entity) {
        self.queue.push(Command::Despawn(e));
    }

    pub fn add(&mut self, e: Entity, c: ComponentId) {
        self.add_with(e, c, Vec::new());
    }

    /// Like `add`, then sets `fields`, also if `e` already has the component.
    pub fn add_with(&mut self, e: Entity, c: ComponentId, fields: Vec<(String, Value)>) {
        self.queue.push(Command::Add(e, (c, fields)));
    }

    pub fn spawn(&mut self, components: Vec<ComponentInit>) {
        self.queue.push(Command::Spawn(components));
        self.pending_spawns += 1;
    }

    /// How many `spawn` commands are queued.
    pub fn pending_spawns(&self) -> usize {
        self.pending_spawns
    }

    pub fn remove(&mut self, e: Entity, c: ComponentId) {
        self.queue.push(Command::Remove(e, c));
    }

    /// Applies and empties the queue. Commands whose target is gone by the time
    /// they run are ignored.
    ///
    /// Panics if a command names an unregistered component or an unknown field,
    /// or has a value of the wrong type: those are caller bugs.
    pub fn apply(&mut self, w: &mut World) {
        self.pending_spawns = 0;
        for command in self.queue.drain(..) {
            let result = match command {
                Command::Despawn(e) => w.despawn(e),
                Command::Add(e, init) => add(w, e, init),
                Command::Remove(e, c) => w.remove(e, c),
                Command::Spawn(components) => {
                    let e = w.spawn();
                    components.into_iter().try_for_each(|init| add(w, e, init))
                }
            };
            match result {
                Ok(()) | Err(EcsError::DeadEntity | EcsError::MissingComponent) => {}
                Err(e) => panic!("invalid command: {e}"),
            }
        }
    }
}

fn add(w: &mut World, e: Entity, (c, fields): ComponentInit) -> Result<(), EcsError> {
    w.add(e, c)?;
    for (field, value) in fields {
        w.set_field(e, c, &field, value)?;
    }
    Ok(())
}
