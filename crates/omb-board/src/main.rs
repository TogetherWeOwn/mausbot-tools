mod github;
mod model;

use std::process::ExitCode;

use github::Github;
use model::{Item, Key, Project, Result, TARGETS};

const USAGE: &str = "omb-board ready
omb-board unblock
omb-board transition [owner/]repo#number <Ready|'In progress'|Review|Blocked|Verified> [--comment TEXT]";

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("omb-board: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<()> {
    match args {
        [cmd] if cmd == "--help" || cmd == "-h" => println!("{USAGE}"),
        [cmd] if cmd == "ready" || cmd == "unblock" => {
            let gh = Github::connect()?;
            let (project, items) = gh.board()?;
            let ready = cmd == "ready";
            let mut candidates = Vec::new();
            for mut item in items.into_iter().filter(|i| i.candidate(ready)) {
                if gh.allowed(&project, &mut item, "Ready")? {
                    candidates.push(item);
                }
            }
            for item in candidates {
                let key = reference(&item)?;
                if ready {
                    println!("{key}");
                } else {
                    change(&gh, &project, &item, "Ready", None, true)
                        .map_err(|e| format!("{key}: {e}"))?;
                }
            }
        }
        [cmd, value, target, rest @ ..]
            if cmd == "transition" && TARGETS.contains(&target.as_str()) =>
        {
            let key = Key::parse(value)?;
            let comment = match rest {
                [] => None,
                [flag, text] if flag == "--comment" && !text.trim().is_empty() => Some(text.trim()),
                _ => return Err(USAGE.into()),
            };
            let gh = Github::connect()?;
            let (project, items) = gh.board()?;
            let mut matches = items
                .into_iter()
                .filter(|item| item.issue().is_some_and(|i| key.matches(i)));
            let mut item = matches.next().ok_or("issue not found on project")?;
            if matches.next().is_some() {
                return Err("ambiguous issue on project".into());
            }
            if !gh.allowed(&project, &mut item, target)? {
                return Err("owner hold or unresolved block".into());
            }
            change(&gh, &project, &item, target, comment, false)?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn reference(item: &Item) -> Result<String> {
    let issue = item.issue().ok_or("expected issue")?;
    Ok(format!(
        "{}#{}",
        issue.repository.name_with_owner, issue.number
    ))
}

fn change(
    gh: &Github,
    project: &Project,
    original: &Item,
    target: &str,
    comment: Option<&str>,
    auto: bool,
) -> Result<()> {
    let key = reference(original)?;
    let mut item = gh.refresh(project, original)?;
    if item.status != original.status || !gh.allowed(project, &mut item, target)? {
        if auto {
            eprintln!("{key}: skipped, Status or eligibility changed");
            return Ok(());
        }
        return Err("Status changed, owner hold or unresolved block".into());
    }
    gh.set_status(project, &mut item, target)
        .map_err(|e| format!("Status unconfirmed ({e}), no comment attempted"))?;
    if let Some(text) = comment {
        gh.ensure_comment(project, &mut item, target, text)
            .map_err(|e| format!("Status {target} verified, comment unconfirmed ({e})"))?;
    }
    println!("{key} {target}");
    Ok(())
}
