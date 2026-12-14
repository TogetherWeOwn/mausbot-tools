use std::time::Duration;

use serde_json::Value;

use crate::cli;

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

#[cfg(test)]
mod tests {
    use super::*;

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
