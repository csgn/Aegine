use std::any::{Any, TypeId};
use std::collections::BTreeMap;

/// Global values, at most one per type.
#[derive(Default)]
pub(crate) struct Resources(BTreeMap<TypeId, Box<dyn Any>>);

impl Resources {
    pub(crate) fn insert<T: 'static>(&mut self, r: T) {
        self.0.insert(TypeId::of::<T>(), Box::new(r));
    }

    pub(crate) fn get<T: 'static>(&self) -> Option<&T> {
        self.0.get(&TypeId::of::<T>())?.downcast_ref()
    }

    pub(crate) fn get_mut<T: 'static>(&mut self) -> Option<&mut T> {
        self.0.get_mut(&TypeId::of::<T>())?.downcast_mut()
    }
}
