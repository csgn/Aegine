mod common;

use common::{health_schema, tag_schema, Position};
use engine_core::{EcsError, Registry, Value};

#[test]
fn duplicate_name_is_rejected() {
    let mut r = Registry::default();
    let id = r.register_dynamic(health_schema()).unwrap();
    assert_eq!(
        r.register_dynamic(health_schema()),
        Err(EcsError::DuplicateComponent)
    );
    assert_eq!(r.id("Health"), Some(id));
}

#[test]
fn typed_and_dynamic_components_share_one_namespace() {
    let mut r = Registry::default();
    r.register::<Position>().unwrap();
    assert_eq!(
        r.register_dynamic(tag_schema("Position")),
        Err(EcsError::DuplicateComponent)
    );
    assert_eq!(r.register::<Position>(), Err(EcsError::DuplicateComponent));
}

#[test]
fn dynamic_column_keeps_value_on_bad_write() {
    let mut r = Registry::default();
    let id = r.register_dynamic(health_schema()).unwrap();
    let mut c = r.new_column(id);
    c.push_default();
    assert_eq!(
        c.set(0, "value", Value::Str("full".into())),
        Err(EcsError::TypeMismatch)
    );
    assert_eq!(c.set(0, "nope", Value::Int(1)), Err(EcsError::UnknownField));
    assert_eq!(c.get(0, "value"), Some(Value::Int(100)));
    c.set(0, "value", Value::Int(7)).unwrap();
    assert_eq!(c.get(0, "value"), Some(Value::Int(7)));
}

#[test]
fn columns_swap_remove_and_move_rows() {
    let mut r = Registry::default();
    let typed = r.register::<Position>().unwrap();
    let dynamic = r
        .register_dynamic(engine_core::Schema {
            name: "Mark".into(),
            fields: vec![engine_core::FieldDef {
                name: "x".into(),
                default: Value::Float(0.0),
            }],
        })
        .unwrap();
    for id in [typed, dynamic] {
        let (mut a, mut b) = (r.new_column(id), r.new_column(id));
        for (row, x) in [1.0, 2.0, 3.0].into_iter().enumerate() {
            a.push_default();
            a.set(row, "x", Value::Float(x)).unwrap();
        }
        a.move_to(0, b.as_mut());
        assert_eq!((a.len(), b.len()), (2, 1));
        assert_eq!(b.get(0, "x"), Some(Value::Float(1.0)));
        assert_eq!(a.get(0, "x"), Some(Value::Float(3.0)));
        a.swap_remove(0);
        assert_eq!(a.len(), 1);
        assert_eq!(a.get(0, "x"), Some(Value::Float(2.0)));
    }
}

#[test]
fn duplicate_field_is_rejected_and_registers_nothing() {
    let mut r = Registry::default();
    let mut s = health_schema();
    s.fields.push(s.fields[0].clone());
    assert_eq!(r.register_dynamic(s), Err(EcsError::DuplicateField));
    assert_eq!(r.id("Health"), None);
    r.register_dynamic(health_schema()).unwrap();
}
