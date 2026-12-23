use std::collections::HashMap;
use std::time::Duration;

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

pub fn standings(
    bot: &str,
    now_ms: i64,
    run: impl Fn(&[&str]) -> Result<String, String>,
) -> Result<HashMap<String, Standing>, String> {
    let reply = match run(&["bots", "get", bot, "--json"]) {
        Err(why) if cli::not_found(&why) => return Ok(HashMap::new()),
        reply => reply?,
    };
    let record: Record = serde_json::from_str(&reply)
        .map_err(|e| format!("openmausbot printed no bot record: {e}"))?;
    Ok(record
        .tasks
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
