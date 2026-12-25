use std::fmt;

use crate::entity::Entity;

/// A dynamically typed field value.
#[derive(Clone, PartialEq, Debug)]
pub enum Value {
    Float(f64),
    Int(i64),
    Bool(bool),
    Str(String),
    /// A reference to an entity, which may have died since, or to none.
    Entity(Option<Entity>),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FieldType {
    Float,
    Int,
    Bool,
    Str,
    Entity,
}

impl Value {
    pub fn ty(&self) -> FieldType {
        match self {
            Value::Float(_) => FieldType::Float,
            Value::Int(_) => FieldType::Int,
            Value::Bool(_) => FieldType::Bool,
            Value::Str(_) => FieldType::Str,
            Value::Entity(_) => FieldType::Entity,
        }
    }
}

/// A field's name and default. The default also fixes the field's type.
#[derive(Clone, PartialEq, Debug)]
pub struct FieldDef {
    pub name: String,
    pub default: Value,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Schema {
    pub name: String,
    pub fields: Vec<FieldDef>,
}

/// Field access by name. A failed `set` must leave the value unchanged.
pub trait Reflect: 'static {
    fn schema() -> Schema;
    fn get(&self, field: &str) -> Option<Value>;
    fn set(&mut self, field: &str, v: Value) -> Result<(), EcsError>;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EcsError {
    DeadEntity,
    /// The entity does not have the component.
    MissingComponent,
    /// The id was not issued by this world's registry.
    UnknownComponent,
    UnknownField,
    TypeMismatch,
    DuplicateComponent,
    DuplicateField,
    /// The component is defined in Rust, so it cannot change at run time.
    NotDynamic,
}

impl fmt::Display for EcsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            EcsError::DeadEntity => "entity is dead",
            EcsError::MissingComponent => "entity does not have the component",
            EcsError::UnknownComponent => "component id is not registered",
            EcsError::UnknownField => "component has no such field",
            EcsError::TypeMismatch => "value has the wrong type for the field",
            EcsError::DuplicateComponent => "component name is already registered",
            EcsError::DuplicateField => "schema has two fields with the same name",
            EcsError::NotDynamic => "component is defined in Rust",
        })
    }
}

impl std::error::Error for EcsError {}
