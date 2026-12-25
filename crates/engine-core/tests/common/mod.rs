//! Components with hand-written `Reflect` impls, shared by the tests.
#![allow(dead_code)]

use engine_core::{EcsError, FieldDef, Reflect, Schema, Value};

macro_rules! float_component {
    ($name:ident { $field:ident }) => {
        #[derive(Default, Debug, PartialEq)]
        pub struct $name {
            pub $field: f64,
        }

        impl Reflect for $name {
            fn schema() -> Schema {
                Schema {
                    name: stringify!($name).into(),
                    fields: vec![FieldDef {
                        name: stringify!($field).into(),
                        default: Value::Float(0.0),
                    }],
                }
            }

            fn get(&self, field: &str) -> Option<Value> {
                (field == stringify!($field)).then_some(Value::Float(self.$field))
            }

            fn set(&mut self, field: &str, v: Value) -> Result<(), EcsError> {
                if field != stringify!($field) {
                    return Err(EcsError::UnknownField);
                }
                let Value::Float(v) = v else {
                    return Err(EcsError::TypeMismatch);
                };
                self.$field = v;
                Ok(())
            }
        }
    };
}

float_component!(Position { x });
float_component!(Velocity { x });

pub fn health_schema() -> Schema {
    Schema {
        name: "Health".into(),
        fields: vec![FieldDef {
            name: "value".into(),
            default: Value::Int(100),
        }],
    }
}

/// A component without fields.
pub fn tag_schema(name: &str) -> Schema {
    Schema {
        name: name.into(),
        fields: vec![],
    }
}
