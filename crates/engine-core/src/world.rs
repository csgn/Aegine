use std::collections::BTreeMap;

use crate::component::{ComponentId, Registry};
use crate::entity::{Entities, Entity};
use crate::event::{Event, Events};
use crate::resource::Resources;
use crate::storage::{Archetype, Column, DynColumn, Redefinition, TypedColumn};
use crate::value::{EcsError, FieldDef, Reflect, Value};
use crate::watch::{Left, WatchId, Watches};

#[derive(Clone, Copy)]
struct Location {
    archetype: usize,
    row: usize,
}

/// Archetype that holds entities without components. It is never freed.
const EMPTY: usize = 0;

/// Fewer archetypes than this are not worth cleaning up.
const MIN_ARCHETYPES: usize = 64;

pub struct World {
    pub registry: Registry,
    entities: Entities,
    /// By entity index; meaningful only while the entity is alive.
    locations: Vec<Location>,
    archetypes: Vec<Archetype>,
    by_key: BTreeMap<Vec<ComponentId>, usize>,
    /// Slots in `archetypes` that can be reused.
    free_archetypes: Vec<usize>,
    /// How many archetypes to allow before freeing those without entities.
    max_archetypes: usize,
    resources: Resources,
    events: Events,
    watches: Watches,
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
                watches: Vec::new(),
            }],
            by_key: BTreeMap::from([(Vec::new(), EMPTY)]),
            free_archetypes: Vec::new(),
            max_archetypes: MIN_ARCHETYPES,
            resources: Resources::default(),
            events: Events::default(),
            watches: Watches::default(),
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
        self.watches.enter(e, &empty.watches);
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
        let archetype = &mut self.archetypes[at.archetype];
        self.watches
            .leave(e, archetype, at.row, None, &self.registry);
        if let Some(moved) = archetype.remove_row(at.row) {
            self.locations[moved.index as usize] = at;
        }
        self.entities.free(e);
        Ok(())
    }

    /// How many entities are alive.
    pub fn entity_count(&self) -> usize {
        self.entities.count()
    }

    pub fn is_alive(&self, e: Entity) -> bool {
        self.entities.is_alive(e)
    }

    /// Adds `c` with its default values. Does nothing if `e` already has it.
    pub fn add(&mut self, e: Entity, c: ComponentId) -> Result<(), EcsError> {
        let at = self.locate(e)?;
        self.check_registered(c)?;
        let mut key = self.archetypes[at.archetype].key.clone();
        if let Err(i) = key.binary_search(&c) {
            key.insert(i, c);
            self.move_entity(e, at, key);
        }
        Ok(())
    }

    pub fn remove(&mut self, e: Entity, c: ComponentId) -> Result<(), EcsError> {
        let at = self.locate(e)?;
        self.check_registered(c)?;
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
        let (column, row) = self.column(e, c)?;
        column.get(row, f).ok_or(EcsError::UnknownField)
    }

    pub fn set_field(
        &mut self,
        e: Entity,
        c: ComponentId,
        f: &str,
        v: Value,
    ) -> Result<(), EcsError> {
        let (column, row) = self.column_mut(e, c)?;
        column.set(row, f, v)
    }

    /// Like `get_field`, with the field's index in the component's schema.
    /// This is faster.
    pub fn get_field_at(&self, e: Entity, c: ComponentId, f: usize) -> Result<Value, EcsError> {
        let (column, row) = self.column(e, c)?;
        column.get_at(row, f).ok_or(EcsError::UnknownField)
    }

    /// Like `set_field`, with the field's index in the component's schema.
    /// This is faster.
    pub fn set_field_at(
        &mut self,
        e: Entity,
        c: ComponentId,
        f: usize,
        v: Value,
    ) -> Result<(), EcsError> {
        let (column, row) = self.column_mut(e, c)?;
        column.set_at(row, f, v)
    }

    /// The column that holds `c` for `e`, and the row in it.
    fn column(&self, e: Entity, c: ComponentId) -> Result<(&dyn Column, usize), EcsError> {
        let at = self.locate(e)?;
        self.check_registered(c)?;
        let column = self.archetypes[at.archetype].column(c);
        Ok((column.ok_or(EcsError::MissingComponent)?, at.row))
    }

    fn column_mut(
        &mut self,
        e: Entity,
        c: ComponentId,
    ) -> Result<(&mut dyn Column, usize), EcsError> {
        let at = self.locate(e)?;
        self.check_registered(c)?;
        let column = self.archetypes[at.archetype].column_mut(c);
        Ok((column.ok_or(EcsError::MissingComponent)?, at.row))
    }

    /// Replaces the fields of a component that was registered with
    /// `register_dynamic`. Entities keep the values of fields whose name and
    /// type stay the same, except that a value equal to the old default becomes
    /// the new default. Field indices can change.
    ///
    /// Do not use this for components that scripts use, because the scripts would
    /// access the wrong fields. Edit the declaration and load the script again.
    pub fn redefine(&mut self, c: ComponentId, fields: Vec<FieldDef>) -> Result<(), EcsError> {
        let old = self.registry.redefine(c, fields)?;
        let change = Redefinition::new(&old, &self.registry.schema(c).fields);
        for archetype in &mut self.archetypes {
            if let Some(column) = archetype.column_mut(c) {
                let column = column.as_any_mut().downcast_mut::<DynColumn>();
                let column = column.expect("the registry knows it is dynamic");
                column.redefine(&change);
            }
        }
        self.watches.redefine(c, &change);
        Ok(())
    }

    /// Entities that have all of `with` and none of `without`, in id order.
    pub fn query(&self, with: &[ComponentId], without: &[ComponentId]) -> Vec<Entity> {
        let mut found: Vec<Entity> = self
            .archetypes
            .iter()
            .filter(|a| with.iter().all(|&c| a.has(c)) && !without.iter().any(|&c| a.has(c)))
            .flat_map(|a| a.entities.iter().copied())
            .collect();
        found.sort_unstable();
        found
    }

    /// Starts to record which entities enter and leave a filter, whoever changes
    /// them. Entities that match already count as entered. An entity that enters
    /// and leaves before it is taken, or the other way round, is not recorded.
    ///
    /// `keep_values` saves the last values of the components in `with`. Call
    /// `unwatch` when the records are no longer read, because they use memory.
    pub fn watch(
        &mut self,
        with: &[ComponentId],
        without: &[ComponentId],
        keep_values: bool,
    ) -> WatchId {
        let matching = self.query(with, without);
        let id = self.watches.add(with, without, keep_values, matching);
        self.update_watched_archetypes();
        id
    }

    pub fn unwatch(&mut self, id: WatchId) {
        self.watches.remove(id);
        self.update_watched_archetypes();
    }

    fn update_watched_archetypes(&mut self) {
        for archetype in &mut self.archetypes {
            archetype.watches = self.watches.matching(&archetype.key);
        }
    }

    /// Entities that entered since the last call, in id order.
    pub fn take_entered(&mut self, id: WatchId) -> Vec<Entity> {
        self.watches.take_entered(id)
    }

    /// How many entities `pop_left` would return.
    pub fn left_count(&self, id: WatchId) -> usize {
        self.watches.left_count(id)
    }

    /// Takes the entity with the lowest id of those that left. An entity that
    /// enters again before it is taken no longer counts.
    pub fn pop_left(&mut self, id: WatchId) -> Option<Left> {
        self.watches.pop_left(id)
    }

    /// Forgets the entities that left a filter whose watch keeps values, so that
    /// `on end` rules do not run for them. Use it after clearing a scene.
    pub fn forget_ended(&mut self) {
        self.watches.forget_ended();
    }

    /// How many filters are watched.
    #[doc(hidden)]
    pub fn watch_count(&self) -> usize {
        self.watches.len()
    }

    /// `None` if `e` is dead, lacks the component, or `T` is not registered.
    pub fn get<T: Reflect>(&self, e: Entity) -> Option<&T> {
        let at = self.locate(e).ok()?;
        self.archetypes[at.archetype]
            .column(self.registry.id_of::<T>()?)?
            .as_any()
            .downcast_ref::<TypedColumn<T>>()?
            .rows
            .get(at.row)
    }

    /// `None` in the same cases as `get`.
    pub fn get_mut<T: Reflect>(&mut self, e: Entity) -> Option<&mut T> {
        let at = self.locate(e).ok()?;
        self.archetypes[at.archetype]
            .column_mut(self.registry.id_of::<T>()?)?
            .as_any_mut()
            .downcast_mut::<TypedColumn<T>>()?
            .rows
            .get_mut(at.row)
    }

    /// Replaces any existing resource of the same type.
    pub fn insert_resource<T: 'static>(&mut self, r: T) {
        self.resources.insert(r);
    }

    pub fn resource<T: 'static>(&self) -> Option<&T> {
        self.resources.get()
    }

    pub fn resource_mut<T: 'static>(&mut self) -> Option<&mut T> {
        self.resources.get_mut()
    }

    /// Queues `e`; it becomes readable after the next `swap_events`.
    pub fn emit(&mut self, e: Event) {
        self.events.emit(e);
    }

    /// Events of the previous frame called `name`, in emission order.
    pub fn events(&self, name: &str) -> Vec<&Event> {
        self.events.named(name)
    }

    /// How many events were emitted since the last `swap_events`.
    pub fn pending_events(&self) -> usize {
        self.events.pending()
    }

    /// Visits the events emitted since the last `swap_events`, and drops those
    /// for which `keep` returns false.
    pub fn retain_pending_events(&mut self, keep: impl FnMut(&mut Event) -> bool) {
        self.events.retain_pending(keep);
    }

    /// Starts a new frame of events. `Schedule::step` calls this.
    pub fn swap_events(&mut self) {
        self.events.swap();
    }

    /// Sorted. Empty if `e` is dead.
    pub(crate) fn components_of(&self, e: Entity) -> &[ComponentId] {
        self.locate(e)
            .map_or(&[], |at| &self.archetypes[at.archetype].key)
    }

    fn check_registered(&self, c: ComponentId) -> Result<(), EcsError> {
        if self.registry.contains(c) {
            Ok(())
        } else {
            Err(EcsError::UnknownComponent)
        }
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
        if src.watches != dst.watches {
            self.watches
                .leave(e, src, from.row, Some(dst), &self.registry);
            let new = dst.watches.iter();
            let new = new.filter(|id| src.watches.binary_search(id).is_err());
            self.watches.enter(e, &new.copied().collect::<Vec<_>>());
        }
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
        if self.by_key.len() >= self.max_archetypes {
            self.free_unused_archetypes();
        }
        let archetype = Archetype {
            columns: key.iter().map(|&c| self.registry.new_column(c)).collect(),
            entities: Vec::new(),
            watches: self.watches.matching(&key),
            key: key.clone(),
        };
        let i = if let Some(i) = self.free_archetypes.pop() {
            self.archetypes[i] = archetype;
            i
        } else {
            self.archetypes.push(archetype);
            self.archetypes.len() - 1
        };
        self.by_key.insert(key, i);
        i
    }

    /// Entities whose components keep changing would otherwise leave an
    /// archetype behind for every combination they ever had.
    fn free_unused_archetypes(&mut self) {
        let archetypes = &mut self.archetypes;
        let free = &mut self.free_archetypes;
        self.by_key.retain(|_, &mut i| {
            let used = i == EMPTY || !archetypes[i].entities.is_empty();
            if !used {
                archetypes[i] = Archetype {
                    key: Vec::new(),
                    columns: Vec::new(),
                    entities: Vec::new(),
                    watches: Vec::new(),
                };
                free.push(i);
            }
            used
        });
        // Doubling keeps the cost of cleaning up small per new archetype.
        self.max_archetypes = MIN_ARCHETYPES.max(self.by_key.len() * 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::Schema;

    #[test]
    fn unused_archetypes_are_freed() {
        let mut w = World::new();
        let register = |i| {
            let name = format!("C{i}");
            let fields = vec![crate::FieldDef {
                name: "n".into(),
                default: Value::Int(0),
            }];
            w.registry
                .register_dynamic(Schema { name, fields })
                .unwrap()
        };
        let components: Vec<_> = (0..12).map(register).collect();
        let keep = w.spawn();
        w.add(keep, components[0]).unwrap();
        w.set_field(keep, components[0], "n", Value::Int(7))
            .unwrap();
        // Visit every combination of components.
        let e = w.spawn();
        for i in 1..4096_u32 {
            let c = components[i.trailing_zeros() as usize];
            if w.has(e, c) {
                w.remove(e, c).unwrap();
            } else {
                w.add(e, c).unwrap();
            }
        }
        assert!(w.archetypes.len() <= 128, "{}", w.archetypes.len());
        assert_eq!(w.get_field(keep, components[0], "n"), Ok(Value::Int(7)));
        assert_eq!(w.query(&[components[0]], &[]).first(), Some(&keep));
        assert_eq!(w.query(&[], &[]), [keep, e]);
    }
}
