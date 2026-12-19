use std::{fs, path::Path, time::Duration};

use serde_json::{Value, json};

use crate::policy::{Result, Selection};

const PROTOCOL: &str = "2026-07-28";

pub struct Mcp {
    agent: ureq::Agent,
    url: String,
    token: String,
}

impl Mcp {
    pub fn open(dir: &Path) -> Result<Self> {
        let url = fs::read_to_string(dir.join("url")).map_err(|_| "missing endpoint")?;
        let token = fs::read_to_string(dir.join("token")).map_err(|_| "missing credential")?;
        if token.trim().is_empty() {
            return Err("empty credential");
        }
        let agent = ureq::Agent::config_builder()
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(25)))
            .build()
            .into();
        Ok(Self { agent, url, token })
    }

    pub fn call(&self, mut params: Value) -> Result<Value> {
        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": PROTOCOL,
            "io.modelcontextprotocol/clientCapabilities": {},
        });
        let name = params["name"].as_str().ok_or("missing tool")?;
        let body = json!({"jsonrpc":"2.0", "id":1, "method":"tools/call", "params":params});
        let mut response = self
            .agent
            .post(self.url.trim())
            .header("Authorization", format!("Bearer {}", self.token.trim()))
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", PROTOCOL)
            .header("Mcp-Method", "tools/call")
            .header("Mcp-Name", name)
            .send(body.to_string())
            .map_err(|_| "MCP request failed")?;
        let text = response
            .body_mut()
            .read_to_string()
            .map_err(|_| "missing MCP response")?;
        let rpc: Value = serde_json::from_str(&text)
            .ok()
            .or_else(|| {
                text.lines()
                    .filter_map(|line| line.strip_prefix("data:"))
                    .filter_map(|s| serde_json::from_str(s).ok())
                    .next_back()
            })
            .ok_or("invalid MCP response")?;
        let result = &rpc["result"];
        if !response.status().is_success()
            || rpc["id"] != 1
            || rpc.get("error").is_some()
            || !result.is_object()
            || result["isError"] == true
        {
            return Err("MCP refused request");
        }
        if let Some(data) = result.get("structuredContent").filter(|v| v.is_object()) {
            return Ok(data.clone());
        }
        let data = result
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .ok_or("missing tool result")?;
        serde_json::from_str(data).map_err(|_| "invalid tool result")
    }

    // Send inherits the thread selection. It has no modelSelection argument.
    pub fn verify(&self, thread: &str, expected: &Selection) -> Result<()> {
        let data =
            self.call(json!({"name":"t3_thread_configure","arguments":{"threadId":thread}}))?;
        verify_selection(&data, thread, expected)
    }
}

pub fn verify_selection(data: &Value, thread: &str, expected: &Selection) -> Result<()> {
    let selection = &data["modelSelection"];
    let mut options = selection["options"].clone();
    if let Some(items) = options.as_array() {
        let [item] = items.as_slice() else {
            return Err("ambiguous effort");
        };
        let key = item["id"].as_str().ok_or("missing effort")?;
        options = json!({ (key): item["value"] });
    }
    let actual = json!({
        "instanceId": selection["instanceId"], "model": selection["model"], "options": options
    });
    if data["threadId"] != thread || actual != json!(expected) {
        return Err("thread or selection differs from lock");
    }
    Ok(())
}
