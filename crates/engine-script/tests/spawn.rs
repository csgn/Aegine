mod common;

use common::{id, load, spawn};
use engine_core::Value;
use engine_script::{runtime_errors, RuntimeErrorKind, MAX_ENTITIES};

#[test]
fn spawned_entities_get_values_from_the_spawner() {
    let (mut w, mut s) = load(
        "component Gun { x = 3.0 } component Bullet { x = 0.0, power = 2 } component Seen {}
         rule fire for Gun { spawn { Bullet { x = Gun.x + 1.0 } } despawn }
         rule see for Bullet { add Seen }",
    );
    spawn(&mut w, &["Gun"]);
    s.step(&mut w, 0.1);
    let (bullet, seen) = (id(&w, "Bullet"), id(&w, "Seen"));
    assert_eq!(w.entity_count(), 1);
    let e = w.query(&[bullet, seen], &[])[0]; // The later rule saw it in the same frame.
    assert_eq!(w.get_field(e, bullet, "x"), Ok(Value::Float(4.0)));
    assert_eq!(w.get_field(e, bullet, "power"), Ok(Value::Int(2)));
}

#[test]
fn add_with_fields_updates_an_existing_component() {
    let (mut w, mut s) =
        load("component A { n = 1, m = 1 } rule r for A { A.m = 5 add A { n = A.n + 1 } }");
    let e = spawn(&mut w, &["A"]);
    s.step(&mut w, 0.1);
    let a = id(&w, "A");
    assert_eq!(w.get_field(e, a, "n"), Ok(Value::Int(2)));
    assert_eq!(w.get_field(e, a, "m"), Ok(Value::Int(5)));
}

#[test]
fn runaway_spawning_is_limited() {
    let (mut w, mut s) = load("component A {} rule r for A { spawn { A } spawn { A } }");
    spawn(&mut w, &["A"]);
    for _ in 0..13 {
        s.step(&mut w, 0.1);
    }
    assert_eq!(w.entity_count(), MAX_ENTITIES);
    assert_eq!(
        runtime_errors(&w)[0].kind,
        RuntimeErrorKind::TooManyEntities
    );
}
