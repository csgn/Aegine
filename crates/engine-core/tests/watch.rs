use engine_core::{ComponentId, FieldDef, Left, Schema, Value, World};

fn field(name: &str, default: Value) -> FieldDef {
    FieldDef {
        name: name.into(),
        default,
    }
}

/// A world with the components `A { n = 0, m = 5 }` and `B {}`.
fn world() -> (World, ComponentId, ComponentId) {
    let mut w = World::new();
    let mut register = |name: &str, fields| {
        let name = name.into();
        let schema = Schema { name, fields };
        w.registry.register_dynamic(schema).unwrap()
    };
    let fields = vec![field("n", Value::Int(0)), field("m", Value::Int(5))];
    let (a, b) = (register("A", fields), register("B", Vec::new()));
    (w, a, b)
}

fn spawn(w: &mut World, c: ComponentId) -> engine_core::Entity {
    let e = w.spawn();
    w.add(e, c).unwrap();
    e
}

/// Whether the first component was lost, and its values.
fn first(left: &Left) -> (bool, &[Value]) {
    (left.components[0].lost, &left.components[0].values)
}

#[test]
fn existing_entities_count_as_entered() {
    let (mut w, a, _) = world();
    let (e, f) = (spawn(&mut w, a), spawn(&mut w, a));
    let id = w.watch(&[a], &[], false);
    assert_eq!(w.take_entered(id), [e, f]);
    assert_eq!(w.take_entered(id), []);
    assert!(w.pop_left(id).is_none());
}

#[test]
fn leaving_keeps_the_last_values() {
    type Leave = fn(&mut World, engine_core::Entity, ComponentId, ComponentId);
    let ways: [(Leave, bool); 3] = [
        (|w, e, a, _| w.remove(e, a).unwrap(), true),
        (|w, e, _, _| w.despawn(e).unwrap(), true),
        (|w, e, _, b| w.add(e, b).unwrap(), false),
    ];
    for (leave, lost) in ways {
        let (mut w, a, b) = world();
        let id = w.watch(&[a], &[b], true);
        let plain = w.watch(&[a], &[b], false);
        let e = spawn(&mut w, a);
        w.set_field(e, a, "n", Value::Int(7)).unwrap();
        assert_eq!(w.take_entered(id), [e]);
        assert_eq!(w.take_entered(plain), [e]);
        leave(&mut w, e, a, b);
        let left = w.pop_left(id).unwrap();
        assert_eq!(left.entity, e);
        assert_eq!(first(&left), (lost, &[Value::Int(7), Value::Int(5)][..]));
        assert!(w.pop_left(id).is_none());
        assert!(w.pop_left(plain).unwrap().components.is_empty());
    }
}

#[test]
fn entities_that_only_pass_through_leave_no_trace() {
    let (mut w, a, b) = world();
    let id = w.watch(&[a], &[b], true);
    let seen = spawn(&mut w, a);
    w.take_entered(id);
    let short = spawn(&mut w, a);
    w.despawn(short).unwrap();
    // Matches only until it gets its second component.
    let both = spawn(&mut w, a);
    w.add(both, b).unwrap();
    w.remove(seen, a).unwrap();
    w.add(seen, a).unwrap();
    assert_eq!(w.take_entered(id), []);
    assert!(w.pop_left(id).is_none());
}

#[test]
fn a_reused_slot_is_a_different_entity() {
    let (mut w, a, _) = world();
    let id = w.watch(&[a], &[], true);
    let old = spawn(&mut w, a);
    w.set_field(old, a, "n", Value::Int(1)).unwrap();
    w.take_entered(id);
    w.despawn(old).unwrap();
    let new = spawn(&mut w, a);
    w.set_field(new, a, "n", Value::Int(2)).unwrap();
    assert_eq!(new.index, old.index);
    let left = w.pop_left(id).unwrap();
    assert_eq!((left.entity, &first(&left).1[0]), (old, &Value::Int(1)));
    assert_eq!(w.take_entered(id), [new]);
}

#[test]
fn archetypes_created_later_are_watched() {
    let (mut w, a, b) = world();
    let id = w.watch(&[a], &[b], true);
    let others: Vec<_> = (0..8)
        .map(|i| {
            let name = format!("C{i}");
            let fields = Vec::new();
            let schema = Schema { name, fields };
            w.registry.register_dynamic(schema).unwrap()
        })
        .collect();
    let e = spawn(&mut w, a);
    assert_eq!(w.take_entered(id), [e]);
    // Visits every combination, so that unused archetypes are freed.
    for i in 1..256_u32 {
        let c = others[i.trailing_zeros() as usize];
        if w.has(e, c) {
            w.remove(e, c).unwrap();
        } else {
            w.add(e, c).unwrap();
        }
        let f = spawn(&mut w, c);
        w.add(f, a).unwrap();
        assert_eq!(w.take_entered(id), [f]);
        w.despawn(f).unwrap();
        assert_eq!(w.pop_left(id).unwrap().entity, f);
    }
    assert!(w.pop_left(id).is_none());
}

#[test]
fn unwatch_and_forget() {
    let (mut w, a, _) = world();
    let gone = w.watch(&[a], &[], true);
    w.unwatch(gone);
    let (ends, fibers) = (w.watch(&[a], &[], true), w.watch(&[a], &[], false));
    assert_ne!(gone, ends);
    let e = spawn(&mut w, a);
    assert_eq!(w.take_entered(gone), []);
    for id in [ends, fibers] {
        assert_eq!(w.take_entered(id), [e]);
    }
    w.despawn(e).unwrap();
    assert!(w.pop_left(gone).is_none());
    w.forget_ended();
    assert!(w.pop_left(ends).is_none());
    assert_eq!(w.pop_left(fibers).unwrap().entity, e);
}

#[test]
fn redefining_updates_values_that_wait() {
    let (mut w, a, _) = world();
    let id = w.watch(&[a], &[], true);
    let e = spawn(&mut w, a);
    w.set_field(e, a, "n", Value::Int(7)).unwrap();
    w.take_entered(id);
    w.remove(e, a).unwrap();
    let fields = vec![
        field("extra", Value::Bool(true)),
        field("m", Value::Int(6)),
        field("n", Value::Int(0)),
    ];
    w.redefine(a, fields).unwrap();
    let left = w.pop_left(id).unwrap();
    let want = [Value::Bool(true), Value::Int(6), Value::Int(7)];
    assert_eq!(first(&left).1, want);
}
