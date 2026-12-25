mod common;

use common::{id, load, only_error, spawn};
use engine_core::{Entity, Schedule, Value, World};
use engine_script::{runtime_errors, RuntimeErrorKind, MAX_FRAME_STEPS, MAX_STEPS};

const DT: f64 = 1.0 / 60.0;

fn steps(w: &mut World, s: &mut Schedule, n: usize, dt: f64) {
    for _ in 0..n {
        s.step(w, dt);
    }
}

fn n(w: &World, e: Entity) -> Value {
    w.get_field(e, id(w, "A"), "n").unwrap()
}

#[test]
fn waits_do_not_drift() {
    let (mut w, mut s) =
        load("component A { n = 0 } fiber f for A { while true { A.n += 1 wait 0.5 } }");
    let e = spawn(&mut w, &["A"]);
    steps(&mut w, &mut s, 30, DT);
    assert_eq!(n(&w, e), Value::Int(1));
    steps(&mut w, &mut s, 1, DT);
    assert_eq!(n(&w, e), Value::Int(2));
    steps(&mut w, &mut s, 36_000 - 31, DT); // Ten minutes.
    assert_eq!(n(&w, e), Value::Int(1200));
}

#[test]
fn overshoot_shortens_the_next_wait() {
    let (mut w, mut s) =
        load("component A { n = 0 } fiber f for A { while true { A.n += 1 wait 0.1 } }");
    let e = spawn(&mut w, &["A"]);
    steps(&mut w, &mut s, 1001, 0.07); // 70 seconds.
    assert_eq!(n(&w, e), Value::Int(701));
}

#[test]
fn every_wait_takes_at_least_one_frame() {
    let (mut w, mut s) = load(
        "component A { n = 0 }
         fiber f for A { A.n = 1 wait 0.0 A.n = 2 wait -5.0 A.n = 3 wait until true A.n = 4 wait 0.0 / 0.0 A.n = 5 }",
    );
    let e = spawn(&mut w, &["A"]);
    for want in [1, 2, 3, 4, 5, 5] {
        s.step(&mut w, DT);
        assert_eq!(n(&w, e), Value::Int(want));
    }
}

#[test]
fn locals_survive_waits_and_until_is_reevaluated() {
    let (mut w, mut s) = load(
        "component A { n = 7 } component Go {}
         fiber f for A { let old = A.n A.n = 0 wait until has Go A.n = old + 1 }",
    );
    let e = spawn(&mut w, &["A"]);
    steps(&mut w, &mut s, 5, DT);
    assert_eq!(n(&w, e), Value::Int(0));
    w.add(e, id(&w, "Go")).unwrap();
    s.step(&mut w, DT);
    assert_eq!(n(&w, e), Value::Int(8));
}

#[test]
fn leaving_the_filter_cancels_and_reentering_restarts() {
    let (mut w, mut s) = load(
        "component A { n = 0 } component Stun {}
         fiber f for A without Stun { A.n += 1 wait 0.0 A.n += 10 wait 100.0 }",
    );
    let e = spawn(&mut w, &["A"]);
    let stun = id(&w, "Stun");
    s.step(&mut w, DT);
    w.add(e, stun).unwrap();
    steps(&mut w, &mut s, 3, DT);
    assert_eq!(n(&w, e), Value::Int(1));
    w.remove(e, stun).unwrap();
    steps(&mut w, &mut s, 2, DT);
    assert_eq!(n(&w, e), Value::Int(12));
}

#[test]
fn a_reused_slot_starts_its_own_fiber() {
    let (mut w, mut s) =
        load("component A { n = 0 } fiber f for A { A.n += 1 wait 0.0 A.n += 10 }");
    let old = spawn(&mut w, &["A"]);
    s.step(&mut w, DT);
    w.despawn(old).unwrap();
    let new = spawn(&mut w, &["A"]);
    assert_eq!(old.index, new.index);
    s.step(&mut w, DT);
    assert_eq!(n(&w, new), Value::Int(1));
}

#[test]
fn a_loop_without_wait_is_stopped_once() {
    let (mut w, mut s) = load("component A { n = 0 } fiber f for A { while true { } }");
    spawn(&mut w, &["A"]);
    steps(&mut w, &mut s, 5, DT);
    assert_eq!(
        only_error(&w),
        ("f".into(), RuntimeErrorKind::TooManySteps, 1)
    );
}

#[test]
fn a_failed_fiber_does_not_restart() {
    let (mut w, mut s) =
        load("component A { n = 0 } fiber f for A { A.n += 1 wait 0.0 A.n = 1 / 0 }");
    let e = spawn(&mut w, &["A"]);
    steps(&mut w, &mut s, 5, DT);
    assert_eq!(n(&w, e), Value::Int(1));
    assert_eq!(
        only_error(&w),
        ("f".into(), RuntimeErrorKind::DivisionByZero, 1)
    );
}

#[test]
fn many_endless_loops_cannot_freeze_a_frame() {
    let (mut w, mut s) = load("component A {} fiber f for A { while true { } }");
    for _ in 0..1_000 {
        spawn(&mut w, &["A"]);
    }
    s.step(&mut w, DT);
    let kinds: Vec<_> = runtime_errors(&w)
        .iter()
        .map(|e| (e.kind, e.count))
        .collect();
    let stopped = (MAX_FRAME_STEPS / MAX_STEPS) as u64;
    assert_eq!(kinds[1], (RuntimeErrorKind::TooManyFrameSteps, 1));
    assert_eq!(kinds[0].0, RuntimeErrorKind::TooManySteps);
    assert!(kinds[0].1 <= stopped);
}

#[test]
fn long_expressions_cost_more_steps() {
    let (mut w, mut s) = load(&format!(
        "component A {{ n = 0, m = 0 }} fiber f for A {{ while true {{ A.n += 1 A.m = 1{} }} }}",
        " + 1".repeat(50)
    ));
    let e = spawn(&mut w, &["A"]);
    s.step(&mut w, DT);
    let Value::Int(n) = n(&w, e) else { panic!() };
    assert!(n > 0 && n < MAX_STEPS as i64 / 50, "{n}");
}

#[test]
fn waits_go_on_while_the_frame_limit_is_hit() {
    let (mut w, mut s) = load(
        "component A { n = 0, run = false }
         fiber f for A { if A.run { while true { } } wait 0.5 A.n = 1 }",
    );
    let busy: Vec<_> = (0..600).map(|_| w.spawn()).collect();
    let waiting = spawn(&mut w, &["A"]);
    s.step(&mut w, 0.1);
    let a = id(&w, "A");
    for e in busy {
        w.add(e, a).unwrap();
        w.set_field(e, a, "run", Value::Bool(true)).unwrap();
    }
    steps(&mut w, &mut s, 4, 0.1);
    assert!(runtime_errors(&w)
        .iter()
        .any(|e| e.kind == RuntimeErrorKind::TooManyFrameSteps));
    assert_eq!(n(&w, waiting), Value::Int(0));
    s.step(&mut w, 0.1);
    assert_eq!(n(&w, waiting), Value::Int(1));
}

#[test]
fn long_waits_end_on_time() {
    let (mut w, mut s) = load("component A { n = 0 } fiber f for A { wait 3600.0 A.n = 1 }");
    let e = spawn(&mut w, &["A"]);
    steps(&mut w, &mut s, 108_000, 1.0 / 30.0);
    assert_eq!(n(&w, e), Value::Int(0));
    s.step(&mut w, 1.0 / 30.0);
    assert_eq!(n(&w, e), Value::Int(1));
}

#[test]
fn an_infinite_wait_never_ends() {
    let (mut w, mut s) = load("component A { n = 0 } fiber f for A { wait 1.0 / 0.0 A.n = 1 }");
    let e = spawn(&mut w, &["A"]);
    steps(&mut w, &mut s, 10, 1e6);
    assert_eq!(n(&w, e), Value::Int(0));
}
