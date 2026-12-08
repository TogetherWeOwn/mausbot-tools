//! The only module that talks to T3. Read-only: `events/poll`, `t3_thread_read` and
//! `list_thread_pull_requests`. A read from outside a thread acknowledges nothing in T3.
//!
//! T3 serves the MCP Events extension on the stateless protocol revision `2026-07-28`. Every
//! request carries the revision in a header and in `_meta`, plus an `Mcp-Method` header, and an
//! `Mcp-Name` header for calls that name a target.

use std::time::Duration;

use serde_json::{Value, json};

use crate::clock::parse_iso_ms;
use crate::decide::{
    Driver, Event, EventKind, InputKind, LAST_MESSAGE_CHARS, MAX_PULL_REQUESTS, Outcome, PrState,
    PullRequest, Snapshot,
};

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
pub struct LiveThread {
    pub thread_id: String,
    pub project_id: String,
    pub item_count: u64,
}

/// A card that blocks a run until a person answers it in T3.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub item_id: String,
    pub kind: String,
    pub label: String,
    pub run_id: String,
    pub updated_ms: Option<i64>,
}

/// A thread from `t3_thread_list`, for the reconcile pass.
#[derive(Debug, PartialEq, Eq)]
pub struct ListedThread {
    pub thread_id: String,
    pub project_id: String,
    pub status: String,
    pub latest_run_id: Option<String>,
    pub updated_ms: i64,
}

/// A question or approval that a run still waits on, as the activity view shows it.
#[derive(Debug, PartialEq, Eq)]
pub struct WaitingRequest {
    /// Equal to the `requestId` of the event T3 sent for it.
    pub request_id: String,
    pub kind: InputKind,
    pub updated_ms: Option<i64>,
}

/// Card types that wait for a person and that `pendingRequestCount` and the events feed miss.
const CARD_TYPES: [&str; 4] = [
    "secret_request",
    "link_request",
    "handoff_request",
    "feedback_request",
];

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

    fn call_tool(&self, tool: &str, args: Value) -> Result<Value, McpError> {
        let result = self.rpc(
            "tools/call",
            Some(tool),
            json!({"name": tool, "arguments": args}),
        )?;
        let text = result
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .ok_or_else(|| McpError::Failed(format!("{tool}: no text content")))?;
        if result.get("isError") == Some(&Value::Bool(true)) {
            return Err(McpError::Failed(format!("{tool}: {}", truncate(text, 200))));
        }
        serde_json::from_str(text).map_err(|e| McpError::Failed(format!("{tool}: {e}")))
    }

    fn read_thread(&self, args: Value) -> Result<Value, McpError> {
        self.call_tool("t3_thread_read", args)
    }

    /// Reads the thread header (what is still running or awaited right now), its title, and the
    /// stopped run's last assistant message.
    pub fn snapshot(&self, thread_id: &str, run_id: &str) -> Result<Snapshot, McpError> {
        let mut page = self.read_thread(json!({"threadId": thread_id, "view": "messages", "limit": 5, "maxCharsPerItem": LAST_MESSAGE_CHARS, "runLimit": 1}))?;
        if let Some(shown) = hidden_newer(&page) {
            let more = self.read_thread(json!({"threadId": thread_id, "view": "messages", "afterPosition": shown, "limit": 5, "maxCharsPerItem": LAST_MESSAGE_CHARS, "runLimit": 1}))?;
            merge_items(&mut page, &more);
        }
        let mut snapshot = header_snapshot(&page);
        snapshot.facts.title = title_of(&page);
        snapshot.facts.last_message = last_message(&page, run_id);
        Ok(snapshot)
    }

    /// The error text of a failed run, from its `error` item in the activity view.
    pub fn run_error(&self, thread_id: &str, run_id: &str) -> Result<Option<String>, McpError> {
        let page = self.read_thread(json!({"threadId": thread_id, "view": "activity", "limit": 20, "maxCharsPerItem": 600, "runLimit": 1}))?;
        Ok(newest_item(&page, |item| {
            item_is(item, "error") && item.get("runId").and_then(Value::as_str) == Some(run_id)
        })
        .and_then(item_text))
    }

    /// The thread title and the newest question or approval request in its activity view.
    pub fn request(
        &self,
        thread_id: &str,
        kind: &InputKind,
    ) -> Result<(String, Option<String>), McpError> {
        let page = self.read_thread(json!({"threadId": thread_id, "view": "activity", "limit": 20, "maxCharsPerItem": 1_000, "runLimit": 1}))?;
        let request = match kind {
            InputKind::Approval => {
                newest_item(&page, |item| item_is(item, "approval_request")).and_then(item_text)
            }
            InputKind::Card { .. } => None,
            _ => newest_item(&page, |item| item_is(item, "user_input_request"))
                .and_then(item_text)
                .map(|text| questions_text(&text)),
        };
        Ok((title_of(&page), request))
    }

    /// Top-level threads with a run in flight, and how many items each has. Live statuses take
    /// T3's fast path, so this stays cheap to call every tick.
    pub fn live_threads(&self) -> Result<Vec<LiveThread>, McpError> {
        let mut threads = Vec::new();
        let mut cursor: Option<Value> = None;
        for _ in 0..20 {
            let mut args =
                json!({"allProjects": true, "statuses": ["running", "waiting"], "limit": 100});
            if let Some(cursor) = cursor.take() {
                args["cursor"] = cursor;
            }
            let page = self.call_tool("t3_thread_list", args)?;
            threads.extend(parse_live_threads(&page));
            match page.get("nextCursor") {
                Some(next) if !next.is_null() => cursor = Some(next.clone()),
                _ => break,
            }
        }
        Ok(threads)
    }

    /// Top-level threads in any of `statuses`, newest update first, down to `updated_since_ms`.
    pub fn list_threads(
        &self,
        statuses: &[&str],
        updated_since_ms: Option<i64>,
    ) -> Result<Vec<ListedThread>, McpError> {
        let mut threads = Vec::new();
        let mut cursor: Option<Value> = None;
        for _ in 0..20 {
            let mut args = json!({"allProjects": true, "statuses": statuses, "limit": 100});
            if let Some(cursor) = cursor.take() {
                args["cursor"] = cursor;
            }
            let page = self.call_tool("t3_thread_list", args)?;
            let listed = parse_listed_threads(&page);
            let reached_end = updated_since_ms
                .is_some_and(|since| listed.last().is_some_and(|t| t.updated_ms < since));
            threads.extend(listed);
            match page.get("nextCursor") {
                Some(next) if !next.is_null() && !reached_end => cursor = Some(next.clone()),
                _ => break,
            }
        }
        if let Some(since) = updated_since_ms {
            threads.retain(|thread| thread.updated_ms >= since);
        }
        Ok(threads)
    }

    /// When the run settled, from the thread's header.
    pub fn run_settled_ms(&self, thread_id: &str, run_id: &str) -> Result<Option<i64>, McpError> {
        let page = self.read_thread(
            json!({"threadId": thread_id, "view": "messages", "limit": 1, "maxCharsPerItem": 1, "runLimit": 1}),
        )?;
        Ok(parse_run_settled_ms(&page, run_id))
    }

    /// The questions and approvals the thread's newest activity shows still waiting.
    pub fn waiting_requests(&self, thread_id: &str) -> Result<Vec<WaitingRequest>, McpError> {
        let page = self.read_thread(json!({"threadId": thread_id, "view": "activity", "limit": 20, "maxCharsPerItem": 1, "runLimit": 1}))?;
        Ok(parse_waiting_requests(&page))
    }

    /// The cards a person must answer that the thread's newest activity shows still waiting.
    pub fn waiting_cards(&self, thread_id: &str) -> Result<Vec<Card>, McpError> {
        let page = self.read_thread(json!({"threadId": thread_id, "view": "activity", "limit": 10, "maxCharsPerItem": 200, "runLimit": 1}))?;
        Ok(parse_waiting_cards(&page))
    }

    /// The thread's pull requests with T3's last known state, open ones first.
    pub fn pull_requests(&self, thread_id: &str) -> Result<Vec<PullRequest>, McpError> {
        let list = self.call_tool("list_thread_pull_requests", json!({"threadId": thread_id}))?;
        Ok(parse_pull_requests(&list))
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

fn driver_from_page(page: &Value) -> Option<Driver> {
    let first = page.get("items")?.as_array()?.first()?;
    if first.get("type").and_then(Value::as_str) != Some("user_message") {
        return None;
    }
    parse_driver(first.get("text")?.as_str()?)
}

/// A brief names its bot on a `driver:` line among its first 8 lines. The canonical form is
/// `driver: <bot name>/<conversation id>`. Bots also write prose such as
/// `driver: <name> (<bot id>) conversation <conversation id>`, so the bot id and the conversation
/// are read from that too. The line is thread text: it only picks a bot from the config, and a
/// conversation that is not a plain id is dropped.
pub fn parse_driver(text: &str) -> Option<Driver> {
    text.lines().take(8).find_map(|line| {
        let (key, value) = line.split_once(':')?;
        if !key.trim().eq_ignore_ascii_case("driver") {
            return None;
        }
        parse_driver_value(value)
    })
}

fn parse_driver_value(value: &str) -> Option<Driver> {
    let (who, after_slash) = match value.split_once('/') {
        Some((who, rest)) => (who, Some(rest.trim())),
        None => (value, None),
    };
    let words: Vec<&str> = who
        .split(|c: char| c.is_whitespace() || "()[],:".contains(c))
        .map(|word| word.trim_end_matches('.'))
        .filter(|word| !word.is_empty())
        .collect();
    let keyword = words
        .iter()
        .position(|w| w.eq_ignore_ascii_case("conversation") || w.eq_ignore_ascii_case("conv"));
    let bot_words = &words[..keyword.unwrap_or(words.len())];
    let first_uuid = bot_words.iter().position(|w| is_uuid(w));
    let name_words = &bot_words[..first_uuid.unwrap_or(bot_words.len())];
    let uuids: Vec<&str> = bot_words.iter().copied().filter(|w| is_uuid(w)).collect();
    let named_conversation =
        after_slash.or_else(|| keyword.and_then(|k| words.get(k + 1).copied()));
    let (id, conversation) = match (named_conversation, uuids.as_slice()) {
        (Some(conversation), ids) => (ids.first().copied(), Some(conversation)),
        (None, [bot, conversation, ..]) => (Some(*bot), Some(*conversation)),
        (None, [bot]) if name_words.is_empty() || who.contains('(') => (Some(*bot), None),
        (None, [conversation]) => (None, Some(*conversation)),
        (None, []) => (None, None),
    };
    let name: String = if name_words.is_empty() {
        uuids.first().copied().unwrap_or_default().to_owned()
    } else {
        name_words.join(" ")
    };
    let name: String = name.chars().take(60).collect();
    (!name.is_empty()).then(|| Driver {
        name,
        id: id.map(str::to_owned),
        conversation: conversation
            .filter(|c| valid_conversation_id(c))
            .map(str::to_owned),
    })
}

fn is_uuid(word: &str) -> bool {
    word.len() == 36
        && word.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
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

fn parse_live_threads(page: &Value) -> Vec<LiveThread> {
    page.get("threads")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|thread| {
            thread.get("relationshipToParent").and_then(Value::as_str) != Some("subagent")
        })
        .filter_map(|thread| {
            Some(LiveThread {
                thread_id: thread.get("threadId")?.as_str()?.to_owned(),
                project_id: thread
                    .get("projectId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                item_count: thread.get("itemCount")?.as_u64()?,
            })
        })
        .collect()
}

fn parse_listed_threads(page: &Value) -> Vec<ListedThread> {
    page.get("threads")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|thread| {
            thread.get("relationshipToParent").and_then(Value::as_str) != Some("subagent")
        })
        .filter_map(|thread| {
            let text = |key: &str| thread.get(key).and_then(Value::as_str).map(str::to_owned);
            Some(ListedThread {
                thread_id: text("threadId")?,
                project_id: text("projectId").unwrap_or_default(),
                status: text("status")?,
                latest_run_id: text("latestRunId"),
                updated_ms: parse_iso_ms(&text("updatedAt")?)?,
            })
        })
        .collect()
}

pub fn parse_run_settled_ms(page: &Value, run_id: &str) -> Option<i64> {
    page.get("recentRuns")?
        .as_array()?
        .iter()
        .find(|run| run.get("runId").and_then(Value::as_str) == Some(run_id))?
        .get("completedAt")
        .and_then(Value::as_str)
        .and_then(parse_iso_ms)
}

/// An activity item's id is `turn-item:runtime-request:` and the event's `requestId`, percent-encoded
/// once more. Anything else is passed on as it is.
fn request_id_of(item_id: &str) -> String {
    let Some(encoded) = item_id.strip_prefix("turn-item:runtime-request:") else {
        return item_id
            .strip_prefix("turn-item:")
            .unwrap_or(item_id)
            .to_owned();
    };
    let bytes = encoded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn parse_waiting_requests(page: &Value) -> Vec<WaitingRequest> {
    page.get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| item.get("status").and_then(Value::as_str) == Some("waiting"))
        .filter_map(|item| {
            let kind = match item.get("type").and_then(Value::as_str)? {
                "user_input_request" => InputKind::UserInput,
                "approval_request" => InputKind::Approval,
                _ => return None,
            };
            let item_id = item.get("itemId").and_then(Value::as_str)?;
            Some(WaitingRequest {
                request_id: request_id_of(item_id),
                kind,
                updated_ms: item
                    .get("updatedAt")
                    .and_then(Value::as_str)
                    .and_then(parse_iso_ms),
            })
        })
        .collect()
}

pub fn parse_waiting_cards(page: &Value) -> Vec<Card> {
    page.get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| {
            CARD_TYPES.iter().any(|kind| item_is(item, kind))
                && item.get("status").and_then(Value::as_str) == Some("waiting")
        })
        .filter_map(|item| {
            let text = |key: &str| item.get(key).and_then(Value::as_str).map(str::to_owned);
            Some(Card {
                item_id: text("itemId")?,
                kind: text("type")?,
                label: text("title").unwrap_or_default(),
                run_id: text("runId").unwrap_or_default(),
                updated_ms: text("updatedAt").and_then(|t| parse_iso_ms(&t)),
            })
        })
        .collect()
}

fn title_of(page: &Value) -> String {
    page.pointer("/thread/title")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn item_is(item: &Value, kind: &str) -> bool {
    item.get("type").and_then(Value::as_str) == Some(kind)
}

/// Items come newest first.
/// The matching item with the highest `position`. T3 lists a page oldest first, so the
/// first match is the oldest one; items without a position keep their listed order.
fn newest_item(page: &Value, wanted: impl Fn(&Value) -> bool) -> Option<&Value> {
    page.get("items")?
        .as_array()?
        .iter()
        .rev()
        .filter(|item| wanted(item))
        .max_by_key(|item| {
            item.get("position")
                .and_then(Value::as_i64)
                .unwrap_or(i64::MIN)
        })
}

/// The highest position a page shows, when its `nextPosition` is past it. A newest-messages
/// read can leave out the newest item (2026-12-08: a run's final report at 581 missing from a
/// page that ended at 571); reading after the last shown position returns it.
fn hidden_newer(page: &Value) -> Option<i64> {
    let shown = page
        .get("items")?
        .as_array()?
        .iter()
        .filter_map(|item| item.get("position").and_then(Value::as_i64))
        .max()?;
    let next = page.get("nextPosition").and_then(Value::as_i64)?;
    (next > shown).then_some(shown)
}

/// Adds a follow-up page's items to `page`, skipping positions it already holds.
fn merge_items(page: &mut Value, more: &Value) {
    let Some(extra) = more.get("items").and_then(Value::as_array) else {
        return;
    };
    let Some(items) = page.get_mut("items").and_then(Value::as_array_mut) else {
        return;
    };
    for item in extra {
        let pos = item.get("position");
        if pos.is_none() || !items.iter().any(|i| i.get("position") == pos) {
            items.push(item.clone());
        }
    }
}

/// The item's text, `…`-ended when T3 cut it.
fn item_text(item: &Value) -> Option<String> {
    let text = item.get("text")?.as_str()?.trim();
    if text.is_empty() {
        return None;
    }
    let cut = item.get("textTruncated") == Some(&Value::Bool(true));
    Some(if cut {
        format!("{text}…")
    } else {
        text.to_owned()
    })
}

/// The newest assistant message of the stopped run; T3 may have added a message since.
fn last_message(page: &Value, run_id: &str) -> Option<String> {
    newest_item(page, |item| {
        item_is(item, "assistant_message")
            && item.get("runId").and_then(Value::as_str) == Some(run_id)
    })
    .and_then(item_text)
}

/// A `user_input_request` item's text is the JSON of its questions; each becomes
/// `<question> [<option> | <option>]`. Anything else is passed on as it is.
fn questions_text(text: &str) -> String {
    let Ok(Value::Array(questions)) = serde_json::from_str::<Value>(text) else {
        return text.to_owned();
    };
    let lines: Vec<String> = questions
        .iter()
        .filter_map(|q| {
            let question = q.get("question").and_then(Value::as_str)?;
            let options: Vec<&str> = q
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|o| o.get("label").and_then(Value::as_str))
                .collect();
            Some(if options.is_empty() {
                question.to_owned()
            } else {
                format!("{question} [{}]", options.join(" | "))
            })
        })
        .collect();
    if lines.is_empty() {
        text.to_owned()
    } else {
        lines.join("\n")
    }
}

pub fn parse_pull_requests(list: &Value) -> Vec<PullRequest> {
    let mut prs: Vec<PullRequest> = list
        .get("pullRequests")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|pr| {
            Some(PullRequest {
                repository: pr.get("repository")?.as_str()?.to_owned(),
                number: pr.get("number")?.as_u64()?,
                state: match pr.get("state").and_then(Value::as_str) {
                    Some("open") if pr.get("isDraft") == Some(&Value::Bool(true)) => PrState::Draft,
                    Some("open") => PrState::Open,
                    Some("merged") => PrState::Merged,
                    Some("closed") => PrState::Closed,
                    _ => PrState::Unknown,
                },
                checks: None,
            })
        })
        .collect();
    prs.sort_by_key(|pr| !matches!(pr.state, PrState::Open | PrState::Draft | PrState::Unknown));
    prs.truncate(MAX_PULL_REQUESTS);
    prs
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
        driver: None,
        facts: Default::default(),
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
    fn an_awaited_background_task_or_pr_watch_is_in_the_snapshot() {
        let page = json!({"thread": {"activeRunId": null, "pendingRequestCount": 0, "blockedOnThreadWait": false,
                                     "pendingBackgroundTasks": [{"kind": "pull_request_watch"}],
                                     "pullRequests": [{"watching": true}]}, "items": []});
        let snapshot = header_snapshot(&page);
        assert_eq!(snapshot.pending_background_tasks, 1);
        assert!(snapshot.watching_pull_request && !snapshot.parked());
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
            id: None,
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

    const BOT: &str = "30031b38-8a9d-49ef-81f1-a4d408f16bae";
    const CONV: &str = "5cc25029-d279-41f0-83c7-743ceb5dbda4";

    fn full(name: &str, id: Option<&str>, conversation: Option<&str>) -> Option<Driver> {
        Some(Driver {
            name: name.into(),
            id: id.map(str::to_owned),
            conversation: conversation.map(str::to_owned),
        })
    }

    #[test]
    fn driver_line_forms_bots_write_all_give_the_bot_and_the_conversation() {
        let cases = [
            (format!("MausBot/{CONV}"), full("MausBot", None, Some(CONV))),
            (
                format!("MausBot / {CONV}"),
                full("MausBot", None, Some(CONV)),
            ),
            (
                format!("MausBot ({BOT}) conversation {CONV}"),
                full("MausBot", Some(BOT), Some(CONV)),
            ),
            (
                format!("MausBot ({BOT}) Conversation: {CONV}."),
                full("MausBot", Some(BOT), Some(CONV)),
            ),
            (
                format!("MausBot ({BOT}) {CONV}"),
                full("MausBot", Some(BOT), Some(CONV)),
            ),
            (format!("{BOT}/{CONV}"), full(BOT, Some(BOT), Some(CONV))),
            (format!("{BOT} {CONV}"), full(BOT, Some(BOT), Some(CONV))),
            (
                format!("MausBot conversation {CONV}"),
                full("MausBot", None, Some(CONV)),
            ),
            (format!("MausBot ({BOT})"), full("MausBot", Some(BOT), None)),
            (format!("MausBot {CONV}"), full("MausBot", None, Some(CONV))),
        ];
        for (value, want) in cases {
            assert_eq!(parse_driver(&format!("driver: {value}")), want, "{value}");
        }
    }

    #[test]
    fn the_line_that_missed_its_conversation_in_the_field_now_parses() {
        let brief = format!("Driver: MausBot ({BOT}) conversation {CONV}\nGoal: fix it");
        assert_eq!(parse_driver(&brief), full("MausBot", Some(BOT), Some(CONV)));
    }

    #[test]
    fn garbage_after_the_name_never_becomes_a_conversation() {
        let too_long = "a".repeat(65);
        for tail in [
            "conversation".to_owned(),
            "conversation -rf".to_owned(),
            "conversation a;b".to_owned(),
            format!("conversation {too_long}"),
            "(not-a-uuid) also not".to_owned(),
        ] {
            let parsed = parse_driver(&format!("driver: MausBot {tail}")).unwrap();
            assert_eq!(parsed.conversation, None, "{tail}");
            assert_eq!(parsed.id, None, "{tail}");
        }
        assert_eq!(parse_driver("driver: conversation"), None);
        assert_eq!(parse_driver("driver: ()"), None);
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
    #[test]
    fn the_last_message_is_the_stopped_runs_newest_assistant_message() {
        let items = json!([
            {"type": "user_message", "runId": "r8", "text": "next task"},
            {"type": "assistant_message", "runId": "r7", "text": "Done. PR #4 merged.", "textTruncated": false},
            {"type": "assistant_message", "runId": "r7", "text": "Working on it", "textTruncated": false},
        ]);
        assert_eq!(
            last_message(&page(items, false), "r7").as_deref(),
            Some("Done. PR #4 merged.")
        );
        let cut = json!([{"type": "assistant_message", "runId": "r7", "text": "Long", "textTruncated": true}]);
        assert_eq!(
            last_message(&page(cut, false), "r7").as_deref(),
            Some("Long…")
        );
        assert_eq!(last_message(&page(json!([]), false), "r7"), None);
    }

    #[test]
    fn the_newest_message_is_the_highest_position_since_t3_lists_oldest_first() {
        let items = json!([
            {"position": 560, "type": "assistant_message", "runId": "r60", "text": "Taking one more sample"},
            {"position": 571, "type": "assistant_message", "runId": "r60", "text": "Final report"},
        ]);
        assert_eq!(
            last_message(&page(items, false), "r60").as_deref(),
            Some("Final report")
        );
    }

    #[test]
    fn a_report_hidden_past_the_newest_page_is_found_by_reading_after_it() {
        let mut first = page(
            json!([
                {"position": 567, "type": "assistant_message", "runId": "r60", "text": "Taking one more sample"},
                {"position": 571, "type": "assistant_message", "runId": "r60", "text": "Slow plays split"},
            ]),
            false,
        );
        first["nextPosition"] = json!(582);
        assert_eq!(hidden_newer(&first), Some(571));
        let more = json!({"items": [
            {"position": 571, "type": "assistant_message", "runId": "r60", "text": "Slow plays split"},
            {"position": 581, "type": "assistant_message", "runId": "r60", "text": "The work is merged"},
        ], "nextPosition": 581});
        assert_eq!(hidden_newer(&more), None);
        merge_items(&mut first, &more);
        assert_eq!(first["items"].as_array().unwrap().len(), 3);
        assert_eq!(
            last_message(&first, "r60").as_deref(),
            Some("The work is merged")
        );
    }

    #[test]
    fn a_question_item_becomes_its_questions_and_options() {
        let text = r#"[{"id":"q1","header":"Plan","question":"A or B?","options":[{"label":"A"},{"label":"B"}]},{"id":"q2","question":"Why?"}]"#;
        assert_eq!(questions_text(text), "A or B? [A | B]\nWhy?");
        assert_eq!(questions_text("plain text"), "plain text");
    }

    #[test]
    fn pull_requests_list_open_ones_first_and_at_most_three() {
        let pr = |number: u64, state: &str| json!({"repository": "org/repo", "number": number, "state": state, "isDraft": false});
        let list = json!({"pullRequests": [pr(1, "merged"), pr(2, "closed"), pr(3, "open"), pr(4, "merged"), {"repository": "org/repo", "number": 5, "state": "open", "isDraft": true}]});
        let prs = parse_pull_requests(&list);
        let seen: Vec<(u64, PrState)> = prs.iter().map(|pr| (pr.number, pr.state)).collect();
        assert_eq!(
            seen,
            [
                (3, PrState::Open),
                (5, PrState::Draft),
                (1, PrState::Merged)
            ]
        );
    }
    #[test]
    fn a_waiting_question_has_the_request_id_its_event_carries() {
        let item = |kind: &str, tool: &str, updated: Option<&str>| {
            let id = format!(
                "turn-item:runtime-request:runtime-request%3Aprovider%3Aturn%253Arun%3Anative-request%3A{tool}%3Aabc"
            );
            let mut item = json!({"type": kind, "status": "waiting", "itemId": id});
            if let Some(updated) = updated {
                item["updatedAt"] = json!(updated);
            }
            item
        };
        let page = json!({"items": [
            item("user_input_request", "tool-1", Some("2026-12-08T03:25:00.000Z")),
            item("approval_request", "tool-2", None),
            {"type": "user_input_request", "status": "completed", "itemId": "turn-item:runtime-request:x"},
            {"type": "secret_request", "status": "waiting", "itemId": "turn-item:secret-request:a"},
        ]});
        let seen: Vec<(String, InputKind)> = parse_waiting_requests(&page)
            .into_iter()
            .map(|r| (r.request_id, r.kind))
            .collect();
        assert_eq!(
            seen,
            [
                (
                    "runtime-request:provider:turn%3Arun:native-request:tool-1:abc".into(),
                    InputKind::UserInput
                ),
                (
                    "runtime-request:provider:turn%3Arun:native-request:tool-2:abc".into(),
                    InputKind::Approval
                )
            ]
        );
    }

    #[test]
    fn only_cards_still_waiting_count_and_live_lists_skip_subagents() {
        let page = json!({"items": [
            {"type": "secret_request", "status": "waiting", "itemId": "turn-item:secret-request:a", "title": "Prod key", "runId": "r9", "updatedAt": "2026-12-07T20:14:59.000Z", "text": "Asked the user for Prod key: pending."},
            {"type": "secret_request", "status": "cancelled", "itemId": "turn-item:secret-request:b", "title": "Old key", "runId": "r8"},
            {"type": "link_request", "status": "waiting", "itemId": "turn-item:link:c", "title": "Link", "runId": "r9"},
            {"type": "command_execution", "status": "waiting", "itemId": "x", "runId": "r9"},
        ]});
        let cards = parse_waiting_cards(&page);
        let seen: Vec<(&str, &str)> = cards
            .iter()
            .map(|c| (c.kind.as_str(), c.label.as_str()))
            .collect();
        assert_eq!(
            seen,
            [("secret_request", "Prod key"), ("link_request", "Link")]
        );
        assert_eq!(
            cards[0].updated_ms,
            parse_iso_ms("2026-12-07T20:14:59.000Z")
        );
        let list = json!({"threads": [
            {"threadId": "t1", "projectId": "p", "itemCount": 300, "relationshipToParent": null},
            {"threadId": "t2", "projectId": "p", "itemCount": 5, "relationshipToParent": "subagent"},
            {"threadId": "t3", "projectId": "p", "itemCount": 9, "relationshipToParent": "fork"},
        ]});
        let ids: Vec<String> = parse_live_threads(&list)
            .into_iter()
            .map(|t| t.thread_id)
            .collect();
        assert_eq!(ids, ["t1", "t3"]);
    }
}
