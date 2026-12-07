//! Runs a CLI with a time limit and returns its stdout. Arguments are passed as they are; there
//! is no shell.

use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

pub fn run(program: &str, args: &[&str], limit: Duration) -> Result<String, String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run {program}: {e}"))?;
    let started = Instant::now();
    loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) => {
                let output = child.wait_with_output().map_err(|e| e.to_string())?;
                if status.success() {
                    return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
                }
                let said = String::from_utf8_lossy(&output.stderr);
                return Err(format!(
                    "{program} exited {status}: {}",
                    said.trim().lines().next().unwrap_or("")
                ));
            }
            None if started.elapsed() > limit => {
                let _ = child.kill();
                return Err(format!("{program} timed out after {}s", limit.as_secs()));
            }
            None => thread::sleep(Duration::from_millis(100)),
        }
    }
}
