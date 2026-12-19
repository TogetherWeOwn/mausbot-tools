use std::collections::BTreeMap;

use serde::Deserialize;

use crate::{Check, Window, hygiene::ephemeral};

#[derive(Deserialize)]
pub struct Routines {
    version: u32,
    routines: Vec<Routine>,
    runs: Vec<Run>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Routine {
    id: String,
    enabled: bool,
    #[serde(default)]
    prompt: String,
    #[serde(default)]
    instructions: String,
    script: Option<Script>,
    script_run: Option<ScriptRun>,
}

#[derive(Deserialize)]
struct Script {
    code: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScriptRun {
    at: u64,
    outcome: String,
    output: Option<String>,
    error_code: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    routine_id: String,
    status: String,
    created_at: u64,
    started_at: Option<u64>,
    finished_at: Option<u64>,
    error: Option<String>,
    error_code: Option<String>,
    skipped: Option<Skips>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Skips {
    last_at: u64,
}

enum Failure {
    Timeout,
    Other,
    MissingDetail,
}

fn failure(code: Option<&str>, detail: Option<&str>) -> Failure {
    // The runner prepends its error to captured output. Only match the first line.
    let message = detail.unwrap_or_default();
    let line = message.lines().next().unwrap_or_default();
    let error = line.strip_prefix("The script failed: ").unwrap_or(line);
    if matches!(
        code,
        Some("routines.server.overLimit" | "routines.server.overOwnLimit")
    ) || error == "The script ran out of time (30 s)."
    {
        Failure::Timeout
    } else if message.trim().is_empty() && code.is_none_or(|s| s.trim().is_empty()) {
        Failure::MissingDetail
    } else {
        Failure::Other
    }
}

fn check_script(
    script: &Script,
    last: Option<&ScriptRun>,
    row: usize,
    window: Window,
    check: &mut Check,
) {
    if script.code.trim().is_empty() {
        check.unknown("empty script", row);
    }
    if script.code.len() > 8192 {
        check.issue("reduce inline script to 8192 bytes", row);
    }
    if ephemeral(&script.code) {
        check.issue("replace temporary routine script path", row);
    }

    // Quiet script checks do not necessarily create a run in runs[].
    let Some(last) = last else {
        check.unknown("no script result", row);
        return;
    };
    let current = window.valid(last.at) && last.at >= window.since;
    if !current {
        check.unknown("stale or invalid script result", row);
    }
    match last.outcome.as_str() {
        "failed" => match failure(last.error_code.as_deref(), last.output.as_deref()) {
            Failure::Timeout => check.incident(current, "script timed out", row),
            Failure::Other => check.incident(current, "script failed", row),
            Failure::MissingDetail => check.unknown("missing script failure detail", row),
        },
        "quiet" | "sent" | "held" | "done" => {}
        _ => check.unknown("unknown script outcome", row),
    }
}

pub fn routines(data: Routines, window: Window, check: &mut Check) {
    if data.version != 1 {
        check.unknown("unsupported routine store", 0);
        return;
    }
    check.examined = data.routines.len();
    let mut enabled = BTreeMap::new();
    for (i, routine) in data.routines.iter().enumerate() {
        let row = i + 1;
        if routine.id.trim().is_empty() || enabled.insert(&routine.id, routine.enabled).is_some() {
            check.unknown("invalid or duplicate routine identity", row);
        }
        if !routine.enabled {
            continue;
        }
        if ephemeral(&routine.prompt) || ephemeral(&routine.instructions) {
            check.issue("replace temporary routine instruction path", row);
        }
        let Some(script) = &routine.script else {
            if routine.script_run.is_some() {
                check.unknown("script result without script", row);
            }
            continue;
        };
        check_script(script, routine.script_run.as_ref(), row, window, check);
    }
    for (i, run) in data.runs.iter().enumerate() {
        check.note("run records");
        let at = run
            .skipped
            .as_ref()
            .map(|s| s.last_at)
            .or(run.finished_at)
            .or(run.started_at)
            .unwrap_or(run.created_at);
        if run.routine_id.trim().is_empty()
            || !window.valid(at)
            || !window.valid(run.created_at)
            || run.started_at.is_some_and(|t| !window.valid(t))
            || run.finished_at.is_some_and(|t| !window.valid(t))
        {
            check.unknown("invalid run identity or timestamp", i + 1);
            continue;
        }
        let current = enabled.get(&run.routine_id) == Some(&true) && at >= window.since;
        match run.status.as_str() {
            "missed" | "skipped" => check.incident(current, "review missed run", i + 1),
            "failed" | "cancelled" => {
                match failure(run.error_code.as_deref(), run.error.as_deref()) {
                    Failure::Timeout => check.incident(current, "run timed out", i + 1),
                    _ if run.status == "cancelled" => {}
                    Failure::Other => check.incident(current, "run failed", i + 1),
                    Failure::MissingDetail => check.unknown("missing run failure detail", i + 1),
                }
            }
            "completed" | "running" | "queued" | "waiting" => {}
            _ => check.unknown("unknown run status", i + 1),
        }
    }
}

#[derive(Deserialize)]
pub struct Webhooks {
    #[serde(flatten)]
    definitions: Definitions,
    attempts: Vec<Attempt>,
}

#[derive(Deserialize)]
pub struct Definitions {
    version: u32,
    webhooks: Vec<Hook>,
}

#[derive(Deserialize)]
struct Hook {
    id: String,
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Attempt {
    webhook_id: String,
    received_at: u64,
    outcome: String,
    status_code: u16,
    reason: Option<String>,
}

pub fn webhooks(data: Webhooks, events: Option<Definitions>, window: Window, check: &mut Check) {
    // Attempts always live in the main store, even for event webhook definitions.
    let mut enabled = BTreeMap::new();
    for store in [Some(data.definitions), events].into_iter().flatten() {
        if store.version != 1 {
            check.unknown("unsupported webhook store", 0);
            return;
        }
        for hook in store.webhooks {
            if hook.id.trim().is_empty() || enabled.insert(hook.id, hook.enabled).is_some() {
                check.unknown("invalid or duplicate webhook identity", 0);
            }
        }
    }
    check.examined = data.attempts.len();
    for (i, attempt) in data.attempts.iter().enumerate() {
        if !window.valid(attempt.received_at)
            || attempt.webhook_id.trim().is_empty()
            || !(100..600).contains(&attempt.status_code)
            || !matches!(
                attempt.outcome.as_str(),
                "accepted" | "duplicate" | "rejected" | "captured" | "ignored"
            )
        {
            check.unknown("invalid webhook attempt", i + 1);
        } else if attempt.status_code == 409 {
            match attempt.reason.as_deref() {
                Some("This webhook is paused") if attempt.outcome == "rejected" => {
                    let current = attempt.received_at >= window.since;
                    match enabled.get(&attempt.webhook_id) {
                        None if current => check.unknown("missing webhook definition", i + 1),
                        active => check.incident(
                            current && active == Some(&false),
                            "redirect paused webhook caller",
                            i + 1,
                        ),
                    }
                }
                Some(reason) if !reason.trim().is_empty() && attempt.outcome == "rejected" => {}
                _ => check.unknown("unexplained webhook conflict", i + 1),
            }
        }
    }
}
