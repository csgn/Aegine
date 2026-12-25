use std::collections::{BTreeMap, BTreeSet};

use crate::component::{ComponentId, Registry};
use crate::entity::Entity;
use crate::storage::{Archetype, Redefinition};
use crate::value::{FieldDef, Value};

/// Names a filter registered with `World::watch`. Never used twice.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct WatchId(u64);

/// An entity that left a filter.
#[derive(Clone, PartialEq, Debug)]
pub struct Left {
    pub entity: Entity,
    /// One for each component of the filter's `with`, in that order. Empty if the
    /// watch does not keep values.
    pub components: Vec<LastValues>,
}

/// A component as it was when its entity left a filter.
#[derive(Clone, PartialEq, Debug)]
pub struct LastValues {
    /// Whether the entity lost this component when it left.
    pub lost: bool,
    /// By index of the field.
    pub values: Vec<Value>,
}

struct Watch {
    with: Vec<ComponentId>,
    without: Vec<ComponentId>,
    keep_values: bool,
    /// Entities that match now but did not when this was last taken.
    entered: BTreeSet<Entity>,
    /// Entities that no longer match, except those that were in `entered`.
    left: BTreeMap<Entity, Vec<LastValues>>,
}

impl Watch {
    fn matches(&self, key: &[ComponentId]) -> bool {
        let has = |c: &ComponentId| key.binary_search(c).is_ok();
        self.with.iter().all(has) && !self.without.iter().any(has)
    }
}

/// Every filter that is being watched. Archetypes list those that they match.
#[derive(Default)]
pub(crate) struct Watches {
    next: u64,
    watches: BTreeMap<WatchId, Watch>,
}

impl Watches {
    pub(crate) fn add(
        &mut self,
        with: &[ComponentId],
        without: &[ComponentId],
        keep_values: bool,
        matching: Vec<Entity>,
    ) -> WatchId {
        let id = WatchId(self.next);
        self.next += 1;
        let watch = Watch {
            with: with.to_vec(),
            without: without.to_vec(),
            keep_values,
            entered: matching.into_iter().collect(),
            left: BTreeMap::new(),
        };
        self.watches.insert(id, watch);
        id
    }

    pub(crate) fn remove(&mut self, id: WatchId) {
        self.watches.remove(&id);
    }

    pub(crate) fn len(&self) -> usize {
        self.watches.len()
    }

    /// Those that match an archetype with this key, sorted.
    pub(crate) fn matching(&self, key: &[ComponentId]) -> Vec<WatchId> {
        let matching = self.watches.iter().filter(|(_, w)| w.matches(key));
        matching.map(|(&id, _)| id).collect()
    }

    pub(crate) fn enter(&mut self, e: Entity, ids: &[WatchId]) {
        for id in ids {
            let watch = self.watches.get_mut(id).expect("archetypes are updated");
            if watch.left.remove(&e).is_none() {
                watch.entered.insert(e);
            }
        }
    }

    /// Must be called while `e` is still at `row` in `from`. `to` is the key of
    /// its next archetype, if it stays alive.
    pub(crate) fn leave(
        &mut self,
        e: Entity,
        from: &Archetype,
        row: usize,
        to: Option<&Archetype>,
        registry: &Registry,
    ) {
        for id in &from.watches {
            if to.is_some_and(|to| to.watches.binary_search(id).is_ok()) {
                continue;
            }
            let watch = self.watches.get_mut(id).expect("archetypes are updated");
            if watch.entered.remove(&e) {
                continue;
            }
            let last = |&c: &ComponentId| {
                let column = from.column(c).expect("the archetype matches");
                let fields = registry.schema(c).fields.iter().enumerate();
                let value = |(i, f): (usize, &FieldDef)| {
                    column.get_at(row, i).unwrap_or_else(|| f.default.clone())
                };
                LastValues {
                    lost: !to.is_some_and(|to| to.has(c)),
                    values: fields.map(value).collect(),
                }
            };
            let kept = watch.with.iter().filter(|_| watch.keep_values);
            let components = kept.map(last).collect();
            watch.left.insert(e, components);
        }
    }

    pub(crate) fn take_entered(&mut self, id: WatchId) -> Vec<Entity> {
        let watch = self.watches.get_mut(&id);
        let entered = watch.map(|w| std::mem::take(&mut w.entered));
        entered.into_iter().flatten().collect()
    }

    pub(crate) fn any_left(&self, id: WatchId) -> bool {
        self.watches.get(&id).is_some_and(|w| !w.left.is_empty())
    }

    pub(crate) fn pop_left(&mut self, id: WatchId) -> Option<Left> {
        let (entity, components) = self.watches.get_mut(&id)?.left.pop_first()?;
        Some(Left { entity, components })
    }

    pub(crate) fn forget_ended(&mut self) {
        for watch in self.watches.values_mut().filter(|w| w.keep_values) {
            watch.left.clear();
        }
    }

    pub(crate) fn redefine(&mut self, c: ComponentId, change: &Redefinition) {
        for watch in self.watches.values_mut() {
            for components in watch.left.values_mut() {
                let named = watch.with.iter().zip(components);
                for (_, last) in named.filter(|(&with, _)| with == c) {
                    change.apply(&mut last.values);
                }
            }
        }
    }
}
