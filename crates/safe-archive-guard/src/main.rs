use std::env;
use std::ffi::OsString;
use std::path::Path;
use std::process::ExitCode;
use std::time::SystemTime;

use target::Target;

mod processes;
mod state;
mod target;

#[cfg(test)]
mod tests;

type Check<T> = Result<T, &'static str>;

fn check(args: &[OsString]) -> Check<()> {
    let [flag, database, path] = args else {
        return Err("invalid_arguments");
    };
    if flag != "--state-db" {
        return Err("invalid_arguments");
    }

    verify(Path::new(database), Path::new(path), processes::inspect)
}

fn verify(
    database: &Path,
    path: &Path,
    mut scan: impl FnMut(&Target) -> Check<processes::Snapshot>,
) -> Check<()> {
    let now = SystemTime::now();
    let target = Target::inspect(path, now)?;
    let state = state::State::open(database, &target)?;
    let worktrees = state.worktrees(&target)?;
    let processes = scan(&target)?;

    // Never combine a process list from one moment with a changed tree or projection.
    if target != Target::inspect(path, now)?
        || worktrees != state.worktrees(&target)?
        || processes != scan(&target)?
    {
        return Err("evidence_changed");
    }
    Ok(())
}

fn main() -> ExitCode {
    let result = check(&env::args_os().skip(1).collect::<Vec<_>>());
    let allow = result.is_ok();
    let reason = result.err().unwrap_or("safe_idle_target");
    println!(
        "{}",
        serde_json::json!({ "allow": allow, "reason": reason })
    );
    if allow {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
