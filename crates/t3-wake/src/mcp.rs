//! The only module that talks to T3. Read-only: `events/poll` plus `t3_thread_read`.
//!
//! T3 serves the MCP Events extension on the stateless protocol revision `2026-07-28`. Every
//! request carries the revision in a header and in `_meta`, plus an `Mcp-Method` header, and an
//! `Mcp-Name` header for calls that name a target.

use std::time::Duration;

use serde_json::{Value, json};

use crate::clock::parse_iso_ms;
use crate::decide::{Driver, Event, EventKind, InputKind, Outcome, Snapshot};

const PROTOCOL: &str = "2026-07-28";

#[derive(Debug)]
pub enum McpError {
    /// The token was rejected (expired or revoked).
    Unauthorized,
    Failed(String),
}

impl std::fmt::Display for McpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            McpError::Unauthorized => write!(f, "T3 rejected the token (401)"),
            McpError::Failed(why) => write!(f, "{why}"),
        }
    }
}

pub struct Mcp {
    agent: ureq::Agent,
    url: String,
    token: String,
}

pub struct Poll {
    pub events: Vec<Event>,
    pub cursor: String,
    pub truncated: bool,
    pub has_more: bool,
    pub next_poll_ms: u64,
    /// Events T3 sent that did not have the fields t3-wake needs.
    pub malformed: usize,
}

/// Header fields of a thread, for the follow-up check.
#[derive(Debug, PartialEq, Eq)]
pub struct ThreadState {
    pub title: String,
    pub run_count: u64,
    pub pending_request_count: u32,
    pub settled: bool,
    pub archived: bool,
}

impl Mcp {
    pub fn new(url: String, token: String) -> Self {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(25)))
            .build()
            .into();
        Self { agent, url, token }
    }

    fn rpc(&self, method: &str, name: Option<&str>, mut params: Value) -> Result<Value, McpError> {
        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": PROTOCOL,
            "io.modelcontextprotocol/clientCapabilities": {},
        });
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let mut request = self
            .agent
            .post(&self.url)
            .header("Authorization", format!("Bearer {}", self.token))
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", PROTOCOL)
            .header("Mcp-Method", method);
        if let Some(name) = name {
            request = request.header("Mcp-Name", name);
        }
        let mut response = request
            .send(body.to_string())
            .map_err(|e| McpError::Failed(format!("{method}: {e}")))?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .read_to_string()
            .map_err(|e| McpError::Failed(format!("{method}: reading body: {e}")))?;
        if status == 401 {
            return Err(McpError::Unauthorized);
        }
        let value = parse_body(&text).ok_or_else(|| {
            McpError::Failed(format!("{method}: HTTP {status}, body was not JSON-RPC"))
        })?;
        if let Some(error) = value.get("error") {
            return Err(McpError::Failed(format!(
                "{method}: HTTP {status}: {error}"
            )));
        }
        value
            .get("result")
            .cloned()
            .ok_or_else(|| McpError::Failed(format!("{method}: HTTP {status}, no result")))
    }

    pub fn poll(&self, event_name: &str, cursor: Option<&str>) -> Result<Poll, McpError> {
        let mut params = json!({"name": event_name, "arguments": {}, "maxEvents": 200});
        if let Some(cursor) = cursor {
            params["cursor"] = json!(cursor);
        }
        let result = self.rpc("events/poll", Some(event_name), params)?;
        parse_poll(&result)
            .ok_or_else(|| McpError::Failed("events/poll: no cursor in result".into()))
    }

    fn read_thread(&self, args: Value) -> Result<Value, McpError> {
        let result = self.rpc(
            "tools/call",
            Some("t3_thread_read"),
            json!({"name": "t3_thread_read", "arguments": args}),
        )?;
        let text = result
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .ok_or_else(|| McpError::Failed("t3_thread_read: no text content".into()))?;
        if result.get("isError") == Some(&Value::Bool(true)) {
            return Err(McpError::Failed(format!(
                "t3_thread_read: {}",
                truncate(text, 200)
            )));
        }
        serde_json::from_str(text).map_err(|e| McpError::Failed(format!("t3_thread_read: {e}")))
    }

    /// Reads the thread header and walks back through its messages until it finds the message
    /// that opened `run_id` (at most four pages of 100).
    pub fn snapshot(&self, thread_id: &str, run_id: &str) -> Result<Snapshot, McpError> {
        let mut args = json!({"threadId": thread_id, "view": "messages", "limit": 100, "maxCharsPerItem": 1, "runLimit": 1});
        let mut snapshot = None;
        for _ in 0..4 {
            let page = self.read_thread(args.clone())?;
            let started = snapshot_from_page(&page, run_id, snapshot.as_ref());
            let (next, done) = started;
            snapshot = Some(next);
            if done {
                break;
            }
            match page.get("earlierPosition").and_then(Value::as_u64) {
                Some(position) if page.get("hasMore") == Some(&Value::Bool(true)) => {
                    args["beforePosition"] = json!(position);
                }
                _ => break,
            }
        }
        snapshot.ok_or_else(|| McpError::Failed("t3_thread_read: empty".into()))
    }

    pub fn driver(&self, thread_id: &str) -> Result<Option<Driver>, McpError> {
        let page = self.read_thread(json!({"threadId": thread_id, "view": "messages", "afterPosition": -1, "limit": 1, "maxCharsPerItem": 600, "runLimit": 1}))?;
        Ok(driver_from_page(&page))
    }

    pub fn thread_state(&self, thread_id: &str) -> Result<ThreadState, McpError> {
        let page = self.read_thread(
            json!({"threadId": thread_id, "view": "messages", "limit": 1, "maxCharsPerItem": 1, "runLimit": 1}),
        )?;
        parse_thread_state(&page)
            .ok_or_else(|| McpError::Failed("t3_thread_read: no thread header".into()))
    }
}

fn truncate(text: &str, max: usize) -> &str {
    let end = text.char_indices().nth(max).map_or(text.len(), |(i, _)| i);
    &text[..end]
}

/// A reply is plain JSON, or one SSE `data:` line carrying it.
fn parse_body(text: &str) -> Option<Value> {
    serde_json::from_str(text).ok().or_else(|| {
        text.lines()
            .filter_map(|line| line.strip_prefix("data:"))
            .filter_map(|data| serde_json::from_str::<Value>(data.trim()).ok())
            .next_back()
    })
}

pub fn parse_poll(result: &Value) -> Option<Poll> {
    let cursor = result.get("cursor")?.as_str()?.to_owned();
    let raw = result
        .get("events")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let events: Vec<Event> = raw.iter().filter_map(parse_event).collect();
    Some(Poll {
        malformed: raw.len() - events.len(),
        events,
        cursor,
        truncated: result
            .get("truncated")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        has_more: result
            .get("hasMore")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        next_poll_ms: result
            .get("nextPollMs")
            .and_then(Value::as_u64)
            .unwrap_or(30_000),
    })
}

pub fn parse_event(raw: &Value) -> Option<Event> {
    let data = raw.get("data")?;
    let text = |key: &str| data.get(key).and_then(Value::as_str).map(str::to_owned);
    let kind = match raw.get("name")?.as_str()? {
        "thread.run_settled" => EventKind::RunSettled {
            run_id: text("runId")?,
            outcome: match data.get("outcome")?.as_str()? {
                "completed" => Outcome::Completed,
                "failed" => Outcome::Failed,
                "interrupted" => Outcome::Interrupted,
                "cancelled" => Outcome::Cancelled,
                _ => Outcome::Other,
            },
        },
        "thread.needs_input" => EventKind::NeedsInput {
            request_id: text("requestId")?,
            kind: match data.get("kind")?.as_str()? {
                "user_input" => InputKind::UserInput,
                "approval" => InputKind::Approval,
                _ => InputKind::Other,
            },
        },
        "thread.input_resolved" => EventKind::InputResolved {
            request_id: text("requestId")?,
        },
        _ => return None,
    };
    Some(Event {
        id: raw.get("eventId")?.as_str()?.to_owned(),
        kind,
        thread_id: text("threadId")?,
        project_id: text("projectId").unwrap_or_default(),
        occurred_at_ms: text("occurredAt")
            .and_then(|t| parse_iso_ms(&t))
            .or_else(|| {
                raw.get("timestamp")
                    .and_then(Value::as_str)
                    .and_then(parse_iso_ms)
            })?,
        is_subagent_child: data
            .get("isSubagentChild")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

/// Builds the snapshot from the first page's header and scans every page for the run's opening
/// message. Returns the snapshot and whether the scan is finished.
fn snapshot_from_page(page: &Value, run_id: &str, so_far: Option<&Snapshot>) -> (Snapshot, bool) {
    let mut snapshot = so_far.cloned().unwrap_or_else(|| header_snapshot(page));
    let items = page
        .get("items")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    for item in items {
        let same_run = item.get("runId").and_then(Value::as_str) == Some(run_id);
        if same_run && item.get("type").and_then(Value::as_str) == Some("user_message") {
            snapshot.run_started_by_outside_send |=
                item.get("creationSource").and_then(Value::as_str) == Some("mcp");
            return (snapshot, true);
        }
    }
    let target = ordinal_of(run_id);
    let oldest = items
        .iter()
        .filter_map(|i| i.get("runId").and_then(Value::as_str))
        .filter_map(ordinal_of)
        .min();
    let reached_before_run = matches!((target, oldest), (Some(t), Some(o)) if o < t);
    (snapshot, reached_before_run)
}

fn driver_from_page(page: &Value) -> Option<Driver> {
    let first = page.get("items")?.as_array()?.first()?;
    if first.get("type").and_then(Value::as_str) != Some("user_message") {
        return None;
    }
    parse_driver(first.get("text")?.as_str()?)
}

/// A brief names its bot on a `driver: <name>` or `driver: <name>/<conversation id>` line among its
/// first 8 lines. The line is thread text, so an id that is not a plain id is dropped.
pub fn parse_driver(text: &str) -> Option<Driver> {
    text.lines().take(8).find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if !key.trim().eq_ignore_ascii_case("driver") {
            return None;
        }
        let (name, conversation) = value.split_once('/').unwrap_or((value, ""));
        let name: String = name.trim().chars().take(60).collect();
        let conversation = conversation.trim();
        (!name.is_empty()).then(|| Driver {
            name,
            conversation: valid_conversation_id(conversation).then(|| conversation.to_owned()),
        })
    })
}

/// 1 to 64 of `[A-Za-z0-9_-]`, starting with a letter or digit, so it can never read as a flag.
fn valid_conversation_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn ordinal_of(run_id: &str) -> Option<u64> {
    run_id.rsplit_once(":ordinal:")?.1.parse().ok()
}

fn header_snapshot(page: &Value) -> Snapshot {
    let thread = page.get("thread").unwrap_or(&Value::Null);
    let flag = |key: &str| thread.get(key).and_then(Value::as_bool).unwrap_or(false);
    let count = |key: &str| {
        thread.get(key).map_or(0, |v| match v {
            Value::Array(items) => u32::try_from(items.len()).unwrap_or(u32::MAX),
            other => other
                .as_u64()
                .map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX)),
        })
    };
    Snapshot {
        active_run_id: thread
            .get("activeRunId")
            .and_then(Value::as_str)
            .map(str::to_owned),
        pending_request_count: count("pendingRequestCount"),
        pending_background_tasks: count("pendingBackgroundTasks"),
        blocked_on_thread_wait: flag("blockedOnThreadWait"),
        watching_pull_request: thread
            .get("pullRequests")
            .and_then(Value::as_array)
            .is_some_and(|prs| {
                prs.iter()
                    .any(|pr| pr.get("watching") == Some(&Value::Bool(true)))
            }),
        run_started_by_outside_send: false,
        driver: None,
    }
}

pub fn parse_thread_state(page: &Value) -> Option<ThreadState> {
    let thread = page.get("thread")?;
    Some(ThreadState {
        title: thread
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        run_count: thread.get("runCount")?.as_u64()?,
        pending_request_count: header_snapshot(page).pending_request_count,
        settled: thread
            .get("settled")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        archived: thread
            .get("archived")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settled_event() -> Value {
        json!({"eventId": "evt_1", "name": "thread.run_settled", "timestamp": "2026-12-07T02:57:50.088Z",
          "data": {"id": "x", "occurredAt": "2026-12-07T02:57:50.088Z", "projectId": "p1", "threadId": "mcp:t1",
                   "parentThreadId": null, "actor": {"type": "agent", "id": "claude-native"},
                   "isSubagentChild": false, "type": "thread.run_settled",
                   "runId": "run:thread:mcp%3At1:ordinal:6", "outcome": "completed"}})
    }

    #[test]
    fn parses_a_real_shaped_poll_result() {
        let needs = json!({"eventId": "evt_2", "name": "thread.needs_input", "timestamp": "2026-12-07T03:00:00.000Z",
          "data": {"occurredAt": "2026-12-07T03:00:00.000Z", "projectId": "p1", "threadId": "mcp:t1",
                   "isSubagentChild": false, "requestId": "req-9", "kind": "user_input"}});
        let result = json!({"events": [settled_event(), needs, {"eventId": "bad", "name": "thread.run_settled", "data": {}}],
                            "cursor": "abc.12", "truncated": false, "hasMore": false, "nextPollMs": 30000});
        let poll = parse_poll(&result).unwrap();
        assert_eq!(
            (poll.events.len(), poll.malformed, poll.cursor.as_str()),
            (2, 1, "abc.12")
        );
        assert_eq!(poll.events[0].occurred_at_ms, 1_796_612_270_088);
        assert!(matches!(
            &poll.events[1].kind,
            EventKind::NeedsInput {
                kind: InputKind::UserInput,
                ..
            }
        ));
    }

    #[test]
    fn unknown_event_names_are_ignored_not_fatal() {
        let mut other = settled_event();
        other["name"] = json!("pr.watch_wake");
        assert!(parse_event(&other).is_none());
    }

    fn page(items: Value, has_more: bool) -> Value {
        json!({"thread": {"title": "Fix it", "activeRunId": null, "pendingRequestCount": 0, "pendingBackgroundTasks": [],
                          "blockedOnThreadWait": false, "settled": false, "archived": false, "snoozed": false,
                          "runCount": 6, "pullRequests": [{"watching": true}]},
               "items": items, "hasMore": has_more, "earlierPosition": 40})
    }

    #[test]
    fn outside_send_is_the_runs_opening_user_message_from_mcp() {
        let run = "run:thread:mcp%3At1:ordinal:6";
        let items = json!([{"runId": run, "type": "assistant_message", "creationSource": "provider"},
                           {"runId": run, "type": "user_message", "creationSource": "mcp"}]);
        let (snapshot, done) = snapshot_from_page(&page(items, true), run, None);
        assert!(done && snapshot.run_started_by_outside_send && snapshot.watching_pull_request);
    }

    #[test]
    fn a_pr_watch_run_has_no_user_message_so_it_is_not_an_outside_send() {
        let run = "run:thread:mcp%3At1:ordinal:6";
        let items = json!([{"runId": run, "type": "assistant_message", "creationSource": "provider"},
                           {"runId": "run:thread:mcp%3At1:ordinal:5", "type": "user_message", "creationSource": "mcp"}]);
        let (snapshot, done) = snapshot_from_page(&page(items, true), run, None);
        assert!(done && !snapshot.run_started_by_outside_send);
    }

    #[test]
    fn keeps_paging_while_the_page_is_still_inside_the_run() {
        let run = "run:thread:mcp%3At1:ordinal:6";
        let items =
            json!([{"runId": run, "type": "assistant_message", "creationSource": "provider"}]);
        let (_, done) = snapshot_from_page(&page(items, true), run, None);
        assert!(!done);
    }

    #[test]
    fn driver_line_may_follow_a_slash_command_and_ignores_case() {
        let brief = "/pstack:poteto-mode\n\nDRIVER:  Worker-B \nGoal: fix it";
        assert_eq!(parse_driver(brief), Some(driver("Worker-B", None)));
    }

    #[test]
    fn driver_line_must_be_named_driver_have_a_value_and_sit_in_the_first_8_lines() {
        assert_eq!(parse_driver("driver:\nGoal: fix it"), None);
        assert_eq!(parse_driver("drivers: bot-b\nthe driver: bot-b"), None);
        let late = format!("{}driver: bot-b", "x\n".repeat(8));
        assert_eq!(parse_driver(&late), None);
        let last_line = format!("{}driver: bot-b", "x\n".repeat(7));
        assert_eq!(parse_driver(&last_line), Some(driver("bot-b", None)));
        assert_eq!(
            parse_driver("driver: a\ndriver: b"),
            Some(driver("a", None))
        );
    }

    fn driver(name: &str, conversation: Option<&str>) -> Driver {
        Driver {
            name: name.into(),
            conversation: conversation.map(str::to_owned),
        }
    }

    #[test]
    fn driver_line_may_carry_the_drivers_conversation_id() {
        assert_eq!(
            parse_driver("driver: bot-b/3f2a-9c_D"),
            Some(driver("bot-b", Some("3f2a-9c_D")))
        );
        assert_eq!(
            parse_driver("driver: bot-b / 3f2a"),
            Some(driver("bot-b", Some("3f2a")))
        );
        assert_eq!(parse_driver("driver: a/b/c"), Some(driver("a", None)));
        let too_long = format!("driver: bot-b/{}", "a".repeat(65));
        assert_eq!(parse_driver(&too_long), Some(driver("bot-b", None)));
        for bad in ["-rf", "a b", "a;b", "", "_x"] {
            assert_eq!(
                parse_driver(&format!("driver: bot-b/{bad}")),
                Some(driver("bot-b", None)),
                "{bad:?}"
            );
        }
        assert_eq!(parse_driver("driver: /3f2a"), None);
    }

    #[test]
    fn driver_comes_from_the_first_item_only_when_it_is_a_user_message() {
        let first = json!([{"position": 0, "type": "user_message", "text": "driver: bot-b"}]);
        assert_eq!(
            driver_from_page(&page(first, true)),
            Some(driver("bot-b", None))
        );
        let not_a_brief =
            json!([{"position": 0, "type": "assistant_message", "text": "driver: bot-b"}]);
        assert_eq!(driver_from_page(&page(not_a_brief, true)), None);
        assert_eq!(driver_from_page(&page(json!([]), false)), None);
    }

    #[test]
    fn thread_state_reads_run_count_and_flags() {
        let state = parse_thread_state(&page(json!([]), false)).unwrap();
        assert_eq!(
            state,
            ThreadState {
                title: "Fix it".into(),
                run_count: 6,
                pending_request_count: 0,
                settled: false,
                archived: false
            }
        );
    }

    #[test]
    fn sse_bodies_are_unwrapped() {
        let body = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n\n";
        assert!(parse_body(body).is_some());
        assert!(parse_body("not json").is_none());
    }
}
