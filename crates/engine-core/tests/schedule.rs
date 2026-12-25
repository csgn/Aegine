mod common;

use common::{Position, Velocity};
use engine_core::{Commands, ComponentId, Event, Schedule, System, Value, World};

#[test]
fn commands_on_despawned_entity_are_ignored() {
    let mut w = World::new();
    let pos = w.registry.register::<Position>().unwrap();
    let vel = w.registry.register::<Velocity>().unwrap();
    let (e, other) = (w.spawn(), w.spawn());
    let mut c = Commands::default();
    c.despawn(e);
    c.add(e, pos);
    c.remove(e, pos);
    c.despawn(e);
    c.remove(other, vel);
    c.add(other, pos);
    c.apply(&mut w);
    assert!(!w.is_alive(e));
    assert!(w.has(other, pos));
}

#[test]
fn commands_are_applied_once() {
    let mut w = World::new();
    let pos = w.registry.register::<Position>().unwrap();
    let e = w.spawn();
    let mut c = Commands::default();
    c.add(e, pos);
    c.apply(&mut w);
    w.remove(e, pos).unwrap();
    c.apply(&mut w);
    assert!(!w.has(e, pos));
}

fn movement(w: &mut World, _: &mut Commands, dt: f64) {
    let pos = w.registry.id("Position").unwrap();
    let vel = w.registry.id("Velocity").unwrap();
    for e in w.query(&[pos, vel], &[]) {
        let v = w.get::<Velocity>(e).unwrap().x;
        w.get_mut::<Position>(e).unwrap().x += v * dt;
    }
}

#[test]
fn movement_is_deterministic() {
    let run = || {
        let mut w = World::new();
        let pos = w.registry.register::<Position>().unwrap();
        let vel = w.registry.register::<Velocity>().unwrap();
        let e = w.spawn();
        w.add(e, pos).unwrap();
        w.add(e, vel).unwrap();
        w.set_field(e, vel, "x", Value::Float(60.0)).unwrap();
        let mut s = Schedule::default();
        s.add("movement", movement);
        for _ in 0..60 {
            s.step(&mut w, 1.0 / 60.0);
        }
        w.get::<Position>(e).unwrap().x
    };
    let x = run();
    assert_eq!(x.to_bits(), run().to_bits());
    assert!((x - 60.0).abs() < 1e-9);
}

#[test]
fn step_swaps_events_then_applies_commands_after_each_system() {
    fn first(w: &mut World, c: &mut Commands, _: f64) {
        let pos = w.registry.id("Position").unwrap();
        for e in w.query(&[], &[pos]) {
            c.add(e, pos);
        }
        w.emit(Event {
            name: "ran".into(),
            args: vec![],
            source: None,
        });
    }
    // Sees the component `first` queued, and only last frame's events.
    fn second(w: &mut World, _: &mut Commands, _: f64) {
        let pos = w.registry.id("Position").unwrap();
        let seen = (w.query(&[pos], &[]).len(), w.events("ran").len());
        w.resource_mut::<Vec<(usize, usize)>>().unwrap().push(seen);
    }
    let mut w = World::new();
    w.registry.register::<Position>().unwrap();
    w.spawn();
    w.insert_resource(Vec::<(usize, usize)>::new());
    let mut s = Schedule::default();
    s.add("first", first);
    s.add("second", second);
    assert_eq!(s.names().collect::<Vec<_>>(), ["first", "second"]);
    s.step(&mut w, 0.1);
    s.step(&mut w, 0.1);
    assert_eq!(
        w.resource::<Vec<(usize, usize)>>().unwrap(),
        &[(1, 0), (1, 1)]
    );
}

#[test]
#[should_panic(expected = "component id is not registered")]
fn command_with_unregistered_component_is_not_hidden() {
    let mut w = World::new();
    let e = w.spawn();
    let mut c = Commands::default();
    c.add(e, ComponentId(99));
    c.apply(&mut w);
}

#[test]
fn closure_systems_keep_their_state() {
    let mut w = World::new();
    w.insert_resource(0_i32);
    let mut calls = 0;
    let mut s = Schedule::default();
    s.add("count", move |w: &mut World, _: &mut Commands, _: f64| {
        calls += 1;
        *w.resource_mut::<i32>().unwrap() = calls;
    });
    s.step(&mut w, 0.1);
    s.step(&mut w, 0.1);
    assert_eq!(w.resource::<i32>(), Some(&2));
}

#[test]
fn spawn_and_add_with_set_fields() {
    let mut w = World::new();
    let pos = w.registry.register::<Position>().unwrap();
    let vel = w.registry.register::<Velocity>().unwrap();
    let e = w.spawn();
    let x = |v| vec![("x".to_string(), Value::Float(v))];
    let mut c = Commands::default();
    c.add_with(e, pos, x(1.0));
    c.spawn(vec![(pos, x(2.0)), (vel, vec![])]);
    assert_eq!((c.pending_spawns(), w.entity_count()), (1, 1));
    c.apply(&mut w);
    assert_eq!((c.pending_spawns(), w.entity_count()), (0, 2));
    assert_eq!(w.get_field(e, pos, "x"), Ok(Value::Float(1.0)));
    let new = w.query(&[pos, vel], &[]);
    assert_eq!(new.len(), 1);
    assert_eq!(w.get_field(new[0], pos, "x"), Ok(Value::Float(2.0)));
}

#[test]
fn add_with_overwrites_only_given_fields_and_ignores_the_dead() {
    let mut w = World::new();
    let pos = w.registry.register::<Position>().unwrap();
    let (a, b) = (w.spawn(), w.spawn());
    w.add(a, pos).unwrap();
    w.set_field(a, pos, "x", Value::Float(5.0)).unwrap();
    let mut c = Commands::default();
    c.add_with(a, pos, vec![]);
    c.despawn(b);
    c.add_with(b, pos, vec![("x".into(), Value::Float(1.0))]);
    c.apply(&mut w);
    assert_eq!(w.get_field(a, pos, "x"), Ok(Value::Float(5.0)));
    assert_eq!(w.entity_count(), 1);
}

#[test]
fn step_with_reports_each_system_after_its_commands() {
    let (mut w, mut s) = (World::new(), Schedule::default());
    s.add("one", |_, c, _| c.spawn(Vec::new()));
    s.add("two", |_, c, _| c.spawn(Vec::new()));
    let mut seen = Vec::new();
    s.step_with(&mut w, 0.1, |name, w| {
        seen.push((name.to_owned(), w.entity_count()));
    });
    assert_eq!(seen, [("one".into(), 1), ("two".into(), 2)]);
}

#[test]
fn a_group_is_replaced_in_place() {
    let nothing = |name: &str| {
        (
            name.to_owned(),
            Box::new(|_: &mut World, _: &mut Commands, _: f64| {}) as System,
        )
    };
    let mut s = Schedule::default();
    s.add("first", |_, _, _| {});
    s.set_group("g", vec![nothing("a"), nothing("b")]);
    s.add("last", |_, _, _| {});
    let names = |s: &Schedule| s.names().map(str::to_owned).collect::<Vec<_>>();
    assert_eq!(names(&s), ["first", "a", "b", "last"]);
    s.set_group("g", Vec::new());
    assert_eq!(names(&s), ["first", "last"]);
    s.set_group("g", vec![nothing("c")]);
    assert_eq!(names(&s), ["first", "c", "last"]);
}
