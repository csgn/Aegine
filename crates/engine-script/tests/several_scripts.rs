mod common;

use common::{load, spawn};
use engine_script::{compile, runtime_errors};

#[test]
fn errors_of_different_scripts_are_kept_apart() {
    let (mut w, mut s) = load("component A { n = 0 } rule r for A { A.n = 1 / 0 }");
    let second = "component B { n = 0 } rule r for B { B.n = 1 / 0 }";
    compile(second, &mut w).unwrap().install(&mut s);
    let (a, b) = (spawn(&mut w, &["A"]), spawn(&mut w, &["B"]));
    s.step(&mut w, 0.1);
    let errors = runtime_errors(&w).iter();
    let got: Vec<_> = errors.map(|e| (e.script, e.entity, e.count)).collect();
    assert_eq!(got, [(0, Some(a), 1), (1, Some(b), 1)]);
}

#[test]
fn scripts_must_agree_on_shared_events() {
    let (mut w, _) = load("event hit { a = 1, b = 2 }");
    for src in [
        "event hit { b = 1, a = 2 }",
        "event hit { a = 1 }",
        "event hit { a = 1, b = 2.0 }",
    ] {
        let errors = compile(src, &mut w).err().unwrap();
        assert_eq!(
            errors[0].to_string(),
            "1:7: event 'hit' is declared differently by an earlier script",
            "{src}"
        );
    }
    // Only the defaults differ.
    assert!(compile("event hit { a = 3, b = 4 }", &mut w).is_ok());
}
