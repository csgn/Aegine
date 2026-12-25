use std::collections::BTreeMap;

use crate::component::{ComponentId, Registry};
use crate::entity::{Entities, Entity};
use crate::storage::Archetype;
use crate::value::{EcsError, Value};

#[derive(Clone, Copy)]
struct Location {
    archetype: usize,
    row: usize,
}

/// Archetype that holds entities without components.
const EMPTY: usize = 0;

pub struct World {
    pub registry: Registry,
    entities: Entities,
    /// By entity index; meaningful only while the entity is alive.
    locations: Vec<Location>,
    archetypes: Vec<Archetype>,
    by_key: BTreeMap<Vec<ComponentId>, usize>,
}

impl Default for World {
    fn default() -> Self {
        Self::new()
    }
}

impl World {
    pub fn new() -> World {
        World {
            registry: Registry::default(),
            entities: Entities::default(),
            locations: Vec::new(),
            archetypes: vec![Archetype {
                key: Vec::new(),
                columns: Vec::new(),
                entities: Vec::new(),
            }],
            by_key: BTreeMap::from([(Vec::new(), EMPTY)]),
        }
    }

    pub fn spawn(&mut self) -> Entity {
        let e = self.entities.alloc();
        let empty = &mut self.archetypes[EMPTY];
        let location = Location {
            archetype: EMPTY,
            row: empty.entities.len(),
        };
        empty.entities.push(e);
        let index = e.index as usize;
        if index == self.locations.len() {
            self.locations.push(location);
        } else {
            self.locations[index] = location;
        }
        e
    }

    pub fn despawn(&mut self, e: Entity) -> Result<(), EcsError> {
        let at = self.locate(e)?;
        if let Some(moved) = self.archetypes[at.archetype].remove_row(at.row) {
            self.locations[moved.index as usize] = at;
        }
        self.entities.free(e);
        Ok(())
    }

    pub fn is_alive(&self, e: Entity) -> bool {
        self.entities.is_alive(e)
    }

    /// Adds `c` with its default values. Does nothing if `e` already has it.
    /// An unregistered `c` is reported as `MissingComponent`.
    pub fn add(&mut self, e: Entity, c: ComponentId) -> Result<(), EcsError> {
        let at = self.locate(e)?;
        if !self.registry.contains(c) {
            return Err(EcsError::MissingComponent);
        }
        let mut key = self.archetypes[at.archetype].key.clone();
        if let Err(i) = key.binary_search(&c) {
            key.insert(i, c);
            self.move_entity(e, at, key);
        }
        Ok(())
    }

    pub fn remove(&mut self, e: Entity, c: ComponentId) -> Result<(), EcsError> {
        let at = self.locate(e)?;
        let mut key = self.archetypes[at.archetype].key.clone();
        let i = key
            .binary_search(&c)
            .map_err(|_| EcsError::MissingComponent)?;
        key.remove(i);
        self.move_entity(e, at, key);
        Ok(())
    }

    pub fn has(&self, e: Entity, c: ComponentId) -> bool {
        self.locate(e)
            .is_ok_and(|at| self.archetypes[at.archetype].has(c))
    }

    pub fn get_field(&self, e: Entity, c: ComponentId, f: &str) -> Result<Value, EcsError> {
        let at = self.locate(e)?;
        self.archetypes[at.archetype]
            .column(c)
            .ok_or(EcsError::MissingComponent)?
            .get(at.row, f)
            .ok_or(EcsError::UnknownField)
    }

    pub fn set_field(
        &mut self,
        e: Entity,
        c: ComponentId,
        f: &str,
        v: Value,
    ) -> Result<(), EcsError> {
        let at = self.locate(e)?;
        self.archetypes[at.archetype]
            .column_mut(c)
            .ok_or(EcsError::MissingComponent)?
            .set(at.row, f, v)
    }

    fn locate(&self, e: Entity) -> Result<Location, EcsError> {
        if self.is_alive(e) {
            Ok(self.locations[e.index as usize])
        } else {
            Err(EcsError::DeadEntity)
        }
    }

    /// `key` must differ from the key of the archetype `e` is in.
    fn move_entity(&mut self, e: Entity, from: Location, key: Vec<ComponentId>) {
        let to = self.archetype_for(key);
        let [src, dst] = self
            .archetypes
            .get_disjoint_mut([from.archetype, to])
            .expect("source and target archetypes are distinct");
        let moved = src.move_row(from.row, dst);
        let row = dst.entities.len() - 1;
        if let Some(moved) = moved {
            self.locations[moved.index as usize] = from;
        }
        self.locations[e.index as usize] = Location { archetype: to, row };
    }

    fn archetype_for(&mut self, key: Vec<ComponentId>) -> usize {
        if let Some(&i) = self.by_key.get(&key) {
            return i;
        }
        let i = self.archetypes.len();
        self.archetypes.push(Archetype {
            columns: key.iter().map(|&c| self.registry.new_column(c)).collect(),
            entities: Vec::new(),
            key: key.clone(),
        });
        self.by_key.insert(key, i);
        i
    }
}
