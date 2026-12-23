use std::io::Read;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const EXITED: &str = " exited ";

pub fn refused(error: &str) -> bool {
    error.contains(EXITED)
}

/// `openmausbot` exits with 7 when the bot or conversation it was given does not exist.
pub fn not_found(error: &str) -> bool {
    error.ends_with("exit status: 7")
}

pub fn run(program: &str, args: &[&str], limit: Duration) -> Result<String, String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run {program}: {e}"))?;
    // Read both pipes while the program runs, so a large reply cannot fill a pipe and stall it.
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            String::from_utf8_lossy(&bytes).into_owned()
        })
    };
    let stdout = drain(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let stderr = drain(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    );
    let started = Instant::now();
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) => break status,
            None if started.elapsed() > limit => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{program} timed out after {}s", limit.as_secs()));
            }
            None => thread::sleep(Duration::from_millis(50)),
        }
    };
    let stdout = stdout.join().unwrap_or_default();
    let stderr = stderr.join().unwrap_or_default();
    if status.success() {
        return Ok(stdout);
    }
    if program == "openmausbot" {
        return Err(format!("{program}{EXITED}{status}"));
    }
    Err(format!(
        "{program}{EXITED}{status}: {}",
        stderr.trim().lines().next().unwrap_or("")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_larger_than_a_pipe_buffer_comes_back_whole() {
        let out = run(
            "sh",
            &["-c", "head -c 300000 /dev/zero | tr '\\0' x"],
            Duration::from_secs(10),
        );
        assert_eq!(out.map(|s| s.len()), Ok(300_000));
    }

    #[test]
    fn thread_text_reaches_the_program_as_one_argument_and_no_shell_reads_it() {
        let text = "$(echo x) `echo y` \"; echo z\" '|' \\";
        let out = run("printf", &["%s", text], Duration::from_secs(10));
        assert_eq!(out.as_deref(), Ok(text));
    }
}
