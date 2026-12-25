use std::io::Read;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const EXITED: &str = " exited ";
const NOT_ALLOWED: &str = "not allowed";
const RESTARTING: &str = "OpenMausBot is restarting";
/// What `openmausbot` says about a failed command. Its whole error could quote the message or a
/// token, so only a phrase from this list reaches the log.
const REASONS: [&str; 13] = [
    NOT_ALLOWED,
    RESTARTING,
    "cannot reach OpenMausBot",
    "no OpenMausBot server answered",
    "is paused",
    "no bot or room named",
    "no bot named",
    "no such bot",
    "no such conversation",
    "does not belong to bot",
    "sendId already belongs to another message",
    "needs you signed in",
    "OpenMausBot API error",
];

pub fn refused(error: &str) -> bool {
    error.contains(EXITED)
}

fn exit_code(error: &str) -> Option<&str> {
    let (_, status) = error.split_once(EXITED)?;
    let code = status.strip_prefix("exit status: ")?;
    code.split(|c: char| !c.is_ascii_digit()).next()
}

/// `openmausbot` exits with 7 when the bot or conversation it was given does not exist.
pub fn not_found(error: &str) -> bool {
    exit_code(error) == Some("7")
}

/// The server gave no answer, or asked to send again after its restart. The message may have
/// arrived. Any other error is an answer, and repeating the send would not change it.
pub fn unanswered(error: &str) -> bool {
    let Some((_, status)) = error.split_once(EXITED) else {
        // Error 7: the message is too long for a command line, and stays so.
        return error.contains(" timed out after ")
            || (error.starts_with("cannot run ") && !error.contains("(os error 7)"));
    };
    // Exit 5 means both "cannot reach the server" and "not allowed".
    status.starts_with("signal: ")
        || status.contains(RESTARTING)
        || (exit_code(error) == Some("5") && !status.contains(NOT_ALLOWED))
}

/// The server refused the send, so it is up.
pub fn answered(error: &str) -> bool {
    refused(error) && !unanswered(error)
}

/// With `--json`, `openmausbot` prints its errors to stdout.
fn reason(stdout: &str) -> Option<&'static str> {
    let reply: serde_json::Value = serde_json::from_str(stdout).ok()?;
    let error = reply.get("error")?.as_str()?;
    REASONS.into_iter().find(|known| error.contains(known))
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
        let reason = reason(&stdout).map_or_else(String::new, |why| format!(": {why}"));
        return Err(format!("{program}{EXITED}{status}{reason}"));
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
    fn only_a_send_without_an_answer_is_repeated() {
        for unanswered_error in [
            "openmausbot exited exit status: 5: cannot reach OpenMausBot (to=new)",
            "openmausbot exited exit status: 5: no OpenMausBot server answered",
            "openmausbot exited exit status: 5",
            "openmausbot exited exit status: 6: OpenMausBot is restarting",
            "openmausbot exited signal: 9 (SIGKILL)",
            "openmausbot timed out after 60s (to=new)",
            "cannot run openmausbot: No such file or directory (os error 2)",
        ] {
            assert!(unanswered(unanswered_error), "{unanswered_error}");
            assert!(!answered(unanswered_error), "{unanswered_error}");
        }
        for answer in [
            "openmausbot exited exit status: 5: not allowed (to=new)",
            "openmausbot exited exit status: 6: is paused",
            "openmausbot exited exit status: 2: no bot or room named",
            "openmausbot exited exit status: 1",
            "openmausbot reply has no taskId",
            "destination unavailable (to=new)",
            "cannot run openmausbot: Argument list too long (os error 7)",
        ] {
            assert!(!unanswered(answer), "{answer}");
        }
    }

    #[test]
    fn a_failed_command_names_a_known_reason_and_never_repeats_what_the_cli_quoted() {
        let printed = |error: &str| serde_json::json!({"ok": false, "error": error}).to_string();
        assert_eq!(
            reason(&printed(
                "cannot reach OpenMausBot at http://127.0.0.1:8799"
            )),
            Some("cannot reach OpenMausBot")
        );
        assert_eq!(
            reason(&printed(
                "not allowed: token abc may not say 'private text'"
            )),
            Some("not allowed")
        );
        assert_eq!(reason(&printed("bad value 'private text'")), None);
        assert_eq!(reason("private text"), None);
        assert!(not_found("openmausbot exited exit status: 7: no such bot"));
        assert!(!not_found("openmausbot exited exit status: 1"));
    }

    #[test]
    fn thread_text_reaches_the_program_as_one_argument_and_no_shell_reads_it() {
        let text = "$(echo x) `echo y` \"; echo z\" '|' \\";
        let out = run("printf", &["%s", text], Duration::from_secs(10));
        assert_eq!(out.as_deref(), Ok(text));
    }
}
