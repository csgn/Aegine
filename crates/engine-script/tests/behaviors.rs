mod common;

use common::{id, load, spawn};
use engine_core::Value;
use engine_script::compile;

#[test]
fn a_behavior_acts_only_while_attached() {
    let (mut w, mut s) = load(
        "component P { x = 0.0 }
         behavior Move { speed = 1.0 } for P { rule go { P.x += Move.speed * dt } }",
    );
    let (a, b) = (spawn(&mut w, &["P", "Move"]), spawn(&mut w, &["P"]));
    let p = id(&w, "P");
    s.step(&mut w, 0.5);
    w.remove(a, id(&w, "Move")).unwrap();
    s.step(&mut w, 0.5);
    assert_eq!(w.get_field(a, p, "x"), Ok(Value::Float(0.5)));
    assert_eq!(w.get_field(b, p, "x"), Ok(Value::Float(0.0)));
    assert_eq!(s.names().collect::<Vec<_>>(), ["Move.go"]);
}

#[test]
fn a_package_is_an_earlier_script() {
    let (mut w, mut s) = load(
        "component P { x = 0.0 }
         behavior Move { speed = 1.0 } for P { rule go { P.x += Move.speed * dt } }",
    );
    compile(
        "component Start {} rule start for Start { add P add Move { speed = 4.0 } remove Start }",
        &mut w,
    )
    .unwrap()
    .install(&mut s);
    let e = spawn(&mut w, &["Start"]);
    s.step(&mut w, 0.5); // The package runs before the rule that adds it.
    s.step(&mut w, 0.5);
    assert_eq!(w.get_field(e, id(&w, "P"), "x"), Ok(Value::Float(2.0)));
}
