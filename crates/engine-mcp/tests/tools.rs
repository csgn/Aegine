mod common;

use common::Client;
use engine_core::{EcsError, FieldDef, FieldType, Reflect, Schema, Value};
use engine_mcp::Access;
use engine_script::{MAX_ENTITIES, MAX_PENDING_EVENTS};
use serde_json::{json, Value as Json};

const GAME: &str = "
component Health { value = 100, armor = 0.5 }
component Name { text = \"\", known = false }
component Target { who = none }
component Dead {}
event hit { by = none, amount = 1 }

on hit for Health { Health.value -= event.amount }
";

fn game() -> Client {
    let mut c = Client::new(Access::Control);
    let script = json!({"name": "game", "source": GAME});
    assert_eq!(c.call("load_script", script), Ok(json!({"loaded": "game"})));
    c
}

fn spawn(c: &mut Client, components: Json) -> Json {
    let spawned = c.call("spawn", json!({ "components": components }));
    spawned.unwrap()["entity"].clone()
}

/// The components of a living entity.
fn components(c: &mut Client, entity: &Json) -> Json {
    let got = c.call("get", json!({"entities": [entity]})).unwrap();
    got["result"]["entities"][0]["components"].clone()
}

fn error(c: &mut Client, tool: &str, arguments: Json) -> String {
    let result = c.call(tool, arguments.clone());
    result.expect_err(&format!("{tool} {arguments}"))
}

#[test]
fn a_whole_session() {
    let mut c = game();
    let world = c.call("describe", json!({})).unwrap();
    assert_eq!(world["scripts"], json!(["game"]));
    assert_eq!(world["systems"], json!(["on hit"]));
    assert_eq!(world["entities"], 0);
    let health = json!({"name": "Health", "fields": [
        {"name": "value", "type": "int", "default": 100},
        {"name": "armor", "type": "float", "default": 0.5},
    ]});
    assert_eq!(world["components"][0], health);
    let hit = json!([{"name": "hit", "fields": [
        {"name": "by", "type": "entity", "default": null},
        {"name": "amount", "type": "int", "default": 1},
    ]}]);
    assert_eq!(world["events"], hit);

    let a = spawn(&mut c, json!({"Health": {"value": 50}, "Dead": {}}));
    let b = spawn(&mut c, json!({"Health": {}}));
    assert_eq!(a, json!({"id": 0, "gen": 0}));
    let hit = json!({"event": "hit", "fields": {"amount": 20, "by": b}, "to": a});
    assert_eq!(c.call("emit", hit), Ok(json!({"emitted": "hit"})));
    let stepped = c.call("step", json!({})).unwrap();
    assert_eq!(stepped["frames"], 1);
    assert_eq!(stepped["errors"], json!([]));
    let expected = json!({"Health": {"value": 30, "armor": 0.5}, "Dead": {}});
    assert_eq!(components(&mut c, &a), expected);
    assert_eq!(components(&mut c, &b)["Health"]["value"], 100);

    // Without a target, everyone gets it.
    c.call("emit", json!({"event": "hit"})).unwrap();
    c.call("step", json!({})).unwrap();
    assert_eq!(components(&mut c, &a)["Health"]["value"], 29);
    assert_eq!(components(&mut c, &b)["Health"]["value"], 99);

    let change = json!({"entity": b, "components": {"Health": {"armor": 1}, "Name": {}}});
    assert_eq!(c.call("set", change), Ok(json!({ "entity": b })));
    let name = json!({"text": "", "known": false});
    let expected = json!({"Health": {"value": 99, "armor": 1.0}, "Name": name});
    assert_eq!(components(&mut c, &b), expected);
    let remove = json!({"entity": b, "components": ["Name"]});
    assert_eq!(c.call("remove", remove), Ok(json!({ "entity": b })));
    assert!(components(&mut c, &b).get("Name").is_none());
    let gone = c.call("despawn", json!({ "entity": b }));
    assert_eq!(gone, Ok(json!({ "entity": b })));
    let got = c.call("get", json!({"entities": [b, a]})).unwrap();
    assert_eq!(got["dead"], json!([b]));
    assert_eq!(got["result"]["entities"].as_array().unwrap().len(), 1);
    let errors = c.call("errors", json!({}));
    assert_eq!(
        errors,
        Ok(json!({"runtime": [], "files": [], "omitted": 0}))
    );
}

#[test]
fn query_pages_through_all_entities() {
    let mut c = game();
    for i in 0..120 {
        let tag = if i % 2 == 0 { "Dead" } else { "Name" };
        spawn(&mut c, json!({"Health": {}, tag: {}}));
    }
    let mut ids = |arguments: Json| {
        let page = c.call("query", arguments).unwrap();
        let entities = page["result"]["entities"].as_array().unwrap().clone();
        let ids: Vec<u64> = entities.iter().map(|e| e["id"].as_u64().unwrap()).collect();
        (page["total"].clone(), page["next"].clone(), ids)
    };
    let (total, next, first) = ids(json!({}));
    assert_eq!((total, next), (json!(120), json!(49)));
    assert_eq!(first, (0..50).collect::<Vec<_>>());
    let (_, next, second) = ids(json!({"after": 49}));
    assert_eq!((next, second), (json!(99), (50..100).collect()));
    let (total, next, third) = ids(json!({"after": 99}));
    assert_eq!((total, next), (json!(120), Json::Null));
    assert_eq!(third, (100..120).collect::<Vec<_>>());
    // A page that ends with the last entity says so.
    let (_, next, all) = ids(json!({"limit": 120}));
    assert_eq!((next, all.len()), (Json::Null, 120));

    let filter = json!({"with": ["Health", "Dead"], "limit": 2});
    assert_eq!(ids(filter), (json!(60), json!(2), vec![0, 2]));
    let filter = json!({"with": ["Health"], "without": ["Dead"], "limit": 2, "after": 1});
    assert_eq!(ids(filter), (json!(60), json!(5), vec![3, 5]));

    // It goes on after an entity that is gone.
    let last = json!({"entity": {"id": 49, "gen": 0}});
    c.call("despawn", last).unwrap();
    let page = c.call("query", json!({"after": 49, "limit": 1})).unwrap();
    assert_eq!(page["result"]["entities"][0]["id"], 50);
    for (arguments, name) in [
        (json!({"limit": 0}), "limit"),
        (json!({"limit": 1001}), "limit"),
        (json!({"after": -1}), "after"),
        (json!({"after": 1u64 << 32}), "after"),
        (json!({"with": "Health"}), "with"),
        (json!({"with": [1]}), "with"),
    ] {
        let error = error(&mut c, "query", arguments);
        assert!(error.contains(name), "{error}");
    }
}

#[test]
fn long_answers_are_refused() {
    let mut c = game();
    let text = "x".repeat(200 * 1024);
    let long = |c: &mut Client| spawn(c, json!({"Name": { "text": text }}));
    let (a, b) = (long(&mut c), long(&mut c));
    assert_eq!(components(&mut c, &a)["Name"]["text"], json!(text));
    let error1 = error(&mut c, "query", json!({}));
    let error2 = error(&mut c, "get", json!({"entities": [a, b]}));
    for error in [error1, error2] {
        assert!(error.contains("fewer entities"), "{error}");
    }
    assert!(c.call("query", json!({"limit": 1})).is_ok());
    let text = "x".repeat(300 * 1024);
    let e = spawn(&mut c, json!({"Name": { "text": text }}));
    let error = error(&mut c, "get", json!({"entities": [e]}));
    assert!(error.contains("one entity"), "{error}");
}

#[test]
fn values_are_converted() {
    let mut c = game();
    let e = spawn(&mut c, json!({"Health": {}, "Name": {}, "Target": {}}));
    let dead = spawn(&mut c, json!({}));
    c.call("despawn", json!({ "entity": dead })).unwrap();
    let mut set = |field: &str, value: &Json| {
        let (component, field) = field.split_once('.').unwrap();
        let change = json!({"entity": e, "components": {component: {field: value}}});
        c.call("set", change)?;
        Ok(components(&mut c, &e)[component][field].clone())
    };
    let largest = 1i64 << 53;
    for (field, value, expected) in [
        ("Health.value", json!(3), json!(3)),
        ("Health.value", json!(3.0), json!(3)),
        ("Health.value", json!(-0.0), json!(0)),
        ("Health.value", json!(i64::MIN), json!(i64::MIN)),
        ("Health.value", json!(i64::MAX), json!(i64::MAX)),
        ("Health.value", json!(largest as f64), json!(largest)),
        ("Health.armor", json!(2), json!(2.0)),
        ("Health.armor", json!(-1e300), json!(-1e300)),
        ("Name.text", json!("a\n\"ü\""), json!("a\n\"ü\"")),
        ("Name.known", json!(true), json!(true)),
        ("Target.who", e.clone(), e.clone()),
        ("Target.who", Json::Null, Json::Null),
    ] {
        assert_eq!(set(field, &value), Ok(expected), "{field} = {value}");
    }
    for (field, value) in [
        ("Health.value", json!(3.5)),
        ("Health.value", json!(1e30)),
        ("Health.value", json!(9_223_372_036_854_775_808u64)),
        ("Health.value", json!("3")),
        ("Health.value", Json::Null),
        ("Health.armor", json!(true)),
        ("Name.text", json!(1)),
        ("Name.known", json!(1)),
        ("Name.known", json!("true")),
        ("Target.who", json!(0)),
        ("Target.who", json!({"id": 0})),
        ("Target.who", json!({"id": -1, "gen": 0})),
        ("Target.who", json!({"id": 1u64 << 32, "gen": 0})),
        ("Target.who", dead),
    ] {
        let error: String = set(field, &value).expect_err(field);
        assert!(error.contains(field), "{field} = {value}: {error}");
    }
}

/// A component written in Rust that takes no negative value.
#[derive(Default)]
struct Stubborn(i64);

impl Reflect for Stubborn {
    fn schema() -> Schema {
        let value = FieldDef {
            name: "value".into(),
            default: Value::Int(0),
        };
        Schema {
            name: "Stubborn".into(),
            fields: vec![value],
        }
    }

    fn get(&self, _: &str) -> Option<Value> {
        Some(Value::Int(self.0))
    }

    fn set(&mut self, _: &str, v: Value) -> Result<(), EcsError> {
        assert_eq!(v.ty(), FieldType::Int);
        match v {
            Value::Int(v) if v >= 0 => self.0 = v,
            _ => return Err(EcsError::TypeMismatch),
        }
        Ok(())
    }
}

#[test]
fn failed_calls_change_nothing() {
    let mut c = Client::new(Access::Control);
    // Registered last, so that it is also changed last.
    let script = json!({"name": "game", "source": GAME});
    c.call("load_script", script).unwrap();
    c.w.registry.register::<Stubborn>().unwrap();
    let e = spawn(&mut c, json!({"Health": {"value": 7}, "Stubborn": {}}));
    c.call("emit", json!({"event": "hit"})).unwrap();
    let before = c.w.dump();
    let hit = |fields: Json| json!({"event": "hit", "fields": fields});
    let set = |components: Json| json!({"entity": e, "components": components});
    let spawn = |components: Json| json!({ "components": components });
    let refused = json!({"Health": {"value": 1}, "Dead": {}, "Stubborn": {"value": -1}});
    for (tool, arguments) in [
        ("spawn", spawn(json!({"Health": {}, "Healt": {}}))),
        ("spawn", spawn(json!({"Health": {"value": 1, "valu": 1}}))),
        ("spawn", spawn(json!({"Health": 1}))),
        ("spawn", spawn(json!([]))),
        ("spawn", spawn(refused.clone())),
        ("set", set(json!({"Dead": {}, "Name": {"known": 1}}))),
        ("set", set(json!({"Health": {"value": 1}, "Nam": {}}))),
        ("set", set(refused)),
        (
            "remove",
            json!({"entity": e, "components": ["Health", "Name"]}),
        ),
        (
            "remove",
            json!({"entity": e, "components": ["Health", "Health"]}),
        ),
        ("remove", json!({"entity": e, "components": "Health"})),
        ("emit", hit(json!({"amount": 1, "x": 1}))),
        ("emit", hit(json!({"amount": "1"}))),
        ("emit", json!({"event": "hit", "to": null})),
        ("emit", json!({"event": "hat"})),
        ("step", json!({"frames": 1, "dt": "1"})),
    ] {
        error(&mut c, tool, arguments.clone());
        assert_eq!(c.w.dump(), before, "{tool} {arguments}");
        assert_eq!(c.w.pending_events(), 1, "{tool} {arguments}");
    }
}

#[test]
fn old_ids_do_not_reach_new_entities() {
    let mut c = game();
    let old = spawn(&mut c, json!({"Health": {}}));
    c.call("despawn", json!({ "entity": old })).unwrap();
    let new = spawn(&mut c, json!({"Health": {}}));
    assert_eq!((&new["id"], &new["gen"]), (&json!(0), &json!(1)));
    let before = c.w.dump();
    for (tool, arguments) in [
        (
            "set",
            json!({"entity": old, "components": {"Health": {"value": 1}}}),
        ),
        ("remove", json!({"entity": old, "components": ["Health"]})),
        ("despawn", json!({ "entity": old })),
        ("emit", json!({"event": "hit", "to": old})),
    ] {
        let error = error(&mut c, tool, arguments);
        assert!(error.contains("dead"), "{tool}: {error}");
        assert_eq!(c.w.dump(), before);
    }
    let got = c.call("get", json!({"entities": [old]})).unwrap();
    assert_eq!(got, json!({"dead": [old], "result": {"entities": []}}));
    for n in [0, 1001] {
        let entities = vec![new.clone(); n];
        let error = error(&mut c, "get", json!({ "entities": entities }));
        assert!(error.contains("1000"), "{error}");
    }
}

#[test]
fn unknown_names_are_explained() {
    let mut c = game();
    let e = spawn(&mut c, json!({"Health": {}}));
    for (tool, arguments, wrong, valid) in [
        (
            "spawn",
            json!({"components": {"Healt": {}}}),
            "Healt'",
            "Health",
        ),
        (
            "set",
            json!({"entity": e, "components": {"Health": {"valu": 1}}}),
            "valu'",
            "value",
        ),
        ("query", json!({"with": ["Healt"]}), "Healt'", "Health"),
        ("query", json!({"witout": []}), "witout'", "without"),
        ("emit", json!({"event": "hot"}), "hot'", "hit"),
        (
            "emit",
            json!({"event": "hit", "fields": {"am": 1}}),
            "am'",
            "amount",
        ),
        ("describe", json!({"x": 1}), "x'", ""),
        ("spawn", json!({}), "components'", "missing"),
    ] {
        let error = error(&mut c, tool, arguments);
        assert!(error.contains(wrong) && error.contains(valid), "{error}");
    }
}

#[test]
fn limits_hold() {
    let mut c = game();
    for _ in 1..MAX_ENTITIES {
        c.w.spawn();
    }
    spawn(&mut c, json!({}));
    let error1 = error(&mut c, "spawn", json!({"components": {}}));
    assert!(error1.contains("100000"), "{error1}");
    assert_eq!(c.w.entity_count(), MAX_ENTITIES);
    for _ in 0..MAX_PENDING_EVENTS {
        c.call("emit", json!({"event": "hit"})).unwrap();
    }
    let error2 = error(&mut c, "emit", json!({"event": "hit"}));
    assert!(error2.contains("step"), "{error2}");
    assert_eq!(c.w.pending_events(), MAX_PENDING_EVENTS);
}

#[test]
fn steps_report_what_happened() {
    let mut c = game();
    let stepped = c.call("step", json!({"frames": 60})).unwrap();
    assert_eq!(stepped["frames"], 60);
    assert_eq!(stepped["frame"], 60);
    assert!((stepped["time"].as_f64().unwrap() - 1.0).abs() < 1e-9);
    assert_eq!(stepped["stopped"], Json::Null);
    let stepped = c.call("step", json!({"dt": 1})).unwrap();
    assert_eq!(stepped["frame"], 61);
    assert!((stepped["time"].as_f64().unwrap() - 2.0).abs() < 1e-9);
    for wrong in [
        json!({"frames": 0}),
        json!({"frames": 10_001}),
        json!({"dt": 0}),
        json!({"dt": 1.5}),
        json!({"dt": -0.1}),
    ] {
        error(&mut c, "step", wrong);
    }

    let script = "rule fail for Health {\n  Health.value = 1 / 0\n}";
    let script = json!({"name": "bad", "source": script});
    c.call("load_script", script).unwrap();
    let e = spawn(&mut c, json!({"Health": {}}));
    let stepped = c.call("step", json!({"frames": 3})).unwrap();
    let expected = json!([{
        "script": "bad", "rule": "fail", "line": 2, "column": 20,
        "error": "DivisionByZero", "entity": e, "count": 3,
    }]);
    assert_eq!(stepped["errors"], expected);
    let errors = c.call("errors", json!({})).unwrap();
    assert_eq!(errors["runtime"], expected);
}

#[test]
fn emit_follows_an_edited_event() {
    let mut c = Client::new(Access::Control);
    let load = |c: &mut Client, event: &str| {
        let rule = "component A { a = 0, b = 0 } on e for A { A.a = event.a A.b = event.b }";
        let script = json!({"name": "s", "source": format!("{event} {rule}")});
        c.call("load_script", script).unwrap();
    };
    load(&mut c, "event e { a = 1, b = 2 }");
    let e = spawn(&mut c, json!({"A": {}}));
    load(&mut c, "event e { b = 3, a = 4 }");
    let event = json!({"event": "e", "fields": {"b": 9}});
    c.call("emit", event).unwrap();
    c.call("step", json!({})).unwrap();
    assert_eq!(components(&mut c, &e)["A"], json!({"a": 4, "b": 9}));
}

#[test]
fn a_broken_script_leaves_the_old_one_running() {
    let mut c = game();
    let e = spawn(&mut c, json!({"Health": {}}));
    let broken = json!({"name": "game", "source": "rule x for Nothing {\n}"});
    let error = error(&mut c, "load_script", broken);
    assert!(error.contains("game:1:12: "), "{error}");
    c.call("emit", json!({"event": "hit"})).unwrap();
    c.call("step", json!({})).unwrap();
    assert_eq!(components(&mut c, &e)["Health"]["value"], 99);
}

/// A fixed-seed generator, so failures repeat.
struct Lcg(u64);

impl Lcg {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 32) as usize % n
    }

    fn pick(&mut self, from: &[Json]) -> Json {
        from[self.below(from.len())].clone()
    }

    /// Often something that fits, sometimes not.
    fn value(&mut self) -> Json {
        let entity = json!({"id": self.below(20), "gen": self.below(3)});
        let odd = json!({"id": 1.5, "gen": [], "Health": {"value": {}}});
        let from = [json!(1), json!(0.5), json!(-7), json!("x"), json!(true)];
        let more = [Json::Null, json!([]), json!({}), entity, odd, json!(1e308)];
        self.pick(&[&from[..], &more[..]].concat())
    }

    fn names(&mut self) -> Json {
        let names = ["Health", "Name", "Target", "Dead", "Nothing"].map(|n| json!(n));
        let n = self.below(3);
        (0..n).map(|_| self.pick(&names)).collect()
    }

    fn components(&mut self) -> Json {
        let mut components = json!({});
        for _ in 0..self.below(3) {
            let fields = [
                ("Health", "value"),
                ("Health", "armor"),
                ("Name", "text"),
                ("Target", "who"),
                ("Dead", "x"),
            ];
            let (component, field) = fields[self.below(5)];
            let fields = match self.below(3) {
                0 => json!({}),
                _ => json!({ field: self.value() }),
            };
            components[component] = fields;
        }
        components
    }

    /// A tool and arguments.
    fn call(&mut self) -> (&'static str, Json) {
        let entity = json!({"id": self.below(20), "gen": self.below(3)});
        let (tool, mut arguments) = match self.below(12) {
            0 => ("describe", json!({})),
            1 => ("errors", json!({})),
            2 => {
                let after = self.below(20);
                ("query", json!({"with": self.names(), "after": after}))
            }
            3 => ("get", json!({"entities": [entity, entity]})),
            4 => (
                "remove",
                json!({"entity": entity, "components": self.names()}),
            ),
            5 => ("despawn", json!({ "entity": entity })),
            6 => ("emit", json!({"event": "hit", "to": entity})),
            7 => {
                let fields = json!({"by": self.value(), "amount": self.value()});
                ("emit", json!({"event": "hit", "fields": fields}))
            }
            8 => ("step", json!({"frames": self.below(4)})),
            9 => ("spawn", json!({ "components": self.components() })),
            10 => ("spawn", json!({"components": {"Health": {}}})),
            _ => {
                let components = self.components();
                ("set", json!({"entity": entity, "components": components}))
            }
        };
        if self.below(5) == 0 {
            let names = ["entity", "entities", "components", "limit", "dt", "to"];
            arguments[names[self.below(6)]] = self.value();
        }
        (tool, arguments)
    }
}

#[test]
fn the_same_calls_give_the_same_world() {
    let run = || {
        let (mut c, mut random) = (game(), Lcg(5));
        let answers = (0..500).map(|_| {
            let (tool, arguments) = random.call();
            c.call(tool, arguments)
        });
        let answers: Vec<_> = answers.collect();
        assert!(answers.iter().filter(|a| a.is_ok()).count() > 100);
        (answers, c.w.dump())
    };
    assert_eq!(run(), run());
}

#[test]
fn random_calls_do_not_panic() {
    let (mut c, mut random) = (game(), Lcg(1));
    let mut done = 0;
    for _ in 0..20_000 {
        let (tool, arguments) = random.call();
        let before = c.w.dump();
        match c.call(tool, arguments.clone()) {
            Ok(_) => done += 1,
            Err(_) => assert_eq!(c.w.dump(), before, "{tool} {arguments}"),
        }
        if c.w.entity_count() > 20 {
            let first = c.w.query(&[], &[])[0];
            c.w.despawn(first).unwrap();
        }
    }
    assert!(done > 5_000, "{done}");
}

/// Keeps `value` at most as large as `max`. Does not show `secret`.
#[derive(Default)]
struct Bar {
    max: i64,
    value: i64,
}

impl Reflect for Bar {
    fn schema() -> Schema {
        let fields = ["max", "value", "secret"].map(|name| FieldDef {
            name: name.into(),
            default: Value::Int(0),
        });
        Schema {
            name: "Bar".into(),
            fields: fields.into(),
        }
    }

    fn get(&self, field: &str) -> Option<Value> {
        match field {
            "max" => Some(Value::Int(self.max)),
            "value" => Some(Value::Int(self.value)),
            _ => None,
        }
    }

    fn set(&mut self, field: &str, v: Value) -> Result<(), EcsError> {
        let Value::Int(v) = v else {
            return Err(EcsError::TypeMismatch);
        };
        match field {
            "max" => self.max = v,
            "value" => self.value = v,
            _ => {}
        }
        self.value = self.value.min(self.max);
        Ok(())
    }
}

#[test]
fn failed_calls_restore_fields_that_depend_on_others() {
    let mut c = Client::new(Access::Control);
    c.w.registry.register::<Bar>().unwrap();
    c.w.registry.register::<Stubborn>().unwrap();
    let e = spawn(&mut c, json!({"Bar": {"max": 100}, "Stubborn": {}}));
    let set = |components: Json| json!({"entity": e, "components": components});
    c.call("set", set(json!({"Bar": {"value": 80}}))).unwrap();
    // A field that cannot be read can still be set.
    c.call("set", set(json!({"Bar": {"secret": 1}}))).unwrap();
    let before = c.w.dump();
    let change = json!({"Bar": {"max": 10}, "Stubborn": {"value": -1}});
    error(&mut c, "set", set(change));
    assert_eq!(c.w.dump(), before);
}

#[test]
fn steps_last_as_long_as_asked() {
    let mut c = Client::new(Access::Control);
    let source = "component Clock { time = 0.0 } rule run for Clock { Clock.time += dt }";
    let script = json!({"name": "clock", "source": source});
    c.call("load_script", script).unwrap();
    let e = spawn(&mut c, json!({"Clock": {}}));
    c.call("step", json!({"frames": 2, "dt": 0.25})).unwrap();
    assert_eq!(components(&mut c, &e)["Clock"]["time"], 0.5);
    c.call("step", json!({})).unwrap();
    assert_eq!(components(&mut c, &e)["Clock"]["time"], 0.5 + 1.0 / 60.0);
}

#[test]
fn many_or_long_errors_are_counted() {
    let mut c = Client::new(Access::Control);
    let rules = (0..1000).map(|i| format!("rule fail{i} for A {{ A.x = 1 / 0 }}\n"));
    let long = format!("rule {} for A {{ A.x = 1 / 0 }}\n", "r".repeat(200));
    let source = format!(
        "component A {{ x = 0 }} {long} {}",
        rules.collect::<String>()
    );
    let script = json!({"name": "s", "source": source});
    c.call("load_script", script).unwrap();
    spawn(&mut c, json!({"A": {}}));
    let long_file = format!("ü{}", "e".repeat(100_000));
    let files = ["one", &long_file, "three"].map(String::from);
    c.server.set_file_errors(files.into());
    for tool in ["step", "errors"] {
        let answer = c.call(tool, json!({})).unwrap();
        let field = if tool == "step" { "errors" } else { "runtime" };
        let listed = answer[field].as_array().unwrap();
        assert!(listed.len() > 100, "{}", listed.len());
        assert_eq!(answer["omitted"], 1001 - listed.len(), "{tool}");
    }
    let answer = c.call("errors", json!({})).unwrap();
    let missing = answer["omitted"].clone();
    let files = answer["files"].as_array().unwrap();
    assert_eq!((&files[0], &files[2]), (&json!("one"), &json!("three")));
    assert!(files[1].as_str().unwrap().starts_with("üeee"));
    // Files that do not fit are counted as well.
    c.server.set_file_errors(vec!["e".repeat(8000); 20]);
    let answer = c.call("errors", json!({})).unwrap();
    let files = answer["files"].as_array().unwrap().len();
    assert!((5..20).contains(&files), "{files}");
    assert_eq!(
        answer["omitted"],
        missing.as_u64().unwrap() + 20 - files as u64
    );
}

#[test]
fn describe_leaves_out_fields_if_there_are_too_many() {
    let mut c = Client::new(Access::Control);
    let components = (0..4000).map(|i| format!("component C{i} {{ a = 1, b = 2 }}\n"));
    let source = components.collect::<String>() + "event e { x = 1 }";
    c.call("load_script", json!({"name": "s", "source": source}))
        .unwrap();
    let world = c.call("describe", json!({})).unwrap();
    assert!(world["note"].as_str().unwrap().contains("names"));
    assert_eq!(world["components"].as_array().unwrap().len(), 4000);
    assert_eq!(world["components"][7], json!({"name": "C7"}));
    let some = json!({"names": ["C7", "e"]});
    let world = c.call("describe", some).unwrap();
    assert_eq!(world["components"].as_array().unwrap().len(), 1);
    assert_eq!(world["components"][0]["fields"][1]["name"], "b");
    assert_eq!(world["events"][0]["fields"][0]["name"], "x");
    assert!(world.get("note").is_none());
    let error = error(&mut c, "describe", json!({"names": ["C7", "f"]}));
    assert!(error.contains("'f'"), "{error}");
}

#[test]
fn long_names_are_not_repeated() {
    let mut c = game();
    let e = spawn(&mut c, json!({"Health": {}}));
    let long = "ü".repeat(500_000);
    let source = format!("rule r for {long} {{}}");
    for (tool, arguments) in [
        ("describe", json!({ &long: 1 })),
        ("describe", json!({ "names": [long] })),
        ("query", json!({ "with": [long] })),
        ("spawn", json!({"components": { &long: {} }})),
        (
            "set",
            json!({"entity": e, "components": {"Health": { &long: 1 }}}),
        ),
        ("emit", json!({ "event": long })),
        ("read_script", json!({ "name": long })),
        ("step", json!({"until": { &long: 1 }})),
        ("step", json!({"until": {"with": [long]}})),
        (
            "step",
            json!({"until": {"where": [{"component": "Health", "field": long, "op": "==", "value": 1}]}}),
        ),
        (
            "step",
            json!({"until": {"where": [{"component": "Health", "field": "value", "op": long, "value": 1}]}}),
        ),
        ("load_script", json!({"name": long, "source": ""})),
        ("load_script", json!({"name": "x", "source": source})),
    ] {
        let error = error(&mut c, tool, arguments);
        assert!(error.len() < 70_000, "{tool}: {}", error.len());
    }
    let answer = c.request("tools/call", json!({ "name": long }));
    assert!(answer.to_string().len() < 5_000);
    let answer = c.request(&long, json!({}));
    assert!(answer.to_string().len() < 5_000);
    let old = json!({"io.modelcontextprotocol/protocolVersion": long});
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "ping", "params": {"_meta": old}});
    let answer = c.send(&request.to_string()).unwrap();
    assert_eq!(answer["error"]["code"], -32022);
    assert!(answer.to_string().len() < 5_000);
}

#[test]
fn a_new_script_with_errors_leaves_nothing_behind() {
    let mut c = Client::new(Access::Control);
    let source = "component A { n = 0, zero = 0 }
        fiber f for A { A.n += 1 A.n = 1 / A.zero }";
    c.call("load_script", json!({"name": "game", "source": source}))
        .unwrap();
    let e = spawn(&mut c, json!({"A": {}}));
    c.call("step", json!({"frames": 3})).unwrap();
    let errors = c.call("errors", json!({})).unwrap();
    assert_eq!(errors["runtime"][0]["count"], 1);

    let uses_later = json!({"name": "bad", "source": "rule r for Later {}"});
    let error = error(&mut c, "load_script", uses_later.clone());
    assert!(!error.contains("previous version"), "{error}");
    // Neither did the errors go away nor the fiber start again.
    assert_eq!(c.call("errors", json!({})).unwrap(), errors);
    c.call("step", json!({"frames": 3})).unwrap();
    assert_eq!(components(&mut c, &e)["A"]["n"], 1);
    // It has no place in the order yet, and does not wait.
    let later = json!({"name": "later", "source": "component Later {}"});
    c.call("load_script", later).unwrap();
    let scripts = |c: &mut Client| c.call("describe", json!({})).unwrap()["scripts"].clone();
    assert_eq!(scripts(&mut c), json!(["game", "later"]));
    c.call("load_script", uses_later).unwrap();
    assert_eq!(scripts(&mut c), json!(["game", "later", "bad"]));
}

#[test]
fn a_script_that_never_ran_can_still_wait() {
    let mut c = game();
    // As the program does with files.
    let source = "rule r for Later {}";
    engine_script::load("file", source, &mut c.w, &mut c.s).unwrap_err();
    let read = c.call("read_script", json!({"name": "file"})).unwrap();
    assert_eq!(read, json!({"source": null, "waiting": source}));
    let newer = "rule newer for Later {}";
    error(
        &mut c,
        "load_script",
        json!({"name": "file", "source": newer}),
    );
    let read = c.call("read_script", json!({"name": "file"})).unwrap();
    assert_eq!(read["waiting"], newer);
}

#[test]
fn describe_says_if_even_the_names_are_too_long() {
    let mut c = Client::new(Access::Control);
    let long = "x".repeat(190);
    let source: String = (0..2000)
        .map(|i| format!("component {long}{i} {{}}\n"))
        .collect();
    c.call("load_script", json!({"name": "s", "source": source}))
        .unwrap();
    assert!(error(&mut c, "describe", json!({})).contains("262144"));
}

#[test]
fn the_script_guide_describes_the_language() {
    let mut c = Client::new(Access::Read);
    let answer = c.request(
        "tools/call",
        json!({"name": "script_guide", "arguments": {}}),
    );
    let text = answer["result"]["content"][0]["text"].as_str().unwrap();
    assert_eq!(text, engine_script::LANGUAGE);
}

#[test]
fn scripts_can_be_checked_without_loading_them() {
    let mut c = game();
    let before = (c.call("describe", json!({})), c.w.dump());
    let mut check = |name: &str, source: &str| {
        let script = json!({"name": name, "source": source});
        c.call("check_script", script).unwrap()
    };
    let fine = json!({"errors": [], "omitted": 0});
    assert_eq!(check("new", "rule r for Health { add Dead }"), fine);
    let wrong = json!({"errors": ["new:1:12: unknown component 'X'"], "omitted": 0});
    assert_eq!(check("new", "rule r for X {}"), wrong);
    // Under its own name, a script may declare its components again.
    assert_eq!(check("game", GAME), fine);
    assert_ne!(check("new", GAME), fine);
    let long = check("new", &format!("rule r for {} {{}}", "x".repeat(300_000)));
    assert!(long.to_string().len() < 70_000);
    assert_eq!((c.call("describe", json!({})), c.w.dump()), before);
    let no_name = json!({"name": "", "source": ""});
    assert!(error(&mut c, "check_script", no_name).contains("name"));
}

#[test]
fn loaded_scripts_can_be_read() {
    let mut c = game();
    let read = |c: &mut Client, name: &str| c.call("read_script", json!({ "name": name }));
    let running = json!({"source": GAME, "waiting": null});
    assert_eq!(read(&mut c, "game"), Ok(running));
    error(
        &mut c,
        "load_script",
        json!({"name": "game", "source": "rule"}),
    );
    let waiting = json!({"source": GAME, "waiting": "rule"});
    assert_eq!(read(&mut c, "game"), Ok(waiting));
    let unknown = read(&mut c, "gome").unwrap_err();
    assert!(
        unknown.contains("'gome'") && unknown.contains("game"),
        "{unknown}"
    );
    // An empty script is a removed one.
    c.call("load_script", json!({"name": "game", "source": ""}))
        .unwrap();
    assert!(read(&mut c, "game").is_err());
    let long = format!("// {}", "x".repeat(300_000));
    c.call("load_script", json!({"name": "long", "source": long}))
        .unwrap();
    assert!(read(&mut c, "long").unwrap_err().contains("262144"));
}

const COUNTER: &str = "
component Count { n = 0, half = 0.0, last = 100 }
component Done {}
component Mark { of = none, text = \"a\" }
rule count for Count {
    Count.n += 1
    Count.half += 0.5
    if Count.n == 5 { add Done }
    if Count.n == Count.last { despawn }
}
";

fn counter() -> Client {
    let mut c = Client::new(Access::Control);
    let script = json!({"name": "count", "source": COUNTER});
    c.call("load_script", script).unwrap();
    c
}

fn step_until(c: &mut Client, until: Json) -> (Json, Json, Json) {
    let answer = c
        .call("step", json!({"frames": 50, "until": until}))
        .unwrap();
    let part = |name: &str| answer.get(name).cloned().expect(name);
    (part("frames"), part("stopped"), part("found"))
}

#[test]
fn steps_stop_at_a_condition() {
    let compare = |field: &str, op: &str, value: Json| json!([{"component": "Count", "field": field, "op": op, "value": value}]);
    for (until, frames) in [
        (json!({"with": ["Done"]}), 5),
        (json!({"with": ["Count"], "without": ["Done"]}), 1),
        (
            json!({"with": ["Count"], "without": ["Done"], "none": true}),
            5,
        ),
        (json!({"where": compare("n", "==", json!(7))}), 7),
        (json!({"where": compare("n", ">", json!(7))}), 8),
        (json!({"where": compare("n", ">=", json!(7))}), 7),
        (json!({"where": compare("n", "!=", json!(1))}), 2),
        (
            json!({"where": compare("n", "<", json!(1)), "none": true}),
            1,
        ),
        (
            json!({"where": compare("half", "<=", json!(2)), "none": true}),
            5,
        ),
        (
            json!({"where": compare("half", ">=", json!(3)), "with": ["Done"]}),
            6,
        ),
    ] {
        let mut c = counter();
        spawn(&mut c, json!({"Mark": {}}));
        let e = spawn(&mut c, json!({"Count": {}}));
        let found = if until["none"] == true { Json::Null } else { e };
        let want = (json!(frames), json!("condition"), found);
        assert_eq!(step_until(&mut c, until.clone()), want, "{until}");
        let world = c.call("describe", json!({})).unwrap();
        assert_eq!(world["frame"], frames);
    }
    // It never becomes true.
    let mut c = counter();
    let e = spawn(&mut c, json!({"Mark": {}}));
    let marked = json!({"with": ["Mark"], "none": true});
    assert_eq!(
        step_until(&mut c, marked),
        (json!(50), Json::Null, Json::Null)
    );
    c.call("despawn", json!({ "entity": e })).unwrap();
    let never = json!({"with": ["Done"]});
    assert_eq!(
        step_until(&mut c, never),
        (json!(50), Json::Null, Json::Null)
    );
    // It becomes true in the last frame.
    spawn(&mut c, json!({"Count": {}}));
    let last = json!({"frames": 5, "until": {"with": ["Done"]}});
    assert_eq!(c.call("step", last).unwrap()["stopped"], "condition");
}

#[test]
fn steps_can_watch_one_entity() {
    let mut c = counter();
    spawn(&mut c, json!({"Count": {"n": 3}}));
    let e = spawn(&mut c, json!({"Count": {"last": 9}}));
    let done = json!({"entity": e, "with": ["Done"]});
    assert_eq!(
        step_until(&mut c, done),
        (json!(5), json!("condition"), e.clone())
    );
    // It is gone before it matches.
    let count = json!({"component": "Count", "field": "n", "op": ">", "value": 20});
    let never = json!({"entity": e, "where": [count]});
    assert_eq!(
        step_until(&mut c, never),
        (json!(4), json!("entity is gone"), Json::Null)
    );
    let dead = json!({"until": {"entity": e, "none": true}});
    assert!(error(&mut c, "step", dead).contains("dead"));

    let e = spawn(&mut c, json!({"Count": {"last": 9}}));
    let without = json!({"entity": e, "without": ["Mark"]});
    assert_eq!(step_until(&mut c, without).0, 1);
    let without = json!({"entity": e, "without": ["Count"], "none": true});
    assert_eq!(step_until(&mut c, without).0, 1);
    let gone = json!({"entity": e, "none": true});
    assert_eq!(
        step_until(&mut c, gone),
        (json!(7), json!("condition"), Json::Null)
    );

    let e = spawn(&mut c, json!({"Count": {}}));
    let text = json!({"component": "Mark", "field": "text", "op": "==", "value": "a"});
    let of = json!({"component": "Mark", "field": "of", "op": "==", "value": e});
    let mark = spawn(&mut c, json!({"Mark": {"of": e}}));
    let both = json!({"where": [text, of]});
    assert_eq!(
        step_until(&mut c, both),
        (json!(1), json!("condition"), mark)
    );
}

#[test]
fn wrong_conditions_run_no_frame() {
    let mut c = counter();
    let where_ = |field: &str, op: &str, value: Json| {
        let part = json!({"component": "Count", "field": field, "op": op, "value": value});
        json!({ "where": [part] })
    };
    let text = json!({"component": "Mark", "field": "text", "op": "<", "value": "b"});
    for (until, part) in [
        (json!(1), "object"),
        (json!({}), "empty"),
        (json!({"whit": []}), "'whit'"),
        (json!({"with": "Count"}), "with"),
        (json!({"with": ["Cuont"]}), "'Cuont'"),
        (json!({"entity": 1}), "entity"),
        (json!({"entity": {"id": 9, "gen": 0}}), "dead"),
        (json!({"with": [], "none": 1}), "none"),
        (json!({"where": {}}), "where"),
        (json!({"where": [1]}), "where"),
        (json!({"where": [{"component": "Count"}]}), "where"),
        (
            json!({"where": [{"component": "Count", "field": "n", "op": "==", "value": 1, "x": 1}]}),
            "where",
        ),
        (
            json!({"where": vec![json!({"component": "Count", "field": "n", "op": "==", "value": 1}); 21]}),
            "20",
        ),
        (where_("m", "==", json!(1)), "'m'"),
        (where_("n", "=", json!(1)), "'='"),
        (where_("n", "==", json!("1")), "int"),
        (json!({"where": [text]}), "number"),
    ] {
        let error = error(&mut c, "step", json!({ "until": until }));
        assert!(error.contains(part), "{until}: {error}");
    }
    assert_eq!(c.call("describe", json!({})).unwrap()["frame"], 0);
}

#[test]
fn conditions_treat_nan_like_scripts_do() {
    let source = "component F { nan = 0.0 } rule r for F { F.nan = 0.0 / 0.0 }";
    for (op, frames) in [
        ("==", 50),
        ("<", 50),
        ("<=", 50),
        (">", 50),
        (">=", 50),
        ("!=", 1),
    ] {
        let mut c = Client::new(Access::Control);
        c.call("load_script", json!({"name": "s", "source": source}))
            .unwrap();
        spawn(&mut c, json!({"F": {}}));
        let part = json!({"component": "F", "field": "nan", "op": op, "value": 1.0});
        assert_eq!(
            step_until(&mut c, json!({ "where": [part] })).0,
            frames,
            "{op}"
        );
    }
}

#[test]
fn checks_count_the_errors_they_leave_out() {
    let mut c = Client::new(Access::Read);
    // The name is part of every error.
    let name = "n".repeat(4000);
    let source = "rule r for B {} ".repeat(500);
    let answer = c
        .call("check_script", json!({"name": name, "source": source}))
        .unwrap();
    let listed = answer["errors"].as_array().unwrap().len();
    assert!((5..50).contains(&listed), "{listed}");
    assert_eq!(answer["omitted"], 101 - listed);
}
