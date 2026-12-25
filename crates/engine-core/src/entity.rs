/// Handle to an entity. A reused slot gets a new generation, so stale handles
/// never refer to the new occupant.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct Entity {
    pub index: u32,
    pub generation: u32,
}

#[derive(Default)]
struct Slot {
    generation: u32,
    alive: bool,
}

/// Entity allocator: a generation counter per slot plus a free list.
#[derive(Default)]
pub struct Entities {
    slots: Vec<Slot>,
    free: Vec<u32>,
    alive: usize,
}

impl Entities {
    pub fn alloc(&mut self) -> Entity {
        let index = self.free.pop().unwrap_or_else(|| {
            let index = u32::try_from(self.slots.len()).expect("entity index space exhausted");
            self.slots.push(Slot::default());
            index
        });
        let slot = &mut self.slots[index as usize];
        slot.alive = true;
        self.alive += 1;
        Entity {
            index,
            generation: slot.generation,
        }
    }

    /// Returns `false` if `e` was already dead.
    pub fn free(&mut self, e: Entity) -> bool {
        if !self.is_alive(e) {
            return false;
        }
        let slot = &mut self.slots[e.index as usize];
        slot.alive = false;
        self.alive -= 1;
        // A slot whose generations run out is retired, so no handle ever repeats.
        if let Some(next) = slot.generation.checked_add(1) {
            slot.generation = next;
            self.free.push(e.index);
        }
        true
    }

    /// How many entities are alive.
    pub fn count(&self) -> usize {
        self.alive
    }

    pub fn is_alive(&self, e: Entity) -> bool {
        self.slots
            .get(e.index as usize)
            .is_some_and(|s| s.alive && s.generation == e.generation)
    }
}
