use std::time::{Duration, Instant};

use serde_json::Value;

use crate::cli;
use crate::clock::parse_iso_ms;
use crate::decide::{Checks, PrState, PullRequest, WatchedPrs};

const BUDGET: Duration = Duration::from_secs(8);
/// Unit tests never reach GitHub.
const GH: &str = if cfg!(test) { "gh-not-in-tests" } else { "gh" };

/// Reads the pull requests again, until `deadline` or for at most `BUDGET`.
pub fn refresh(prs: &mut [PullRequest], deadline: Option<Instant>) -> Result<(), String> {
    let deadline = deadline.unwrap_or_else(|| Instant::now() + BUDGET);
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
                pr.checks_pending = rollup_of(&view).is_some_and(any_running);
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

/// Whether any check on these pull requests is unfinished. One small query covers them all, and
/// any answer it cannot read in full is an error.
pub fn checks_pending(prs: &WatchedPrs, limit: Duration) -> Result<bool, String> {
    let mut query = "query=query{".to_owned();
    for (index, (repository, number)) in prs.iter().enumerate() {
        let (owner, name) = repository
            .split_once('/')
            .filter(|_| valid_repository(repository))
            .ok_or_else(|| format!("bad repository {repository:?}"))?;
        query.push_str(&format!(
            "p{index}:repository(owner:\"{owner}\",name:\"{name}\"){{pullRequest(number:{number}){{\
             commits(last:1){{nodes{{commit{{statusCheckRollup{{contexts{{\
             checkRunCountsByState{{state count}} statusContextCountsByState{{state count}}\
             }}}}}}}}}}}}}}"
        ));
    }
    query.push('}');
    let reply = cli::run(GH, &["api", "graphql", "-f", &query], limit)?;
    let reply: Value = serde_json::from_str(&reply).map_err(|e| format!("gh: {e}"))?;
    parse_pending(&reply, prs.len()).ok_or_else(|| "gh: unreadable check counts".to_owned())
}

fn parse_pending(reply: &Value, count: usize) -> Option<bool> {
    let mut pending = false;
    for index in 0..count {
        let commit = reply
            .pointer(&format!(
                "/data/p{index}/pullRequest/commits/nodes/0/commit"
            ))?
            .as_object()?;
        let rollup = commit.get("statusCheckRollup")?;
        if rollup.is_null() {
            continue;
        }
        for key in ["checkRunCountsByState", "statusContextCountsByState"] {
            for entry in rollup["contexts"][key].as_array()? {
                pending |= entry["count"].as_u64()? > 0 && !finished(entry["state"].as_str()?);
            }
        }
    }
    Some(pending)
}

/// GitHub's final check states. A state added later counts as unfinished.
fn finished(state: &str) -> bool {
    matches!(
        state,
        "SUCCESS"
            | "FAILURE"
            | "ERROR"
            | "NEUTRAL"
            | "SKIPPED"
            | "CANCELLED"
            | "TIMED_OUT"
            | "ACTION_REQUIRED"
            | "STARTUP_FAILURE"
            | "STALE"
            | "COMPLETED"
    )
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
    (state, rollup_of(view).map(checks_of))
}

fn rollup_of(view: &Value) -> Option<&[Value]> {
    view.get("statusCheckRollup")?.as_array().map(Vec::as_slice)
}

// A check run has `status` and `conclusion`; a commit status has `state`.
fn word(check: &Value, key: &str) -> String {
    check
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_uppercase()
}

fn any_running(rollup: &[Value]) -> bool {
    rollup.iter().any(|check| {
        let state = word(check, "state");
        if state.is_empty() {
            word(check, "status") != "COMPLETED"
        } else {
            matches!(state.as_str(), "PENDING" | "EXPECTED")
        }
    })
}

fn checks_of(rollup: &[Value]) -> Checks {
    for check in rollup {
        let (conclusion, state) = (word(check, "conclusion"), word(check, "state"));
        let failed = matches!(
            conclusion.as_str(),
            "FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "STARTUP_FAILURE"
        ) || matches!(state.as_str(), "FAILURE" | "ERROR");
        if failed {
            return Checks::Red;
        }
    }
    match (rollup.is_empty(), any_running(rollup)) {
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
    fn checks_are_pending_while_any_pull_request_has_an_unfinished_one() {
        let pr = |rollup: Value| json!({"pullRequest": {"commits": {"nodes": [{"commit": {"statusCheckRollup": rollup}}]}}});
        let counts = |run: &str, status: &str| {
            pr(json!({"contexts": {
                "checkRunCountsByState": [{"state": "SUCCESS", "count": 3}, {"state": "IN_PROGRESS", "count": 0}, {"state": run, "count": 1}],
                "statusContextCountsByState": [{"state": status, "count": 1}],
            }}))
        };
        let of = |prs: &[Value]| {
            let data: serde_json::Map<String, Value> = prs
                .iter()
                .enumerate()
                .map(|(i, pr)| (format!("p{i}"), pr.clone()))
                .collect();
            parse_pending(&json!({"data": data}), prs.len())
        };
        let done = counts("FAILURE", "ERROR");
        assert_eq!(of(&[done.clone(), pr(Value::Null)]), Some(false));
        for (run, status) in [
            ("IN_PROGRESS", "SUCCESS"),
            ("QUEUED", "SUCCESS"),
            ("WAITING", "SUCCESS"),
            ("ADDED_LATER", "SUCCESS"),
            ("SUCCESS", "PENDING"),
            ("SUCCESS", "EXPECTED"),
        ] {
            assert_eq!(of(&[done.clone(), counts(run, status)]), Some(true));
        }
        assert_eq!(of(&[done, json!({"pullRequest": null})]), None);
        assert_eq!(of(&[pr(json!({}))]), None);
    }

    #[test]
    fn only_plain_owner_and_name_repositories_reach_gh() {
        assert!(valid_repository("togetherweown/mausbot-tools"));
        for bad in ["-R/x", "a/b/c", "a", "a/", "a/--json", "a b/c", "../x"] {
            assert!(!valid_repository(bad), "{bad}");
        }
    }
}
