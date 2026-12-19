use serde::Deserialize;

use crate::{Check, Map, Policy, Window};

#[derive(Deserialize)]
pub struct Routes {
    default: String,
    approval: String,
    #[serde(default)]
    projects: Map<Route>,
    #[serde(default)]
    bots: Map<String>,
    #[serde(default)]
    fresh: Vec<String>,
    secrets_vault: Option<String>,
}

#[derive(Deserialize)]
struct Route {
    bot: String,
    name: Option<String>,
}

pub fn routes(routes: Routes, policy: Option<&Policy>, check: &mut Check) {
    let Some(policy) = policy else {
        check.unknown("expected routes unavailable", 0);
        return;
    };
    // Default coverage plus all explicit overrides covers even newly created projects.
    check.examined = 2 + routes.projects.len();
    if routes.default != policy.default {
        check.issue("restore expected default", 0);
    }
    if routes.approval != policy.approval {
        check.issue("restore expected approver", 0);
    }
    if routes
        .bots
        .iter()
        .any(|(name, bot)| name.trim().is_empty() || bot.trim().is_empty())
        || routes.fresh.iter().any(|id| id.trim().is_empty())
        || routes.secrets_vault.is_some_and(|s| s.trim().is_empty())
    {
        check.unknown("empty routing identifier", 0);
    }
    for (i, (id, route)) in routes.projects.iter().enumerate() {
        if id.trim().is_empty()
            || route
                .name
                .as_ref()
                .is_some_and(|name| name.trim().is_empty())
        {
            check.unknown("invalid project", i + 1);
        }
        if &route.bot != policy.projects.get(id).unwrap_or(&policy.default) {
            check.issue("correct project destination", i + 1);
        }
    }
    for (i, id) in policy.projects.keys().enumerate() {
        if !routes.projects.contains_key(id) {
            check.issue("missing policy project override", i + 1);
        }
    }
}

#[derive(Deserialize)]
pub struct State {
    synced_ms: u64,
    gap_from_ms: Option<u64>,
    wakes: Vec<Wake>,
}

#[derive(Deserialize)]
struct Wake {
    kind: String,
    event_ms: u64,
    sent_ms: u64,
    // Required field. Null is a pending follow-up, absence is invalid.
    acted: serde_json::Value,
}

pub fn fresh(ms: u64, window: Window, check: &mut Check) {
    if !window.valid(ms) || window.now - ms > 300_000 {
        check.unknown("stale or invalid wake poll time", 0);
    }
}

pub fn wakes(state: State, window: Window, check: &mut Check) {
    fresh(state.synced_ms, window, check);
    if state.gap_from_ms.is_some() {
        check.unknown("unreconciled wake gap", 0);
    }
    check.examined = state.wakes.len();
    for (i, wake) in state.wakes.iter().enumerate() {
        if !window.valid(wake.event_ms)
            || !window.valid(wake.sent_ms)
            || !(wake.acted.is_boolean() || wake.acted.is_null())
        {
            check.unknown("invalid wake evidence", i + 1);
            continue;
        }
        let rule = match wake.kind.as_str() {
            "failed" => "review unacted failed wake",
            "cap" => "review unacted cap wake",
            "parked" | "question" | "approval" => continue,
            _ => {
                check.unknown("unknown wake kind", i + 1);
                continue;
            }
        };
        match wake.acted.as_bool() {
            Some(false) => check.incident(wake.event_ms >= window.since, rule, i + 1),
            None if window.now - wake.sent_ms >= 1_800_000 => {
                check.unknown("overdue wake follow-up", i + 1);
            }
            None => check.note("pending wake follow-up"),
            _ => {}
        }
    }
}
