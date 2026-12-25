mod common;

use common::{id, load, spawn};
use engine_core::{EcsError, FieldDef, Reflect, Schedule, Schema, Value, World};
use engine_script::{compile, runtime_errors, RuntimeErrorKind, MAX_ENTITIES};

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

/// Refuses negative values, which its schema cannot express.
#[derive(Default)]
struct Hp(i64);

impl Reflect for Hp {
    fn schema() -> Schema {
        Schema {
            name: "Hp".into(),
            fields: vec![FieldDef {
                name: "v".into(),
                default: Value::Int(0),
            }],
        }
    }

    fn get(&self, field: &str) -> Option<Value> {
        (field == "v").then_some(Value::Int(self.0))
    }

    fn set(&mut self, _: &str, v: Value) -> Result<(), EcsError> {
        match v {
            Value::Int(v) if v >= 0 => {
                self.0 = v;
                Ok(())
            }
            _ => Err(EcsError::TypeMismatch),
        }
    }
}

#[test]
fn values_refused_by_a_rust_component_are_reported() {
    let (mut w, mut s) = (World::new(), Schedule::default());
    w.registry.register::<Hp>().unwrap();
    let src = "component A {}
        rule r for A { add Hp { v = 5 } add Hp { v = -1 } spawn { Hp { v = -2 } } remove A }";
    compile(src, &mut w).unwrap().install(&mut s);
    let e = spawn(&mut w, &["A"]);
    s.step(&mut w, 0.1);
    assert_eq!(w.get::<Hp>(e).unwrap().0, 5);
    assert!(!w.has(e, id(&w, "A")));
    let errors: Vec<_> = runtime_errors(&w)
        .iter()
        .map(|e| (e.pos.column, e.kind))
        .collect();
    let refused = RuntimeErrorKind::Ecs(EcsError::TypeMismatch);
    assert_eq!(errors, [(41, refused), (59, refused)]);
}

#[test]
fn queued_commands_are_limited() {
    let (mut w, mut s) = load(&format!(
        "component A {{ s = \"\" }} fiber f for A {{ while true {{ add A {{ s = \"{}\" }} }} }}",
        "x".repeat(6_400)
    ));
    for _ in 0..20 {
        spawn(&mut w, &["A"]);
    }
    s.step(&mut w, 0.1);
    let kinds: Vec<_> = runtime_errors(&w).iter().map(|e| e.kind).collect();
    assert!(
        kinds.contains(&RuntimeErrorKind::TooManyCommands),
        "{kinds:?}"
    );
}

#[test]
fn long_strings_in_events_and_defaults_are_limited() {
    let long = "x".repeat(64_000);
    for body in ["emit e", "emit e to none", "spawn { B }", "add B"] {
        let (mut w, mut s) = load(&format!(
            "component A {{}} component B {{ s = \"{long}\" }} event e {{ s = \"{long}\" }}
             fiber f for A {{ while true {{ {body} }} }}"
        ));
        spawn(&mut w, &["A"]);
        s.step(&mut w, 0.1);
        let kinds: Vec<_> = runtime_errors(&w).iter().map(|e| e.kind).collect();
        assert_eq!(kinds, [RuntimeErrorKind::TooManyCommands], "{body}");
    }
}
