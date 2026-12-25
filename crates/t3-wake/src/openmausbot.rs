use std::collections::HashMap;
use std::io::BufReader;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::cli;
use crate::store::FOLLOWUP_MS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task<'a> {
    Existing(&'a str),
    New { title: &'a str },
}

/// The owner's required first line for every conversation t3-wake starts.
const FIRST_LINE: &str = "/poteto-mode";

fn message(task: Task, text: &str) -> String {
    match task {
        Task::Existing(_) => text.to_owned(),
        Task::New { .. } => format!("{FIRST_LINE}\n{text}"),
    }
}

fn args<'a>(bot: &'a str, task: Task<'a>, send_id: &'a str, text: &'a str) -> Vec<&'a str> {
    let mut args = vec!["send", bot, "--task"];
    match task {
        Task::Existing(id) => args.push(id),
        Task::New { title } => args.extend(["new", "--title", title]),
    }
    args.extend(["--send-id", send_id, "--text", text, "--json"]);
    args
}

fn conversation_id(stdout: &str) -> Result<String, String> {
    let reply: Value = serde_json::from_str(stdout.trim())
        .map_err(|e| format!("openmausbot printed no JSON: {e}"))?;
    if reply.get("success") == Some(&Value::Bool(false)) {
        return Err("openmausbot refused the message".into());
    }
    reply
        .get("taskId")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| "openmausbot reply has no taskId".to_owned())
}

/// One message through the CLI, returning the id of the conversation it landed in. A repeated
/// `--send-id` is a no-op there, and returns the same conversation.
pub fn send(bot: &str, task: Task, send_id: &str, text: &str) -> Result<String, String> {
    let text = message(task, text);
    let stdout = cli::run(
        "openmausbot",
        &args(bot, task, send_id, &text),
        Duration::from_secs(60),
    )?;
    conversation_id(&stdout)
}

pub enum Standing {
    Idle,
    /// Used in the last 30 minutes, or archiving now would drop a turn, a question or a hand-off.
    InUse,
    Archived,
}

// A bot's record runs to megabytes, so only what decides the standing is kept.
#[derive(serde::Deserialize)]
struct Record {
    tasks: Vec<Conversation>,
}

#[derive(serde::Deserialize)]
struct BotReply {
    bot: Record,
}

#[derive(serde::Deserialize)]
struct Named {
    id: String,
    name: String,
}

#[derive(serde::Deserialize)]
struct BotsReply {
    bots: Vec<Named>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Conversation {
    thread_id: String,
    activity: Option<String>,
    busy: Option<bool>,
    waiting_for_teammates: Option<bool>,
    updated_at: Option<i64>,
    archived_at: Option<serde::de::IgnoredAny>,
}

impl Conversation {
    fn standing(&self, now_ms: i64) -> Standing {
        if self.archived_at.is_some() {
            return Standing::Archived;
        }
        let idle = self.activity.as_deref() == Some("idle")
            && self.busy == Some(false)
            && self.waiting_for_teammates == Some(false)
            && self.updated_at.is_some_and(|at| now_ms - at >= FOLLOWUP_MS);
        if idle {
            Standing::Idle
        } else {
            Standing::InUse
        }
    }
}

enum ApiError {
    /// The server wants a sign-in, which only the CLI has.
    SignIn,
    Failed(String),
}

impl From<String> for ApiError {
    fn from(why: String) -> Self {
        Self::Failed(why)
    }
}

/// `trim` as in JavaScript, which the CLI matches bots with. It differs from Rust's in two characters.
fn js_trim(text: &str) -> &str {
    text.trim_matches(|c: char| c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}'))
}

/// OpenMausBot's own API. `openmausbot bots get` loads the conversations of every bot at once.
pub struct Api {
    agent: ureq::Agent,
    url: String,
}

impl Api {
    /// The server the CLI uses, when it is on this computer and the CLI has no sign-in there.
    /// A signed-in CLI can see other bots than a read without its token.
    pub fn find(run: impl Fn(&[&str]) -> Result<String, String>) -> Option<Self> {
        let reply: Value = serde_json::from_str(&run(&["whoami", "--json"]).ok()?).ok()?;
        if reply.pointer("/session/kind")?.as_str()? != "loopback" {
            return None;
        }
        let url = reply.get("url")?.as_str()?;
        let local = ["http://127.0.0.1:", "http://localhost:", "http://[::1]:"];
        local
            .iter()
            .any(|host| url.starts_with(host))
            .then(|| Self {
                agent: ureq::Agent::config_builder()
                    .http_status_as_error(false)
                    .proxy(None)
                    .build()
                    .into(),
                url: url.to_owned(),
            })
    }

    fn get<T: DeserializeOwned>(&self, path: &str, limit: Duration) -> Result<Option<T>, ApiError> {
        let mut response = self
            .agent
            .get(format!("{}{path}", self.url))
            .config()
            .timeout_global(Some(limit))
            .build()
            .call()
            .map_err(|e| format!("openmausbot API: {e}"))?;
        match response.status().as_u16() {
            200 => serde_json::from_reader(BufReader::new(response.body_mut().as_reader()))
                .map(Some)
                .map_err(|e| format!("openmausbot API sent no bot record: {e}").into()),
            401 | 403 => Err(ApiError::SignIn),
            404 => Ok(None),
            status => Err(format!("openmausbot API: HTTP {status}").into()),
        }
    }

    fn record(&self, id: &str, limit: Duration) -> Result<Option<Record>, ApiError> {
        let reply: Option<BotReply> = self.get(&format!("/api/bots/{id}?messages=0"), limit)?;
        Ok(reply.map(|reply| reply.bot))
    }

    /// `None` when there is no such bot. Takes an id, or a name as the CLI matches it.
    fn find_record(
        &self,
        bot: &str,
        left: impl Fn() -> Duration,
    ) -> Result<Option<Record>, ApiError> {
        let bot = js_trim(bot);
        if bot.is_empty() {
            return Err("no bot is named".to_owned().into());
        }
        let is_id = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
        if bot.chars().all(is_id)
            && let Some(record) = self.record(bot, left())?
        {
            return Ok(Some(record));
        }
        let listed: Option<BotsReply> = self.get("/api/bots?messages=0&threads=page", left())?;
        let bots = listed
            .ok_or_else(|| "openmausbot API has no bot list".to_owned())?
            .bots;
        let lower = |name: &str| js_trim(name).to_lowercase();
        let named: Vec<&Named> = match bots.iter().find(|b| b.id == bot) {
            Some(found) => vec![found],
            None => bots
                .iter()
                .filter(|b| lower(&b.name) == lower(bot))
                .collect(),
        };
        match named[..] {
            [] => Ok(None),
            [one] => match self.record(&one.id, left())? {
                None => Err("openmausbot API lists the bot but has no record of it"
                    .to_owned()
                    .into()),
                found => Ok(found),
            },
            _ => Err(format!("{} bots have this name", named.len()).into()),
        }
    }
}

fn cli_record(
    bot: &str,
    run: impl Fn(&[&str]) -> Result<String, String>,
) -> Result<Option<Record>, String> {
    let reply = match run(&["bots", "get", bot, "--json"]) {
        Err(why) if cli::not_found(&why) => return Ok(None),
        reply => reply?,
    };
    serde_json::from_str(&reply)
        .map(Some)
        .map_err(|e| format!("openmausbot printed no bot record: {e}"))
}

pub fn standings(
    bot: &str,
    now_ms: i64,
    api: Option<&Api>,
    left: impl Fn() -> Duration,
    run: impl Fn(&[&str]) -> Result<String, String>,
) -> Result<HashMap<String, Standing>, String> {
    // The CLI takes a leading dash for an option and refuses it.
    let api = api.filter(|_| !bot.starts_with('-'));
    let record = match api.map(|api| api.find_record(bot, left)) {
        Some(Ok(record)) => record,
        Some(Err(ApiError::Failed(why))) => return Err(why),
        Some(Err(ApiError::SignIn)) | None => cli_record(bot, run)?,
    };
    Ok(record
        .map_or_else(Vec::new, |record| record.tasks)
        .into_iter()
        .map(|task| {
            let standing = task.standing(now_ms);
            (task.thread_id, standing)
        })
        .collect())
}

pub fn archive(
    bot: &str,
    ids: &[&str],
    run: impl Fn(&[&str]) -> Result<String, String>,
) -> Result<(), String> {
    run(&[&["threads", "archive", bot], ids, &["--json"]].concat()).map(drop)
}

#[derive(serde::Deserialize)]
struct Bot {
    id: String,
    name: String,
    state: String,
}

#[derive(serde::Deserialize)]
struct Status {
    #[serde(rename = "pausedKnown")]
    paused_known: Option<bool>,
    bots: Vec<Bot>,
}

impl Status {
    fn find(&self, target: &str) -> Option<&Bot> {
        if let Some(bot) = self.bots.iter().find(|b| b.id == target) {
            return Some(bot);
        }
        let mut named = self
            .bots
            .iter()
            .filter(|b| b.name.eq_ignore_ascii_case(target));
        let bot = named.next()?;
        named.next().is_none().then_some(bot)
    }
}

/// One lazy, read-only snapshot per tick. A failed probe says nothing about a specific bot.
#[derive(Default)]
pub struct Directory(std::cell::OnceCell<Option<Status>>);

impl Directory {
    #[cfg(test)]
    pub fn fixture() -> Self {
        let status = serde_json::from_str(
            r#"{"bots":[
            {"id":"bot-default","name":"lead","state":"idle"},
            {"id":"bot-lead","name":"builder","state":"idle"},
            {"id":"bot-alert","name":"alert","state":"idle"},
            {"id":"bot-paused","name":"paused","state":"paused"}
        ]}"#,
        )
        .unwrap();
        Self(std::cell::OnceCell::from(Some(status)))
    }

    fn status(&self) -> Option<&Status> {
        self.0
            .get_or_init(|| {
                let status: Option<Status> = cli::run(
                    "openmausbot",
                    &["status", "--json"],
                    Duration::from_secs(10),
                )
                .ok()
                .and_then(|output| serde_json::from_str(&output).ok());
                if status
                    .as_ref()
                    .is_none_or(|s| s.paused_known == Some(false))
                {
                    eprintln!("t3-wake: bot pause status unavailable, checking send results");
                }
                status
            })
            .as_ref()
    }

    pub fn unavailable(&self, target: &str) -> bool {
        self.status().is_some_and(|s| {
            s.find(target)
                .is_none_or(|b| matches!(b.state.as_str(), "paused" | "failed" | "unavailable"))
        })
    }

    pub fn same_bot(&self, a: &str, b: &str) -> bool {
        a.eq_ignore_ascii_case(b)
            || self
                .status()
                .is_some_and(|s| s.find(a).zip(s.find(b)).is_some_and(|(x, y)| x.id == y.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bot_status_resolves_names_ids_and_unavailable_targets() {
        let bots = Directory::fixture();
        assert!(bots.same_bot("LEAD", "bot-default"));
        assert!(!bots.unavailable("lead"));
        assert!(bots.unavailable("bot-paused"));
        assert!(bots.unavailable("missing"));
    }

    #[test]
    fn an_existing_conversation_is_named_by_id_and_a_new_one_by_title() {
        let existing = args("bot-b", Task::Existing("conv-1"), "sid", "hi");
        assert_eq!(
            existing,
            [
                "send",
                "bot-b",
                "--task",
                "conv-1",
                "--send-id",
                "sid",
                "--text",
                "hi",
                "--json"
            ]
        );
        let new = args("bot-b", Task::New { title: "T3: x" }, "sid", "hi");
        assert_eq!(
            new,
            [
                "send",
                "bot-b",
                "--task",
                "new",
                "--title",
                "T3: x",
                "--send-id",
                "sid",
                "--text",
                "hi",
                "--json"
            ]
        );
        assert!(!existing.contains(&"current") && !new.contains(&"current"));
    }

    #[test]
    fn only_a_new_conversation_starts_with_the_owners_first_line() {
        assert_eq!(
            message(Task::New { title: "T3: x" }, "[t3-wake] a\n[t3-wake] b"),
            "/poteto-mode\n[t3-wake] a\n[t3-wake] b"
        );
        assert_eq!(
            message(Task::Existing("conv-1"), "[t3-wake] a"),
            "[t3-wake] a"
        );
    }

    #[test]
    fn the_conversation_id_is_the_task_id_of_the_json_reply() {
        let out = r#"{"success":true,"botId":"b","taskId":"conv-1","messageId":"m"}"#;
        assert_eq!(conversation_id(out).as_deref(), Ok("conv-1"));
        assert!(conversation_id(r#"{"success":true}"#).is_err());
        assert!(conversation_id("sent").is_err());
    }
}
