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

    pub(crate) fn retain_pending(&mut self, keep: impl FnMut(&mut Event) -> bool) {
        self.pending.retain_mut(keep);
    }

    pub(crate) fn swap(&mut self) {
        self.readable.clear();
        std::mem::swap(&mut self.readable, &mut self.pending);
    }
}
