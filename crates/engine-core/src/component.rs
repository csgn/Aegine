use std::any::TypeId;
use std::collections::{BTreeMap, BTreeSet};

use crate::storage::{Column, DynColumn, TypedColumn};
use crate::value::{EcsError, FieldDef, Reflect, Schema};

/// Identifies a component within the `Registry` that issued it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct ComponentId(pub u32);

struct ComponentInfo {
    schema: Schema,
    new_column: fn(&Schema) -> Box<dyn Column>,
}

/// All known components, compiled and run-time defined, in one namespace.
#[derive(Default)]
pub struct Registry {
    components: Vec<ComponentInfo>,
    by_name: BTreeMap<String, ComponentId>,
    by_type: BTreeMap<TypeId, ComponentId>,
}

impl Registry {
    pub fn register<T: Reflect + Default>(&mut self) -> Result<ComponentId, EcsError> {
        let id = self.insert(T::schema(), |s| {
            Box::new(TypedColumn::<T> {
                fields: s.fields.iter().map(|f| f.name.clone()).collect(),
                rows: Vec::new(),
            })
        })?;
        self.by_type.insert(TypeId::of::<T>(), id);
        Ok(id)
    }

    pub fn register_dynamic(&mut self, s: Schema) -> Result<ComponentId, EcsError> {
        self.insert(s, |s| {
            Box::new(DynColumn {
                fields: s.fields.clone(),
                rows: Vec::new(),
            })
        })
    }

    fn insert(
        &mut self,
        schema: Schema,
        new_column: fn(&Schema) -> Box<dyn Column>,
    ) -> Result<ComponentId, EcsError> {
        if self.by_name.contains_key(&schema.name) {
            return Err(EcsError::DuplicateComponent);
        }
        check_fields(&schema.fields)?;
        let id = ComponentId(self.components.len() as u32);
        self.by_name.insert(schema.name.clone(), id);
        self.components.push(ComponentInfo { schema, new_column });
        Ok(id)
    }

    /// Replaces the fields of a component that was registered with
    /// `register_dynamic`, and returns the old ones. Its columns must be changed
    /// as well.
    pub(crate) fn redefine(
        &mut self,
        id: ComponentId,
        fields: Vec<FieldDef>,
    ) -> Result<Vec<FieldDef>, EcsError> {
        if self.by_type.values().any(|&typed| typed == id) {
            return Err(EcsError::NotDynamic);
        }
        let info = self.components.get_mut(id.0 as usize);
        let info = info.ok_or(EcsError::UnknownComponent)?;
        check_fields(&fields)?;
        Ok(std::mem::replace(&mut info.schema.fields, fields))
    }

    /// The schemas of all components, in the order they were registered.
    pub fn schemas(&self) -> impl Iterator<Item = &Schema> {
        self.components.iter().map(|info| &info.schema)
    }

    pub fn id(&self, name: &str) -> Option<ComponentId> {
        self.by_name.get(name).copied()
    }

    pub(crate) fn id_of<T: 'static>(&self) -> Option<ComponentId> {
        self.by_type.get(&TypeId::of::<T>()).copied()
    }

    pub(crate) fn contains(&self, id: ComponentId) -> bool {
        (id.0 as usize) < self.components.len()
    }

    /// Panics if `id` was not issued by this registry.
    pub fn schema(&self, id: ComponentId) -> &Schema {
        &self.components[id.0 as usize].schema
    }

    /// Panics if `id` was not issued by this registry.
    pub fn new_column(&self, id: ComponentId) -> Box<dyn Column> {
        let info = &self.components[id.0 as usize];
        (info.new_column)(&info.schema)
    }
}

fn check_fields(fields: &[FieldDef]) -> Result<(), EcsError> {
    let mut names = BTreeSet::new();
    if fields.iter().all(|f| names.insert(&f.name)) {
        Ok(())
    } else {
        Err(EcsError::DuplicateField)
    }
}
