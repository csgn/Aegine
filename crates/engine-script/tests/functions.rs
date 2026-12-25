mod common;

use std::time::Instant;

use common::{id, load, spawn};
use engine_core::{Value, World};
use engine_script::{compile, runtime_errors, RuntimeErrorKind};

const N: &str = "component N { a = 0, x = 0.0, b = false, s = \"\", e = none }\n";

/// The value of a field of `N` after the rule ran once.
fn after(src: &str, field: &str) -> Value {
    let (mut w, mut s) = load(&format!("{N}{src}"));
    let e = spawn(&mut w, &["N"]);
    s.step(&mut w, 0.5);
    assert!(runtime_errors(&w).is_empty(), "{:?}", runtime_errors(&w));
    w.get_field(e, id(&w, "N"), field).unwrap()
}

/// All errors as "line:column: message". The script begins in line 2.
fn errors(src: &str) -> Vec<String> {
    let found = compile(&format!("{N}{src}"), &mut World::new()).err();
    let found = found.unwrap_or_default();
    found.iter().map(ToString::to_string).collect()
}

const CLAMP: &str = "function clamp(value: Float, low: Float, high: Float) {
    if value < low { return low }
    if value > high { return high }
    return value
}\n";

#[test]
fn every_path_gives_its_value() {
    for (value, want) in [("0.5", 1.0), ("9.0", 2.0), ("1.5", 1.5)] {
        let src = format!("{CLAMP}rule r for N {{ N.x = clamp({value}, 1.0, 2.0) }}");
        assert_eq!(after(&src, "x"), Value::Float(want));
    }
    let size = "function size(n: Int) {
        let half = n / 2
        if half > 10 {
            let much = half * 100
            return much
        } else if half > 5 {
            return 2
        } else {
            let much = 1
            if n == 0 { return 0 } else { return much }
        }
    }";
    for (n, want) in [(30, 1500), (14, 2), (4, 1), (0, 0)] {
        let src = format!("{size} rule r for N {{ N.a = size({n}) }}");
        assert_eq!(after(&src, "a"), Value::Int(want), "{n}");
    }
}

#[test]
fn every_type_can_be_passed_and_returned() {
    for (ty, field, value) in [
        ("Int", "a", "7"),
        ("Float", "x", "7.5"),
        ("Bool", "b", "true"),
        ("Str", "s", "\"hi\""),
        ("Entity", "e", "self"),
    ] {
        let src = format!(
            "function same(it: {ty}) {{ return it }}
            rule r for N {{ N.{field} = {value} N.a = N.a N.{field} = same(N.{field}) }}
            rule check for N {{ if N.{field} != {value} {{ despawn }} }}"
        );
        after(&src, field);
    }
}

#[test]
fn they_can_be_used_in_every_place() {
    let src = "
        rule early for N { N.a += three() }
        function three() { return 3 }
        function twice(n: Int,) { return n * 2 + three() - three() }
        function far(x: Float) { return x + 100.0 }
        function chance(top: Int) { return random(top, top) }
        event got { n = 0 }
        rule r for N {
            let far = far(1.0)
            N.x = far
            if twice(twice(1)) == 4 and not (chance(4) != 4) { N.a += 10 }
            nearest n for N by N.x within far(0.0) { N.a = 0 } else { N.a += 100 }
        }";
    assert_eq!(after(src, "a"), Value::Int(113));

    let (mut w, mut s) = load(&format!(
        "{N}event got {{ n = 0 }}
        function pick(a: Entity, b: Entity, first: Bool) {{ if first {{ return a }} return b }}
        function second() {{ return 1.0 }}
        function ready(n: Int) {{ return n > 0 }}
        fiber f for N {{
            wait second()
            emit got {{ n = 4 }} to pick(none, self, false)
            wait until ready(N.a)
            N.x = 1.0
        }}
        on got for N {{ N.a += event.n }}"
    ));
    let e = spawn(&mut w, &["N"]);
    for _ in 0..8 {
        s.step(&mut w, 0.5);
    }
    let n = id(&w, "N");
    assert_eq!(w.get_field(e, n, "a").unwrap(), Value::Int(4));
    assert_eq!(w.get_field(e, n, "x").unwrap(), Value::Float(1.0));
}

#[test]
fn mistakes_are_reported() {
    let outside = "a function only knows its parameters; pass the value to it";
    let steps = "expected 'let', 'if' or 'return', found";
    for (src, want) in [
        ("rule r for N { N.a = f(1) }", "2:22: unknown function 'f'"),
        (
            "function f() { return g() } function g() { return 1 }",
            "2:23: 'g' is declared further down; a function can only call those above it",
        ),
        (
            "function f(n: Int) { return f(n) }",
            "2:29: a function cannot call itself",
        ),
        (
            "function f(a: Int, b: Int) { return a } rule r for N { N.a = f(1) }",
            "2:62: 'f' takes 2 values, found 1",
        ),
        (
            "function f(a: Int) { return a } rule r for N { N.a = f() }",
            "2:54: 'f' takes 1 value, found 0",
        ),
        (
            "function f(x: Float) { return x } rule r for N { N.x = f(N.a) }",
            "2:58: expected Float, found Int; use float(...)",
        ),
        (
            "function f(x: Float) { return x } rule r for N { N.a = f(1.0) }",
            "2:56: expected Int, found Float; use int(...)",
        ),
        ("function f() { return N.a }", &format!("2:23: {outside}")),
        ("function f() { return self }", &format!("2:23: {outside}")),
        ("function f() { return dt }", &format!("2:23: {outside}")),
        (
            "function f() { return event.a }",
            &format!("2:23: {outside}"),
        ),
        ("function f() { return has N }", &format!("2:23: {outside}")),
        (
            "function f(e: Entity) { return e.N.a }",
            &format!("2:32: {outside}"),
        ),
        ("function f() { return x }", "2:23: unknown name 'x'"),
        (
            "function f(a: Bool, n: Int) { if a { return 1.0 } return n }",
            "2:58: expected Float, found Int; use float(...)",
        ),
        (
            "function f(n: Int) { if n { return 1 } return n }",
            "2:25: expected Bool, found Int",
        ),
        ("function f() { }", &format!("2:16: {steps} '}}'")),
        (
            "function f(a: Bool) { if a { return 1 } }",
            &format!("2:41: {steps} '}}'"),
        ),
        ("function f() { N.a = 1 }", &format!("2:16: {steps} 'N'")),
        (
            "function f() { return 1 let a = 2 }",
            "2:25: expected '}', found 'let'",
        ),
        (
            "function f(a: Bool) { if a { return 1 } else { return 2 } return 3 }",
            "2:59: expected '}', found 'return'",
        ),
        (
            "rule r for N { return 1 }",
            "2:16: 'return' is only available in functions",
        ),
        (
            "function f(a: Int) { return a } rule r for N { f(1) }",
            "2:48: a function only gives a value; use it in an expression",
        ),
        (
            "rule r for N { random(1, 2) }",
            "2:16: a function only gives a value; use it in an expression",
        ),
        (
            "rule r for N { sqrt(1.0) }",
            "2:16: a function only gives a value; use it in an expression",
        ),
        (
            "function f(x: Number) { return x }",
            "2:15: unknown type 'Number'; use Int, Float, Bool, Str or Entity",
        ),
        (
            "function f(x) { return x }",
            "2:13: expected ':', found ')'",
        ),
        (
            "function f() { return 1 } function f() { return 2 }",
            "2:36: duplicate function 'f'",
        ),
        (
            "function f(x: Int, x: Int) { return x }",
            "2:20: 'x' is already defined",
        ),
        (
            "function f(x: Int) { let x = 1 return x }",
            "2:26: 'x' is already defined",
        ),
        (
            "function sqrt() { return 1 }",
            "2:10: 'sqrt' is a reserved word",
        ),
        ("component return {}", "2:11: 'return' is a reserved word"),
        (
            "rule r for N { function f() { return 1 } }",
            "2:16: expected '}', found 'function'",
        ),
    ] {
        assert_eq!(errors(src), [want], "{src}");
    }
}

#[test]
fn a_wrong_function_causes_no_other_errors() {
    let src = "function f() { return x } function g() { return f() + 1 }
        rule r for N { N.a = f() N.x = f() let y = g() N.b = y > 2 }";
    assert_eq!(errors(src), ["2:23: unknown name 'x'"]);
}

#[test]
fn extreme_calls_are_refused_quickly() {
    let chain = |n: usize, body: &str| {
        let call = |i: usize| body.replace("PREV", &format!("f{}", i - 1));
        let rest = (1..n).map(|i| format!("function f{i}(n: Int) {{ return {} }}\n", call(i)));
        let all: String = rest.collect();
        let last = n - 1;
        format!("function f0(n: Int) {{ return n }}\n{all}rule r for N {{ N.a = f{last}(1) }}")
    };
    let start = Instant::now();
    let twice = errors(&chain(40, "PREV(n) + PREV(n)"));
    assert_eq!(twice.len(), 1, "{twice:?}");
    assert!(twice[0].ends_with(": this calls too many functions"));
    let long = errors(&chain(10_000, "PREV(n)"));
    assert!(long[0].ends_with(": nesting is too deep"), "{}", long[0]);
    assert_eq!(after(&chain(60, "PREV(n)"), "a"), Value::Int(1));
    assert!(!errors(&chain(70, "PREV(n)")).is_empty());

    let ifs = "if n == 5 { return 6 }\n".repeat(1000);
    let src = format!("function f(n: Int) {{ {ifs} return n }} rule r for N {{ N.a = f(5) }}");
    assert_eq!(after(&src, "a"), Value::Int(6));
    // One statement with many calls, each of which is fine.
    let calls = "f(5) + ".repeat(50);
    let many = src.replace("N.a = f(5)", &format!("N.a = f({calls} 1)"));
    assert!(errors(&many)[0].ends_with("this calls too many functions"));
    let two = format!("{many} rule q for N {{ N.a = f({calls} 1) }}");
    assert_eq!(errors(&two).len(), 2);
    let deep = format!("{}1{}", "f(".repeat(100_000), ")".repeat(100_000));
    assert!(!errors(&src.replace("f(5)", &deep)).is_empty());
    let nested = format!("{}return 1", "if true { ".repeat(100_000));
    assert!(!errors(&format!("function f() {{ {nested} }}")).is_empty());
    let seconds = start.elapsed().as_secs_f64();
    assert!(seconds < 5.0, "{seconds}");
}

#[test]
fn calls_count_as_steps() {
    // Without a limit this would run 10,000 times 400 calls for each entity.
    let ifs = "if n == 5 { return 6 }\n".repeat(400);
    let (mut w, mut s) = load(&format!(
        "{N}function f(n: Int) {{ {ifs} return n }}
        fiber r for N {{ while true {{ N.a = f(1) }} }}"
    ));
    spawn(&mut w, &["N"]);
    s.step(&mut w, 0.1);
    let e = &runtime_errors(&w)[0];
    assert_eq!(e.kind, RuntimeErrorKind::TooManySteps);
}

#[test]
fn only_the_parts_that_run_count() {
    let ifs: String = (1..200)
        .map(|i| format!("if n == {i} {{ return {} }}\n", i * 10))
        .collect();
    let f = format!("{N}function f(n: Int) {{ {ifs} return 0 }}");
    // All of it would be about 1,200 steps for each call.
    let (mut w, mut s) = load(&format!(
        "{f} fiber r for N {{ while N.a < 100 {{ N.x = float(f(1)) N.a += 1 }} }}"
    ));
    let e = spawn(&mut w, &["N"]);
    s.step(&mut w, 0.1);
    assert!(runtime_errors(&w).is_empty(), "{:?}", runtime_errors(&w));
    let a = w.get_field(e, id(&w, "N"), "a").unwrap();
    assert_eq!(a, Value::Int(100));

    // What runs does count, also over all entities and in "wait until".
    for rule in [
        "rule r for N { N.a = f(0) }",
        "fiber r for N { wait until f(0) == 1 }",
    ] {
        let (mut w, mut s) = load(&format!("{f} {rule}"));
        for _ in 0..5_000 {
            spawn(&mut w, &["N"]);
        }
        s.step(&mut w, 0.1);
        s.step(&mut w, 0.1);
        let found = runtime_errors(&w).first().map(|e| e.kind);
        assert_eq!(found, Some(RuntimeErrorKind::TooManyFrameSteps), "{rule}");
    }
}

#[test]
fn errors_name_the_place_and_the_rule() {
    let (mut w, mut s) = load(&format!(
        "{N}function share(a: Int, b: Int) {{\n return a / b }}
        rule first for N {{ N.a = share(1, 0) }}
        rule second for N {{ N.a = share(1, 0) }}"
    ));
    spawn(&mut w, &["N"]);
    s.step(&mut w, 0.1);
    s.step(&mut w, 0.1);
    let found = runtime_errors(&w).iter();
    let found: Vec<_> = found
        .map(|e| (e.rule.as_str(), e.pos.line, e.pos.column, e.kind, e.count))
        .collect();
    let zero = RuntimeErrorKind::DivisionByZero;
    assert_eq!(
        found,
        [("first", 3, 11, zero, 2), ("second", 3, 11, zero, 2)]
    );
}
