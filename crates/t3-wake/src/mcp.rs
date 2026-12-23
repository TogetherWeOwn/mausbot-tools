//! A read from outside a thread acknowledges nothing in T3.
//!
//! T3 serves the MCP Events extension on the stateless protocol revision `2026-07-28`. Every
//! request carries the revision in a header and in `_meta`, plus an `Mcp-Method` header, and an
//! `Mcp-Name` header for calls that name a target.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::clock::parse_iso_ms;
use crate::decide::{
    Driver, Event, EventKind, InputKind, LAST_MESSAGE_CHARS, Outcome, PrState, PullRequest,
    RunSpan, Snapshot,
};

const PROTOCOL: &str = "2026-07-28";

#[derive(Debug)]
pub enum McpError {
    Deferred,
    Unauthorized,
    ThreadNotFound,
    Failed(String),
}

impl std::fmt::Display for McpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            McpError::Deferred => write!(f, "activity scan will resume next tick"),
            McpError::Unauthorized => write!(f, "T3 rejected the token (401)"),
            McpError::ThreadNotFound => write!(f, "T3 has no such thread"),
            McpError::Failed(why) => write!(f, "{why}"),
        }
    }
}

pub struct Mcp {
    agent: ureq::Agent,
    url: String,
    token: String,
    deadline: Option<Instant>,
}

pub struct Poll {
    pub events: Vec<Event>,
    pub cursor: String,
    pub truncated: bool,
    pub has_more: bool,
    pub next_poll_ms: u64,
    pub malformed: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub struct LiveThread {
    pub thread_id: String,
    pub project_id: String,
    pub item_count: u64,
    pub updated_ms: Option<i64>,
    pub watch: Option<Watching>,
}

/// A thread with no run going and nothing pending but pull request watches.
#[derive(Debug, PartialEq, Eq)]
pub struct Watching {
    pub run_id: String,
    pub pull_requests: WatchedPrs,
}

/// GitHub repository and number of each watched pull request.
pub type WatchedPrs = BTreeSet<(String, u64)>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub item_id: String,
    pub kind: String,
    pub label: String,
    pub run_id: String,
    pub updated_ms: Option<i64>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ListedThread {
    pub thread_id: String,
    pub project_id: String,
    pub status: String,
    pub latest_run_id: Option<String>,
    pub updated_ms: i64,
    pub item_count: Option<u64>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct WaitingRequest {
    pub request_id: String,
    pub kind: InputKind,
    pub updated_ms: Option<i64>,
}

const CARD_TYPES: [&str; 4] = [
    "secret_request",
    "link_request",
    "handoff_request",
    "feedback_request",
];

#[derive(Debug, PartialEq, Eq)]
pub struct ThreadState {
    pub project_id: Option<String>,
    pub latest_run_id: Option<String>,
    pub active_run_id: Option<String>,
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
        Self {
            agent,
            url,
            token,
            deadline: None,
        }
    }

    /// The same connection, for calls that must all have ended by `deadline`.
    pub fn until(&self, deadline: Instant) -> Self {
        Self {
            agent: self.agent.clone(),
            url: self.url.clone(),
            token: self.token.clone(),
            deadline: Some(deadline),
        }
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
        if let Some(deadline) = self.deadline {
            let left = deadline.saturating_duration_since(Instant::now());
            request = request.config().timeout_global(Some(left)).build();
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
            if serde_json::from_str::<Value>(text).is_ok_and(|e| e["code"] == "thread_not_found") {
                return Err(McpError::ThreadNotFound);
            }
            return Err(McpError::Failed(format!("{tool}: {}", truncate(text, 200))));
        }
        serde_json::from_str(text).map_err(|e| McpError::Failed(format!("{tool}: {e}")))
    }

    fn read_thread(&self, args: Value) -> Result<Value, McpError> {
        self.call_tool("t3_thread_read", args)
    }

    pub fn snapshot(&self, thread_id: &str, run_id: &str) -> Result<Snapshot, McpError> {
        read_snapshot(run_id, |cursor| {
            let mut args = json!({"threadId": thread_id, "view": "messages", "limit": 5, "maxCharsPerItem": LAST_MESSAGE_CHARS, "runLimit": 1});
            match cursor {
                MessageCursor::Newest => {}
                MessageCursor::After(pos) => args["afterPosition"] = json!(pos),
                MessageCursor::Before(pos) => args["beforePosition"] = json!(pos),
            }
            self.read_thread(args)
        })
    }

    pub fn run_error(&self, thread_id: &str, run_id: &str) -> Result<Option<String>, McpError> {
        let page = self.read_thread(json!({"threadId": thread_id, "view": "activity", "limit": 20, "maxCharsPerItem": 600, "runLimit": 1}))?;
        Ok(newest_item(&page, |item| {
            item_is(item, "error") && item.get("runId").and_then(Value::as_str) == Some(run_id)
        })
        .and_then(item_text))
    }

    fn pending(
        &self,
        thread_id: &str,
        scans: &mut Activity,
        query: Query,
        limit: usize,
    ) -> Result<Pending, McpError> {
        scans.pending(thread_id, query, |before| {
            let mut args = json!({"threadId": thread_id, "view": "activity", "limit": if before.is_none() { limit } else { 100 },
                "maxCharsPerItem": 1_000, "runLimit": 1});
            if let Some(pos) = before {
                args["beforePosition"] = json!(pos);
            }
            self.read_thread(args)
        })
    }

    pub fn request(
        &self,
        thread_id: &str,
        scans: &mut Activity,
        request_id: &str,
        kind: &InputKind,
    ) -> Result<(String, Option<String>), McpError> {
        let pending = self.pending(thread_id, scans, Query::Exact(request_id), 20)?;
        let text = pending.items.first().and_then(|item| match kind {
            InputKind::Approval if item_is(item, "approval_request") => item_text(item),
            InputKind::UserInput if item_is(item, "user_input_request") => {
                item_text(item).map(|text| questions_text(&text))
            }
            _ => None,
        });
        Ok((pending.title, text))
    }

    pub fn still_waiting(
        &self,
        thread_id: &str,
        scans: &mut Activity,
        id: &str,
    ) -> Result<bool, McpError> {
        Ok(!self
            .pending(thread_id, scans, Query::Validate(id), 10)?
            .items
            .is_empty())
    }

    /// Live statuses take T3's fast path, so this stays cheap to call every tick.
    pub fn live_threads(&self) -> Result<(Vec<LiveThread>, bool), McpError> {
        let mut threads = Vec::new();
        let mut cursor: Option<Value> = None;
        for _ in 0..20 {
            let mut args =
                json!({"allProjects": true, "statuses": ["running", "waiting"], "limit": 100});
            if let Some(cursor) = cursor.take() {
                args["cursor"] = cursor;
            }
            let page = self.call_tool("t3_thread_list", args)?;
            if !page["threads"].as_array().is_some_and(|rows| {
                rows.iter().all(|row| {
                    row["relationshipToParent"] == "subagent"
                        || (row["threadId"].is_string() && row["itemCount"].is_u64())
                })
            }) {
                return Err(McpError::Failed("incomplete live thread list".into()));
            }
            threads.extend(parse_live_threads(&page));
            match page.get("nextCursor") {
                Some(next) if !next.is_null() => cursor = Some(next.clone()),
                _ => break,
            }
        }
        Ok((threads, cursor.is_none()))
    }

    /// Non-subagent threads in any of `statuses`, newest update first, down to `updated_since_ms`.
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

    pub fn run_settled_ms(&self, thread_id: &str, run_id: &str) -> Result<Option<i64>, McpError> {
        let page = self.read_thread(
            json!({"threadId": thread_id, "view": "messages", "limit": 1, "maxCharsPerItem": 1, "runLimit": 1}),
        )?;
        Ok(parse_run_settled_ms(&page, run_id))
    }

    pub fn waiting_requests(
        &self,
        thread_id: &str,
        scans: &mut Activity,
    ) -> Result<(Vec<WaitingRequest>, bool), McpError> {
        let pending = self.pending(thread_id, scans, Query::Requests, 20)?;
        Ok((parse_waiting_requests(&pending.items), pending.complete))
    }

    pub fn waiting_cards(
        &self,
        thread_id: &str,
        scans: &mut Activity,
    ) -> Result<(Vec<Card>, bool), McpError> {
        let pending = self.pending(thread_id, scans, Query::Cards, 10)?;
        Ok((parse_waiting_cards(&pending.items), pending.complete))
    }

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

const OPENMAUSBOT_TASK_KEYWORDS: [&str; 2] = ["new", "current"];

fn valid_conversation_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !OPENMAUSBOT_TASK_KEYWORDS
            .iter()
            .any(|word| id.eq_ignore_ascii_case(word))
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
                updated_ms: thread["updatedAt"].as_str().and_then(parse_iso_ms),
                watch: parse_watching(thread),
            })
        })
        .collect()
}

fn parse_watching(thread: &Value) -> Option<Watching> {
    let waits_elsewhere =
        thread["blockedOnThreadWait"] == true || thread["waitingForInput"] == true;
    if thread["status"] != "waiting" || waits_elsewhere {
        return None;
    }
    Some(Watching {
        run_id: thread["latestRunId"].as_str()?.to_owned(),
        pull_requests: only_watched_prs(thread)?,
    })
}

/// `None` when no pull request is watched, or when anything else, or anything unreadable, is pending.
fn only_watched_prs(thread: &Value) -> Option<WatchedPrs> {
    let list = |key: &str| match &thread[key] {
        Value::Null => Some(&[][..]),
        value => value.as_array().map(Vec::as_slice),
    };
    let mut watched = WatchedPrs::new();
    for task in list("pendingBackgroundTasks")? {
        let id = task["taskId"].as_str()?;
        let (repository, number) = id
            .strip_prefix("pull-request-watch:github.com/")?
            .rsplit_once('#')?;
        watched.insert((repository.to_owned(), number.parse().ok()?));
    }
    for pr in list("pullRequests")? {
        if pr["watching"] == true {
            if pr["host"] != "github.com" {
                return None;
            }
            watched.insert((
                pr["repository"].as_str()?.to_owned(),
                pr["number"].as_u64()?,
            ));
        }
    }
    (!watched.is_empty()).then_some(watched)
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
                item_count: thread["itemCount"].as_u64(),
            })
        })
        .collect()
}

pub fn parse_run_settled_ms(page: &Value, run_id: &str) -> Option<i64> {
    run_time_ms(page, run_id, "completedAt")
}

fn run_time_ms(page: &Value, run_id: &str, key: &str) -> Option<i64> {
    page.get("recentRuns")?
        .as_array()?
        .iter()
        .find(|run| run.get("runId").and_then(Value::as_str) == Some(run_id))?
        .get(key)
        .and_then(Value::as_str)
        .and_then(parse_iso_ms)
}

/// An activity item's id is `turn-item:runtime-request:` and the event's `requestId`, percent-encoded
/// once more.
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

struct Pending {
    complete: bool,
    title: String,
    items: Vec<Value>,
}

// Unlike the messages view, activity has a dense, zero-based position for every
// visible item. Validate the whole page before trusting even an exact match:
// a missing newer item could resolve an older waiting copy.
fn activity_page(page: &Value, before: Option<i64>) -> Result<(&[Value], Option<i64>), McpError> {
    let incomplete = || McpError::Failed("incomplete activity page".into());
    let items = page["items"].as_array().ok_or_else(incomplete)?;
    let more = page["hasMore"].as_bool().ok_or_else(incomplete)?;
    let count = match page["thread"].get("itemCount") {
        Some(n) => Some(n.as_i64().ok_or_else(incomplete)?),
        None => None,
    };
    if before.zip(count).is_some_and(|(cursor, n)| cursor > n) {
        return Err(incomplete());
    }
    let Some(last) = items.last() else {
        if before.is_some()
            || count.is_some_and(|n| n != 0)
            || more
            || !page["nextPosition"].is_null()
            || !page["earlierPosition"].is_null()
        {
            return Err(incomplete());
        }
        return Ok((items, None));
    };
    if !page["nextPosition"].is_null() && page["nextPosition"] != last["position"] {
        return Err(incomplete());
    }

    let mut end = before.or(count);
    for item in items.iter().rev() {
        let pos = item["position"].as_i64().ok_or_else(incomplete)?;
        if pos < 0 || end.is_some_and(|n| pos.checked_add(1) != Some(n)) {
            return Err(incomplete());
        }
        end = Some(pos);
    }
    // hasMore can point toward newer items on a backward read. Only reaching
    // position zero proves there is no older activity.
    let start = end.ok_or_else(incomplete)?;
    if start == 0 && page["earlierPosition"].is_null() && (!more || before.is_some()) {
        Ok((items, None))
    } else if start > 0 && page["earlierPosition"].as_i64() == Some(start) {
        Ok((items, Some(start)))
    } else {
        Err(incomplete())
    }
}

// Only positions and IDs survive a restart. Re-read waiting items before using
// them, both for their current status and to avoid saving private activity text.
const PAGES_PER_THREAD: usize = 8;
const PAGES_PER_TICK: usize = 64;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Activity {
    scans: HashMap<String, Scan>,
    deferred: VecDeque<String>,
    route_revision: Option<String>,
    #[serde(skip)]
    pages: usize,
    #[serde(skip)]
    reserved: HashSet<String>,
}

impl Activity {
    pub fn begin_tick(&mut self) {
        self.pages = 0;
        self.reserved.clear();
        // Leave half the budget available for new work. Rotate deferred
        // threads so even a long list in a fixed order makes progress.
        for _ in 0..PAGES_PER_TICK / PAGES_PER_THREAD / 2 {
            if let Some(id) = self.deferred.pop_front() {
                self.reserved.insert(id);
            }
        }
        for scan in self.scans.values_mut() {
            scan.tick = Tick::default();
        }
    }

    // Only a complete listing proves that unvisited threads are gone.
    pub fn end_tick(&mut self, listed: bool) {
        if listed {
            self.scans.retain(|_, scan| scan.tick.used);
        }
        self.deferred.retain(|id| self.scans.contains_key(id));
    }

    // An acknowledged batch can include routing skips. Reconsider them on
    // reload, keeping the position index and the separate delivery receipts.
    pub fn routes_changed(&mut self, revision: &str) -> bool {
        if self.route_revision.as_deref() == Some(revision) {
            return false;
        }
        self.route_revision = Some(revision.to_owned());
        for scan in self.scans.values_mut() {
            scan.cards_read = None;
            scan.requests_read = None;
            for hit in scan.latest.values_mut() {
                hit.reported = false;
            }
        }
        true
    }

    pub fn cards_due(&mut self, thread: &LiveThread) -> bool {
        let scan = self.scans.entry(thread.thread_id.clone()).or_default();
        scan.observe(Some(thread.item_count), thread.updated_ms);
        scan.cards_read != Some(thread.item_count)
    }

    pub fn cards_done(&mut self, thread: &LiveThread, complete: bool) {
        if let Some(scan) = self.scans.get_mut(&thread.thread_id)
            && scan.finish_batch(true, complete)
        {
            scan.cards_read = scan.ranges.last().map(|r| r.end as u64);
        }
    }

    // A gap can span more waiting threads than one tick can visit. Remember
    // completed threads until their listing changes or a new gap begins.
    pub fn requests_due(&mut self, thread: &ListedThread, from: i64) -> bool {
        let scan = self.scans.entry(thread.thread_id.clone()).or_default();
        scan.observe(thread.item_count, Some(thread.updated_ms));
        if scan.requests_read == Some((from, thread.updated_ms, thread.item_count)) {
            return false;
        }
        // Extend an append in the same gap. Otherwise invalidate a finished
        // pass before reading, even if the old count returns after an error.
        if let Some((gap, _, count)) = scan.requests_read.take()
            && scan.tick.pages == 0
            && (gap != from
                || count
                    .zip(thread.item_count)
                    .is_none_or(|(old, new)| old >= new))
        {
            scan.reset();
        }
        true
    }

    pub fn requests_done(&mut self, thread: &ListedThread, from: i64, complete: bool) -> bool {
        if let Some(scan) = self.scans.get_mut(&thread.thread_id)
            && scan.finish_batch(false, complete)
        {
            scan.requests_read = Some((from, thread.updated_ms, thread.item_count));
            return true;
        }
        false
    }

    fn pending(
        &mut self,
        thread: &str,
        query: Query<'_>,
        read: impl FnMut(Option<i64>) -> Result<Value, McpError>,
    ) -> Result<Pending, McpError> {
        self.reserved.remove(thread);
        let available = PAGES_PER_TICK - self.pages - self.reserved.len() * PAGES_PER_THREAD;
        let scan = self.scans.entry(thread.to_owned()).or_default();
        let before = scan.tick.pages;
        let limit = PAGES_PER_THREAD.min(before + available);
        let result = scan.pending(query, limit, read);
        self.pages += scan.tick.pages - before;
        if matches!(result, Err(McpError::Deferred))
            && limit < PAGES_PER_THREAD
            && !self.deferred.iter().any(|id| id == thread)
        {
            self.deferred.push_back(thread.to_owned());
        }
        result
    }
}

#[derive(Clone, Copy)]
enum Query<'a> {
    Exact(&'a str),
    Validate(&'a str),
    Requests,
    Cards,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Hit {
    position: i64,
    waiting: bool,
    card: bool,
    reported: bool,
}

#[derive(Clone, Debug, Default)]
struct Tick {
    used: bool,
    pages: usize,
    title: String,
    fresh: HashMap<String, Value>,
    failed: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Scan {
    // Sorted, disjoint half-open ranges. Appends can leave a hole between
    // the new tail and the saved suffix. Fill that hole before looking older.
    ranges: Vec<std::ops::Range<i64>>,
    latest: HashMap<String, Hit>,
    listing: Option<(u64, i64)>,
    #[serde(default)]
    revisit: bool,
    cards_read: Option<u64>,
    requests_read: Option<(i64, i64, Option<u64>)>,
    #[serde(skip)]
    tick: Tick,
}

impl Scan {
    // A changed thread can have the same visible length after edits or
    // rewind. Finish an in-progress pass before revisiting it so repeated
    // updates cannot keep a buried item out of reach.
    fn observe(&mut self, count: Option<u64>, updated: Option<i64>) {
        self.tick.used = true;
        let Some(version) = count.zip(updated) else {
            return;
        };
        if let Some((n, time)) = self.listing.replace(version)
            && n == version.0
            && time != version.1
            && self.ranges.last().is_some_and(|r| r.end as u64 == n)
        {
            if self.tick.pages == 0 && (self.cards_read.is_some() || self.requests_read.is_some()) {
                self.reset();
            } else {
                self.revisit = true;
            }
        }
    }

    fn reset(&mut self) {
        self.revisit = false;
        self.tick.fresh.clear();
        self.ranges.clear();
        self.latest.clear();
        self.requests_read = None;
        self.cards_read = None;
    }

    // When many waiting items need separate refreshes, the caller acknowledges
    // only the batch it actually handled. Newly appended IDs remain eligible.
    fn finish_batch(&mut self, cards: bool, complete: bool) -> bool {
        if complete && self.revisit {
            self.reset();
            self.tick.failed = true;
            return false;
        }
        for (id, hit) in &mut self.latest {
            if hit.card == cards {
                hit.reported = !complete && (hit.reported || self.tick.fresh.contains_key(id));
            }
        }
        complete
    }

    fn page(&mut self, page: &Value, before: Option<i64>) -> Result<(), McpError> {
        let incomplete = || McpError::Failed("incomplete activity page".into());
        let (items, earlier) = activity_page(page, before)?;
        let end = match items.last() {
            Some(last) => last["position"]
                .as_i64()
                .and_then(|p| p.checked_add(1))
                .ok_or_else(incomplete)?,
            None => 0,
        };
        let start = earlier.unwrap_or(0);
        let mut hits = Vec::new();
        for item in items {
            let kind = item["type"].as_str().ok_or_else(incomplete)?;
            let card = CARD_TYPES.contains(&kind);
            if !card && !matches!(kind, "user_input_request" | "approval_request") {
                continue;
            }
            let raw = item["itemId"].as_str().ok_or_else(incomplete)?;
            let id = if card {
                raw.to_owned()
            } else {
                request_id_of(raw)
            };
            let waiting = item["status"].as_str().ok_or_else(incomplete)? == "waiting";
            let position = item["position"].as_i64().ok_or_else(incomplete)?;
            hits.push((
                id,
                Hit {
                    position,
                    waiting,
                    card,
                    reported: false,
                },
                item,
            ));
        }

        if before.is_none() {
            self.tick.title = title_of(page);
            if self.ranges.last().is_some_and(|r| end < r.end) {
                self.reset();
            }
        }
        for (id, mut hit, item) in hits {
            if let Some(old) = self.latest.get(&id) {
                if old.position > hit.position {
                    continue;
                }
                hit.reported = old.position == hit.position && old.reported;
            }
            if hit.waiting {
                self.tick.fresh.insert(id.clone(), item.clone());
            } else {
                self.tick.fresh.remove(&id);
            }
            self.latest.insert(id, hit);
        }
        let mut range = start..end;
        while self
            .ranges
            .last()
            .is_some_and(|r| r.start <= range.end && r.end >= range.start)
        {
            let Some(r) = self.ranges.pop() else { break };
            range = range.start.min(r.start)..range.end.max(r.end);
        }
        self.ranges.push(range);
        if before.is_some()
            && let Some(n) = page["thread"]["itemCount"].as_i64()
            && self.ranges.last().is_some_and(|r| r.end != n)
        {
            return Err(McpError::Deferred);
        }
        Ok(())
    }

    // A bad page must leave the cursor in place and prevent another caller
    // from trusting an older snapshot for the rest of this tick.
    fn fetch(
        &mut self,
        before: Option<i64>,
        read: &mut impl FnMut(Option<i64>) -> Result<Value, McpError>,
    ) -> Result<(), McpError> {
        self.tick.pages += 1;
        self.tick.failed = true;
        self.page(&read(before)?, before)?;
        self.tick.failed = false;
        Ok(())
    }

    fn pending(
        &mut self,
        query: Query<'_>,
        limit: usize,
        mut read: impl FnMut(Option<i64>) -> Result<Value, McpError>,
    ) -> Result<Pending, McpError> {
        self.tick.used = true;
        if self.tick.failed {
            return Err(McpError::Deferred);
        }
        // Discovery and fact lookup may share a snapshot. A release or
        // reminder must check both the current tail and the target anew.
        let query = if let Query::Validate(id) = query {
            if self.tick.pages >= limit {
                return Err(McpError::Deferred);
            }
            self.tick.fresh.remove(id);
            self.fetch(None, &mut read)?;
            Query::Exact(id)
        } else {
            query
        };
        loop {
            let before = if self.tick.pages == 0 {
                None
            } else {
                let start = self.ranges.last().map_or(0, |r| r.start);
                match query {
                    Query::Exact(id)
                        if self.latest.get(id).is_some_and(|hit| hit.position >= start) =>
                    {
                        break;
                    }
                    _ if start == 0 => break,
                    _ => Some(start),
                }
            };
            if self.tick.pages >= limit {
                return Err(McpError::Deferred);
            }
            self.fetch(before, &mut read)?;
        }
        let mut result = Pending {
            complete: true,
            title: self.tick.title.clone(),
            items: Vec::new(),
        };
        let mut waiting: Vec<_> = match query {
            Query::Exact(id) => self
                .latest
                .get(id)
                .filter(|hit| hit.waiting)
                .map(|hit| (hit.position, id.to_owned()))
                .into_iter()
                .collect(),
            _ => self
                .latest
                .iter()
                .filter(|(_, hit)| {
                    hit.waiting && !hit.reported && hit.card == matches!(query, Query::Cards)
                })
                .map(|(id, hit)| (hit.position, id.clone()))
                .collect(),
        };
        waiting.sort_unstable();
        for (pos, id) in waiting.into_iter().rev() {
            if !self.tick.fresh.contains_key(&id) {
                if self.tick.pages >= limit {
                    if matches!(query, Query::Exact(_)) {
                        return Err(McpError::Deferred);
                    }
                    result.complete = false;
                    continue;
                }
                self.fetch(Some(pos + 1), &mut read)?;
                if self.latest[&id].waiting && !self.tick.fresh.contains_key(&id) {
                    // A different item occupies the saved position. Forget the
                    // index and rebuild it before concluding the request is gone.
                    self.reset();
                    self.tick.failed = true;
                    return Err(McpError::Deferred);
                }
            }
            if let Some(item) = self.tick.fresh.get(&id) {
                result.items.push(item.clone());
            }
        }
        if !result.complete && result.items.is_empty() {
            return Err(McpError::Deferred);
        }
        result.items.reverse();
        Ok(result)
    }
}

fn parse_waiting_requests(items: &[Value]) -> Vec<WaitingRequest> {
    items
        .iter()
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

fn parse_waiting_cards(items: &[Value]) -> Vec<Card> {
    items
        .iter()
        .filter(|item| CARD_TYPES.iter().any(|kind| item_is(item, kind)))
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

/// T3 lists a page oldest first, so the first match is the oldest one; items without a position
/// keep their listed order.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MessageCursor {
    Newest,
    After(i64),
    Before(i64),
}

fn read_snapshot(
    run_id: &str,
    mut read: impl FnMut(MessageCursor) -> Result<Value, McpError>,
) -> Result<Snapshot, McpError> {
    let mut page = read(MessageCursor::Newest)?;
    let mut snapshot = header_snapshot(&page);
    let thread = &page["thread"];
    snapshot.superseded = thread["latestRunId"]
        .as_str()
        .is_some_and(|id| id != run_id)
        || thread["runCount"]
            .as_u64()
            .zip(crate::decide::run_ordinal(run_id).parse::<u64>().ok())
            .is_some_and(|(count, ordinal)| count > ordinal);

    snapshot.run_completed = page["recentRuns"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|run| run["runId"] == run_id && run["status"] == "completed");
    snapshot.facts.title = title_of(&page);
    snapshot.facts.run = run_time_ms(&page, run_id, "startedAt")
        .zip(run_time_ms(&page, run_id, "completedAt"))
        .map(|(started_ms, completed_ms)| RunSpan {
            started_ms,
            completed_ms,
        });
    let mut cursor = MessageCursor::Newest;
    let mut earlier = None;
    let mut report = None;
    while let Some((shown, next)) = message_positions(&page) {
        let more = page["hasMore"] == true;
        if next < shown {
            break;
        }
        // A newest read can omit the end even with hasMore=false.
        let newer = match cursor {
            MessageCursor::After(prev) => {
                if shown <= prev {
                    break;
                }
                next > shown || more
            }
            MessageCursor::Newest => {
                earlier = page["earlierPosition"].as_i64().filter(|_| more);
                next > shown || (more && earlier.is_none())
            }
            MessageCursor::Before(prev) => {
                if shown > prev || next > shown {
                    break;
                }
                earlier = page["earlierPosition"]
                    .as_i64()
                    .filter(|&pos| more && pos < prev);
                false
            }
        };
        if let Some(item) = last_assistant(&page, run_id) {
            report = Some(item.clone());
        }

        cursor = if newer {
            MessageCursor::After(shown)
        } else if let Some(item) = report {
            snapshot.facts.last_message = item["textTruncated"]
                .as_bool()
                .and_then(|_| item_text(&item));
            break;
        } else if let Some(pos) = earlier {
            MessageCursor::Before(pos)
        } else {
            break;
        };
        page = match read(cursor) {
            Ok(page) => page,
            Err(McpError::Unauthorized) => return Err(McpError::Unauthorized),
            Err(_) => break,
        };
    }
    Ok(snapshot)
}

fn message_positions(page: &Value) -> Option<(i64, i64)> {
    let mut shown = None;
    for item in page["items"].as_array()? {
        if item["type"].as_str()? == "assistant_message" {
            item["runId"].as_str()?;
        }
        shown = shown.max(Some(item["position"].as_i64()?));
    }
    Some((shown?, page["nextPosition"].as_i64()?))
}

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

fn last_assistant<'a>(page: &'a Value, run_id: &str) -> Option<&'a Value> {
    newest_item(page, |item| {
        item_is(item, "assistant_message")
            && item.get("runId").and_then(Value::as_str) == Some(run_id)
    })
}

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
        .map(|pr| {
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
                opened_ms: None,
                closed_ms: None,
            })
        })
        .collect::<Option<_>>()
        .unwrap_or_default();
    prs.sort_by_key(|pr| !matches!(pr.state, PrState::Open | PrState::Draft | PrState::Unknown));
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
        superseded: false,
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
        only_watches: only_watched_prs(thread).is_some(),
        run_completed: false,
        driver: None,
        facts: Default::default(),
    }
}

pub fn parse_thread_state(page: &Value) -> Option<ThreadState> {
    let thread = page.get("thread")?;
    let snapshot = header_snapshot(page);
    Some(ThreadState {
        project_id: thread["projectId"].as_str().map(str::to_owned),
        latest_run_id: thread
            .get("latestRunId")
            .and_then(Value::as_str)
            .map(str::to_owned),
        active_run_id: snapshot.active_run_id,
        title: thread
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        run_count: thread.get("runCount")?.as_u64()?,
        pending_request_count: snapshot.pending_request_count,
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
    fn only_a_waiting_thread_with_nothing_but_readable_watches_pending_is_watching() {
        let watch = |id: &str| json!({"taskId": id, "kind": "monitor", "awaited": true});
        let ours = watch("pull-request-watch:github.com/org/repo#7");
        let row = |status: &str, tasks: Value, prs: Value| {
            json!({"threadId": "t1", "projectId": "p", "itemCount": 9, "status": status, "latestRunId": "r1",
                   "blockedOnThreadWait": false, "waitingForInput": false,
                   "pendingBackgroundTasks": tasks, "pullRequests": prs})
        };
        let watched = |row: Value| {
            let threads = parse_live_threads(&json!({"threads": [row]}));
            let prs = threads[0].watch.as_ref()?.pull_requests.clone();
            Some(prs.into_iter().collect::<Vec<_>>())
        };
        let pr = |number: u64, host: &str, watching: bool| json!({"host": host, "repository": "org/repo", "number": number, "watching": watching});
        let repo = |number| ("org/repo".to_owned(), number);
        assert_eq!(
            watched(row(
                "waiting",
                json!([ours]),
                json!([
                    pr(7, "github.com", true),
                    pr(8, "github.com", true),
                    pr(9, "github.com", false)
                ])
            )),
            Some(vec![repo(7), repo(8)])
        );
        let mut blocked = row("waiting", json!([ours]), json!([]));
        blocked["blockedOnThreadWait"] = json!(true);
        let mut asked = row("waiting", json!([ours]), json!([]));
        asked["waitingForInput"] = json!(true);
        for asleep in [
            row("running", json!([ours]), json!([])),
            row("waiting", json!([ours, watch("build")]), json!([])),
            row(
                "waiting",
                json!([watch("pull-request-watch:github.com/org/repo")]),
                json!([]),
            ),
            row(
                "waiting",
                json!([watch("pull-request-watch:git.example/org/repo#7")]),
                json!([]),
            ),
            row("waiting", json!(1), json!([pr(7, "github.com", true)])),
            row("waiting", json!([]), json!([pr(7, "git.example", true)])),
            row("waiting", json!([]), json!([pr(7, "github.com", false)])),
            blocked,
            asked,
        ] {
            assert_eq!(watched(asleep.clone()), None, "{asleep}");
        }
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
        for bad in ["-rf", "a b", "a;b", "", "_x", "current", "new"] {
            assert_eq!(
                parse_driver(&format!("driver: bot-b/{bad}")),
                Some(driver("bot-b", None)),
                "{bad:?}"
            );
        }
        assert_eq!(parse_driver("driver: /3f2a"), None);
    }

    const BOT: &str = "00000000-0000-4000-8000-00000000000b";
    const CONV: &str = "00000000-0000-4000-8000-00000000000c";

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
                project_id: None,
                latest_run_id: None,
                active_run_id: None,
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
            last_assistant(&page(items, false), "r7")
                .and_then(item_text)
                .as_deref(),
            Some("Done. PR #4 merged.")
        );
        let cut = json!([{"type": "assistant_message", "runId": "r7", "text": "Long", "textTruncated": true}]);
        assert_eq!(
            last_assistant(&page(cut, false), "r7")
                .and_then(item_text)
                .as_deref(),
            Some("Long…")
        );
        assert_eq!(last_assistant(&page(json!([]), false), "r7"), None);
    }

    #[test]
    fn the_newest_message_is_the_highest_position_since_t3_lists_oldest_first() {
        let items = json!([
            {"position": 560, "type": "assistant_message", "runId": "r60", "text": "Taking one more sample"},
            {"position": 571, "type": "assistant_message", "runId": "r60", "text": "Final report"},
        ]);
        assert_eq!(
            last_assistant(&page(items, false), "r60")
                .and_then(item_text)
                .as_deref(),
            Some("Final report")
        );
    }

    fn splits(items: &[Value], mut code: usize) -> Vec<&[Value]> {
        let mut pages = Vec::new();
        let mut start = 0;
        for i in 1..items.len() {
            let boundary = code % 3;
            code /= 3;
            if boundary != 0 {
                pages.push(&items[start..i]);
                start = if boundary == 2 { i - 1 } else { i };
            }
        }
        pages.push(&items[start..]);
        pages
    }

    #[derive(Debug, Clone, Copy)]
    enum Paging {
        HiddenEnd,
        Forward,
        Backward,
    }

    fn replay(run_id: &str, pages: &[&[Value]], mode: Paging) -> Snapshot {
        let end = |items: &[Value]| items.last().unwrap()["position"].as_i64().unwrap();
        let mut iter = pages.iter();
        let mut cursor = MessageCursor::Newest;
        let snapshot = read_snapshot(run_id, |request| {
            assert_eq!(request, cursor);
            let mut items = iter.next().unwrap().to_vec();
            let pos = end(&items);
            let more = !iter.as_slice().is_empty();
            if matches!(mode, Paging::Backward) {
                cursor = MessageCursor::Before(pos);
                items.reverse();
                Ok(json!({
                    "items": items, "earlierPosition": pos, "hasMore": more,
                    "nextPosition": end(&items)
                }))
            } else {
                cursor = MessageCursor::After(pos);
                let hidden = matches!(mode, Paging::HiddenEnd);
                Ok(json!({
                    "items": items, "hasMore": more && !hidden,
                    "nextPosition": if hidden { end(pages.last().unwrap()) } else { pos }
                }))
            }
        })
        .unwrap();
        assert!(
            matches!(mode, Paging::Backward) || iter.next().is_none(),
            "pages={pages:?}"
        );
        snapshot
    }

    #[test]
    fn every_report_pagination_matches_the_ordered_transcript() {
        use crate::decide::{Decision, Routes, decide};

        let event = parse_event(&settled_event()).unwrap();
        let EventKind::RunSettled { run_id, .. } = &event.kind else {
            unreachable!()
        };
        let routes = Routes {
            default: Some("bot".into()),
            ..Routes::default()
        };
        let prs = parse_pull_requests(&json!({"pullRequests": [
            {"repository": "org/repo", "number": 7, "state": "merged"}
        ]}));
        let decision = |mut snapshot: Snapshot| {
            snapshot.facts.pull_requests.clone_from(&prs);
            snapshot.facts.pull_requests[0].opened_ms = Some(1_500);
            snapshot.facts.pull_requests[0].closed_ms = Some(2_000);
            snapshot.facts.run = Some(RunSpan {
                started_ms: 1_000,
                completed_ms: 3_000,
            });
            decide(&event, &snapshot, &routes)
        };
        let assistant = |id: &str, text: &str, cut: bool| json!({"type": "assistant_message", "runId": id, "text": text, "textTruncated": cut});
        let older = assistant("older", "Old question?", false);
        let update = assistant(run_id, "Working", false);
        let question = assistant(run_id, "Approve?", false);
        let user = json!({"type": "user_message", "text": "Reply"});
        let mut cases = 0;
        for len in 1..=8_usize {
            for (prior, last, wake) in [
                (&update, question.clone(), true),
                (&update, assistant(run_id, "NEEDS review", false), true),
                (&update, assistant(run_id, "Blocked", false), true),
                (&update, assistant(run_id, "Merged", true), true),
                (&update, assistant(run_id, " ", false), true),
                (&question, assistant(run_id, "Merged", false), false),
                (&older, older.clone(), true),
                (&question, user.clone(), true),
            ] {
                let mut items = vec![prior.clone(); len];
                if len > 2 {
                    items[0] = older.clone();
                }
                items[len - 1] = last;
                for (i, item) in items.iter_mut().enumerate() {
                    item["position"] = json!(10 * (i + 1));
                }
                let mut full = Snapshot::default();
                full.facts.last_message = items
                    .iter()
                    .rev()
                    .find(|item| item["type"] == "assistant_message" && item["runId"] == *run_id)
                    .and_then(item_text);
                let expected = decision(full);
                assert_eq!(matches!(expected, Decision::Wake(_)), wake);
                for mode in [Paging::HiddenEnd, Paging::Forward, Paging::Backward] {
                    if matches!(mode, Paging::Backward) {
                        items.reverse();
                    }
                    for code in 0..3_usize.pow((len - 1) as u32) {
                        let pages = splits(&items, code);
                        let actual = decision(replay(run_id, &pages, mode));
                        assert_eq!(actual, expected, "{mode:?} pages={pages:?}");
                        cases += 1;
                    }
                }
            }
        }
        assert_eq!(cases, 78_720);
    }

    #[test]
    fn incomplete_pages_cannot_certify_an_earlier_update_as_final() {
        let update = json!({"position": 1, "type": "assistant_message", "runId": "r", "text": "Merged", "textTruncated": false});
        let first = json!({"items": [update], "nextPosition": 2});
        for next in [
            Ok(json!({"items": [], "nextPosition": 2})),
            Ok(json!({"items": [update], "nextPosition": 1})),
            Ok(
                json!({"items": [{"position": 2, "type": "assistant_message", "text": "Approve?"}], "nextPosition": 2}),
            ),
            Ok(json!({"items": [{"position": 2, "type": "user_message"}]})),
            Ok(
                json!({"items": [{"type": "assistant_message", "runId": "r", "text": "Approve?"}], "nextPosition": 2}),
            ),
            Err(McpError::Failed("offline".into())),
        ] {
            let mut pages = [Ok(first.clone()), next].into_iter();
            let snapshot = read_snapshot("r", |_| pages.next().unwrap()).unwrap();
            assert_eq!(snapshot.facts.last_message, None);
        }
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
        let more = json!({"items": [
            {"position": 571, "type": "assistant_message", "runId": "r60", "text": "Slow plays split"},
            {"position": 581, "type": "assistant_message", "runId": "r60", "text": "The work is merged", "textTruncated": false},
        ], "nextPosition": 581});
        let mut pages = [
            (MessageCursor::Newest, first),
            (MessageCursor::After(571), more),
        ]
        .into_iter();
        let snapshot = read_snapshot("r60", |after| {
            let (expected, page) = pages.next().unwrap();
            assert_eq!(after, expected);
            Ok(page)
        })
        .unwrap();
        assert_eq!(snapshot.facts.title, "Fix it");
        assert_eq!(
            snapshot.facts.last_message.as_deref(),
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
    fn pull_requests_keep_all_states_with_open_ones_first() {
        let pr = |number: u64, state: &str| json!({"repository": "org/repo", "number": number, "state": state, "isDraft": false});
        let list = json!({"pullRequests": [pr(1, "merged"), pr(2, "closed"), pr(3, "open"), pr(4, "merged"), {"repository": "org/repo", "number": 5, "state": "open", "isDraft": true}]});
        let prs = parse_pull_requests(&list);
        let seen: Vec<(u64, PrState)> = prs.iter().map(|pr| (pr.number, pr.state)).collect();
        assert_eq!(
            seen,
            [
                (3, PrState::Open),
                (5, PrState::Draft),
                (1, PrState::Merged),
                (2, PrState::Closed),
                (4, PrState::Merged)
            ]
        );
    }
    fn read_pending(
        target: Option<&str>,
        mut read: impl FnMut(Option<i64>) -> Result<Value, McpError>,
    ) -> Result<Pending, McpError> {
        let mut scan = Scan::default();
        let query = target.map_or(Query::Requests, Query::Exact);
        let mut pending = scan.pending(query, PAGES_PER_THREAD, &mut read)?;
        if target.is_none() {
            pending
                .items
                .extend(scan.pending(Query::Cards, PAGES_PER_THREAD, read)?.items);
        }
        Ok(pending)
    }

    // Serve one item per page so this exercises more than 100 page boundaries.
    fn history_page(end: i64, before: Option<i64>, mut item: Value) -> Value {
        let pos = before.unwrap_or(end) - 1;
        item["position"] = json!(pos);
        json!({"thread":{"itemCount":end}, "hasMore":before.is_some(),
            "items":[item], "earlierPosition":(pos > 0).then_some(pos), "nextPosition":pos})
    }

    #[test]
    fn busy_history_resumes_after_restart_and_a_bad_page_without_reviving_resolved_work() {
        let mut activity = Activity::default();
        for tick in 0..30 {
            activity.begin_tick();
            let end = 110 + tick;
            let mut reads = 0;
            let mut read = |before: Option<i64>| {
                reads += 1;
                if tick == 3 && reads == 2 {
                    return Ok(json!({"hasMore":false, "items":[]}));
                }
                let item = match before.unwrap_or(end) - 1 {
                    0 => {
                        json!({"type":"user_input_request","itemId":"turn-item:q","status":"waiting"})
                    }
                    1 => {
                        json!({"type":"approval_request","itemId":"turn-item:a","status":"waiting"})
                    }
                    2 => {
                        json!({"type":"link_request","itemId":"turn-item:card","status":"waiting"})
                    }
                    107 => {
                        json!({"type":"user_input_request","itemId":"turn-item:old","status":"waiting","text":"private body"})
                    }
                    114 => {
                        json!({"type":"user_input_request","itemId":"turn-item:old","status":"completed"})
                    }
                    _ => json!({"type":"tool_call"}),
                };
                Ok(history_page(end, before, item))
            };
            let requests = activity.pending("job", Query::Requests, &mut read);
            let cards = activity.pending("job", Query::Cards, &mut read);
            let exact = activity.pending("job", Query::Exact("q"), &mut read);
            assert!(reads <= PAGES_PER_THREAD);
            if let Ok(pending) = requests {
                assert!(pending.complete);
                let found = parse_waiting_requests(&pending.items);
                assert_eq!(
                    found
                        .iter()
                        .map(|r| r.request_id.as_str())
                        .collect::<Vec<_>>(),
                    ["q", "a"]
                );
                assert_eq!(
                    parse_waiting_cards(&cards.unwrap().items)[0].item_id,
                    "turn-item:card"
                );
                assert_eq!(exact.unwrap().items[0]["itemId"], "turn-item:q");
                return;
            }
            assert!(cards.is_err() && exact.is_err());
            activity.end_tick(true);
            let saved = serde_json::to_string(&activity).unwrap();
            assert!(!saved.contains("private body"));
            activity = serde_json::from_str(&saved).unwrap();
        }
        panic!("no progress in a growing thread");
    }

    #[test]
    fn failed_listings_preserve_progress_until_a_complete_listing_prunes_it() {
        let mut activity = Activity::default();
        for tick in 0..6 {
            activity.begin_tick();
            if tick % 2 == 0 {
                let pending = activity.pending("job", Query::Cards, |before| {
                    let item = if before == Some(1) {
                        json!({"type":"link_request","itemId":"turn-item:card","status":"waiting"})
                    } else {
                        json!({"type":"tool_call"})
                    };
                    Ok(history_page(18, before, item))
                });
                if tick == 4 {
                    assert_eq!(pending.unwrap().items.len(), 1);
                } else {
                    assert!(matches!(pending, Err(McpError::Deferred)));
                }
            }
            activity.end_tick(tick % 2 == 0);
            activity = serde_json::from_value(serde_json::to_value(activity).unwrap()).unwrap();
        }
        activity.begin_tick();
        activity.end_tick(true);
        assert!(activity.scans.is_empty());
    }

    #[test]
    fn validation_needs_a_new_read_even_after_discovery() {
        let mut scan = Scan::default();
        let page = |before, status| {
            let item = if before == Some(1) {
                json!({"type":"user_input_request","itemId":"turn-item:q","status":status})
            } else {
                json!({"type":"user_input_request","itemId":"turn-item:other","status":"waiting"})
            };
            Ok(history_page(2, before, item))
        };
        let found = scan
            .pending(Query::Requests, 2, |b| page(b, "waiting"))
            .unwrap();
        assert_eq!(found.items.len(), 2);
        let validate = |b| page(b, "completed");
        assert!(matches!(
            scan.pending(Query::Validate("q"), 2, validate),
            Err(McpError::Deferred)
        ));
        assert!(
            scan.pending(Query::Validate("q"), 4, validate)
                .unwrap()
                .items
                .is_empty()
        );
        assert_eq!(scan.tick.pages, 4);
    }

    #[test]
    fn a_route_reload_reopens_partial_batches_without_losing_the_index() {
        let mut activity = Activity::default();
        activity.routes_changed("first");
        let thread = LiveThread {
            thread_id: "job".into(),
            project_id: "p".into(),
            item_count: 3,
            updated_ms: Some(1),
            watch: None,
        };
        let read = |before: Option<i64>| {
            let id = before.unwrap_or(3) - 1;
            Ok(history_page(
                3,
                before,
                json!({"type":"link_request","itemId":format!("turn-item:{id}"),"status":"waiting"}),
            ))
        };
        assert!(activity.cards_due(&thread));
        activity.pending("job", Query::Cards, read).unwrap();
        activity.begin_tick();
        let batch = activity
            .scans
            .get_mut("job")
            .unwrap()
            .pending(Query::Cards, 2, read)
            .unwrap();
        assert!(!batch.complete);
        activity.cards_done(&thread, false);
        activity.begin_tick();
        let mut reloaded = activity.clone();
        assert!(reloaded.routes_changed("second"));
        assert_eq!(
            reloaded
                .pending("job", Query::Cards, read)
                .unwrap()
                .items
                .len(),
            3
        );
        assert!(!activity.routes_changed("first"));
        assert_eq!(
            activity
                .pending("job", Query::Cards, read)
                .unwrap()
                .items
                .len(),
            1
        );
        activity.cards_done(&thread, true);
        assert!(!activity.cards_due(&thread));
        assert!(activity.routes_changed("second"));
        assert!(activity.cards_due(&thread));
        assert_eq!(
            activity
                .pending("job", Query::Cards, read)
                .unwrap()
                .items
                .len(),
            3
        );
    }

    #[test]
    fn a_changed_listing_invalidates_a_finished_pass_even_if_the_count_returns() {
        let mut activity = Activity::default();
        let mut thread = ListedThread {
            thread_id: "job".into(),
            project_id: "p".into(),
            status: "waiting".into(),
            latest_run_id: None,
            updated_ms: 10,
            item_count: Some(3),
        };
        let mut read = |before| Ok(history_page(3, before, json!({"type":"tool_call"})));
        assert!(activity.requests_due(&thread, 1));
        assert!(
            activity
                .pending("job", Query::Requests, &mut read)
                .unwrap()
                .complete
        );
        activity.requests_done(&thread, 1, true);
        activity.begin_tick();
        assert!(!activity.requests_due(&thread, 1));
        thread.item_count = Some(2);
        assert!(activity.requests_due(&thread, 1));
        assert!(
            activity
                .pending("job", Query::Requests, |_| Ok(json!({})))
                .is_err()
        );
        activity.begin_tick();
        thread.item_count = Some(3);
        assert!(activity.requests_due(&thread, 1));
        let found = activity.pending("job", Query::Requests, |before| {
            if before == Some(1) {
                Ok(history_page(3, before, json!({"type":"approval_request","itemId":"turn-item:a","status":"waiting"})))
            } else {
                read(before)
            }
        }).unwrap();
        assert_eq!(found.items.len(), 1);
    }

    #[test]
    fn a_full_tick_leaves_room_for_deferred_threads_on_the_next_pass() {
        let mut activity = Activity::default();
        for tick in 0..2 {
            activity.begin_tick();
            let mut reads = 0;
            for n in 0..PAGES_PER_TICK / PAGES_PER_THREAD {
                let result = activity.pending(&n.to_string(), Query::Cards, |before| {
                    reads += 1;
                    Ok(history_page(200, before, json!({"type":"tool_call"})))
                });
                assert!(matches!(result, Err(McpError::Deferred)));
            }
            let short = activity.pending("short", Query::Requests, |before| {
                reads += 1;
                Ok(history_page(
                    1,
                    before,
                    json!({"type":"approval_request","itemId":"turn-item:a","status":"waiting"}),
                ))
            });
            assert!(reads <= PAGES_PER_TICK);
            if tick == 0 {
                assert!(matches!(short, Err(McpError::Deferred)));
            } else {
                assert_eq!(short.unwrap().items.len(), 1);
            }
            activity.end_tick(true);
        }
    }

    #[test]
    fn multiple_batches_refresh_old_candidates_and_include_new_arrivals() {
        let mut activity = Activity::default();
        let mut found = HashSet::new();
        let mut end = 32;
        for tick in 0..20 {
            activity.begin_tick();
            let thread = LiveThread {
                thread_id: "job".into(),
                project_id: "p".into(),
                item_count: end as u64,
                updated_ms: None,
                watch: None,
            };
            let pending = activity.pending("job", Query::Cards, |before| {
                let pos = before.unwrap_or(end) - 1;
                let status = if pos == 30 && tick > 0 { "completed" } else { "waiting" };
                Ok(history_page(end, before, json!({"type":"link_request","itemId":format!("turn-item:{pos}"),"status":status})))
            });
            if let Ok(batch) = pending {
                for card in parse_waiting_cards(&batch.items) {
                    assert!(found.insert(card.item_id));
                }
                activity.cards_done(&thread, batch.complete);
                if batch.complete {
                    assert_eq!(found.len(), end as usize - 1);
                    assert!(!found.contains("turn-item:30"));
                    assert!(found.contains("turn-item:32"));
                    assert!(!activity.cards_due(&thread));
                    return;
                }
                end = 33;
            }
            activity.end_tick(true);
        }
        panic!("did not finish refreshing waiting cards");
    }

    fn pending_page(mut page: Value) -> Pending {
        page["hasMore"] = json!(false);
        for (i, item) in page["items"].as_array_mut().unwrap().iter_mut().enumerate() {
            item["position"] = json!(i);
        }
        read_pending(None, |_| Ok(page.clone())).unwrap()
    }

    #[test]
    fn older_activity_uses_the_exclusive_cursor_and_newest_status_per_id() {
        let pages = [
            json!({"hasMore":false,"earlierPosition":4,"items":[
                {"position":4,"type":"link_request","itemId":"turn-item:done","status":"completed"},
                {"position":5,"type":"approval_request","itemId":"turn-item:a","status":"waiting"}
            ]}),
            json!({"hasMore":true,"earlierPosition":2,"items":[
                {"position":2,"type":"link_request","itemId":"turn-item:done","status":"waiting"},
                {"position":3,"type":"approval_request","itemId":"turn-item:a","status":"waiting"}
            ]}),
            json!({"hasMore":true,"items":[
                {"position":0,"type":"secret_request","itemId":"turn-item:key","status":"waiting"},
                {"position":1,"type":"user_input_request","itemId":"turn-item:q","status":"waiting"}
            ]}),
        ];
        let read = |cursor| {
            Ok(match cursor {
                None => pages[0].clone(),
                Some(4) => pages[1].clone(),
                Some(2) => pages[2].clone(),
                _ => panic!("unexpected cursor {cursor:?}"),
            })
        };
        let pending = read_pending(None, read).unwrap();
        let requests = parse_waiting_requests(&pending.items);
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].kind, InputKind::UserInput);
        assert_eq!(requests[1].kind, InputKind::Approval);
        let cards = parse_waiting_cards(&pending.items);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].item_id, "turn-item:key");
        for (id, waiting) in [
            ("turn-item:done", false),
            ("turn-item:key", true),
            ("q", true),
            ("a", true),
        ] {
            let found = read_pending(Some(id), read).unwrap();
            assert_eq!(found.items.len(), usize::from(waiting));
        }
    }

    #[test]
    fn incomplete_activity_cannot_hide_a_question_or_its_newer_resolution() {
        let page = |positions: &[i64]| {
            let items: Vec<_> = positions.iter().map(|pos| {
                if *pos == 0 {
                    json!({"position":pos,"type":"user_input_request","itemId":"turn-item:q","status":"waiting"})
                } else {
                    json!({"position":pos,"type":"tool_call"})
                }
            }).collect();
            json!({"thread":{"itemCount":11},"items":items,"nextPosition":positions.last(),"hasMore":false})
        };
        let missing = page(&(1..=10).collect::<Vec<_>>());
        let mut null = missing.clone();
        null["earlierPosition"] = Value::Null;
        let mut newest = page(&[2, 3, 4, 5, 6, 7, 8, 9, 10]);
        newest["earlierPosition"] = json!(2);
        let mut accepted = Vec::new();
        for (case, pages) in [
            ("missing cursor", vec![missing]),
            ("null cursor", vec![null]),
            ("empty older page", vec![newest.clone(), page(&[])]),
            ("gap between pages", vec![newest, page(&[0])]),
            (
                "gap within page",
                vec![page(&[0, 2, 3, 4, 5, 6, 7, 8, 9, 10])],
            ),
            (
                "missing newest",
                vec![page(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9])],
            ),
            ("empty page with positive count", vec![page(&[])]),
        ] {
            for target in [None, Some("q")] {
                let mut replies = pages.iter();
                if read_pending(target, |_| Ok(replies.next().unwrap().clone())).is_ok() {
                    accepted.push((case, target));
                }
            }
        }
        assert!(
            accepted.is_empty(),
            "accepted incomplete activity: {accepted:?}"
        );
    }

    #[test]
    fn empty_threads_and_complete_terminal_pages_can_prove_absence() {
        for page in [
            json!({"thread":{"itemCount":0},"items":[],"nextPosition":null,"hasMore":false}),
            json!({"thread":{"itemCount":1},"items":[{"position":0,"type":"tool_call"}],
                   "nextPosition":0,"hasMore":false,"earlierPosition":null}),
        ] {
            for target in [None, Some("q")] {
                let pending = read_pending(target, |_| Ok(page.clone())).unwrap();
                assert!(pending.items.is_empty());
            }
        }
    }

    #[test]
    fn incomplete_activity_never_proves_resolution_or_returns_a_partial_list() {
        let page = json!({"hasMore":false,"earlierPosition":5,"items":[
            {"position":5,"type":"approval_request","itemId":"turn-item:a","status":"waiting"}
        ]});
        for target in [None, Some("q")] {
            for next in [
                Err(McpError::Unauthorized),
                Err(McpError::Failed("offline".into())),
                Ok(page.clone()),
                Ok(json!({"hasMore":true,"items":[]})),
                Ok(json!({"hasMore":false,"earlierPosition":4,"items":[]})),
                Ok(json!({"hasMore":false,"items":[{"position":1,"type":"link_request"}]})),
            ] {
                let mut replies = [Ok(page.clone()), next].into_iter();
                assert!(read_pending(target, |_| replies.next().unwrap()).is_err());
            }
        }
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
        let seen: Vec<(String, InputKind)> = parse_waiting_requests(&pending_page(page).items)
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
        let cards = parse_waiting_cards(&pending_page(page).items);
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
