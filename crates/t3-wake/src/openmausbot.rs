//! The only module that runs the `openmausbot` CLI. A wake always names its conversation: an
//! existing one by id, or a new one by title. There is no path that sends to `current`.

use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task<'a> {
    Existing(&'a str),
    New { title: &'a str },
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
    let mut child = Command::new("openmausbot")
        .args(args(bot, task, send_id, text))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run openmausbot: {e}"))?;
    let started = Instant::now();
    loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) => {
                let output = child.wait_with_output().map_err(|e| e.to_string())?;
                if status.success() {
                    return conversation_id(&String::from_utf8_lossy(&output.stdout));
                }
                let said = String::from_utf8_lossy(&output.stderr);
                return Err(format!(
                    "openmausbot exited {status}: {}",
                    said.trim().lines().next().unwrap_or("")
                ));
            }
            None if started.elapsed() > Duration::from_secs(60) => {
                let _ = child.kill();
                return Err("openmausbot timed out after 60s".into());
            }
            None => thread::sleep(Duration::from_millis(100)),
        }
    }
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
    fn the_conversation_id_is_the_task_id_of_the_json_reply() {
        let out = r#"{"success":true,"botId":"b","taskId":"conv-1","messageId":"m"}"#;
        assert_eq!(conversation_id(out).as_deref(), Ok("conv-1"));
        assert!(conversation_id(r#"{"success":true}"#).is_err());
        assert!(conversation_id("sent").is_err());
    }
}
