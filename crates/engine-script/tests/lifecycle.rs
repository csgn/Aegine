mod common;

use common::{id, load, only_error, spawn};
use engine_core::{Entity, Schedule, Value, World};
use engine_script::{compile, runtime_errors, RuntimeErrorKind, MAX_PENDING_ENDS};

const DT: f64 = 0.1;

fn get(w: &World, e: Entity, field: &str) -> Value {
    let (component, field) = field.split_once('.').unwrap();
    w.get_field(e, id(w, component), field).unwrap()
}

/// `field` of every entity that has the component.
fn all(w: &World, field: &str) -> Vec<Value> {
    let component = id(w, field.split_once('.').unwrap().0);
    let found = w.query(&[component], &[]);
    found.into_iter().map(|e| get(w, e, field)).collect()
}

fn steps(w: &mut World, s: &mut Schedule, n: usize) {
    for _ in 0..n {
        s.step(w, DT);
    }
}

/// How often `on end` ran, for scripts that keep count with `COUNT`.
const COUNT: &str = "
    component Count { n = 0 }
    event ended { by = 1 }
    on ended for Count { Count.n += event.by }
";

#[test]
fn removing_a_component_undoes_its_effect() {
    let (mut w, mut s) = load(
        "component Speed { value = 4.0 }
         behavior Slow { factor = 0.5 } for Speed {
             fiber run { Speed.value *= Slow.factor wait 3.0 remove Slow }
             on end { Speed.value /= Slow.factor }
         }",
    );
    let e = spawn(&mut w, &["Speed", "Slow"]);
    steps(&mut w, &mut s, 20);
    assert_eq!(get(&w, e, "Speed.value"), Value::Float(2.0));
    steps(&mut w, &mut s, 20);
    assert_eq!(get(&w, e, "Speed.value"), Value::Float(4.0));
    assert!(!w.has(e, id(&w, "Slow")));
    assert!(runtime_errors(&w).is_empty());
}

#[test]
fn the_last_position_survives_death() {
    let src = "component Position { x = 0.0 } component Enemy {} component Loot {} component Hit {}
               rule die for Hit { despawn }
               on end for Enemy, Position { spawn { Loot, Position { x = Position.x } } }";
    for by_script in [true, false] {
        let (mut w, mut s) = load(src);
        let e = spawn(&mut w, &["Enemy", "Position"]);
        steps(&mut w, &mut s, 1);
        let position = id(&w, "Position");
        w.set_field(e, position, "x", Value::Float(7.5)).unwrap();
        if by_script {
            let hit = id(&w, "Hit");
            w.add(e, hit).unwrap();
        } else {
            w.despawn(e).unwrap();
        }
        steps(&mut w, &mut s, 3);
        assert_eq!(w.query(&[id(&w, "Loot")], &[]).len(), 1);
        assert_eq!(all(&w, "Position.x"), [Value::Float(7.5)]);
        assert!(runtime_errors(&w).is_empty());
    }
}

#[test]
fn end_runs_in_the_same_or_the_next_frame() {
    let die = "rule die for A, Hit { despawn }";
    let end = "on end for A { spawn { Mark } }";
    for (rules, same_frame) in [([die, end], true), ([end, die], false)] {
        let decls = "component A {} component Hit {} component Mark {}";
        let (mut w, mut s) = load(&format!("{decls} {} {}", rules[0], rules[1]));
        let e = spawn(&mut w, &["A"]);
        steps(&mut w, &mut s, 1);
        let (hit, mark) = (id(&w, "Hit"), id(&w, "Mark"));
        w.add(e, hit).unwrap();
        steps(&mut w, &mut s, 1);
        assert_eq!(w.query(&[mark], &[]).len(), usize::from(same_frame));
        steps(&mut w, &mut s, 3);
        assert_eq!(w.query(&[mark], &[]).len(), 1);
    }
}

#[test]
fn adding_an_excluded_component_ends_the_match() {
    let (mut w, mut s) = load(
        "component A { n = 1 } component Dead {} component Mark { n = 0 }
         on end for A without Dead { A.n += 1 spawn { Mark { n = A.n } } }",
    );
    let e = spawn(&mut w, &["A"]);
    steps(&mut w, &mut s, 1);
    let dead = id(&w, "Dead");
    w.add(e, dead).unwrap();
    steps(&mut w, &mut s, 1);
    // The entity still has `A`, so this changed it.
    assert_eq!(get(&w, e, "A.n"), Value::Int(2));
    w.despawn(e).unwrap();
    steps(&mut w, &mut s, 2);
    assert_eq!(all(&w, "Mark.n"), [Value::Int(2)]);
}

#[test]
fn an_entity_that_dies_later_still_has_its_values() {
    let (mut w, mut s) = load(
        "component A { n = 1 } component B { n = 2 } component Mark { n = 0 }
         on end for A, B { B.n += 1 spawn { Mark { n = A.n * 10 + B.n } } }",
    );
    let e = spawn(&mut w, &["A", "B"]);
    steps(&mut w, &mut s, 1);
    let a = id(&w, "A");
    w.remove(e, a).unwrap();
    w.despawn(e).unwrap();
    steps(&mut w, &mut s, 1);
    assert_eq!(all(&w, "Mark.n"), [Value::Int(13)]);
    assert!(runtime_errors(&w).is_empty());
}

#[test]
fn writes_to_a_lost_component_are_dropped() {
    let (mut w, mut s) = load(
        "component A { n = 5 } component Out { n = 0 }
         on end for A, Out { A.n += 1 Out.n = A.n }",
    );
    let e = spawn(&mut w, &["A", "Out"]);
    steps(&mut w, &mut s, 1);
    let a = id(&w, "A");
    w.remove(e, a).unwrap();
    steps(&mut w, &mut s, 1);
    assert_eq!(get(&w, e, "Out.n"), Value::Int(6));
    assert!(!w.has(e, a));
    assert!(runtime_errors(&w).is_empty());
}

#[test]
fn has_tells_death_from_removal() {
    let (mut w, mut s) = load(
        "component A {} component Body {} component Mark { alive = false }
         on end for A, Body {
             if has Body { spawn { Mark { alive = true } } } else { spawn { Mark } }
             with self as me for Body { } else { emit ping to self }
             add Body despawn
         }
         event ping {}",
    );
    let (e, f) = (spawn(&mut w, &["A", "Body"]), spawn(&mut w, &["A", "Body"]));
    steps(&mut w, &mut s, 1);
    let a = id(&w, "A");
    w.remove(e, a).unwrap();
    w.despawn(f).unwrap();
    steps(&mut w, &mut s, 1);
    // The second one reuses the id of `e`.
    let want = [false, true].map(Value::Bool);
    assert_eq!(all(&w, "Mark.alive"), want);
    assert!(runtime_errors(&w).is_empty());
}

#[test]
fn an_entity_that_was_never_seen_does_not_end() {
    let (mut w, mut s) = load(
        "component A {} component B {} component Gun {} component Mark {}
         on end for A without B { spawn { Mark } }
         rule fire for Gun { spawn { A, B } spawn { A } }
         rule clean for A without B { despawn }",
    );
    spawn(&mut w, &["Gun"]);
    let e = spawn(&mut w, &["A"]);
    // Before the first frame of the rule.
    w.despawn(e).unwrap();
    steps(&mut w, &mut s, 5);
    assert!(w.query(&[id(&w, "Mark")], &[]).is_empty());
}

#[test]
fn end_cannot_loop_within_a_frame() {
    let src = format!(
        "{COUNT} component A {{ old = false }}
         on end for A {{ spawn {{ A }} broadcast ended }}
         rule age for A {{ if A.old {{ despawn }} A.old = true }}"
    );
    let (mut w, mut s) = load(&src);
    let count = spawn(&mut w, &["Count"]);
    spawn(&mut w, &["A"]);
    steps(&mut w, &mut s, 21);
    // Each one lives for two frames, and the event takes another one.
    assert_eq!(get(&w, count, "Count.n"), Value::Int(9));
}

#[test]
fn end_is_reserved() {
    let mut w = World::new();
    assert!(compile("component end {}", &mut w).is_err());
    assert!(compile("event end {}", &mut w).is_err());
    let src = "component A { end = 1 } on end for A { A.end += 1 }";
    assert!(compile(src, &mut w).is_ok());
    let errors = compile("on end for A { wait 1.0 }", &mut w).err().unwrap();
    let want = "1:16: 'wait' is only available in fibers";
    assert_eq!(errors[0].to_string(), want);
}

/// Runs `on end` with `body` for 1,000 entities that die at once, and returns
/// how often it ran, and the error.
fn overload(body: &str) -> (i64, RuntimeErrorKind) {
    let src = format!("{COUNT} component A {{ text = \"\" }} on end for A {{ {body} }}");
    let (mut w, mut s) = load(&src);
    let count = spawn(&mut w, &["Count"]);
    let entities: Vec<_> = (0..1_000).map(|_| spawn(&mut w, &["A"])).collect();
    steps(&mut w, &mut s, 1);
    for e in entities {
        w.despawn(e).unwrap();
    }
    steps(&mut w, &mut s, 20);
    let Value::Int(n) = get(&w, count, "Count.n") else {
        panic!()
    };
    (n, only_error(&w).1)
}

#[test]
fn too_many_steps_delay_ends_but_lose_none() {
    let body = "broadcast ended let i = 0";
    // About 9,000 steps for each entity.
    let work = "if true { let x = 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 + 1 } ".repeat(420);
    let (n, error) = overload(&format!("{body} {work}"));
    assert_eq!((n, error), (1_000, RuntimeErrorKind::TooManyFrameSteps));
}

#[test]
fn steps_only_count_if_an_end_is_left() {
    // The first entity does not use up the steps, but both together do.
    let src = "component A {} component N {}
               on end for A { each a for N { each b for N { let x = 1 + 1 + 1 + 1 + 1 + 1 } } }";
    let (mut w, mut s) = load(src);
    for _ in 0..350 {
        spawn(&mut w, &["N"]);
    }
    let ended = [(); 2].map(|_| spawn(&mut w, &["A"]));
    steps(&mut w, &mut s, 1);
    for e in ended {
        w.despawn(e).unwrap();
    }
    steps(&mut w, &mut s, 1);
    assert!(runtime_errors(&w).is_empty(), "{:?}", runtime_errors(&w));
}

#[test]
fn too_many_events_delay_ends() {
    let src = format!("{COUNT} component A {{}} on end for A {{ broadcast ended }}");
    let (mut w, mut s) = load(&src);
    let count = spawn(&mut w, &["Count"]);
    let entities: Vec<_> = (0..12_000).map(|_| spawn(&mut w, &["A"])).collect();
    steps(&mut w, &mut s, 1);
    for e in entities {
        w.despawn(e).unwrap();
    }
    steps(&mut w, &mut s, 4);
    assert_eq!(only_error(&w).1, RuntimeErrorKind::TooManyEvents);
    // Only the body that reached the limit is lost.
    assert_eq!(get(&w, count, "Count.n"), Value::Int(11_999));
}

#[test]
fn waiting_ends_are_limited() {
    let src = format!("{COUNT} component A {{}} on end for A {{ broadcast ended }}");
    let (mut w, mut s) = load(&src);
    let count = spawn(&mut w, &["Count"]);
    let n = MAX_PENDING_ENDS + 20_000;
    let entities: Vec<_> = (0..n).map(|_| spawn(&mut w, &["A"])).collect();
    steps(&mut w, &mut s, 1);
    for e in entities {
        w.despawn(e).unwrap();
    }
    steps(&mut w, &mut s, 14);
    let errors = runtime_errors(&w).iter().map(|e| (e.kind, e.count));
    // Each full frame handles 10,000, and one that fails.
    let want = [
        (RuntimeErrorKind::TooManyEvents, 10),
        (RuntimeErrorKind::TooManyEnds, 9_999),
    ];
    assert_eq!(errors.collect::<Vec<_>>(), want);
    let handled = n as i64 - 10 - 9_999;
    assert_eq!(get(&w, count, "Count.n"), Value::Int(handled));
}

#[test]
fn too_many_commands_delay_ends() {
    let text = "x".repeat(64 * 5_000);
    // Only the body that reaches the limit in each frame is lost.
    let (n, error) = overload(&format!(
        "spawn {{ A {{ text = \"{text}\" }} }} broadcast ended"
    ));
    assert_eq!(error, RuntimeErrorKind::TooManyCommands);
    assert!((990..1_000).contains(&n), "{n}");
}
