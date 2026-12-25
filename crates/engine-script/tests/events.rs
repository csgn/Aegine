mod common;

use common::{id, load, spawn};
use engine_core::{Entity, Event, Value, World};
use engine_script::{runtime_errors, RuntimeErrorKind, MAX_PENDING_EVENTS};

const SRC: &str = "component H { hp = 10 } component Dead {}
    event hit { amount = 1, crit = false } event died {}
    on hit for H without Dead {
        if event.crit { H.hp -= event.amount * 2 } else { H.hp -= event.amount }
        if H.hp <= 0 { emit died }
    }
    on died for H { add Dead }";

fn hit(amount: i64, source: Option<Entity>) -> Event {
    Event {
        name: "hit".into(),
        args: vec![Value::Int(amount), Value::Bool(false)],
        source,
    }
}

#[test]
fn event_reaches_only_its_source() {
    let (mut w, mut s) = load(SRC);
    let (a, b) = (spawn(&mut w, &["H"]), spawn(&mut w, &["H"]));
    w.emit(hit(3, Some(a)));
    w.emit(hit(4, Some(a)));
    s.step(&mut w, 0.1);
    s.step(&mut w, 0.1);
    let h = id(&w, "H");
    assert_eq!(w.get_field(a, h, "hp"), Ok(Value::Int(3)));
    assert_eq!(w.get_field(b, h, "hp"), Ok(Value::Int(10)));
}

#[test]
fn event_without_source_reaches_every_match() {
    let (mut w, mut s) = load(SRC);
    let es = [
        spawn(&mut w, &["H"]),
        spawn(&mut w, &["H"]),
        spawn(&mut w, &["H", "Dead"]),
    ];
    w.emit(hit(1, None));
    s.step(&mut w, 0.1);
    let h = id(&w, "H");
    assert_eq!(
        es.map(|e| w.get_field(e, h, "hp").unwrap()),
        [Value::Int(9), Value::Int(9), Value::Int(10)]
    );
}

#[test]
fn emitted_events_are_handled_next_frame() {
    let (mut w, mut s) = load(SRC);
    let e = spawn(&mut w, &["H"]);
    let dead = id(&w, "Dead");
    w.emit(hit(10, Some(e)));
    s.step(&mut w, 0.1);
    assert!(!w.has(e, dead));
    s.step(&mut w, 0.1);
    assert!(w.has(e, dead));
}

#[test]
fn emit_fills_defaults_in_declaration_order() {
    let (mut w, mut s) = load(
        "component A {} event e { a = 1, b = true, c = \"z\" }
         rule r for A { emit e { c = \"y\", a = 5 } broadcast e }",
    );
    let a = spawn(&mut w, &["A"]);
    s.step(&mut w, 0.1);
    w.swap_events();
    let got: Vec<_> = w
        .events("e")
        .into_iter()
        .map(|e| (e.args.clone(), e.source))
        .collect();
    assert_eq!(
        got,
        [
            (
                vec![Value::Int(5), Value::Bool(true), Value::Str("y".into())],
                Some(a)
            ),
            (
                vec![Value::Int(1), Value::Bool(true), Value::Str("z".into())],
                None
            ),
        ]
    );
}

#[test]
fn malformed_host_events_are_reported_and_skipped() {
    let (mut w, mut s) = load(SRC);
    let e = spawn(&mut w, &["H"]);
    for args in [vec![], vec![Value::Float(1.0), Value::Bool(false)]] {
        w.emit(Event {
            name: "hit".into(),
            args,
            source: Some(e),
        });
    }
    w.emit(hit(1, Some(e)));
    s.step(&mut w, 0.1);
    assert_eq!(w.get_field(e, id(&w, "H"), "hp"), Ok(Value::Int(9)));
    let [err] = runtime_errors(&w) else { panic!() };
    assert_eq!(
        (err.rule.as_str(), err.kind, err.count),
        ("on hit", RuntimeErrorKind::BadEventArgs, 2)
    );
}

#[test]
fn events_from_dead_entities_are_ignored() {
    let (mut w, mut s) = load(SRC);
    let old = spawn(&mut w, &["H"]);
    w.emit(hit(5, Some(old)));
    w.despawn(old).unwrap();
    let new = spawn(&mut w, &["H"]);
    s.step(&mut w, 0.1);
    assert_eq!(old.index, new.index);
    assert_eq!(w.get_field(new, id(&w, "H"), "hp"), Ok(Value::Int(10)));
    assert!(runtime_errors(&w).is_empty());
}

#[test]
fn failing_emit_argument_sends_nothing() {
    let (mut w, mut s) = load(
        "component A { n = 0 } event e { a = 1 }
         rule r for A { emit e { a = 1 / A.n } }",
    );
    spawn(&mut w, &["A"]);
    s.step(&mut w, 0.1);
    w.swap_events();
    assert!(w.events("e").is_empty());
    assert_eq!(runtime_errors(&w)[0].kind, RuntimeErrorKind::DivisionByZero);
}

#[test]
fn runaway_events_are_limited() {
    let (mut w, mut s) = load(
        "component A {} event e {}
         on e for A { broadcast e broadcast e }",
    );
    for _ in 0..10 {
        spawn(&mut w, &["A"]);
    }
    w.emit(Event {
        name: "e".into(),
        args: vec![],
        source: None,
    });
    for _ in 0..5 {
        s.step(&mut w, 0.1);
        assert!(w.pending_events() <= MAX_PENDING_EVENTS);
    }
    assert_eq!(runtime_errors(&w)[0].kind, RuntimeErrorKind::TooManyEvents);
}

#[test]
fn many_events_for_many_entities_cannot_freeze_a_frame() {
    let (mut w, mut s) = load(
        "component A { n = 0 } event e {}
         on e for A { A.n += 1 }",
    );
    let es: Vec<_> = (0..1_000).map(|_| spawn(&mut w, &["A"])).collect();
    let e = || Event {
        name: "e".into(),
        args: vec![],
        source: None,
    };
    for _ in 0..10_000 {
        w.emit(e());
    }
    s.step(&mut w, 0.1);
    let [error] = runtime_errors(&w) else {
        panic!("{:?}", runtime_errors(&w))
    };
    assert_eq!(error.kind, RuntimeErrorKind::TooManyFrameSteps);
    assert_eq!((error.entity, error.count), (None, 1));

    // The next frame is unaffected.
    let last = |w: &World| w.get_field(es[999], id(w, "A"), "n").unwrap();
    let Value::Int(before) = last(&w) else {
        panic!()
    };
    w.emit(e());
    s.step(&mut w, 0.1);
    assert_eq!(last(&w), Value::Int(before + 1));
}
