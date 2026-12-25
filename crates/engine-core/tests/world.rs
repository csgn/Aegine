mod common;

use common::{health_schema, Position, Velocity};
use engine_core::{ComponentId, EcsError, FieldDef, Schema, Value, World};

fn setup() -> (World, ComponentId, ComponentId) {
    let mut w = World::new();
    let pos = w.registry.register::<Position>().unwrap();
    let vel = w.registry.register::<Velocity>().unwrap();
    (w, pos, vel)
}

#[test]
fn add_keeps_existing_data() {
    let (mut w, pos, vel) = setup();
    let e = w.spawn();
    w.add(e, pos).unwrap();
    w.set_field(e, pos, "x", Value::Float(5.0)).unwrap();
    w.add(e, vel).unwrap();
    assert_eq!(w.get_field(e, pos, "x"), Ok(Value::Float(5.0)));
    assert_eq!(w.get_field(e, vel, "x"), Ok(Value::Float(0.0)));
}

#[test]
fn adding_twice_changes_nothing() {
    let (mut w, pos, _) = setup();
    let e = w.spawn();
    w.add(e, pos).unwrap();
    w.set_field(e, pos, "x", Value::Float(5.0)).unwrap();
    w.add(e, pos).unwrap();
    assert_eq!(w.get_field(e, pos, "x"), Ok(Value::Float(5.0)));
}

#[test]
fn despawn_middle_keeps_others() {
    let (mut w, pos, _) = setup();
    let es = [1.0, 2.0, 3.0].map(|x| {
        let e = w.spawn();
        w.add(e, pos).unwrap();
        w.set_field(e, pos, "x", Value::Float(x)).unwrap();
        e
    });
    w.despawn(es[1]).unwrap();
    assert!(!w.is_alive(es[1]));
    assert_eq!(w.get_field(es[0], pos, "x"), Ok(Value::Float(1.0)));
    assert_eq!(w.get_field(es[2], pos, "x"), Ok(Value::Float(3.0)));
}

#[test]
fn moving_first_entity_out_keeps_others() {
    let (mut w, pos, vel) = setup();
    let health = w.registry.register_dynamic(health_schema()).unwrap();
    let es = [1.0, 2.0, 3.0].map(|x| {
        let e = w.spawn();
        w.add(e, pos).unwrap();
        w.add(e, health).unwrap();
        w.set_field(e, pos, "x", Value::Float(x)).unwrap();
        w.set_field(e, health, "value", Value::Int(x as i64))
            .unwrap();
        e
    });
    w.add(es[0], vel).unwrap();
    w.remove(es[1], pos).unwrap();
    assert_eq!(w.get_field(es[0], pos, "x"), Ok(Value::Float(1.0)));
    assert_eq!(w.get_field(es[2], pos, "x"), Ok(Value::Float(3.0)));
    for (i, e) in es.into_iter().enumerate() {
        assert_eq!(
            w.get_field(e, health, "value"),
            Ok(Value::Int(i as i64 + 1))
        );
    }
}

#[test]
fn dead_entity_is_rejected() {
    let (mut w, pos, _) = setup();
    let old = w.spawn();
    w.add(old, pos).unwrap();
    w.despawn(old).unwrap();
    let new = w.spawn();
    w.add(new, pos).unwrap();
    assert_eq!(old.index, new.index);

    let dead = Err(EcsError::DeadEntity);
    assert_eq!(w.set_field(old, pos, "x", Value::Float(9.0)), dead);
    assert_eq!(w.add(old, pos), dead);
    assert_eq!(w.remove(old, pos), dead);
    assert_eq!(w.despawn(old), dead);
    assert_eq!(w.get_field(old, pos, "x"), Err(EcsError::DeadEntity));
    assert!(!w.has(old, pos));
    assert_eq!(w.get_field(new, pos, "x"), Ok(Value::Float(0.0)));
}

#[test]
fn remove_missing_component() {
    let (mut w, pos, vel) = setup();
    let e = w.spawn();
    w.add(e, pos).unwrap();
    assert_eq!(w.remove(e, vel), Err(EcsError::MissingComponent));
    assert!(w.has(e, pos));
    w.remove(e, pos).unwrap();
    assert!(!w.has(e, pos));
}

#[test]
fn field_errors_are_reported() {
    let (mut w, pos, vel) = setup();
    let e = w.spawn();
    w.add(e, pos).unwrap();
    assert_eq!(w.get_field(e, vel, "x"), Err(EcsError::MissingComponent));
    assert_eq!(w.get_field(e, pos, "nope"), Err(EcsError::UnknownField));
    assert_eq!(
        w.set_field(e, pos, "x", Value::Int(1)),
        Err(EcsError::TypeMismatch)
    );
}

#[test]
fn unregistered_component_is_an_error_not_a_panic() {
    let (mut w, ..) = setup();
    let e = w.spawn();
    let unknown = ComponentId(99);
    let err = Err(EcsError::UnknownComponent);
    assert_eq!(w.add(e, unknown), err);
    assert_eq!(w.remove(e, unknown), err);
    assert_eq!(w.set_field(e, unknown, "x", Value::Int(1)), err);
    assert_eq!(
        w.get_field(e, unknown, "x"),
        Err(EcsError::UnknownComponent)
    );
    assert!(!w.has(e, unknown));
}

#[test]
fn fields_can_be_accessed_by_index() {
    let mut w = World::new();
    let pos = w.registry.register::<Position>().unwrap();
    let health = w.registry.register_dynamic(health_schema()).unwrap();
    let e = w.spawn();
    for (c, value) in [(pos, Value::Float(2.0)), (health, Value::Int(7))] {
        assert_eq!(w.get_field_at(e, c, 0), Err(EcsError::MissingComponent));
        w.add(e, c).unwrap();
        w.set_field_at(e, c, 0, value.clone()).unwrap();
        assert_eq!(w.get_field_at(e, c, 0), Ok(value.clone()));
        let name = w.registry.schema(c).fields[0].name.clone();
        assert_eq!(w.get_field(e, c, &name), Ok(value.clone()));
        let wrong = Value::Str("s".into());
        let mismatch = Err(EcsError::TypeMismatch);
        assert_eq!(w.set_field_at(e, c, 0, wrong), mismatch);
        assert_eq!(w.get_field_at(e, c, 9), Err(EcsError::UnknownField));
        let unknown = Err(EcsError::UnknownField);
        assert_eq!(w.set_field_at(e, c, 9, value), unknown);
    }
}

fn field(name: &str, default: Value) -> FieldDef {
    FieldDef {
        name: name.into(),
        default,
    }
}

#[test]
fn redefining_a_component_keeps_what_still_fits() {
    let mut w = World::new();
    let fields = vec![
        field("kept", Value::Int(1)),
        field("gone", Value::Int(1)),
        field("retyped", Value::Int(1)),
        field("tuned", Value::Int(1)),
    ];
    let name = "C".into();
    let c = w.registry.register_dynamic(Schema { name, fields });
    let c = c.unwrap();
    let other = w.registry.register::<Position>().unwrap();
    let (a, b) = (w.spawn(), w.spawn());
    for e in [a, b] {
        w.add(e, c).unwrap();
    }
    // In another archetype.
    w.add(b, other).unwrap();
    w.set_field(b, c, "kept", Value::Int(7)).unwrap();
    w.set_field(b, c, "tuned", Value::Int(8)).unwrap();
    let new = vec![
        field("tuned", Value::Int(2)),
        field("added", Value::Bool(true)),
        field("retyped", Value::Float(0.5)),
        field("kept", Value::Int(1)),
    ];
    w.redefine(c, new).unwrap();
    let values = |w: &World, e| [0, 1, 2, 3].map(|i| w.get_field_at(e, c, i).unwrap());
    let (added, retyped) = (Value::Bool(true), Value::Float(0.5));
    // A value that was still the default follows the new default.
    let want = [Value::Int(2), added.clone(), retyped.clone(), Value::Int(1)];
    assert_eq!(values(&w, a), want);
    let want = [Value::Int(8), added, retyped, Value::Int(7)];
    assert_eq!(values(&w, b), want);
    assert_eq!(w.get_field(a, c, "gone"), Err(EcsError::UnknownField));
    let new = w.spawn();
    w.add(new, c).unwrap();
    assert_eq!(values(&w, new), values(&w, a));
}

#[test]
fn bad_redefinitions_change_nothing() {
    let mut w = World::new();
    let pos = w.registry.register::<Position>().unwrap();
    let health = w.registry.register_dynamic(health_schema()).unwrap();
    let twice = vec![field("a", Value::Int(1)), field("a", Value::Int(1))];
    assert_eq!(w.redefine(pos, Vec::new()), Err(EcsError::NotDynamic));
    assert_eq!(w.redefine(health, twice), Err(EcsError::DuplicateField));
    let unknown = w.redefine(ComponentId(9), Vec::new());
    assert_eq!(unknown, Err(EcsError::UnknownComponent));
    assert_eq!(w.registry.schema(health), &health_schema());
}
