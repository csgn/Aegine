use crate::component::ComponentId;
use crate::entity::Entity;
use crate::value::EcsError;
use crate::world::World;

enum Command {
    Despawn(Entity),
    Add(Entity, ComponentId),
    Remove(Entity, ComponentId),
}

/// Structural changes queued by a system and applied, in order, after it ran.
#[derive(Default)]
pub struct Commands {
    queue: Vec<Command>,
}

impl Commands {
    pub fn despawn(&mut self, e: Entity) {
        self.queue.push(Command::Despawn(e));
    }

    pub fn add(&mut self, e: Entity, c: ComponentId) {
        self.queue.push(Command::Add(e, c));
    }

    pub fn remove(&mut self, e: Entity, c: ComponentId) {
        self.queue.push(Command::Remove(e, c));
    }

    /// Applies and empties the queue. Commands whose target is gone by the time
    /// they run are ignored.
    ///
    /// Panics if a command on a live entity names an unregistered component:
    /// that is a caller bug.
    pub fn apply(&mut self, w: &mut World) {
        for command in self.queue.drain(..) {
            let result = match command {
                Command::Despawn(e) => w.despawn(e),
                Command::Add(e, c) => w.add(e, c),
                Command::Remove(e, c) => w.remove(e, c),
            };
            match result {
                Ok(()) | Err(EcsError::DeadEntity | EcsError::MissingComponent) => {}
                Err(e) => panic!("invalid command: {e}"),
            }
        }
    }
}
