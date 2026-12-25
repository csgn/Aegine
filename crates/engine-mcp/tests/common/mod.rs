//! Helpers shared by the tests.
#![allow(dead_code)]

use engine_core::{Schedule, World};
use engine_mcp::{Access, Server};
use serde_json::{json, Value as Json};

pub struct Client {
    pub server: Server,
    pub w: World,
    pub s: Schedule,
}

impl Client {
    pub fn new(access: Access) -> Client {
        Client {
            server: Server::new(access),
            w: World::new(),
            s: Schedule::default(),
        }
    }

    /// Sends a line and returns the answer.
    pub fn send(&mut self, line: &str) -> Option<Json> {
        let answer = self.server.handle(line, &mut self.w, &mut self.s)?;
        assert!(!answer.contains('\n'), "{answer}");
        let answer: Json = serde_json::from_str(&answer).unwrap();
        assert_eq!(answer["jsonrpc"], "2.0");
        Some(answer)
    }

    /// Sends a request of the current protocol version.
    pub fn request(&mut self, method: &str, mut params: Json) -> Json {
        params["_meta"] = meta("2026-07-28");
        let message = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let answer = self.send(&message.to_string()).unwrap();
        assert_eq!(answer["id"], 1);
        answer
    }

    /// Calls a tool. Returns its result, or its error message.
    pub fn call(&mut self, tool: &str, arguments: Json) -> Result<Json, String> {
        let params = json!({"name": tool, "arguments": arguments});
        let answer = self.request("tools/call", params);
        let result = &answer["result"];
        let [content] = &result["content"].as_array().expect("a result")[..] else {
            panic!("{answer}")
        };
        assert_eq!(content["type"], "text");
        let text = content["text"].as_str().unwrap();
        if result["isError"] == true {
            return Err(text.to_owned());
        }
        Ok(serde_json::from_str(text).unwrap())
    }
}

pub fn meta(version: &str) -> Json {
    json!({
        "io.modelcontextprotocol/protocolVersion": version,
        "io.modelcontextprotocol/clientCapabilities": {},
    })
}

pub fn tool_names(list: &Json) -> Vec<&str> {
    let tools = list["result"]["tools"].as_array().unwrap();
    tools.iter().map(|t| t["name"].as_str().unwrap()).collect()
}
