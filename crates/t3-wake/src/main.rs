//! t3-wake: tell the bot that drives a T3 thread when the thread stops.
//!
//! It polls T3's MCP Events feed with a read-only token, decides in plain code whether a bot must
//! hear about each event, and sends one message with `openmausbot send`. It runs no model, never
//! sends to a thread, and never nudges: a stop is reported once (the send id makes a repeat a no-op).

mod clock;
mod decide;
mod mcp;
mod store;

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use clock::{day_of, format_iso, now_ms};
use decide::{
    Cap, Decision, Event, EventKind, Routes, Skip, Snapshot, Via, Wake, WakeKind, cap, cap_notice,
    decide,
};
use mcp::{Mcp, McpError};
use store::{FOLLOWUP_MS, State, WakeRecord, days_to_log, summarize};

const STREAMS: [&str; 3] = [
    "thread.run_settled",
    "thread.needs_input",
    "thread.input_resolved",
];
/// A send that keeps failing is given up after this many ticks, so one bad event cannot block the feed.
const MAX_ATTEMPTS: u32 = 5;
const HOUR_MS: i64 = 3_600_000;

macro_rules! log {
    ($($arg:tt)*) => { println!("{} {}", format_iso(now_ms()), format_args!($($arg)*)) };
}

struct Config {
    config_dir: PathBuf,
    state_path: PathBuf,
    heartbeat_path: PathBuf,
    url: String,
    dry_run: bool,
    once: bool,
}

impl Config {
    fn from_env() -> Result<Self, String> {
        let home = PathBuf::from(env::var("HOME").map_err(|_| "HOME is not set")?);
        let dir = |var: &str, default: PathBuf| env::var_os(var).map_or(default, PathBuf::from);
        let state_dir = dir("T3_WAKE_STATE_DIR", home.join(".local/state/t3-wake"));
        let args: Vec<String> = env::args().skip(1).collect();
        Ok(Self {
            config_dir: dir("T3_WAKE_CONFIG_DIR", home.join(".config/t3-wake")),
            state_path: state_dir.join("state.json"),
            heartbeat_path: state_dir.join("heartbeat"),
            url: env::var("T3_WAKE_URL").unwrap_or_else(|_| "http://127.0.0.1:3773/mcp".into()),
            dry_run: args.iter().any(|a| a == "--dry-run")
                || env::var_os("T3_WAKE_DRY_RUN").is_some(),
            once: args.iter().any(|a| a == "--once"),
        })
    }

    fn routes(&self) -> Result<Routes, String> {
        let path = self.config_dir.join("routes.json");
        let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    fn token(&self) -> Result<String, String> {
        let path = self.config_dir.join("token");
        let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(text.trim().to_owned())
    }
}

fn main() {
    if let Err(why) = run() {
        eprintln!("t3-wake: {why}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let config = Config::from_env()?;
    let mcp = Mcp::new(config.url.clone(), config.token()?);
    let mut state = State::load(&config.state_path).map_err(|e| format!("state: {e}"))?;
    let mut routes = config.routes()?;
    let mut attempts: HashMap<String, u32> = HashMap::new();
    log!(
        "start url={} dry_run={} routes={} default={}",
        config.url,
        config.dry_run,
        routes.projects.len(),
        routes.default.is_some()
    );
    if state.last_logged_day.is_none() {
        state.last_logged_day = Some(day_of(now_ms() - 86_400_000));
    }
    loop {
        match config.routes() {
            Ok(fresh) => routes = fresh,
            Err(why) => log!("routes unreadable, keeping the last good copy: {why}"),
        }
        let mut next_poll_ms = 30_000;
        for stream in STREAMS {
            match drain(&config, &mcp, &routes, &mut state, &mut attempts, stream) {
                Ok(ms) => next_poll_ms = next_poll_ms.min(ms),
                Err(McpError::Unauthorized) => {
                    log!("T3 rejected the token (401)");
                    alert_auth(&config, &routes, &mut state);
                    next_poll_ms = 60_000;
                    break;
                }
                Err(why) => {
                    log!("poll {stream} failed: {why}");
                    next_poll_ms = next_poll_ms.max(30_000);
                }
            }
        }
        follow_up(&mcp, &mut state);
        report_days(&mut state);
        let now = now_ms();
        if let Err(why) = state.save(&config.state_path, now) {
            log!("cannot save state: {why}");
        }
        let _ = store::write_atomic(&config.heartbeat_path, now.to_string().as_bytes());
        if config.once {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(next_poll_ms.clamp(5_000, 120_000)));
    }
}

/// Polls one stream until it is empty. The cursor only moves after every event in a batch is done.
fn drain(
    config: &Config,
    mcp: &Mcp,
    routes: &Routes,
    state: &mut State,
    attempts: &mut HashMap<String, u32>,
    stream: &str,
) -> Result<u64, McpError> {
    let mut next_poll_ms = 30_000;
    for _ in 0..10 {
        let poll = mcp.poll(stream, state.cursors.get(stream).map(String::as_str))?;
        next_poll_ms = poll.next_poll_ms;
        let now = now_ms();
        if poll.truncated && state.cursors.contains_key(stream) {
            log!("poll {stream} truncated: T3 dropped events before this cursor");
            state.count_today(now).truncated += 1;
        }
        state.count_today(now).malformed += u32::try_from(poll.malformed).unwrap_or(u32::MAX);
        for event in &poll.events {
            if !handle(config, mcp, routes, state, attempts, event)? {
                return Ok(next_poll_ms);
            }
        }
        state.cursors.insert(stream.to_owned(), poll.cursor);
        if !poll.has_more {
            break;
        }
    }
    Ok(next_poll_ms)
}

/// `Ok(true)`: done with this event. `Ok(false)`: try the whole batch again next tick.
fn handle(
    config: &Config,
    mcp: &Mcp,
    routes: &Routes,
    state: &mut State,
    attempts: &mut HashMap<String, u32>,
    event: &Event,
) -> Result<bool, McpError> {
    let mut snapshot = match &event.kind {
        EventKind::RunSettled { run_id, outcome }
            if !event.is_subagent_child && wants_snapshot(outcome) =>
        {
            match mcp.snapshot(&event.thread_id, run_id) {
                Ok(snapshot) => snapshot,
                Err(McpError::Unauthorized) => return Err(McpError::Unauthorized),
                Err(why) => {
                    return Ok(give_up_or_retry(
                        state,
                        attempts,
                        event,
                        &format!("snapshot: {why}"),
                    ));
                }
            }
        }
        _ => Snapshot::default(),
    };
    if let EventKind::InputResolved { request_id } = &event.kind {
        for record in state
            .wakes
            .iter_mut()
            .filter(|w| w.request_id.as_deref() == Some(request_id))
        {
            record.acted = Some(true);
        }
    }
    let mut decision = decide(event, &snapshot, routes);
    let reads_driver = !routes.bots.is_empty()
        && matches!(&decision, Decision::Wake(wake) if wake.kind != WakeKind::Approval);
    if reads_driver {
        match mcp.driver(&event.thread_id) {
            Ok(driver) => {
                snapshot.driver = driver;
                decision = decide(event, &snapshot, routes);
            }
            Err(McpError::Unauthorized) => return Err(McpError::Unauthorized),
            Err(why) => {
                return Ok(give_up_or_retry(
                    state,
                    attempts,
                    event,
                    &format!("driver: {why}"),
                ));
            }
        }
    }
    log_decision(event, &decision);
    let Decision::Wake(wake) = decision else {
        return Ok(true);
    };
    if wake.via == Some(Via::UnknownDriver) {
        let name = snapshot.driver.as_deref().unwrap_or_default();
        log!("unknown driver thread={} name={name:?}", wake.thread_id);
    }
    if state.already_sent(&wake.send_id) {
        return Ok(true);
    }
    let now = now_ms();
    let (send_id, text, notice) =
        match cap(state.wakes_for_thread_since(&wake.thread_id, now - HOUR_MS)) {
            Cap::Send => (wake.send_id.clone(), wake.text.clone(), false),
            Cap::NoticeOnly => {
                let (id, text) = cap_notice(&wake.thread_id, now / HOUR_MS);
                (id, text, true)
            }
            Cap::Silent => {
                log!(
                    "cap thread={} held back {}",
                    wake.thread_id,
                    wake.kind.as_str()
                );
                return Ok(true);
            }
        };
    if config.dry_run {
        log!("dry-run would send bot={} id={send_id}", wake.bot);
        return Ok(true);
    }
    match send(&wake.bot, &send_id, &text) {
        Ok(()) => {
            let sent_ms = now_ms();
            log!(
                "wake sent kind={} thread={} bot={} via={} latency_ms={}",
                if notice { "cap" } else { wake.kind.as_str() },
                wake.thread_id,
                wake.bot,
                wake.via.map_or("approval", Via::as_str),
                sent_ms - event.occurred_at_ms
            );
            state
                .wakes
                .push(record(&wake, send_id, event, sent_ms, notice));
            attempts.remove(&event.id);
            Ok(true)
        }
        Err(why) => Ok(give_up_or_retry(
            state,
            attempts,
            event,
            &format!("send: {why}"),
        )),
    }
}

fn wants_snapshot(outcome: &decide::Outcome) -> bool {
    matches!(outcome, decide::Outcome::Completed)
}

/// `true` once the event is given up on (the caller moves on), `false` to retry next tick.
fn give_up_or_retry(
    state: &mut State,
    attempts: &mut HashMap<String, u32>,
    event: &Event,
    why: &str,
) -> bool {
    let tries = attempts.entry(event.id.clone()).or_insert(0);
    *tries += 1;
    log!(
        "event {} thread={} {why} (attempt {tries}/{MAX_ATTEMPTS})",
        event.id,
        event.thread_id
    );
    if *tries < MAX_ATTEMPTS {
        return false;
    }
    log!("giving up on event {}", event.id);
    state.count_today(now_ms()).send_failed += 1;
    attempts.remove(&event.id);
    true
}

fn record(wake: &Wake, send_id: String, event: &Event, sent_ms: i64, notice: bool) -> WakeRecord {
    WakeRecord {
        send_id,
        thread_id: wake.thread_id.clone(),
        kind: if notice { "cap" } else { wake.kind.as_str() }.to_owned(),
        bot: wake.bot.clone(),
        run_ordinal: wake
            .run_id
            .as_deref()
            .and_then(|r| decide::run_ordinal(r).parse().ok()),
        request_id: wake.request_id.clone(),
        event_ms: event.occurred_at_ms,
        sent_ms,
        notice,
        acted: notice.then_some(false),
    }
}

fn log_decision(event: &Event, decision: &Decision) {
    let what = match &event.kind {
        EventKind::RunSettled { run_id, outcome } => format!(
            "run_settled run={} outcome={outcome:?}",
            decide::run_ordinal(run_id)
        ),
        EventKind::NeedsInput { request_id, kind } => {
            format!("needs_input request={request_id} kind={kind:?}")
        }
        EventKind::InputResolved { request_id } => format!("input_resolved request={request_id}"),
    };
    let verdict = match decision {
        Decision::Wake(wake) => format!("wake({})", wake.kind.as_str()),
        Decision::Skip(Skip::NoRoute(kind)) => format!("skip(no_route:{})", kind.as_str()),
        Decision::Skip(skip) => format!("skip({skip:?})"),
    };
    log!("decision thread={} {what} -> {verdict}", event.thread_id);
}

/// One message per wake through the openmausbot CLI. A repeated `--send-id` is a no-op there.
fn send(bot: &str, send_id: &str, text: &str) -> Result<(), String> {
    let mut child = Command::new("openmausbot")
        .args([
            "send",
            bot,
            "--task",
            "current",
            "--send-id",
            send_id,
            "--text",
            text,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run openmausbot: {e}"))?;
    let started = Instant::now();
    loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(status) if status.success() => return Ok(()),
            Some(status) => {
                let output = child.wait_with_output().map_err(|e| e.to_string())?;
                let said = String::from_utf8_lossy(&output.stderr);
                return Err(format!(
                    "openmausbot exited {status}: {}",
                    said.trim().lines().next().unwrap_or("")
                ));
            }
            None if started.elapsed() > Duration::from_secs(60) => {
                let _ = child.kill();
                return Err("openmausbot timed out after 60s".into());
            }
            None => thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// Once a day at most, tell the approval bot that the token no longer works.
fn alert_auth(config: &Config, routes: &Routes, state: &mut State) {
    let today = day_of(now_ms());
    let Some(bot) = routes.approval.as_ref().or(routes.default.as_ref()) else {
        return;
    };
    if config.dry_run || state.last_auth_alert_day.as_deref() == Some(&today) {
        return;
    }
    let id = decide::send_id(WakeKind::Approval, "t3-wake-auth", &today);
    let text = "[t3-wake] T3 rejected the t3-wake token (401). No wakes until it is reissued: t3 auth session issue --scope orchestration:read --subject mcp-client, then replace ~/.config/t3-wake/token.";
    match send(bot, &id, text) {
        Ok(()) => state.last_auth_alert_day = Some(today),
        Err(why) => log!("auth alert not sent: {why}"),
    }
}

/// For each wake whose follow-up window has closed, ask T3 once whether the thread moved on.
fn follow_up(mcp: &Mcp, state: &mut State) {
    let now = now_ms();
    for record in state
        .wakes
        .iter_mut()
        .filter(|w| w.acted.is_none() && now - w.sent_ms >= FOLLOWUP_MS)
    {
        match mcp.thread_state(&record.thread_id) {
            Ok(thread) => {
                let moved_on = thread.settled
                    || thread.archived
                    || match (record.run_ordinal, &record.request_id) {
                        (Some(ordinal), _) => thread.run_count > ordinal,
                        (None, Some(_)) => thread.pending_request_count == 0,
                        (None, None) => false,
                    };
                record.acted = Some(moved_on);
            }
            Err(why) if now - record.sent_ms > 4 * HOUR_MS => {
                log!("follow-up for {} abandoned: {why}", record.send_id);
                record.acted = Some(false);
            }
            Err(why) => log!("follow-up for {} will retry: {why}", record.send_id),
        }
    }
}

fn report_days(state: &mut State) {
    let Some(last) = state.last_logged_day.clone() else {
        return;
    };
    for day in days_to_log(&last, now_ms()) {
        let counts = state.counts.get(&day).cloned().unwrap_or_default();
        log!("{}", summarize(&day, &state.wakes).line(&counts));
        state.last_logged_day = Some(day);
    }
}
