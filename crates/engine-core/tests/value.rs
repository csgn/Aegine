use engine_core::{EcsError, FieldDef, FieldType, Reflect, Schema, Value};

struct Position {
    x: f64,
}

impl Reflect for Position {
    fn schema() -> Schema {
        Schema {
            name: "Position".into(),
            fields: vec![FieldDef {
                name: "x".into(),
                default: Value::Float(0.0),
            }],
        }
    }

    fn get(&self, field: &str) -> Option<Value> {
        (field == "x").then_some(Value::Float(self.x))
    }

    fn set(&mut self, field: &str, v: Value) -> Result<(), EcsError> {
        match (field, v) {
            ("x", Value::Float(x)) => {
                self.x = x;
                Ok(())
            }
            ("x", _) => Err(EcsError::TypeMismatch),
            _ => Err(EcsError::UnknownField),
        }
    }
}

#[test]
fn reflect_rejects_wrong_type_and_unknown_field() {
    let mut p = Position { x: 1.0 };
    assert_eq!(p.set("x", Value::Bool(true)), Err(EcsError::TypeMismatch));
    assert_eq!(p.set("y", Value::Float(2.0)), Err(EcsError::UnknownField));
    assert_eq!(p.get("x"), Some(Value::Float(1.0)));
}

#[test]
fn value_reports_its_type() {
    assert_eq!(Value::Float(1.0).ty(), FieldType::Float);
    assert_eq!(Value::Int(1).ty(), FieldType::Int);
    assert_eq!(Value::Bool(true).ty(), FieldType::Bool);
    assert_eq!(Value::Str("a".into()).ty(), FieldType::Str);
}
