//! Headless, single-threaded, deterministic ECS core.

mod component;
mod entity;
mod event;
mod resource;
mod storage;
mod value;
mod world;

pub use component::{ComponentId, Registry};
pub use entity::{Entities, Entity};
pub use event::Event;
pub use storage::Column;
pub use value::{EcsError, FieldDef, FieldType, Reflect, Schema, Value};
pub use world::World;
