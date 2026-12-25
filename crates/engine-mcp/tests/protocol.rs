mod common;

use common::{meta, tool_names, Client};
use engine_mcp::Access;
use serde_json::{json, Value as Json};

const VERSIONS: [&str; 3] = ["2026-07-28", "2025-11-25", "2025-06-18"];
const SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";

/// A request as clients before 2026-07-28 send it.
fn old(method: &str, params: Json) -> String {
    json!({"jsonrpc": "2.0", "id": 5, "method": method, "params": params}).to_string()
}

fn initialize(version: &str) -> String {
    let info = json!({"name": "test", "version": "1"});
    let params = json!({"protocolVersion": version, "capabilities": {}, "clientInfo": info});
    old("initialize", params)
}

#[test]
fn old_clients_shake_hands() {
    for (asked, agreed) in [
        ("2025-11-25", "2025-11-25"),
        ("2025-06-18", "2025-06-18"),
        ("1999-01-01", "2025-11-25"),
    ] {
        let mut c = Client::new(Access::Control);
        let answer = c.send(&initialize(asked)).unwrap();
        assert_eq!(answer["id"], 5);
        let result = &answer["result"];
        assert_eq!(result["protocolVersion"], agreed);
        assert_eq!(result["capabilities"], json!({"tools": {}}));
        assert_eq!(result["serverInfo"]["name"], "aegine");
        assert!(result["instructions"].is_string());
        assert!(result.get("resultType").is_none());

        let ready = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        assert_eq!(c.send(ready), None);
        let ping = c.send(&old("ping", json!({}))).unwrap();
        assert_eq!(ping["result"], json!({}));
        let list = c.send(r#"{"jsonrpc":"2.0","id":5,"method":"tools/list"}"#);
        let list = list.unwrap();
        assert!(tool_names(&list).contains(&"describe"));
        assert!(list["result"].get("ttlMs").is_none());
        let call = old("tools/call", json!({"name": "describe"}));
        let result = &c.send(&call).unwrap()["result"];
        assert_eq!(result["isError"], false);
        assert!(result.get("resultType").is_none());
        let discover = c.send(&old("server/discover", json!({}))).unwrap();
        assert_eq!(discover["error"]["code"], -32601);
    }
}

#[test]
fn new_clients_need_no_handshake() {
    let mut c = Client::new(Access::Control);
    let discover = &c.request("server/discover", json!({}))["result"];
    assert_eq!(discover["supportedVersions"], json!(VERSIONS));
    assert_eq!(discover["capabilities"], json!({"tools": {}}));
    assert!(discover["instructions"].is_string());
    let list = &c.request("tools/list", json!({}))["result"];
    for result in [discover, list] {
        assert_eq!(result["ttlMs"], 3_600_000);
        assert_eq!(result["cacheScope"], "public");
    }
    let call = &c.request("tools/call", json!({"name": "describe"}))["result"];
    for result in [discover, list, call] {
        assert_eq!(result["resultType"], "complete");
        assert_eq!(result["_meta"][SERVER_INFO]["name"], "aegine");
    }
    for tool in list["tools"].as_array().unwrap() {
        assert_eq!(tool["inputSchema"]["type"], "object", "{tool}");
        assert!(tool["description"].as_str().unwrap().len() > 20, "{tool}");
        assert!(tool["annotations"]["readOnlyHint"].is_boolean(), "{tool}");
    }
}

#[test]
fn new_requests_are_checked() {
    let mut c = Client::new(Access::Control);
    let mut error = |method: &str, meta: Json| {
        let answer = c.send(&old(method, json!({"_meta": meta}))).unwrap();
        answer["error"].clone()
    };
    let unsupported = error("tools/list", meta("2030-01-01"));
    assert_eq!(unsupported["code"], -32022);
    let data = json!({"supported": VERSIONS, "requested": "2030-01-01"});
    assert_eq!(unsupported["data"], data);
    // This version exists, but it has no requests like this one.
    assert_eq!(error("tools/list", meta("2025-11-25"))["code"], -32022);

    let mut incomplete = meta("2026-07-28");
    incomplete["io.modelcontextprotocol/clientCapabilities"].take();
    assert_eq!(error("tools/list", incomplete)["code"], -32602);
    let number = json!({"io.modelcontextprotocol/protocolVersion": 1});
    assert_eq!(error("tools/list", number)["code"], -32602);
    assert_eq!(error("ping", meta("2026-07-28"))["code"], -32601);
    assert_eq!(error("initialize", meta("2026-07-28"))["code"], -32601);
}

#[test]
fn requests_before_a_handshake_are_refused() {
    let mut c = Client::new(Access::Control);
    let answer = c.send(&old("tools/list", json!({}))).unwrap();
    assert_eq!(answer["error"]["code"], -32602);
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(message.contains("initialize"), "{message}");
    let ping = c.send(&old("ping", json!({}))).unwrap();
    assert_eq!(ping["result"], json!({}));
    let answer = c.send(&old("initialize", json!({}))).unwrap();
    assert_eq!(answer["error"]["code"], -32602);
    let answer = c.send(&old("tools/list", json!({}))).unwrap();
    assert_eq!(answer["error"]["code"], -32602);
}

#[test]
fn broken_messages_get_an_error() {
    let mut c = Client::new(Access::Control);
    c.send(&initialize("2025-11-25")).unwrap();
    let null = Json::Null;
    let deep = "[".repeat(100_000);
    let deep_arguments = format!(r#"{{"id":5,"params":{}"#, r#"{"a":"#.repeat(100_000));
    let call = |params| old("tools/call", params);
    for (message, code, id) in [
        ("", -32700, &null),
        ("{", -32700, &null),
        (r#"{"jsonrpc":"2.0"} x"#, -32700, &null),
        (&deep, -32700, &null),
        (&deep_arguments, -32700, &null),
        ("1", -32600, &null),
        ("[]", -32600, &null),
        (
            r#"[{"jsonrpc":"2.0","id":5,"method":"ping"}]"#,
            -32600,
            &null,
        ),
        ("{}", -32600, &null),
        (r#"{"id":5,"method":"ping"}"#, -32600, &json!(5)),
        (
            r#"{"jsonrpc":"1.0","id":5,"method":"ping"}"#,
            -32600,
            &json!(5),
        ),
        (r#"{"jsonrpc":"2.0","id":5}"#, -32600, &json!(5)),
        (r#"{"jsonrpc":"2.0","id":5,"method":7}"#, -32600, &json!(5)),
        (
            r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#,
            -32600,
            &null,
        ),
        (
            r#"{"jsonrpc":"2.0","id":1.5,"method":"ping"}"#,
            -32600,
            &null,
        ),
        (
            r#"{"jsonrpc":"2.0","id":{},"method":"ping"}"#,
            -32600,
            &null,
        ),
        (&old("ping", json!([])), -32602, &json!(5)),
        (&old("fly", json!({})), -32601, &json!(5)),
        (&call(json!({})), -32602, &json!(5)),
        (&call(json!({"name": "fly"})), -32602, &json!(5)),
        (
            &call(json!({"name": "describe", "arguments": 1})),
            -32602,
            &json!(5),
        ),
    ] {
        let start = &message[..message.len().min(80)];
        let answer = c.send(message).unwrap();
        assert_eq!(answer["error"]["code"], code, "{start}");
        assert!(answer["error"]["message"].is_string(), "{start}");
        assert_eq!(answer.get("id"), Some(id), "{start}");
        assert!(answer.get("result").is_none(), "{start}");
        let ping = c.send(&old("ping", json!({}))).unwrap();
        assert_eq!(ping["result"], json!({}));
    }
    for silent in [
        r#"{"jsonrpc":"2.0","method":"tools/call","params":{"name":"describe"}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}}"#,
        r#"{"jsonrpc":"2.0","id":9,"result":{}}"#,
        r#"{"jsonrpc":"2.0","id":9,"error":{"code":1,"message":""}}"#,
    ] {
        assert_eq!(c.send(silent), None, "{silent}");
    }
}

#[test]
fn ids_come_back_unchanged() {
    let mut c = Client::new(Access::Control);
    for id in [
        json!(7),
        json!("a\nb"),
        json!(-1),
        json!(u64::MAX),
        json!(""),
    ] {
        let ping = json!({"jsonrpc": "2.0", "id": id, "method": "ping"});
        assert_eq!(c.send(&ping.to_string()).unwrap()["id"], id);
    }
}

#[test]
fn reading_only_hides_the_other_tools() {
    let mut c = Client::new(Access::Read);
    let list = c.request("tools/list", json!({}));
    assert_eq!(
        tool_names(&list),
        [
            "describe",
            "query",
            "get",
            "errors",
            "script_guide",
            "read_script",
            "check_script"
        ]
    );
    let tools = list["result"]["tools"].as_array().unwrap();
    let reads = |t: &Json| t["annotations"]["readOnlyHint"] == true;
    assert!(tools.iter().all(reads));
    let spawn = json!({"name": "spawn", "arguments": {"components": {}}});
    let refused = c.request("tools/call", spawn);
    assert_eq!(refused["error"]["code"], -32602);
    assert_eq!(c.w.entity_count(), 0);

    let mut c = Client::new(Access::Control);
    let list = c.request("tools/list", json!({}));
    assert_eq!(tool_names(&list).len(), 14);
}
