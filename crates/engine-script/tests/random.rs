mod common;

use common::{load, only_error, spawn};
use engine_core::{Schedule, Value, World};
use engine_script::{check_script, compile, runtime_errors, set_random_seed};

const N: &str = "component N { a = 0, b = 0.0 }\n";

/// The values of `a` or `b` in each of the next frames.
fn values(w: &mut World, s: &mut Schedule, field: &str, frames: usize) -> Vec<Value> {
    let n = w.registry.id("N").unwrap();
    let e = w.query(&[n], &[])[0];
    let mut next = || {
        s.step(w, 0.1);
        w.get_field(e, n, field).unwrap()
    };
    let found = (0..frames).map(|_| next()).collect();
    assert!(runtime_errors(w).is_empty(), "{:?}", runtime_errors(w));
    found
}

fn play(rule: &str, seed: Option<u64>, field: &str, frames: usize) -> Vec<Value> {
    let (mut w, mut s) = load(&format!("{N}{rule}"));
    if let Some(seed) = seed {
        set_random_seed(&mut w, seed);
    }
    spawn(&mut w, &["N"]);
    values(&mut w, &mut s, field, frames)
}

#[test]
fn values_are_in_the_range() {
    let dice = play("rule r for N { N.a = random(1, 6) }", None, "a", 300);
    for v in 1..=6 {
        assert!(dice.contains(&Value::Int(v)), "{v}");
    }
    assert!(dice.iter().all(|v| (1..=6).any(|n| *v == Value::Int(n))));
    let far = play("rule r for N { N.b = random(-2.0, 3.0) }", None, "b", 300);
    let far = far.iter().map(|v| match v {
        Value::Float(v) => *v,
        _ => panic!("{v:?}"),
    });
    let (low, high) = far.fold((9.0_f64, -9.0_f64), |(l, h), v| (l.min(v), h.max(v)));
    assert!((-2.0..-1.8).contains(&low), "{low}");
    assert!((2.8..3.0).contains(&high), "{high}");
}

#[test]
fn the_seed_decides_the_values() {
    let play = |seed| play("rule r for N { N.a = random(0, 1000000) }", seed, "a", 20);
    assert_eq!(play(Some(5)), play(Some(5)));
    assert_ne!(play(Some(5)), play(Some(6)));
    assert_eq!(play(None), play(None));
    assert_eq!(play(None), play(Some(0)));
}

#[test]
fn scripts_with_errors_do_not_use_up_values() {
    let good = format!("{N}rule r for N {{ N.a = random(0, 1000000) }}");
    let run = |disturb: bool| {
        let (mut w, mut s) = (World::new(), Schedule::default());
        engine_script::load("a", &good, &mut w, &mut s).unwrap();
        spawn(&mut w, &["N"]);
        let mut found = values(&mut w, &mut s, "a", 3);
        if disturb {
            check_script("a", &good, &mut w).unwrap();
            let bad = format!("{good} rule x for N {{ N.a = random(1, true) }}");
            engine_script::load("a", &bad, &mut w, &mut s).unwrap_err();
            // The same rule again does not start the sequence again.
            engine_script::load("a", &format!("{good} "), &mut w, &mut s).unwrap();
        }
        found.extend(values(&mut w, &mut s, "a", 3));
        found
    };
    assert_eq!(run(false), run(true));
}

#[test]
fn every_kind_of_rule_can_use_it() {
    let (mut w, mut s) = load(
        "component N { a = 0, b = 0.0 } component Gone {} event go { v = 0 }
        fiber f for N {
            wait random(0.1, 0.2)
            wait until random(1, 3) == 2
            emit go { v = random(1, 1) }
        }
        on go for N { N.a += event.v + random(1, 1) add Gone }
        on end for N without Gone { N.a += random(3, 3) }",
    );
    let e = spawn(&mut w, &["N"]);
    for _ in 0..100 {
        s.step(&mut w, 0.1);
    }
    let n = w.registry.id("N").unwrap();
    assert_eq!(w.get_field(e, n, "a").unwrap(), Value::Int(5));
}

#[test]
fn mistakes_are_reported() {
    for (code, want) in [
        (
            "N.b = random(1, 2.0)",
            "expected Float, found Int; write 1.0",
        ),
        (
            "N.a = random(N.a, 2.0)",
            "expected Int, found Float; use int(...)",
        ),
        (
            "N.a = random(1.0, 2.0)",
            "expected Int, found Float; use int(...)",
        ),
        (
            "N.b = random(0, 1)",
            "expected Float, found Int; use bounds like 0.0 and 1.0",
        ),
        ("N.a = random(true, false)", "expected a number, found Bool"),
        ("N.a = random(1)", "expected ',', found ')'"),
        ("N.a = random(1, 2, 3)", "expected ')', found ','"),
        ("N.a = random", "expected '(', found '}'"),
        ("let random = 1", "'random' is a reserved word"),
    ] {
        let src = format!("{N}rule r for N {{ {code} }}");
        let errors = compile(&src, &mut World::new()).err().expect(code);
        assert_eq!(errors[0].message, want, "{code}");
    }
}

#[test]
fn deep_nesting_is_an_error() {
    let deep = |n: usize| format!("{}1{}", "random(1, ".repeat(n), ")".repeat(n));
    for (n, fits) in [(30, true), (70, false), (100_000, false)] {
        let src = format!("{N}rule r for N {{ N.a = {} }}", deep(n));
        assert_eq!(compile(&src, &mut World::new()).is_ok(), fits, "{n}");
    }
}

#[test]
fn errors_in_the_bounds_stop_the_rule() {
    let (mut w, mut s) = load(&format!("{N}rule r for N {{ N.a = random(1 / N.a, 2) }}"));
    spawn(&mut w, &["N"]);
    s.step(&mut w, 0.1);
    let kind = engine_script::RuntimeErrorKind::DivisionByZero;
    assert_eq!(only_error(&w), ("r".into(), kind, 1));
}
