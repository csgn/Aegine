mod common;

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use common::meta;
use serde_json::{json, Value as Json};

/// A new folder that is removed at the end.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("aegine-mcp-{}-{name}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Folder(path)
    }

    fn write(&self, file: &str, text: &str) -> PathBuf {
        let path = self.0.join(file);
        fs::write(&path, text).unwrap();
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The running program.
struct Program {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

fn command() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_aegine-mcp"));
    command.stdin(Stdio::piped()).stdout(Stdio::piped());
    command.stderr(Stdio::piped());
    command
}

impl Program {
    fn start(options: &[&str], scripts: &[&Path]) -> Program {
        let mut child = command().args(options).args(scripts).spawn().unwrap();
        Program {
            input: child.stdin.take().unwrap(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
        }
    }

    fn send(&mut self, line: &[u8]) {
        self.input.write_all(line).unwrap();
        self.input.write_all(b"\n").unwrap();
    }

    fn receive(&mut self) -> Json {
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        let answer: Json = serde_json::from_str(&line).expect(&line);
        assert_eq!(answer["jsonrpc"], "2.0");
        answer
    }

    fn ask(&mut self, message: Json) -> Json {
        self.send(message.to_string().as_bytes());
        self.receive()
    }

    fn call(&mut self, tool: &str, arguments: Json) -> Json {
        let params = json!({"name": tool, "arguments": arguments, "_meta": meta("2026-07-28")});
        let answer = self.ask(json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params,
        }));
        let text = answer["result"]["content"][0]["text"].as_str();
        serde_json::from_str(text.unwrap()).unwrap()
    }

    /// Ends the input. Returns the exit code.
    fn end(mut self) -> Option<i32> {
        drop(self.input);
        let mut rest = String::new();
        assert_eq!(self.output.read_line(&mut rest).unwrap(), 0, "{rest}");
        self.child.wait().unwrap().code()
    }
}

#[test]
fn answers_over_stdio_and_ends_with_its_input() {
    let folder = Folder::new("stdio");
    let a = folder.write("a.script", "component A { x = 1 }");
    let b = folder.write("b.script", "rule grow for A { A.x += 1 }");
    let mut p = Program::start(&[], &[&a, &b]);
    let world = p.call("describe", json!({}));
    assert_eq!(world["scripts"], json!([a, b]));
    assert_eq!(world["systems"], json!(["grow"]));
    p.call("spawn", json!({"components": {"A": {}}}));
    p.call("step", json!({"frames": 5}));
    let found = p.call("query", json!({"with": ["A"]}));
    assert_eq!(found["result"]["entities"][0]["components"]["A"]["x"], 6);

    // The same process also serves an older client. It ignores empty lines, and
    // a carriage return before the line break.
    let info = json!({"name": "test", "version": "1"});
    let params = json!({"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": info});
    let start = json!({"jsonrpc": "2.0", "id": 2, "method": "initialize", "params": params});
    assert_eq!(p.ask(start)["result"]["protocolVersion"], "2025-11-25");
    p.send(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    p.send(b"");
    p.send(b"  \r");
    p.send(b"{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"ping\"}\r");
    let answer = p.receive();
    assert_eq!((&answer["id"], &answer["result"]), (&json!(3), &json!({})));

    // The last line may lack its line break.
    let ping = br#"{"jsonrpc":"2.0","id":4,"method":"ping"}"#;
    p.input.write_all(ping).unwrap();
    let Program {
        mut child,
        input,
        mut output,
    } = p;
    drop(input);
    let mut rest = String::new();
    output.read_line(&mut rest).unwrap();
    assert!(rest.contains(r#""id":4"#), "{rest}");
    assert_eq!(child.wait().unwrap().code(), Some(0));
}

#[test]
fn picks_up_a_saved_script() {
    let folder = Folder::new("saved");
    let a = folder.write("a.script", "component A { x = 1 }");
    let mut p = Program::start(&[], &[&a]);
    let components = |p: &mut Program| p.call("describe", json!({}))["components"].clone();
    assert_eq!(components(&mut p)[0]["fields"][0]["name"], "x");
    for name in ["first", "second", "third_one"] {
        folder.write("a.script", &format!("component A {{ {name} = 1 }}"));
        assert_eq!(components(&mut p)[0]["fields"][0]["name"], name);
    }
    // A version from the client stays until the file is saved again.
    let source = "component A { mine = 1 }";
    p.call("load_script", json!({"name": a, "source": source}));
    assert_eq!(components(&mut p)[0]["fields"][0]["name"], "mine");
    assert_eq!(components(&mut p)[0]["fields"][0]["name"], "mine");
    folder.write("a.script", "component A { saved = 1 }");
    assert_eq!(components(&mut p)[0]["fields"][0]["name"], "saved");
    assert_eq!(p.end(), Some(0));
}

#[test]
fn reports_broken_and_missing_files() {
    let folder = Folder::new("broken");
    let a = folder.write("a.script", "component A { x = 1 }");
    let b = folder.write("b.script", "rule r for B { B.x += 1 }");
    let missing = folder.0.join("c.script");
    let mut p = Program::start(&[], &[&a, &b, &missing]);
    let files = |p: &mut Program| p.call("errors", json!({}))["files"].clone();
    for _ in 0..2 {
        let errors = files(&mut p);
        let errors: Vec<&str> = (0..2).map(|i| errors[i].as_str().unwrap()).collect();
        assert!(errors[0].contains("b.script:1:12: "), "{errors:?}");
        assert!(errors[1].contains("c.script"), "{errors:?}");
    }
    let world = p.call("describe", json!({}));
    assert_eq!(world["scripts"], json!([a]));
    // Another file brings what the broken one needs.
    folder.write("a.script", "component A { x = 1 } component B { x = 1 }");
    assert_eq!(files(&mut p).as_array().unwrap().len(), 1);
    folder.write("c.script", "component C {}");
    assert_eq!(files(&mut p), json!([]));
    let world = p.call("describe", json!({}));
    assert_eq!(world["systems"], json!(["r"]));
    assert_eq!(world["components"].as_array().unwrap().len(), 3);

    folder.write("a.script", "component A {");
    let errors = files(&mut p);
    assert!(errors[0].as_str().unwrap().contains("a.script:1:"));
    assert_eq!(p.call("describe", json!({}))["systems"], json!(["r"]));
    assert_eq!(p.end(), Some(0));
}

#[test]
fn reads_only_if_told_so() {
    let mut p = Program::start(&["--read-only"], &[]);
    let params = json!({ "_meta": meta("2026-07-28") });
    let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": params});
    let list = p.ask(list);
    assert_eq!(common::tool_names(&list).len(), 7);
    assert_eq!(p.end(), Some(0));
}

#[test]
fn refuses_unknown_options() {
    let output = command().arg("--fast").output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    let message = String::from_utf8(output.stderr).unwrap();
    assert!(message.contains("--fast") && message.contains("--read-only"));
}

#[test]
fn very_long_lines_are_refused() {
    let mut p = Program::start(&[], &[]);
    let method = "x".repeat((4 << 20) - 100);
    let longest = json!({"jsonrpc": "2.0", "id": 1, "method": method});
    assert_eq!(p.ask(longest)["error"]["code"], -32602);
    let long = json!({"jsonrpc": "2.0", "id": 1, "method": "x".repeat(4 << 20)});
    let answer = p.ask(long);
    assert_eq!(answer["error"]["code"], -32600);
    assert_eq!(answer["id"], Json::Null);
    p.send(b"{\"id\": \"\xff\"}");
    assert_eq!(p.receive()["error"]["code"], -32700);
    let ping = json!({"jsonrpc": "2.0", "id": 2, "method": "ping"});
    assert_eq!(p.ask(ping)["result"], json!({}));
    assert_eq!(p.end(), Some(0));
}

#[test]
fn files_keep_their_order_even_if_they_come_later() {
    let folder = Folder::new("order");
    let a = folder.write("a.script", "component A {}");
    let b = folder.0.join("b.script");
    let c = folder.write("c.script", "rule r for B {}");
    let mut p = Program::start(&[], &[&a, &b, &c]);
    let errors = p.call("errors", json!({}));
    assert_eq!(errors["files"].as_array().unwrap().len(), 2);
    folder.write("b.script", "component B {}");
    assert_eq!(p.call("errors", json!({}))["files"], json!([]));
    let world = p.call("describe", json!({}));
    assert_eq!(world["scripts"], json!([a, b, c]));
    assert_eq!(world["systems"], json!(["r"]));
}

#[test]
fn a_broken_file_does_not_replace_the_version_of_the_client() {
    let folder = Folder::new("client");
    let a = folder.write("a.script", "component A {}");
    let b = folder.write("b.script", "rule file for B {}");
    let mut p = Program::start(&[], &[&a, &b]);
    let systems = |p: &mut Program| p.call("describe", json!({}))["systems"].clone();
    let source = "rule mine for A {}";
    p.call("load_script", json!({"name": b, "source": source}));
    assert_eq!(systems(&mut p), json!(["mine"]));
    assert_eq!(p.call("errors", json!({}))["files"], json!([]));
    folder.write("a.script", "component A {} component B {}");
    assert_eq!(systems(&mut p), json!(["mine"]));
    folder.write("b.script", "rule file_again for B {}");
    assert_eq!(systems(&mut p), json!(["file_again"]));
}

#[test]
fn errors_of_files_are_up_to_date_after_the_client_loads_a_script() {
    let folder = Folder::new("current");
    let a = folder.write("a.script", "component A {}");
    let b = folder.write("b.script", "rule r for B, C {}");
    let mut p = Program::start(&[], &[&a, &b]);
    let error = |p: &mut Program| p.call("errors", json!({}))["files"][0].to_string();
    assert!(error(&mut p).contains("'B'"));
    let source = "component A {} component B {}";
    p.call("load_script", json!({"name": a, "source": source}));
    let now = error(&mut p);
    assert!(!now.contains("'B'") && now.contains("'C'"), "{now}");
}

/// Many clients never read stderr, or close it.
#[test]
fn stderr_does_not_matter() {
    let folder = Folder::new("stderr");
    let rules = "rule r for Nothing {}\n".repeat(3000);
    let a = folder.write("a.script", &rules);
    let mut p = Program::start(&[], &[&a]);
    // Not read, although all errors together do not fit into a pipe.
    let errors = p.call("errors", json!({}));
    let error = errors["files"][0].as_str().unwrap();
    assert!(error.contains("a.script:1:"), "{error}");
    drop(p.child.stderr.take());
    folder.write("a.script", "rule");
    p.call("describe", json!({}));
    assert_eq!(p.end(), Some(0));
}

/// Many editors empty a file before they write it.
#[test]
fn an_emptied_file_must_stay_empty_for_a_second() {
    let folder = Folder::new("emptied");
    let a = folder.write("a.script", "component A {}");
    let good = "rule one for A {}";
    let b = folder.write("b.script", good);
    let mut p = Program::start(&[], &[&a, &b]);
    let systems = |p: &mut Program| p.call("describe", json!({}))["systems"].clone();
    for broken in ["rule", "rule two for Nothing {}"] {
        assert_eq!(systems(&mut p), json!(["one"]));
        folder.write("b.script", broken);
        assert_eq!(systems(&mut p), json!(["one"]));
        assert_eq!(
            p.call("errors", json!({}))["files"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        folder.write("a.script", &format!("component A {{}} // {broken}"));
        folder.write("b.script", "");
        assert_eq!(systems(&mut p), json!(["one"]));
        folder.write("b.script", good);
    }
    assert_eq!(p.call("errors", json!({}))["files"], json!([]));
    folder.write("b.script", "");
    std::thread::sleep(std::time::Duration::from_millis(1100));
    assert_eq!(systems(&mut p), json!([]));
}

#[test]
fn unreadable_files_are_reported_until_they_are_fixed() {
    let folder = Folder::new("unreadable");
    let a = folder.write("a.script", "component A {}");
    fs::write(&a, b"component \xff {}").unwrap();
    let mut p = Program::start(&[], &[&a]);
    let error = |p: &mut Program| p.call("errors", json!({}))["files"][0].to_string();
    for _ in 0..2 {
        assert!(error(&mut p).contains("UTF-8"));
    }
    fs::remove_file(&a).unwrap();
    assert!(error(&mut p).contains("cannot read"));
    folder.write("a.script", "component A {}");
    assert_eq!(p.call("errors", json!({}))["files"], json!([]));
    assert_eq!(p.call("describe", json!({}))["scripts"], json!([a]));
}

#[test]
fn a_waiting_version_of_the_client_is_kept() {
    let folder = Folder::new("waits");
    let a = folder.write("a.script", "component A {}");
    let b = folder.write("b.script", "rule file for B {}");
    let mut p = Program::start(&[], &[&a, &b]);
    let mine = "rule mine for C {}";
    let params = json!({
        "name": "load_script",
        "arguments": {"name": b, "source": mine},
        "_meta": meta("2026-07-28"),
    });
    let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params});
    assert_eq!(p.ask(call)["result"]["isError"], true);
    // The version in the file no longer waits.
    assert_eq!(p.call("errors", json!({}))["files"], json!([]));
    p.call(
        "load_script",
        json!({"name": "other", "source": "component Other {}"}),
    );
    let read = p.call("read_script", json!({ "name": b }));
    assert_eq!(read["waiting"], mine);
    folder.write("a.script", "component A {} component C {}");
    assert_eq!(p.call("describe", json!({}))["systems"], json!(["mine"]));
}
