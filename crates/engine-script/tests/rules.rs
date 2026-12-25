mod common;

use common::{id, load, spawn};
use engine_core::{Schedule, Value, World};
use engine_script::{compile, runtime_errors, RuntimeErrorKind};

#[test]
fn movement_rule_respects_filters_and_dt() {
    let (mut w, mut s) = load(
        "component P { x = 0.0 } component V { x = 60.0 } component Dead {}
         rule movement for P, V without Dead { P.x += V.x * dt }",
    );
    let (a, b) = (
        spawn(&mut w, &["P", "V"]),
        spawn(&mut w, &["P", "V", "Dead"]),
    );
    s.step(&mut w, 0.5);
    assert_eq!(w.get_field(a, id(&w, "P"), "x"), Ok(Value::Float(30.0)));
    assert_eq!(w.get_field(b, id(&w, "P"), "x"), Ok(Value::Float(0.0)));
    assert_eq!(s.names().collect::<Vec<_>>(), ["movement"]);
}

#[test]
fn structural_changes_apply_after_the_rule() {
    let (mut w, mut s) = load(
        "component A { n = 0 } component B {} component C {}
         rule one for A { add B remove C if has B { A.n = -1 } else { A.n = 1 } }
         rule two for A, B without C { A.n += 10 }",
    );
    let e = spawn(&mut w, &["A", "C"]);
    s.step(&mut w, 0.1);
    assert_eq!(w.get_field(e, id(&w, "A"), "n"), Ok(Value::Int(11)));
    assert!(w.has(e, id(&w, "B")) && !w.has(e, id(&w, "C")));
}

#[test]
fn despawn_does_not_stop_the_body() {
    let (mut w, mut s) = load(
        "component A { n = 0 } component Log {}
         rule r for A { despawn add Log A.n = 1 / A.n }",
    );
    let e = spawn(&mut w, &["A"]);
    s.step(&mut w, 0.1);
    assert!(!w.is_alive(e));
    assert_eq!(runtime_errors(&w).len(), 1); // `despawn` sonrasındaki deyim çalıştı
}

#[test]
fn and_or_short_circuit() {
    let (mut w, mut s) = load(
        "component A { n = 0, ok = false }
         rule r for A { A.ok = A.n == 0 or 1 / A.n > 0 if A.n != 0 and 1 / A.n > 0 { A.ok = false } }",
    );
    let e = spawn(&mut w, &["A"]);
    s.step(&mut w, 0.1);
    assert_eq!(w.get_field(e, id(&w, "A"), "ok"), Ok(Value::Bool(true)));
    assert!(runtime_errors(&w).is_empty());
}

#[test]
fn runtime_error_stops_only_that_entity() {
    let (mut w, mut s) = load(
        "component A { d = 0, out = 0 }
         rule r for A { A.out = 1 A.out = 10 / A.d A.out += 1 }",
    );
    let (bad, good) = (spawn(&mut w, &["A"]), spawn(&mut w, &["A"]));
    let a = id(&w, "A");
    w.set_field(good, a, "d", Value::Int(2)).unwrap();
    s.step(&mut w, 0.1);
    s.step(&mut w, 0.1);
    assert_eq!(w.get_field(bad, a, "out"), Ok(Value::Int(1)));
    assert_eq!(w.get_field(good, a, "out"), Ok(Value::Int(6)));
    let [e] = runtime_errors(&w) else { panic!() };
    assert_eq!(
        (e.rule.as_str(), e.kind, e.entity, e.count),
        ("r", RuntimeErrorKind::DivisionByZero, Some(bad), 2)
    );
}

#[test]
fn int_overflow_is_an_error() {
    for expr in [
        "A.max + 1",
        "-A.max - 2",
        "A.max * 2",
        "(-A.max - 1) / -1",
        "(-A.max - 1) % -1",
        "-(-A.max - 1)",
    ] {
        let (mut w, mut s) = load(&format!(
            "component A {{ max = 9223372036854775807, out = 7 }} rule r for A {{ A.out = {expr} }}"
        ));
        let e = spawn(&mut w, &["A"]);
        s.step(&mut w, 0.1);
        assert_eq!(
            w.get_field(e, id(&w, "A"), "out"),
            Ok(Value::Int(7)),
            "{expr}"
        );
        assert_eq!(
            runtime_errors(&w)[0].kind,
            RuntimeErrorKind::IntOverflow,
            "{expr}"
        );
    }
}

#[test]
fn failed_compile_leaves_the_world_unchanged() {
    let mut w = World::new();
    let errors = compile("component A { x = 0.0 } rule r for A { A.x = 1 }", &mut w)
        .err()
        .unwrap();
    assert_eq!(
        errors[0].to_string(),
        "1:46: expected Float, found Int; write 1.0"
    );
    assert_eq!(w.registry.id("A"), None);
    assert!(compile("component A { x = 0.0 } rule r for A { A.x = 1.0 }", &mut w).is_ok());
}

#[test]
fn scripts_drive_rust_components() {
    #[derive(engine_core::Reflect, Default)]
    struct Health {
        value: i64,
    }
    let (mut w, mut s) = (World::new(), Schedule::default());
    w.registry.register::<Health>().unwrap();
    compile("rule heal for Health { Health.value += 5 }", &mut w)
        .unwrap()
        .install(&mut s);
    let e = spawn(&mut w, &["Health"]);
    s.step(&mut w, 0.1);
    assert_eq!(w.get::<Health>(e).unwrap().value, 5);
}
