use crate::entity::Entity;
use crate::value::Value;

#[derive(Clone, PartialEq, Debug)]
pub struct Event {
    pub name: String,
    pub args: Vec<Value>,
    pub source: Option<Entity>,
}

/// Double buffer: events written in one frame are read in the next.
#[derive(Default)]
pub(crate) struct Events {
    readable: Vec<Event>,
    pending: Vec<Event>,
}

impl Events {
    pub(crate) fn emit(&mut self, e: Event) {
        self.pending.push(e);
    }

    /// In the order they were emitted.
    pub(crate) fn named(&self, name: &str) -> Vec<&Event> {
        self.readable.iter().filter(|e| e.name == name).collect()
    }

    pub(crate) fn pending(&self) -> usize {
        self.pending.len()
    }

    pub(crate) fn pending_mut(&mut self) -> &mut [Event] {
        &mut self.pending
    }

    pub(crate) fn swap(&mut self) {
        self.readable.clear();
        std::mem::swap(&mut self.readable, &mut self.pending);
    }
}
