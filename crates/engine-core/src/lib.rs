//! Headless, single-threaded, deterministic ECS core.

mod entity;
mod value;

pub use entity::{Entities, Entity};
pub use value::{EcsError, FieldDef, FieldType, Reflect, Schema, Value};
