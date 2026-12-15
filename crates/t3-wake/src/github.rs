use std::time::{Duration, Instant};

use serde_json::Value;

use crate::cli;
use crate::clock::parse_iso_ms;
use crate::decide::{Checks, PrState, PullRequest};

const BUDGET: Duration = Duration::from_secs(8);
/// Unit tests never reach GitHub.
const GH: &str = if cfg!(test) { "gh-not-in-tests" } else { "gh" };

pub fn refresh(prs: &mut [PullRequest]) -> Result<(), String> {
    let deadline = Instant::now() + BUDGET;
    let mut failed = Vec::new();
    // With every PR closed, closing times tell this run's merge from an earlier one.
    let closed = |pr: &PullRequest| matches!(pr.state, PrState::Merged | PrState::Closed);
    let all_closed = prs.iter().all(closed);
    for pr in prs.iter_mut().filter(|pr| all_closed || !closed(pr)) {
        let left = deadline.saturating_duration_since(Instant::now());
        if !valid_repository(&pr.repository) || left.is_zero() {
            continue;
        }
        let number = pr.number.to_string();
        let view = cli::run(
            GH,
            &[
                "pr",
                "view",
                &number,
                "-R",
                &pr.repository,
                "--json",
                "state,isDraft,statusCheckRollup,createdAt,closedAt",
            ],
            left,
        )
        .and_then(|stdout| serde_json::from_str::<Value>(&stdout).map_err(|e| format!("gh: {e}")));
        match view {
            Ok(view) => {
                (pr.state, pr.checks) = parse_view(&view);
                let time = |key: &str| view.get(key).and_then(Value::as_str).and_then(parse_iso_ms);
                (pr.opened_ms, pr.closed_ms) = (time("createdAt"), time("closedAt"));
            }
            Err(why) => failed.push(format!("#{number}: {why}")),
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(failed.join("; "))
    }
}

fn valid_repository(repository: &str) -> bool {
    let mut parts = repository.split('/');
    let ok = |part: Option<&str>| {
        part.is_some_and(|p| {
            !p.is_empty()
                && !p.starts_with(['-', '.'])
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        })
    };
    ok(parts.next()) && ok(parts.next()) && parts.next().is_none()
}

pub fn parse_view(view: &Value) -> (PrState, Option<Checks>) {
    let state = match view.get("state").and_then(Value::as_str) {
        Some("OPEN") if view.get("isDraft") == Some(&Value::Bool(true)) => PrState::Draft,
        Some("OPEN") => PrState::Open,
        Some("MERGED") => PrState::Merged,
        Some("CLOSED") => PrState::Closed,
        _ => PrState::Unknown,
    };
    let checks = view
        .get("statusCheckRollup")
        .and_then(Value::as_array)
        .map(|rollup| checks_of(rollup));
    (state, checks)
}

/// A check run has `status` and `conclusion`; a commit status has `state`.
fn checks_of(rollup: &[Value]) -> Checks {
    let word = |check: &Value, key: &str| {
        check
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_uppercase()
    };
    let mut pending = false;
    for check in rollup {
        let (status, conclusion, state) = (
            word(check, "status"),
            word(check, "conclusion"),
            word(check, "state"),
        );
        let failed = matches!(
            conclusion.as_str(),
            "FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "STARTUP_FAILURE"
        ) || matches!(state.as_str(), "FAILURE" | "ERROR");
        if failed {
            return Checks::Red;
        }
        let running = if state.is_empty() {
            status != "COMPLETED"
        } else {
            matches!(state.as_str(), "PENDING" | "EXPECTED")
        };
        pending |= running;
    }
    match (rollup.is_empty(), pending) {
        (true, _) => Checks::None,
        (false, true) => Checks::Pending,
        (false, false) => Checks::Green,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn checks_are_red_on_any_failure_pending_while_any_runs_else_green() {
        let view = |rollup: Value| {
            parse_view(&json!({"state": "OPEN", "isDraft": false, "statusCheckRollup": rollup}))
        };
        let done = json!({"status": "COMPLETED", "conclusion": "SUCCESS"});
        let skipped = json!({"status": "COMPLETED", "conclusion": "SKIPPED"});
        let running = json!({"status": "IN_PROGRESS", "conclusion": ""});
        let failed = json!({"status": "COMPLETED", "conclusion": "FAILURE"});
        let status_ok = json!({"state": "SUCCESS"});
        let status_pending = json!({"state": "PENDING"});
        assert_eq!(
            view(json!([done, skipped, status_ok])),
            (PrState::Open, Some(Checks::Green))
        );
        assert_eq!(
            view(json!([done, running])),
            (PrState::Open, Some(Checks::Pending))
        );
        assert_eq!(
            view(json!([done, status_pending])),
            (PrState::Open, Some(Checks::Pending))
        );
        assert_eq!(
            view(json!([running, failed])),
            (PrState::Open, Some(Checks::Red))
        );
        assert_eq!(view(json!([])), (PrState::Open, Some(Checks::None)));
        assert_eq!(
            parse_view(&json!({"state": "MERGED", "statusCheckRollup": [done]})).0,
            PrState::Merged
        );
    }

    #[test]
    fn only_plain_owner_and_name_repositories_reach_gh() {
        assert!(valid_repository("togetherweown/mausbot-tools"));
        for bad in ["-R/x", "a/b/c", "a", "a/", "a/--json", "a b/c", "../x"] {
            assert!(!valid_repository(bad), "{bad}");
        }
    }
}
