use std::any::Any;

use crate::component::ComponentId;
use crate::entity::Entity;
use crate::value::{EcsError, FieldDef, Reflect, Value};
use crate::watch::WatchId;

/// One component's values for every row of an archetype.
///
/// `row` must be in bounds, except in `get`, which returns `None`.
pub trait Column {
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn push_default(&mut self);
    /// Removes `row`; the last row takes its place.
    fn swap_remove(&mut self, row: usize);
    /// Like `swap_remove`, but appends the value to `dst`, which must be a
    /// column of the same component.
    fn move_to(&mut self, row: usize, dst: &mut dyn Column);
    fn get(&self, row: usize, field: &str) -> Option<Value>;
    fn set(&mut self, row: usize, field: &str, v: Value) -> Result<(), EcsError>;
    /// Like `get`, with the field's index in the component's schema.
    fn get_at(&self, row: usize, field: usize) -> Option<Value>;
    /// Like `set`, with the field's index in the component's schema.
    fn set_at(&mut self, row: usize, field: usize, v: Value) -> Result<(), EcsError>;
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

const COLUMN_MISMATCH: &str = "move_to between columns of different components";

/// A change to a component's fields. Values move to the field with the same name
/// and type, unless they are still the old default.
pub(crate) struct Redefinition<'a> {
    old: &'a [FieldDef],
    new: &'a [FieldDef],
    /// For each new field, the index of the old one that its values come from.
    sources: Vec<Option<usize>>,
}

impl Redefinition<'_> {
    pub(crate) fn new<'a>(old: &'a [FieldDef], new: &'a [FieldDef]) -> Redefinition<'a> {
        let same = |f: &FieldDef| {
            let same = |o: &FieldDef| o.name == f.name && o.default.ty() == f.default.ty();
            old.iter().position(same)
        };
        Redefinition {
            old,
            new,
            sources: new.iter().map(same).collect(),
        }
    }

    pub(crate) fn apply(&self, row: &mut Vec<Value>) {
        let values = self
            .new
            .iter()
            .zip(&self.sources)
            .map(|(f, source)| match *source {
                Some(i) if row[i] != self.old[i].default => row[i].clone(),
                _ => f.default.clone(),
            });
        *row = values.collect();
    }
}

/// Column of a component compiled in Rust.
pub(crate) struct TypedColumn<T> {
    /// Field names in schema order.
    pub(crate) fields: Vec<String>,
    pub(crate) rows: Vec<T>,
}

impl<T: Reflect + Default> Column for TypedColumn<T> {
    fn len(&self) -> usize {
        self.rows.len()
    }

    fn push_default(&mut self) {
        self.rows.push(T::default());
    }

    fn swap_remove(&mut self, row: usize) {
        self.rows.swap_remove(row);
    }

    fn move_to(&mut self, row: usize, dst: &mut dyn Column) {
        let dst = dst
            .as_any_mut()
            .downcast_mut::<Self>()
            .expect(COLUMN_MISMATCH);
        dst.rows.push(self.rows.swap_remove(row));
    }

    fn get(&self, row: usize, field: &str) -> Option<Value> {
        self.rows.get(row)?.get(field)
    }

    fn set(&mut self, row: usize, field: &str, v: Value) -> Result<(), EcsError> {
        self.rows[row].set(field, v)
    }

    fn get_at(&self, row: usize, field: usize) -> Option<Value> {
        self.get(row, self.fields.get(field)?)
    }

    fn set_at(&mut self, row: usize, field: usize, v: Value) -> Result<(), EcsError> {
        let name = self.fields.get(field).ok_or(EcsError::UnknownField)?;
        self.rows[row].set(name, v)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// Column of a component defined at run time. Values follow the field order.
pub(crate) struct DynColumn {
    pub(crate) fields: Vec<FieldDef>,
    pub(crate) rows: Vec<Vec<Value>>,
}

impl DynColumn {
    fn field_index(&self, field: &str) -> Option<usize> {
        self.fields.iter().position(|f| f.name == field)
    }

    pub(crate) fn redefine(&mut self, change: &Redefinition) {
        for row in &mut self.rows {
            change.apply(row);
        }
        self.fields = change.new.to_vec();
    }
}

impl Column for DynColumn {
    fn len(&self) -> usize {
        self.rows.len()
    }

    fn push_default(&mut self) {
        self.rows
            .push(self.fields.iter().map(|f| f.default.clone()).collect());
    }

    fn swap_remove(&mut self, row: usize) {
        self.rows.swap_remove(row);
    }

    fn move_to(&mut self, row: usize, dst: &mut dyn Column) {
        let dst = dst
            .as_any_mut()
            .downcast_mut::<Self>()
            .expect(COLUMN_MISMATCH);
        dst.rows.push(self.rows.swap_remove(row));
    }

    fn get(&self, row: usize, field: &str) -> Option<Value> {
        self.get_at(row, self.field_index(field)?)
    }

    fn set(&mut self, row: usize, field: &str, v: Value) -> Result<(), EcsError> {
        let i = self.field_index(field).ok_or(EcsError::UnknownField)?;
        self.set_at(row, i, v)
    }

    fn get_at(&self, row: usize, field: usize) -> Option<Value> {
        self.rows.get(row)?.get(field).cloned()
    }

    fn set_at(&mut self, row: usize, field: usize, v: Value) -> Result<(), EcsError> {
        let old = self.rows[row].get_mut(field);
        let old = old.ok_or(EcsError::UnknownField)?;
        if v.ty() != old.ty() {
            return Err(EcsError::TypeMismatch);
        }
        *old = v;
        Ok(())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// All entities that have exactly the components in `key`.
pub(crate) struct Archetype {
    /// Sorted; `columns` follows the same order.
    pub(crate) key: Vec<ComponentId>,
    pub(crate) columns: Vec<Box<dyn Column>>,
    pub(crate) entities: Vec<Entity>,
    /// The watched filters that these entities match, sorted.
    pub(crate) watches: Vec<WatchId>,
}

impl Archetype {
    pub(crate) fn has(&self, c: ComponentId) -> bool {
        self.key.binary_search(&c).is_ok()
    }

    pub(crate) fn column(&self, c: ComponentId) -> Option<&dyn Column> {
        let i = self.key.binary_search(&c).ok()?;
        Some(self.columns[i].as_ref())
    }

    pub(crate) fn column_mut(&mut self, c: ComponentId) -> Option<&mut dyn Column> {
        let i = self.key.binary_search(&c).ok()?;
        Some(self.columns[i].as_mut())
    }

    /// Drops `row`. Returns the entity that now occupies it, if any.
    pub(crate) fn remove_row(&mut self, row: usize) -> Option<Entity> {
        for column in &mut self.columns {
            column.swap_remove(row);
        }
        self.entities.swap_remove(row);
        self.entities.get(row).copied()
    }

    /// Moves `row` to the end of `dst`: shared components keep their data, new
    /// ones get defaults, the rest are dropped. Returns the entity that now
    /// occupies `row`, if any.
    pub(crate) fn move_row(&mut self, row: usize, dst: &mut Archetype) -> Option<Entity> {
        for (c, column) in self.key.iter().zip(&mut self.columns) {
            match dst.column_mut(*c) {
                Some(dst_column) => column.move_to(row, dst_column),
                None => column.swap_remove(row),
            }
        }
        for (c, column) in dst.key.iter().zip(&mut dst.columns) {
            if !self.has(*c) {
                column.push_default();
            }
        }
        dst.entities.push(self.entities.swap_remove(row));
        self.entities.get(row).copied()
    }
}
