mod cli;
mod clock;
mod decide;
mod github;
mod mcp;
mod openmausbot;
mod store;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;
use std::{env, fs, thread};

use clock::{day_of, format_iso, now_ms};
use decide::{
    Cap, Decision, Event, EventKind, Facts, InputKind, Outcome, Routes, Skip, Snapshot, Via, Wake,
    WakeKind, bundle_send_id, bundle_text, cap, cap_notice, decide, held_still_stands,
};
use mcp::{ListedThread, Mcp, McpError};
use openmausbot::Task;
use store::{FOLLOWUP_MS, Queued, State, WakeRecord, days_to_log, summarize};

const STREAMS: [&str; 3] = [
    "thread.needs_input",
    "thread.run_settled",
    "thread.input_resolved",
];
const MAX_ATTEMPTS: u32 = 5;
const HOUR_MS: i64 = 3_600_000;
const FALLBACK_AFTER: u32 = 2;
const RECONCILE_MAX_MS: i64 = 24 * HOUR_MS;
const RECONCILE_MARGIN_MS: i64 = 120_000;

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
        if let Some(unknown) = args
            .iter()
            .find(|a| !["--dry-run", "--once"].contains(&a.as_str()))
        {
            return Err(format!(
                "unknown argument {unknown}; t3-wake takes --dry-run and --once"
            ));
        }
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
    let mut decided: HashSet<String> = HashSet::new();
    let mut quiet: HashMap<String, Quiet> = HashMap::new();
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
    state.synced_ms.get_or_insert_with(now_ms);
    loop {
        match config.routes() {
            Ok(fresh) => routes = fresh,
            Err(why) => log!("routes unreadable, keeping the last good copy: {why}"),
        }
        let tick_ms = now_ms();
        let mut clean = true;
        let mut next_poll_ms = 30_000;
        for stream in STREAMS {
            match drain(
                &mcp,
                &routes,
                &mut state,
                &mut attempts,
                &mut decided,
                stream,
            ) {
                Ok((ms, done)) => {
                    clean &= done;
                    next_poll_ms = next_poll_ms.min(ms);
                    flush_outbox(&config, &mcp, &routes, &mut state, openmausbot::send);
                }
                Err(McpError::Unauthorized) => {
                    log!("T3 rejected the token (401)");
                    alert_auth(&config, &routes, &mut state);
                    next_poll_ms = 60_000;
                    clean = false;
                    break;
                }
                Err(why) => {
                    log!("poll {stream} failed: {why}");
                    next_poll_ms = next_poll_ms.max(30_000);
                    clean = false;
                }
            }
        }
        if clean {
            match reconcile_gap(&mcp, &routes, &mut state, &mut attempts) {
                Ok(()) => {}
                Err(McpError::Unauthorized) => alert_auth(&config, &routes, &mut state),
                Err(why) => log!("reconcile failed, will retry: {why}"),
            }
            if state.gap_from_ms.is_none() {
                state.synced_ms = Some(tick_ms);
            }
        }
        match scan_cards(&mcp, &routes, &mut state, &mut attempts, &mut quiet) {
            Ok(()) => {}
            Err(McpError::Unauthorized) => alert_auth(&config, &routes, &mut state),
            Err(why) => log!("card scan failed: {why}"),
        }
        flush_held(&config, &mcp, &mut state);
        flush_outbox(&config, &mcp, &routes, &mut state, openmausbot::send);
        follow_up(&mcp, &mut state);
        report_days(&mut state);
        if !config.dry_run {
            let now = now_ms();
            if let Err(why) = state.save(&config.state_path, now) {
                log!("cannot save state: {why}");
            }
            let _ = store::write_atomic(&config.heartbeat_path, now.to_string().as_bytes());
        }
        if config.once {
            return Ok(());
        }
        let next_send_ms = state
            .next_due_in(now_ms())
            .map_or(u64::MAX, |ms| u64::try_from(ms).unwrap_or(0));
        thread::sleep(Duration::from_millis(
            next_poll_ms.min(next_send_ms).clamp(5_000, 120_000),
        ));
    }
}

struct Quiet {
    item_count: u64,
    read: bool,
}

/// Finds runs that wait on a card a person must answer (a secret, a link, a handoff, feedback).
/// T3 sends no event for those and counts them in no pending request, so each tick lists live
/// threads and reads the newest activity of a thread once its item count has held still for a
/// tick: a run waiting on a card adds nothing until it is answered.
fn scan_cards(
    mcp: &Mcp,
    routes: &Routes,
    state: &mut State,
    attempts: &mut HashMap<String, u32>,
    quiet: &mut HashMap<String, Quiet>,
) -> Result<(), McpError> {
    let live = mcp.live_threads()?;
    quiet.retain(|id, _| live.iter().any(|thread| &thread.thread_id == id));
    for thread in live {
        let seen = quiet.entry(thread.thread_id.clone()).or_insert(Quiet {
            item_count: u64::MAX,
            read: false,
        });
        if seen.item_count != thread.item_count {
            *seen = Quiet {
                item_count: thread.item_count,
                read: false,
            };
            continue;
        }
        if seen.read {
            continue;
        }
        let cards = match mcp.waiting_cards(&thread.thread_id) {
            Ok(cards) => cards,
            Err(McpError::Unauthorized) => return Err(McpError::Unauthorized),
            Err(why) => {
                log!("cards thread={} unreadable: {why}", thread.thread_id);
                continue;
            }
        };
        let mut done = true;
        for card in cards {
            let event = Event {
                id: card.item_id.clone(),
                kind: EventKind::NeedsInput {
                    request_id: card.item_id,
                    kind: InputKind::Card {
                        kind: card.kind,
                        label: card.label,
                        run_id: card.run_id,
                    },
                },
                thread_id: thread.thread_id.clone(),
                project_id: thread.project_id.clone(),
                occurred_at_ms: card.updated_ms.unwrap_or_else(now_ms),
                is_subagent_child: false,
            };
            done &= handle(mcp, routes, state, attempts, &event)?;
        }
        if let Some(seen) = quiet.get_mut(&thread.thread_id) {
            seen.read = done;
        }
    }
    Ok(())
}

fn reconcile_gap(
    mcp: &Mcp,
    routes: &Routes,
    state: &mut State,
    attempts: &mut HashMap<String, u32>,
) -> Result<(), McpError> {
    let Some(from) = state.gap_from_ms else {
        return Ok(());
    };
    let since = (from - RECONCILE_MARGIN_MS).max(now_ms() - RECONCILE_MAX_MS);
    let queued_before = state.outbox.len();
    let complete = reconcile(mcp, routes, state, attempts, since)?;
    log!(
        "reconcile since={} queued={} complete={complete}",
        format_iso(since),
        state.outbox.len().saturating_sub(queued_before)
    );
    if complete {
        state.gap_from_ms = None;
    }
    Ok(())
}

fn reconcile(
    mcp: &Mcp,
    routes: &Routes,
    state: &mut State,
    attempts: &mut HashMap<String, u32>,
    since_ms: i64,
) -> Result<bool, McpError> {
    let mut complete = true;
    for thread in mcp.list_threads(&["completed", "failed"], Some(since_ms))? {
        let Some(run_id) = thread.latest_run_id.clone() else {
            continue;
        };
        let (kind, outcome) = match thread.status.as_str() {
            "failed" => (WakeKind::Failed, Outcome::Failed),
            _ => (WakeKind::Parked, Outcome::Completed),
        };
        if state.already_sent(&decide::send_id(kind, &thread.thread_id, &run_id)) {
            continue;
        }
        let key = format!("reconcile:{}", thread.thread_id);
        let settled_ms = match mcp.run_settled_ms(&thread.thread_id, &run_id) {
            Ok(Some(ms)) if ms >= since_ms => ms,
            Ok(_) => continue,
            Err(McpError::Unauthorized) => return Err(McpError::Unauthorized),
            Err(why) => {
                let why = format!("run unreadable: {why}");
                complete &= give_up_or_retry(state, attempts, &key, &thread.thread_id, &why);
                continue;
            }
        };
        attempts.remove(&key);
        if state
            .wakes
            .iter()
            .any(|w| w.thread_id == thread.thread_id && w.sent_ms >= settled_ms)
        {
            continue;
        }
        let event = reconciled(
            &thread,
            format!("reconcile:{run_id}"),
            EventKind::RunSettled { run_id, outcome },
            settled_ms,
        );
        complete &= handle(mcp, routes, state, attempts, &event)?;
    }
    for thread in mcp.list_threads(&["waiting"], None)? {
        let requests = match mcp.waiting_requests(&thread.thread_id) {
            Ok(requests) => requests,
            Err(McpError::Unauthorized) => return Err(McpError::Unauthorized),
            Err(why) => {
                let (key, why) = (
                    format!("reconcile:{}", thread.thread_id),
                    format!("requests unreadable: {why}"),
                );
                complete &= give_up_or_retry(state, attempts, &key, &thread.thread_id, &why);
                continue;
            }
        };
        for request in requests {
            if request.updated_ms.is_some_and(|ms| ms < since_ms) {
                continue;
            }
            let wake_kind = match request.kind {
                InputKind::Approval => WakeKind::Approval,
                _ => WakeKind::Question,
            };
            if state.already_sent(&decide::send_id(
                wake_kind,
                &thread.thread_id,
                &request.request_id,
            )) {
                continue;
            }
            let event = reconciled(
                &thread,
                format!("reconcile:{}", request.request_id),
                EventKind::NeedsInput {
                    request_id: request.request_id,
                    kind: request.kind,
                },
                request.updated_ms.unwrap_or_else(now_ms),
            );
            complete &= handle(mcp, routes, state, attempts, &event)?;
        }
    }
    Ok(complete)
}

fn reconciled(thread: &ListedThread, id: String, kind: EventKind, occurred_at_ms: i64) -> Event {
    Event {
        id,
        kind,
        thread_id: thread.thread_id.clone(),
        project_id: thread.project_id.clone(),
        occurred_at_ms,
        is_subagent_child: false,
    }
}

fn drain(
    mcp: &Mcp,
    routes: &Routes,
    state: &mut State,
    attempts: &mut HashMap<String, u32>,
    decided: &mut HashSet<String>,
    stream: &str,
) -> Result<(u64, bool), McpError> {
    let mut next_poll_ms = 30_000;
    for _ in 0..10 {
        let poll = mcp
            .poll(stream, state.cursors.get(stream).map(String::as_str))
            .inspect_err(|_| state.mark_gap(now_ms()))?;
        next_poll_ms = poll.next_poll_ms;
        let now = now_ms();
        if poll.truncated && state.cursors.contains_key(stream) {
            log!("poll {stream} truncated: T3 dropped events before this cursor");
            state.count_today(now).truncated += 1;
            state.mark_gap(now);
        }
        state.count_today(now).malformed += u32::try_from(poll.malformed).unwrap_or(u32::MAX);
        let done = run_batch(&poll.events, decided, |event| {
            handle(mcp, routes, state, attempts, event)
        })?;
        if !done {
            return Ok((next_poll_ms, false));
        }
        state.cursors.insert(stream.to_owned(), poll.cursor);
        if !poll.has_more {
            break;
        }
    }
    Ok((next_poll_ms, true))
}

fn decided_key(event: &Event) -> String {
    match &event.kind {
        EventKind::RunSettled { run_id, .. } => format!("{}|{run_id}", event.thread_id),
        _ => event.id.clone(),
    }
}

fn run_batch(
    events: &[Event],
    decided: &mut HashSet<String>,
    mut handle: impl FnMut(&Event) -> Result<bool, McpError>,
) -> Result<bool, McpError> {
    let superseded = decide::superseded(events);
    for (index, event) in events.iter().enumerate() {
        let key = decided_key(event);
        if decided.contains(&key) {
            continue;
        }
        if superseded.contains(&index) {
            log_decision(event, &Decision::Skip(Skip::Superseded));
        } else if !handle(event)? {
            return Ok(false);
        }
        decided.insert(key);
    }
    for event in events {
        decided.remove(&decided_key(event));
    }
    Ok(true)
}

fn handle(
    mcp: &Mcp,
    routes: &Routes,
    state: &mut State,
    attempts: &mut HashMap<String, u32>,
    event: &Event,
) -> Result<bool, McpError> {
    if decide::still_settling(event, now_ms()) {
        log!(
            "hold thread={} {}: a poll must pass before a completed run is decided",
            event.thread_id,
            event_label(event)
        );
        return Ok(false);
    }
    let mut snapshot = match &event.kind {
        EventKind::RunSettled { run_id, outcome }
            if !event.is_subagent_child && wants_snapshot(outcome) =>
        {
            match mcp.snapshot(&event.thread_id, run_id) {
                Ok(snapshot) => snapshot,
                Err(McpError::Unauthorized) => return Err(McpError::Unauthorized),
                Err(why) if *outcome == Outcome::Failed => {
                    log!(
                        "facts thread={} snapshot unavailable: {why}",
                        event.thread_id
                    );
                    Snapshot::default()
                }
                Err(why) => {
                    return Ok(give_up_or_retry(
                        state,
                        attempts,
                        &event.id,
                        &event.thread_id,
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
    if let Decision::Wake(wake) = &decision {
        if !routes.bots.is_empty() && wake.kind != WakeKind::Approval {
            match mcp.driver(&event.thread_id) {
                Ok(driver) => snapshot.driver = driver,
                Err(McpError::Unauthorized) => return Err(McpError::Unauthorized),
                Err(why) => {
                    return Ok(give_up_or_retry(
                        state,
                        attempts,
                        &event.id,
                        &event.thread_id,
                        &format!("driver: {why}"),
                    ));
                }
            }
        }
        add_facts(mcp, event, &mut snapshot.facts);
        decision = decide(event, &snapshot, routes);
    }
    log_decision(event, &decision);
    if decision == Decision::Skip(Skip::MergedNoQuestion) {
        log!("{}", skip_audit(&event.thread_id, &snapshot.facts));
    }
    let Decision::Wake(wake) = decision else {
        return Ok(true);
    };
    if wake.via == Some(Via::UnknownDriver) {
        let driver = snapshot.driver.as_ref();
        log!(
            "unknown driver thread={} name={:?} id={:?} conversation={:?}",
            wake.thread_id,
            driver.map_or("", |d| d.name.as_str()),
            driver.and_then(|d| d.id.as_deref()),
            driver.and_then(|d| d.conversation.as_deref()),
        );
    }
    if state.already_sent(&wake.send_id) {
        return Ok(true);
    }
    let (wake, notice) = match cap(state.wakes_for_thread_since(&wake.thread_id, now_ms() - HOUR_MS))
    {
        Cap::Send => (wake, false),
        Cap::NoticeOnly => {
            let (send_id, text) = cap_notice(&wake.thread_id, now_ms() / HOUR_MS, &wake.text);
            (
                Wake {
                    send_id,
                    text,
                    ..wake
                },
                true,
            )
        }
        Cap::Hold => {
            log!(
                "cap thread={} held {} until the hour window has room",
                wake.thread_id,
                wake.kind.as_str()
            );
            state.hold(wake, event.occurred_at_ms);
            return Ok(true);
        }
    };
    attempts.remove(&event.id);
    state.queue(Queued {
        wake,
        event_ms: event.occurred_at_ms,
        notice,
        attempts: 0,
        sent_as: None,
    });
    Ok(true)
}

fn add_facts(mcp: &Mcp, event: &Event, facts: &mut Facts) {
    let thread = &event.thread_id;
    let missing = |what: &str, why: &dyn std::fmt::Display| {
        log!("facts thread={thread} {what} unavailable: {why}");
    };
    match &event.kind {
        EventKind::RunSettled { run_id, outcome } => {
            if *outcome == Outcome::Failed {
                match mcp.run_error(thread, run_id) {
                    Ok(error) => facts.error = error,
                    Err(why) => missing("error", &why),
                }
            }
            match mcp.pull_requests(thread) {
                Ok(mut prs) => {
                    let limit = prs.len().min(decide::MAX_PULL_REQUESTS);
                    if let Err(why) = github::refresh(&mut prs[..limit]) {
                        missing("checks", &why);
                    }
                    facts.pull_requests = prs;
                }
                Err(why) => missing("pull requests", &why),
            }
        }
        EventKind::NeedsInput {
            kind: InputKind::Card { run_id, .. },
            ..
        } => match mcp.snapshot(thread, run_id) {
            Ok(snapshot) => *facts = snapshot.facts,
            Err(why) => missing("last message", &why),
        },
        EventKind::NeedsInput { kind, .. } => match mcp.request(thread, kind) {
            Ok((title, request)) => {
                facts.title = title;
                facts.request = request;
            }
            Err(why) => missing("request", &why),
        },
        EventKind::InputResolved { .. } => {}
    }
}

fn flush_outbox(
    config: &Config,
    mcp: &Mcp,
    routes: &Routes,
    state: &mut State,
    send: impl Fn(&str, Task, &str, &str) -> Result<String, String>,
) {
    for mut batch in state.take_due(now_ms(), routes) {
        let send_id = batch[0].sent_as.clone().unwrap_or_else(|| {
            let ids: Vec<&str> = batch.iter().map(|q| q.wake.send_id.as_str()).collect();
            match ids.as_slice() {
                [one] => (*one).to_owned(),
                _ => bundle_send_id(&ids),
            }
        });
        let texts: Vec<&str> = batch.iter().map(|q| q.wake.text.as_str()).collect();
        let text = bundle_text(&texts);
        let first = batch[0].wake.clone();
        if config.dry_run {
            let target = Target::pick(
                state,
                &first.bot,
                &first.thread_id,
                first.conversation.as_deref(),
                routes.fresh_for(&first.bot),
            );
            log!(
                "dry-run would send bot={} id={send_id} wakes={} {}",
                first.bot,
                batch.len(),
                target.describe()
            );
            continue;
        }
        for queued in &mut batch {
            queued.sent_as = Some(send_id.clone());
        }
        state.outbox.extend(batch.iter().cloned());
        if let Err(why) = state.save(&config.state_path, now_ms()) {
            log!("cannot save state: {why}");
        }
        state
            .outbox
            .retain(|q| q.sent_as.as_deref() != Some(send_id.as_str()));
        let sent = deliver(
            state,
            routes.fresh_for(&first.bot),
            &first.bot,
            &first.thread_id,
            first.conversation.as_deref(),
            || new_title(mcp, &first.thread_id),
            |task| send(&first.bot, task, &send_id, &text),
        );
        match sent {
            Ok((conversation, to)) => {
                let sent_ms = now_ms();
                for queued in &batch {
                    let wake = &queued.wake;
                    log!(
                        "wake sent kind={} thread={} bot={} via={} conv={conversation} to={to} latency_ms={} bundle={}",
                        if queued.notice {
                            "cap"
                        } else {
                            wake.kind.as_str()
                        },
                        wake.thread_id,
                        wake.bot,
                        wake.via.map_or("approval", Via::as_str),
                        sent_ms - queued.event_ms,
                        batch.len()
                    );
                    state.add_wake(record(
                        wake,
                        wake.send_id.clone(),
                        queued.event_ms,
                        sent_ms,
                        queued.notice,
                    ));
                }
            }
            Err(why) => {
                log!("send bot={} wakes={} failed: {why}", first.bot, batch.len());
                for queued in &mut batch {
                    queued.attempts += 1;
                    if queued.attempts >= FALLBACK_AFTER
                        && cli::refused(&why)
                        && routes.fall_back(&mut queued.wake)
                    {
                        log!(
                            "send bot={} refused thread={}, sending to the default bot instead",
                            first.bot,
                            queued.wake.thread_id
                        );
                        queued.attempts = 0;
                    }
                }
                let (dead, retry): (Vec<_>, Vec<_>) =
                    batch.into_iter().partition(|q| q.attempts >= MAX_ATTEMPTS);
                for queued in dead {
                    log!(
                        "giving up on wake kind={} thread={}",
                        queued.wake.kind.as_str(),
                        queued.wake.thread_id
                    );
                    state.count_today(now_ms()).send_failed += 1;
                }
                state.outbox.extend(retry);
            }
        }
    }
}

const HELD_GIVE_UP_MS: i64 = 4 * HOUR_MS;

fn flush_held(config: &Config, mcp: &Mcp, state: &mut State) {
    if config.dry_run {
        return;
    }
    let now = now_ms();
    for held in state.take_due_held(now - HOUR_MS) {
        let wake = &held.wake;
        let kind = wake.kind.as_str();
        if now - held.event_ms > HELD_GIVE_UP_MS {
            log!("cap thread={} gave up on held {kind}", wake.thread_id);
            state.count_today(now).send_failed += 1;
            continue;
        }
        let thread = match mcp.thread_state(&wake.thread_id) {
            Ok(thread) => thread,
            Err(why) => {
                log!(
                    "cap thread={} held {kind} will retry: {why}",
                    wake.thread_id
                );
                state.held.push(held);
                continue;
            }
        };
        let stands = match wake.request_id.as_deref() {
            Some(card) if decide::is_card_request(card) => match mcp.waiting_cards(&wake.thread_id)
            {
                Ok(cards) => cards.iter().any(|c| c.item_id == card),
                Err(why) => {
                    log!(
                        "cap thread={} held {kind} will retry: {why}",
                        wake.thread_id
                    );
                    state.held.push(held);
                    continue;
                }
            },
            _ => held_still_stands(wake, thread.run_count, thread.pending_request_count),
        };
        if !stands {
            log!("cap thread={} dropped stale held {kind}", wake.thread_id);
            continue;
        }
        log!("cap thread={} flush held {kind}", wake.thread_id);
        state.queue(Queued {
            wake: held.wake,
            event_ms: held.event_ms,
            notice: false,
            attempts: 0,
            sent_as: None,
        });
    }
}

fn wants_snapshot(outcome: &Outcome) -> bool {
    matches!(outcome, Outcome::Completed | Outcome::Failed)
}

fn give_up_or_retry(
    state: &mut State,
    attempts: &mut HashMap<String, u32>,
    id: &str,
    thread_id: &str,
    why: &str,
) -> bool {
    let tries = attempts.entry(id.to_owned()).or_insert(0);
    *tries += 1;
    log!("event {id} thread={thread_id} {why} (attempt {tries}/{MAX_ATTEMPTS})");
    if *tries < MAX_ATTEMPTS {
        return false;
    }
    log!("giving up on event {id}");
    state.count_today(now_ms()).send_failed += 1;
    attempts.remove(id);
    true
}

fn record(wake: &Wake, send_id: String, event_ms: i64, sent_ms: i64, notice: bool) -> WakeRecord {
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
        event_ms,
        sent_ms,
        notice,
        acted: notice.then_some(false),
    }
}

fn event_label(event: &Event) -> String {
    match &event.kind {
        EventKind::RunSettled { run_id, outcome } => format!(
            "run_settled run={} outcome={outcome:?}",
            decide::run_ordinal(run_id)
        ),
        EventKind::NeedsInput {
            request_id,
            kind: InputKind::Card { kind, .. },
        } => format!("card={kind} item={request_id}"),
        EventKind::NeedsInput { request_id, kind } => {
            format!("needs_input request={request_id} kind={kind:?}")
        }
        EventKind::InputResolved { request_id } => format!("input_resolved request={request_id}"),
    }
}

fn skip_audit(thread_id: &str, facts: &Facts) -> String {
    let prs: Vec<String> = facts
        .pull_requests
        .iter()
        .map(|pr| format!("{}#{}:{:?}", pr.repository, pr.number, pr.state))
        .collect();
    let last = facts.last_message.as_deref().unwrap_or("");
    let tail: String = last
        .chars()
        .rev()
        .take(160)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!(
        "skip-audit reason=merged_no_question thread={thread_id} prs={} last_tail={:?}",
        prs.join(","),
        tail.replace('\n', " ")
    )
}

fn log_decision(event: &Event, decision: &Decision) {
    let verdict = match decision {
        Decision::Wake(wake) => format!("wake({})", wake.kind.as_str()),
        Decision::Skip(Skip::NoRoute(kind)) => format!("skip(no_route:{})", kind.as_str()),
        Decision::Skip(skip) => format!("skip({skip:?})"),
    };
    log!(
        "decision thread={} {} -> {verdict}",
        event.thread_id,
        event_label(event)
    );
}

struct Target {
    to: &'static str,
    conversation: Option<String>,
}

impl Target {
    fn pick(
        state: &State,
        bot: &str,
        thread_id: &str,
        driver_conversation: Option<&str>,
        fresh: bool,
    ) -> Self {
        if fresh {
            return Self {
                to: "fresh",
                conversation: None,
            };
        }
        if let Some(id) = driver_conversation {
            return Self {
                to: "driver",
                conversation: Some(id.to_owned()),
            };
        }
        match state.conversation_for(bot, thread_id) {
            Some(id) => Self {
                to: "saved",
                conversation: Some(id.to_owned()),
            },
            None => Self {
                to: "new",
                conversation: None,
            },
        }
    }

    fn describe(&self) -> String {
        match &self.conversation {
            Some(id) => format!("to={} conv={id}", self.to),
            None => format!("to={}", self.to),
        }
    }
}

fn deliver(
    state: &mut State,
    fresh: bool,
    bot: &str,
    thread_id: &str,
    driver_conversation: Option<&str>,
    title: impl FnOnce() -> String,
    send: impl FnOnce(Task) -> Result<String, String>,
) -> Result<(String, &'static str), String> {
    let target = Target::pick(state, bot, thread_id, driver_conversation, fresh);
    let sent = match &target.conversation {
        Some(id) => send(Task::Existing(id)),
        None => send(Task::New { title: &title() }),
    };
    let conversation = sent.map_err(|why| format!("{why} ({})", target.describe()))?;
    if target.to != "driver" && target.to != "fresh" {
        state.remember_conversation(bot, thread_id, &conversation, now_ms());
    }
    Ok((conversation, target.to))
}

fn new_title(mcp: &Mcp, thread_id: &str) -> String {
    let title = match mcp.thread_state(thread_id) {
        Ok(thread) => thread.title,
        Err(why) => {
            log!("thread={thread_id} title unavailable: {why}");
            String::new()
        }
    };
    match title.lines().map(str::trim).find(|line| !line.is_empty()) {
        Some(line) => format!("T3: {line}"),
        None => format!("T3: {thread_id}"),
    }
}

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
    let sent = deliver(
        state,
        routes.fresh_for(bot),
        bot,
        "t3-wake",
        None,
        || "T3: t3-wake alerts".to_owned(),
        |task| openmausbot::send(bot, task, &id, text),
    );
    match sent {
        Ok(_) => state.last_auth_alert_day = Some(today),
        Err(why) => log!("auth alert not sent: {why}"),
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decide::Route;
    use serde_json::{Value, json};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn a_fresh_bot_gets_a_new_conversation_even_when_one_is_saved() {
        let mut state = State::default();
        state.remember_conversation("bot-e", "t-1", "conv-saved", 0);
        let normal = Target::pick(&state, "bot-e", "t-1", Some("conv-driver"), false);
        assert_eq!(normal.conversation.as_deref(), Some("conv-driver"));
        let saved = Target::pick(&state, "bot-e", "t-1", None, false);
        assert_eq!(saved.conversation.as_deref(), Some("conv-saved"));
        let fresh = Target::pick(&state, "bot-e", "t-1", Some("conv-driver"), true);
        assert_eq!((fresh.to, fresh.conversation), ("fresh", None));
    }
    const RUN: &str = "run:thread:t-1:ordinal:3";

    struct FakeT3 {
        url: String,
        up: Arc<AtomicBool>,
        truncated: Arc<AtomicBool>,
        just_settled: Arc<AtomicBool>,
    }

    fn fake_t3() -> FakeT3 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        let (up, truncated, just_settled) = (
            Arc::new(AtomicBool::new(true)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        );
        let (is_up, is_truncated, is_just_settled) =
            (up.clone(), truncated.clone(), just_settled.clone());
        thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut request = Vec::new();
                let mut buf = [0u8; 4096];
                let body = loop {
                    let n = stream.read(&mut buf).unwrap_or(0);
                    request.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&request).into_owned();
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let length = head
                            .to_lowercase()
                            .split("content-length: ")
                            .nth(1)
                            .and_then(|rest| rest.split("\r\n").next()?.parse::<usize>().ok())
                            .unwrap_or(0);
                        if body.len() >= length || n == 0 {
                            break body.to_owned();
                        }
                    } else if n == 0 {
                        break String::new();
                    }
                };
                let (status, reply) = if is_up.load(Ordering::SeqCst) {
                    let request: Value = serde_json::from_str(&body).unwrap_or_default();
                    let result = answer(
                        &request,
                        is_truncated.load(Ordering::SeqCst),
                        is_just_settled.load(Ordering::SeqCst),
                    );
                    (
                        "200 OK",
                        json!({"jsonrpc": "2.0", "id": 1, "result": result}).to_string(),
                    )
                } else {
                    ("503 Service Unavailable", "unavailable".to_owned())
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                );
            }
        });
        FakeT3 {
            url,
            up,
            truncated,
            just_settled,
        }
    }

    fn answer(request: &Value, truncated: bool, just_settled: bool) -> Value {
        let tool_text =
            |value: Value| json!({"content": [{"type": "text", "text": value.to_string()}]});
        let settled_at = format_iso(now_ms() - if just_settled { 0 } else { 60_000 });
        let params = &request["params"];
        let args = &params["arguments"];
        let thread = args["threadId"].as_str().unwrap_or_default();
        let report_thread = matches!(thread, "full-report" | "cut-report");
        match request["method"].as_str().unwrap_or_default() {
            "events/poll" => {
                let stop = json!({"eventId": "e-1", "name": "thread.run_settled", "data": {"threadId": "t-1", "projectId": "p-1", "runId": RUN, "outcome": "completed", "occurredAt": settled_at}});
                let events = if just_settled { vec![stop] } else { vec![] };
                json!({"cursor": "c2", "events": events, "truncated": truncated, "hasMore": false, "nextPollMs": 30000})
            }
            _ => match params["name"].as_str().unwrap_or_default() {
                "t3_thread_list" => {
                    let waiting = args["statuses"][0] == "waiting";
                    let (id, status) = if waiting {
                        ("t-2", "waiting")
                    } else {
                        ("t-1", "completed")
                    };
                    tool_text(
                        json!({"threads": [{"threadId": id, "projectId": "p-1", "status": status, "latestRunId": RUN, "updatedAt": settled_at, "relationshipToParent": null, "itemCount": 5}]}),
                    )
                }
                "list_thread_pull_requests" if report_thread => tool_text(json!({
                    "pullRequests": [{"repository": "org/repo", "number": 7, "state": "merged"}]
                })),
                "t3_thread_read" if report_thread => {
                    let run = format!("run:thread:{thread}:ordinal:3");
                    let item = if args["afterPosition"].is_null() {
                        json!({"position": 560, "type": "assistant_message", "runId": "older", "text": "Question?"})
                    } else if args["afterPosition"] == 571 {
                        json!({
                            "position": 581, "type": "assistant_message", "runId": run,
                            "text": "All changes merged", "textTruncated": thread == "cut-report"
                        })
                    } else {
                        json!({"position": 571, "type": "assistant_message", "runId": run, "text": "Running checks."})
                    };
                    tool_text(
                        json!({"thread": {"threadId": thread}, "items": [item], "nextPosition": 581}),
                    )
                }
                "list_thread_pull_requests" => {
                    json!({"content": [{"type": "text", "text": "unavailable"}], "isError": true})
                }
                _ => {
                    let activity = args["view"] == "activity";
                    let item = if activity {
                        json!({"type": "user_input_request", "status": "waiting", "itemId": "turn-item:runtime-request:runtime-request%3Aprovider%3Ar1", "text": "[{\"question\":\"A or B?\"}]", "updatedAt": settled_at})
                    } else {
                        json!({"type": "assistant_message", "runId": RUN, "text": "Two questions for the owner."})
                    };
                    tool_text(
                        json!({"thread": {"threadId": "t-1", "projectId": "p-1", "title": "Job", "status": "completed", "latestRunId": RUN, "activeRunId": null, "pendingRequestCount": 0, "pendingBackgroundTasks": [], "blockedOnThreadWait": false, "pullRequests": [], "runCount": 3}, "recentRuns": [{"runId": RUN, "status": "completed", "completedAt": settled_at}], "items": [item]}),
                    )
                }
            },
        }
    }

    fn routes() -> Routes {
        Routes {
            default: Some("bot-default".into()),
            projects: HashMap::from([(
                "p-1".to_owned(),
                Route {
                    bot: "bot-lead".into(),
                    name: Some("Job".into()),
                },
            )]),
            ..Routes::default()
        }
    }

    fn poll_run_settled(mcp: &Mcp, state: &mut State) -> Result<(u64, bool), McpError> {
        drain(
            mcp,
            &routes(),
            state,
            &mut HashMap::new(),
            &mut HashSet::new(),
            "thread.run_settled",
        )
    }

    fn reconcile_now(mcp: &Mcp, state: &mut State) {
        reconcile_gap(mcp, &routes(), state, &mut HashMap::new()).unwrap();
    }

    fn queued(state: &State) -> Vec<(WakeKind, &str, &str)> {
        state
            .outbox
            .iter()
            .map(|q| (q.wake.kind, q.wake.thread_id.as_str(), q.wake.bot.as_str()))
            .collect()
    }

    #[test]
    fn a_truncated_poll_is_reconciled_into_the_stop_and_question_it_dropped_once() {
        let t3 = fake_t3();
        let mcp = Mcp::new(t3.url.clone(), "token".into());
        let last_clean = now_ms() - 600_000;
        let mut state = State {
            synced_ms: Some(last_clean),
            ..State::default()
        };
        state
            .cursors
            .insert("thread.run_settled".into(), "c1".into());
        t3.truncated.store(true, Ordering::SeqCst);
        poll_run_settled(&mcp, &mut state).unwrap();
        assert_eq!(state.gap_from_ms, Some(last_clean));
        assert!(state.outbox.is_empty());

        reconcile_now(&mcp, &mut state);
        assert_eq!(state.gap_from_ms, None);
        assert_eq!(
            queued(&state),
            [
                (WakeKind::Parked, "t-1", "bot-lead"),
                (WakeKind::Question, "t-2", "bot-lead")
            ]
        );
        assert_eq!(
            state.outbox[0].wake.send_id,
            decide::send_id(WakeKind::Parked, "t-1", RUN)
        );
        assert_eq!(
            state.outbox[1].wake.send_id,
            decide::send_id(WakeKind::Question, "t-2", "runtime-request:provider:r1"),
            "the question must dedupe against the one the feed carries"
        );

        state.mark_gap(now_ms());
        reconcile_now(&mcp, &mut state);
        assert_eq!(state.outbox.len(), 2, "a second pass must not wake again");
    }

    #[test]
    fn a_stop_a_later_wake_for_the_thread_already_covered_is_not_woken_again() {
        let t3 = fake_t3();
        let mcp = Mcp::new(t3.url.clone(), "token".into());
        let mut state = State {
            synced_ms: Some(now_ms() - 600_000),
            ..State::default()
        };
        state.add_wake(store::WakeRecord {
            thread_id: "t-1".into(),
            kind: "cap".into(),
            sent_ms: now_ms(),
            notice: true,
            ..store::WakeRecord::default()
        });
        state.mark_gap(now_ms());
        reconcile_now(&mcp, &mut state);
        assert_eq!(queued(&state), [(WakeKind::Question, "t-2", "bot-lead")]);
    }

    #[test]
    fn only_a_send_the_program_refused_may_move_to_another_bot() {
        assert!(cli::refused("openmausbot exited exit status: 1: usage"));
        assert!(!cli::refused("openmausbot timed out after 60s"));
        assert!(!cli::refused("cannot run openmausbot: not found"));
    }

    #[test]
    fn failed_polls_keep_the_earliest_gap_until_a_reconcile_sees_everything() {
        let t3 = fake_t3();
        let mcp = Mcp::new(t3.url.clone(), "token".into());
        let last_clean = now_ms() - 600_000;
        let mut state = State {
            synced_ms: Some(last_clean),
            ..State::default()
        };
        t3.up.store(false, Ordering::SeqCst);
        assert!(poll_run_settled(&mcp, &mut state).is_err());
        state.synced_ms = Some(now_ms());
        assert!(poll_run_settled(&mcp, &mut state).is_err());
        assert_eq!(state.gap_from_ms, Some(last_clean));

        t3.up.store(true, Ordering::SeqCst);
        poll_run_settled(&mcp, &mut state).unwrap();
        reconcile_now(&mcp, &mut state);
        assert_eq!(state.gap_from_ms, None);
        assert_eq!(state.outbox.len(), 2);
    }

    fn settled(id: &str, thread: &str, ordinal: u32) -> Event {
        Event {
            id: id.into(),
            kind: EventKind::RunSettled {
                run_id: format!("run:thread:{thread}:ordinal:{ordinal}"),
                outcome: decide::Outcome::Completed,
            },
            thread_id: thread.into(),
            project_id: "p".into(),
            occurred_at_ms: 0,
            is_subagent_child: false,
        }
    }

    #[test]
    fn a_report_beyond_the_first_page_wakes_once_when_the_merge_time_is_unknown() {
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let mut state = State::default();
        for thread in ["full-report", "cut-report"] {
            for id in ["poll", "reconcile"] {
                let event = settled(id, thread, 3);
                assert!(handle(&mcp, &routes(), &mut state, &mut HashMap::new(), &event).unwrap());
            }
        }
        assert_eq!(
            queued(&state),
            [
                (WakeKind::Parked, "full-report", "bot-default"),
                (WakeKind::Parked, "cut-report", "bot-default")
            ]
        );
        assert!(state.outbox[0].wake.text.contains("> All changes merged\n"));
        assert!(state.outbox[1].wake.text.contains("All changes merged…"));
    }

    #[test]
    fn a_batch_polled_again_decides_each_run_once_and_forgets_it_when_done() {
        let batch = [
            settled("e1", "t1", 2),
            settled("e2", "t1", 3),
            settled("replay", "t1", 3),
            settled("e3", "t2", 5),
        ];
        let mut decided = HashSet::new();
        let mut handled = Vec::new();
        let mut pass = |hold_e3: bool, decided: &mut HashSet<String>| {
            run_batch(&batch, decided, |event| {
                if event.id == "e3" && hold_e3 {
                    return Ok(false);
                }
                handled.push(event.id.clone());
                Ok(true)
            })
            .unwrap()
        };
        assert!(!pass(true, &mut decided));
        assert_eq!(decided.len(), 2);
        assert!(pass(false, &mut decided));
        assert_eq!(handled, ["e2", "e3"]);
        assert!(decided.is_empty());
    }

    #[test]
    fn a_stop_not_yet_decided_keeps_the_cursor_and_the_gap_where_they_are() {
        let t3 = fake_t3();
        t3.just_settled.store(true, Ordering::SeqCst);
        let mcp = Mcp::new(t3.url.clone(), "token".into());
        let mut state = State {
            synced_ms: Some(now_ms() - 600_000),
            ..State::default()
        };
        state
            .cursors
            .insert("thread.run_settled".into(), "c1".into());
        assert!(!poll_run_settled(&mcp, &mut state).unwrap().1);
        assert_eq!(state.cursors["thread.run_settled"], "c1");
        state.mark_gap(now_ms());
        reconcile_now(&mcp, &mut state);
        assert!(
            state.gap_from_ms.is_some(),
            "a stop still settling keeps the gap open"
        );
    }

    #[test]
    fn an_event_that_keeps_failing_is_given_up_so_the_feed_moves_on() {
        let (mut state, mut attempts) = (State::default(), HashMap::new());
        let mut fail = || give_up_or_retry(&mut state, &mut attempts, "e-1", "t-1", "unreadable");
        assert!((0..10).any(|_| fail()));
    }

    #[test]
    fn a_message_is_on_disk_before_it_is_sent_and_a_drivers_conversation_is_never_stored() {
        let dir = env::temp_dir().join(format!("t3-wake-flush-{}", std::process::id()));
        let config = Config {
            config_dir: dir.clone(),
            state_path: dir.join("state.json"),
            heartbeat_path: dir.join("heartbeat"),
            url: String::new(),
            dry_run: false,
            once: true,
        };
        let mut state = State::default();
        state.queue(Queued {
            wake: Wake {
                bot: "bot-b".into(),
                via: Some(Via::Driver),
                kind: WakeKind::Question,
                thread_id: "t-1".into(),
                run_id: None,
                request_id: Some("r-1".into()),
                send_id: "sid-1".into(),
                text: "[t3-wake] question".into(),
                conversation: Some("conv-d".into()),
            },
            event_ms: 0,
            notice: false,
            attempts: 0,
            sent_as: None,
        });
        let mcp = Mcp::new(String::new(), String::new());
        flush_outbox(&config, &mcp, &routes(), &mut state, |_, _, send_id, _| {
            let saved = State::load(&config.state_path).unwrap();
            let ids: Vec<_> = saved.outbox.iter().map(|q| q.sent_as.as_deref()).collect();
            assert_eq!(
                ids,
                [Some(send_id)],
                "a crash after the send must resend this id"
            );
            Ok("conv-d".into())
        });
        assert_eq!(state.wakes.len(), 1);
        assert!(state.conversations.is_empty());
        fs::remove_dir_all(dir).unwrap();
    }
}
