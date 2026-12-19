use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Selection {
    instance_id: String,
    model: String,
    options: BTreeMap<String, String>,
}

pub fn present(value: &str) -> bool {
    !value.is_empty() && value.trim() == value
}

impl Selection {
    fn check(&self) -> Result<()> {
        if !present(&self.instance_id)
            || !present(&self.model)
            || self.options.len() != 1
            || !self.options.iter().any(|(key, value)| {
                matches!(key.as_str(), "reasoningEffort" | "effort" | "thinkingLevel")
                    && present(value)
            })
        {
            return Err("explicit provider, model and effort required");
        }
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Record {
    pub revision: u64,
    pub locked: bool,
    pub model_selection: Selection,
    #[serde(default)]
    pub pending: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Change {
    thread_id: String,
    revision: u64,
    from: Selection,
    to: Selection,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Policy {
    valid_until: u64,
    available: Vec<Selection>,
    #[serde(default)]
    changes: Vec<Change>,
    #[serde(default)]
    allow_local_only: bool,
    #[serde(default)]
    allow_sonnet: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(
    tag = "name",
    content = "arguments",
    deny_unknown_fields,
    rename_all_fields = "camelCase"
)]
pub enum Call {
    #[serde(rename = "t3_thread_launch")]
    Launch {
        title: String,
        message: String,
        runtime_mode: String,
        model_selection: Selection,
        project_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        client_request_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        workspace_strategy: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        output_schema: Option<Value>,
    },
    #[serde(rename = "t3_thread_send")]
    Send {
        thread_id: String,
        #[serde(skip_serializing)]
        revision: u64,
        message: String,
        #[serde(skip_serializing)]
        model_selection: Option<Selection>,
        #[serde(skip_serializing_if = "Option::is_none")]
        mode: Option<Mode>,
        #[serde(skip_serializing_if = "Option::is_none")]
        fresh_context: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        client_request_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        output_schema: Option<Value>,
    },
    #[serde(rename = "t3_thread_configure")]
    Configure {
        thread_id: String,
        #[serde(skip_serializing)]
        revision: u64,
        model_selection: Selection,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Auto,
    Queue,
    Steer,
    Restart,
}

impl Policy {
    pub fn fresh(&self, now: u64) -> Result<()> {
        if now >= self.valid_until {
            return Err("availability and approvals expired");
        }
        Ok(())
    }

    pub fn message(&self, message: &str) -> Result<()> {
        if message.trim().is_empty() {
            return Err("empty message");
        }
        let lower = message.to_ascii_lowercase();
        let words: Vec<_> = lower
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .filter(|s| !s.is_empty())
            .collect();
        if !self.allow_local_only
            && (words
                .windows(3)
                .any(|s| s == ["private", "worktree", "only"] || s == ["keep", "commits", "local"])
                || words
                    .windows(4)
                    .any(|s| s == ["keep", "all", "commits", "local"]))
        {
            return Err("local-only instruction needs approval");
        }
        Ok(())
    }

    pub fn launch(&self, runtime: &str, message: &str, selection: &Selection) -> Result<()> {
        if runtime != "full-access" {
            return Err("launch requires full-access");
        }
        if !message
            .strip_prefix("/poteto-mode")
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
        {
            return Err("launch requires /poteto-mode first");
        }
        self.message(message)?;
        self.available(selection, false)
    }

    fn available(&self, target: &Selection, locked: bool) -> Result<()> {
        target.check()?;
        if !self.allow_sonnet && target.model.to_ascii_lowercase().contains("sonnet") {
            return Err("model needs approval");
        }
        if !self.available.contains(target) {
            return Err(if locked {
                "locked model unavailable; stop without fallback"
            } else {
                "selection unavailable"
            });
        }
        Ok(())
    }

    pub fn continuation(
        &self,
        thread: &str,
        revision: u64,
        record: &Record,
        requested: Option<&Selection>,
        configure: bool,
    ) -> Result<()> {
        if !present(thread) || record.pending || revision == 0 || revision != record.revision {
            return Err("stale or pending thread lock");
        }
        let current = &record.model_selection;
        current.check()?;
        let target = requested.unwrap_or(current);
        if target != current {
            if !configure {
                self.available(current, record.locked)?;
                return Err("wrong provider, model or effort for send");
            }
            if record.locked
                && !self.changes.iter().any(|change| {
                    change.thread_id == thread
                        && change.revision == revision
                        && change.from == *current
                        && change.to == *target
                })
            {
                self.available(current, true)?;
                return Err("locked selection change needs owner approval");
            }
        }
        self.available(target, record.locked && target == current)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{from_value, json};

    use super::*;

    #[test]
    fn only_a_matching_owner_change_can_replace_a_lock() {
        let selection =
            |model| json!({"instanceId":"provider", "model":model, "options":{"effort":"high"}});
        let record: Record = from_value(json!({
            "revision": 3, "locked": true, "modelSelection": selection("a")
        }))
        .expect("record");
        let target: Selection = from_value(selection("b")).expect("target");
        let change =
            json!({"threadId":"thread", "revision":3, "from":selection("a"), "to":selection("b")});
        for (field, wrong) in [
            ("threadId", json!("other")),
            ("revision", json!(2)),
            ("from", selection("c")),
            ("to", selection("c")),
        ] {
            let mut other = change.clone();
            other[field] = wrong;
            for approval in [&other, &change] {
                let policy: Policy = from_value(json!({
                    "validUntil":2, "available":[selection("a"),selection("b")], "changes":[approval]
                })).expect("policy");
                for configure in [true, false] {
                    let allowed = policy
                        .continuation("thread", 3, &record, Some(&target), configure)
                        .is_ok();
                    assert_eq!(allowed, configure && approval == &change, "{field}");
                }
            }
        }
    }
}
