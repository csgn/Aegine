//! Headless, single-threaded, deterministic ECS core.

mod command;
mod component;
mod entity;
mod event;
mod resource;
mod schedule;
mod storage;
mod value;
mod world;

pub use command::Commands;
pub use component::{ComponentId, Registry};
pub use entity::{Entities, Entity};
pub use event::Event;
pub use schedule::{Schedule, System};
pub use storage::Column;
pub use value::{EcsError, FieldDef, FieldType, Reflect, Schema, Value};
pub use world::World;
