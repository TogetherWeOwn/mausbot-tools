mod cli;
mod clock;
mod decide;
mod github;
mod mcp;
mod openmausbot;
mod store;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use clock::{day_of, format_iso, now_ms};
use decide::{
    Cap, Decision, Event, EventKind, Facts, InputKind, Outcome, Routes, Skip, Snapshot, Via, Wake,
    WakeKind, bundle_send_id, bundle_text, cap, cap_notice, decide, held_still_stands,
};
use mcp::{ListedThread, LiveThread, Mcp, McpError};
use openmausbot::{Api, Directory, Standing, Task};
use store::{
    ALERT_THREAD, Attempt, Conversation, FOLLOWUP_MS, Phase, Queued, Recovery, State, Target, To,
    WakeRecord, Watch, WatchedChecks, days_to_log, summarize,
};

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
const SEND_PASS_MS: i64 = 60_000;

/// One pass over the due messages. After a minute it starts no new send, so a busy queue holds up
/// neither polling nor escalations. The first send always goes out: slow reads must not keep a
/// message waiting forever.
struct Pass {
    started_ms: i64,
    sent: Cell<bool>,
}

impl Pass {
    fn start() -> Self {
        Self {
            started_ms: now_ms(),
            sent: Cell::new(false),
        }
    }

    fn over(&self) -> bool {
        self.sent.get() && now_ms() - self.started_ms >= SEND_PASS_MS
    }
}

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

    fn routes(&self) -> Result<(Routes, String), String> {
        let path = self.config_dir.join("routes.json");
        let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        serde_json::from_str(&text)
            .map(|routes| (routes, decide::hashed_id("routes", &text)))
            .map_err(|e| format!("{}: {e}", path.display()))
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
    let (mut routes, mut revision) = config.routes()?;
    let mut runtime = Runtime::default();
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
            Ok(fresh) => (routes, revision) = fresh,
            Err(why) => log!("routes unreadable, keeping the last good copy: {why}"),
        }
        let bots = Directory::default();
        let env = TickEnv {
            config: &config,
            mcp: &mcp,
            routes: &routes,
            revision: &revision,
            bots: &bots,
        };
        let next_poll_ms = tick(
            &env,
            &mut state,
            &mut runtime,
            openmausbot::send,
            |args, limit| cli::run("openmausbot", args, limit),
        );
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

#[derive(Default)]
struct Runtime {
    attempts: HashMap<String, u32>,
    decided: HashSet<String>,
    archive_due_ms: i64,
}

struct TickEnv<'a> {
    config: &'a Config,
    mcp: &'a Mcp,
    routes: &'a Routes,
    revision: &'a str,
    bots: &'a Directory,
}

fn tick(
    env: &TickEnv,
    state: &mut State,
    runtime: &mut Runtime,
    raw_send: impl Fn(&str, Task, &str, &str) -> Result<String, String>,
    run_cli: impl Fn(&[&str], Duration) -> Result<String, String>,
) -> u64 {
    let TickEnv {
        config,
        mcp,
        routes,
        revision,
        bots,
    } = *env;
    if state.activity.routes_changed(revision) {
        runtime.decided.clear();
    }
    let send = |bot: &str, task: Task, id: &str, text: &str| {
        if routes.escalation.is_some() && bots.unavailable(bot) {
            return Err("destination unavailable".into());
        }
        raw_send(bot, task, id, text)
    };
    state.activity.begin_tick();
    let tick_ms = now_ms();
    let mut clean = true;
    let mut next_poll_ms = 30_000;
    for stream in STREAMS {
        match drain(
            mcp,
            routes,
            state,
            &mut runtime.attempts,
            &mut runtime.decided,
            stream,
        ) {
            Ok((ms, done)) => {
                clean &= done;
                next_poll_ms = next_poll_ms.min(ms);
                send_due(config, mcp, routes, state, bots, send);
            }
            Err(McpError::Unauthorized) => {
                log!("T3 rejected the token (401)");
                alert_auth(config, routes, state, send);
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
        match reconcile_gap(mcp, routes, state, &mut runtime.attempts, tick_ms) {
            Ok(()) => {}
            Err(McpError::Unauthorized) => alert_auth(config, routes, state, send),
            Err(why) => log!("reconcile failed, will retry: {why}"),
        }
        if state.gap_from_ms.is_none() {
            state.synced_ms = Some(tick_ms);
        }
    }
    let listed = match mcp.live_threads().and_then(|(threads, complete)| {
        scan_cards(mcp, routes, state, &mut runtime.attempts, &threads)?;
        wake_watching(mcp, routes, state, &threads, complete)?;
        Ok(complete)
    }) {
        Ok(complete) => complete,
        Err(McpError::Unauthorized) => {
            alert_auth(config, routes, state, send);
            false
        }
        Err(why) => {
            log!("live thread scan failed: {why}");
            false
        }
    };
    flush_held(config, mcp, routes, state);
    send_due(config, mcp, routes, state, bots, send);
    if !config.dry_run && routes.escalation.is_some() && now_ms() >= state.send_after_ms {
        // A paused bot cannot consume even a wake still waiting for its bundle. A wake that was
        // sent before finds out when it is repeated.
        for queued in std::mem::take(&mut state.outbox) {
            if queued.sent_as.is_none() && bots.unavailable(&queued.wake.bot) {
                delivery_failed(
                    state,
                    &queued,
                    Phase::Escalate("destination unavailable".into()),
                );
            } else {
                state.queue(queued);
            }
        }
    }
    follow_up(config, mcp, routes, state, bots, send);
    state.activity.end_tick(listed);
    if now_ms() >= runtime.archive_due_ms {
        archive_finished(config, mcp, state, run_cli);
        runtime.archive_due_ms = now_ms() + ARCHIVE_EVERY_MS;
    }
    report_days(state);
    if !config.dry_run {
        let now = now_ms();
        if let Err(why) = state.save(&config.state_path, now) {
            log!("cannot save state: {why}");
        }
        let _ = store::write_atomic(&config.heartbeat_path, now.to_string().as_bytes());
    }
    next_poll_ms
}

// Waiting cards have no event and do not count as pending requests. Resume
// even on a busy thread, then skip the unchanged history once it is covered.
fn scan_cards(
    mcp: &Mcp,
    routes: &Routes,
    state: &mut State,
    attempts: &mut HashMap<String, u32>,
    threads: &[LiveThread],
) -> Result<(), McpError> {
    for thread in threads {
        if !state.activity.cards_due(thread) {
            continue;
        }
        let (cards, covered) = match mcp.waiting_cards(&thread.thread_id, &mut state.activity) {
            Ok(cards) => cards,
            Err(McpError::Deferred) => continue,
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
            done &= handle(mcp, routes, state, attempts, &event)?.advance_cursor();
        }
        if done {
            state.activity.cards_done(thread, covered);
        }
    }
    Ok(())
}

const CHECKS_EVERY_MS: i64 = 60_000;
const CHECKS_DONE_MS: i64 = 3 * 60_000;
/// Reads hold up every other event. GitHub reads for watched checks, the one just before a wake
/// included, must all end this long after the tick's first.
const CHECKS_BUDGET: Duration = Duration::from_secs(5);

// While checks run, a pull request watch starts the next run itself. Once none are pending it only
// has the merge left to report, and the merge waits for the driver.
fn wake_watching(
    mcp: &Mcp,
    routes: &Routes,
    state: &mut State,
    threads: &[LiveThread],
    complete: bool,
) -> Result<(), McpError> {
    let watching: HashMap<&str, _> = threads
        .iter()
        .filter(|thread| !routes.ignore_projects.contains(&thread.project_id))
        .filter_map(|thread| Some((thread.thread_id.as_str(), (thread, thread.watch.as_ref()?))))
        .collect();
    if complete {
        state
            .watches
            .retain(|id, _| watching.contains_key(id.as_str()));
    }
    let mut due = Vec::new();
    for (id, (thread, watch)) in watching {
        let new = || Watch {
            run_id: watch.run_id.clone(),
            pull_requests: watch.pull_requests.clone(),
            checked_ms: 0,
            checks: WatchedChecks::Unfinished,
        };
        let known = state.watches.entry(id.to_owned()).or_insert_with(new);
        if known.run_id != watch.run_id || known.pull_requests != watch.pull_requests {
            *known = new();
        }
        if known.checks != WatchedChecks::Decided && now_ms() - known.checked_ms >= CHECKS_EVERY_MS
        {
            due.push((known.checked_ms, thread, watch));
        }
    }
    due.sort_by_key(|(checked_ms, ..)| *checked_ms);
    let deadline = Instant::now() + CHECKS_BUDGET;
    for (checked_ms, thread, watch) in due {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        let pending = github::checks_pending(&watch.pull_requests, left).unwrap_or_else(|why| {
            log!("checks thread={} unavailable: {why}", thread.thread_id);
            true
        });
        let now = now_ms();
        let Some(known) = state.watches.get_mut(&thread.thread_id) else {
            continue;
        };
        known.checked_ms = now;
        let since = match known.checks {
            _ if pending => {
                known.checks = WatchedChecks::Unfinished;
                continue;
            }
            // After a longer break, nobody saw what the checks did meanwhile.
            WatchedChecks::DoneSince(since) if now - checked_ms < CHECKS_DONE_MS => since,
            _ => now,
        };
        known.checks = WatchedChecks::DoneSince(since);
        if now - since < CHECKS_DONE_MS {
            continue;
        }
        let event = Event {
            id: format!("checks:{}", watch.run_id),
            kind: EventKind::RunSettled {
                run_id: watch.run_id.clone(),
                outcome: Outcome::ChecksDone(watch.pull_requests.clone()),
            },
            thread_id: thread.thread_id.clone(),
            project_id: thread.project_id.clone(),
            occurred_at_ms: since,
            is_subagent_child: false,
        };
        // No shared attempt count: a run that cannot be decided yet is observed again, never given up.
        let mut attempts = HashMap::new();
        let decided =
            handle_by(mcp, routes, state, &mut attempts, &event, Some(deadline))?.advance_cursor();
        if let Some(known) = state.watches.get_mut(&thread.thread_id) {
            known.checks = if decided {
                WatchedChecks::Decided
            } else {
                WatchedChecks::Unfinished
            };
        }
    }
    Ok(())
}

fn reconcile_gap(
    mcp: &Mcp,
    routes: &Routes,
    state: &mut State,
    attempts: &mut HashMap<String, u32>,
    now: i64,
) -> Result<(), McpError> {
    let Some(from) = state.gap_from_ms else {
        return Ok(());
    };
    let runs_since = (from - RECONCILE_MARGIN_MS).max(now - RECONCILE_MAX_MS);
    let queued_before = state.outbox.len();
    let complete = reconcile(mcp, routes, state, attempts, runs_since, from)?;
    log!(
        "reconcile since={} queued={} complete={complete}",
        format_iso(runs_since),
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
    runs_since: i64,
    gap_from: i64,
) -> Result<bool, McpError> {
    let mut complete = true;
    for thread in mcp.list_threads(&["completed", "failed"], Some(runs_since))? {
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
            Ok(Some(ms)) if ms >= runs_since => ms,
            Ok(_) => continue,
            Err(McpError::Unauthorized) => return Err(McpError::Unauthorized),
            Err(why) => {
                let why = format!("run unreadable: {why}");
                complete &= give_up_or_retry(state, attempts, &key, &thread.thread_id, &why)
                    .advance_cursor();
                continue;
            }
        };
        attempts.remove(&key);
        if state.run_covered(&thread.thread_id, &run_id, settled_ms) {
            continue;
        }
        let event = reconciled(
            &thread,
            format!("reconcile:{run_id}"),
            EventKind::RunSettled { run_id, outcome },
            settled_ms,
        );
        complete &= handle(mcp, routes, state, attempts, &event)?.advance_cursor();
    }
    for thread in mcp.list_threads(&["waiting"], None)? {
        if !state.activity.requests_due(&thread, gap_from) {
            continue;
        }
        let (requests, covered) = match mcp.waiting_requests(&thread.thread_id, &mut state.activity)
        {
            Ok(requests) => requests,
            Err(McpError::Deferred) => {
                complete = false;
                continue;
            }
            Err(McpError::Unauthorized) => return Err(McpError::Unauthorized),
            Err(why) => {
                log!(
                    "reconcile thread={} requests unreadable: {why}",
                    thread.thread_id
                );
                complete = false;
                continue;
            }
        };
        let mut done = true;
        for request in requests {
            // A still-waiting request can outlast the bounded history of settled runs.
            if request.updated_ms.is_some_and(|ms| ms < gap_from) {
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
            done &= handle(mcp, routes, state, attempts, &event)?.advance_cursor();
        }
        complete &= done && state.activity.requests_done(&thread, gap_from, covered);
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
    let mut caught_up = false;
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
            handle(mcp, routes, state, attempts, event).map(StopOutcome::advance_cursor)
        })?;
        if !done {
            return Ok((next_poll_ms, false));
        }
        state.cursors.insert(stream.to_owned(), poll.cursor);
        if !poll.has_more {
            caught_up = true;
            break;
        }
    }
    Ok((next_poll_ms, caught_up))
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

#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopOutcome {
    Queued,
    Held,
    Skipped(Skip),
    Duplicate,
    Deferred,
    GaveUp,
}

impl StopOutcome {
    fn advance_cursor(self) -> bool {
        !matches!(
            self,
            StopOutcome::Deferred | StopOutcome::Skipped(Skip::ChecksChanged)
        )
    }
}

fn handle(
    mcp: &Mcp,
    routes: &Routes,
    state: &mut State,
    attempts: &mut HashMap<String, u32>,
    event: &Event,
) -> Result<StopOutcome, McpError> {
    handle_by(mcp, routes, state, attempts, event, None)
}

/// `handle`, with GitHub reads that end by `github_deadline`.
fn handle_by(
    mcp: &Mcp,
    routes: &Routes,
    state: &mut State,
    attempts: &mut HashMap<String, u32>,
    event: &Event,
    github_deadline: Option<Instant>,
) -> Result<StopOutcome, McpError> {
    if decide::still_settling(event, now_ms()) {
        log!(
            "hold thread={} {}: a poll must pass before a completed run is decided",
            event.thread_id,
            event_label(event)
        );
        return Ok(StopOutcome::Deferred);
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
        for record in state.wakes.iter_mut().filter(|w| {
            w.thread_id == event.thread_id && w.request_id.as_deref() == Some(request_id)
        }) {
            record.acted = Some(true);
            record.recovery = None;
        }
    }
    let mut decision = decide(event, &snapshot, routes);
    if let Decision::Wake(wake) = &decision {
        if !routes.bots.is_empty() && wake.kind != WakeKind::Approval {
            match mcp.driver(&event.thread_id) {
                Ok(driver) => {
                    if let Some(id) = driver.as_ref().and_then(|d| d.conversation.as_deref()) {
                        state.share_conversation(id, &event.thread_id);
                    }
                    snapshot.driver = driver;
                }
                Err(McpError::Unauthorized) => return Err(McpError::Unauthorized),
                Err(why) if routes.escalation.is_some() => {
                    log!(
                        "thread={} driver unavailable, using project route: {why}",
                        event.thread_id
                    );
                }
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
        // A replayed poll must not spend its scan budget on requests
        // delivered before a deferred sibling. Driver lookup preserves IDs.
        let replay = wake.request_id.is_some()
            && (state.already_sent(&wake.send_id) || state.covered_by_notice(wake));
        let facts = &mut snapshot.facts;
        if !replay && !add_facts(mcp, &mut state.activity, event, facts, github_deadline) {
            log!("facts thread={} request deferred", event.thread_id);
            return Ok(StopOutcome::Deferred);
        }
        decision = decide(event, &snapshot, routes);
    }
    log_decision(event, &decision);
    if decision == Decision::Skip(Skip::MergedNoQuestion) {
        log!("{}", skip_audit(&event.thread_id, &snapshot.facts));
    }
    let Decision::Wake(wake) = decision else {
        let Decision::Skip(skip) = decision else {
            unreachable!();
        };
        return Ok(StopOutcome::Skipped(skip));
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
    if state.already_sent(&wake.send_id) || state.covered_by_notice(&wake) {
        log!("skip duplicate thread={} bot={}", wake.thread_id, wake.bot);
        return Ok(StopOutcome::Duplicate);
    }
    let limit = if wake.kind == WakeKind::Approval {
        Cap::Send
    } else {
        cap(state.wakes_for_thread_since(&wake.thread_id, now_ms() - HOUR_MS))
    };
    let (wake, notice) = match limit {
        Cap::Send => (wake, false),
        Cap::NoticeOnly => {
            // The notice represents this stop. A replay must not become a held copy.
            let text = cap_notice(&wake.thread_id, &wake.text);
            (Wake { text, ..wake }, true)
        }
        // A held wake goes out later without a new look at the checks, so observe them again instead.
        Cap::Hold if is_checks_done(event) => {
            log!(
                "cap thread={} watched checks are observed again",
                wake.thread_id
            );
            return Ok(StopOutcome::Deferred);
        }
        Cap::Hold => {
            log!(
                "cap thread={} held {} until the hour window has room",
                wake.thread_id,
                wake.kind.as_str()
            );
            state.hold(wake, event.occurred_at_ms);
            return Ok(StopOutcome::Held);
        }
    };
    attempts.remove(&event.id);
    state.queue(Queued {
        wake,
        event_ms: event.occurred_at_ms,
        notice,
        attempts: 0,
        sent_as: None,
        attempt: None,
    });
    Ok(StopOutcome::Queued)
}

// Only a budget deferral holds the poll cursor. Unavailable facts are optional.
fn add_facts(
    mcp: &Mcp,
    scans: &mut mcp::Activity,
    event: &Event,
    facts: &mut Facts,
    github_deadline: Option<Instant>,
) -> bool {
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
                    // Only the first few are read again, and a watched one can still stop the wake.
                    if let Outcome::ChecksDone(watched) = outcome {
                        prs.sort_by_key(|pr| !pr.is_in(watched));
                    }
                    let limit = prs.len().min(decide::MAX_PULL_REQUESTS);
                    if let Err(why) = github::refresh(&mut prs[..limit], github_deadline) {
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
        EventKind::NeedsInput { kind, request_id } => {
            match mcp.request(thread, scans, request_id, kind) {
                Ok((title, request)) => {
                    facts.title = title;
                    facts.request = request;
                }
                Err(McpError::Deferred) => return false,
                Err(why) => missing("request", &why),
            }
        }
        EventKind::InputResolved { .. } => {}
    }
    true
}

/// Sends what is due, reminders and escalations first. When one of those caused a pause, the outbox
/// gets the next try, so neither keeps the other from finding out that the server is back.
fn send_due(
    config: &Config,
    mcp: &Mcp,
    routes: &Routes,
    state: &mut State,
    bots: &Directory,
    send: impl Fn(&str, Task, &str, &str) -> Result<String, String> + Copy,
) {
    if now_ms() < state.send_after_ms {
        return;
    }
    if !std::mem::take(&mut state.outbox_first) {
        let recovering = |w: &WakeRecord| w.recovery.is_some();
        follow_up_on(config, mcp, routes, state, bots, send, recovering);
    }
    flush_outbox(config, mcp, routes, state, send);
}

fn flush_outbox(
    config: &Config,
    mcp: &Mcp,
    routes: &Routes,
    state: &mut State,
    send: impl Fn(&str, Task, &str, &str) -> Result<String, String>,
) {
    if now_ms() < state.send_after_ms {
        return;
    }
    for mut q in std::mem::take(&mut state.outbox) {
        // A checkpoint can precede a successful send. Replay that exact destination and ID.
        if q.sent_as.is_some() || q.attempts > 0 {
            q.sent_as.get_or_insert_with(|| q.wake.send_id.clone());
            state.queue(q);
            continue;
        }
        if q.wake.kind != WakeKind::Approval && q.wake.project_id.is_empty() {
            let Some(project) = mcp
                .thread_state(&q.wake.thread_id)
                .ok()
                .and_then(|t| t.project_id)
                .filter(|id| !id.is_empty())
            else {
                delivery_failed(
                    state,
                    &q,
                    Phase::Unresolved("unknown legacy project".into()),
                );
                continue;
            };
            q.wake.project_id = project;
        }
        match routes.refresh(&mut q.wake) {
            Ok(()) => state.queue(q),
            Err(Skip::IgnoredProject) => log!(
                "skip ignored project thread={} bot={}",
                q.wake.thread_id,
                q.wake.bot
            ),
            Err(_) => delivery_failed(state, &q, Phase::Unresolved("no current route".into())),
        }
    }
    let due = boundary::prepare_due(state, now_ms(), routes);
    let pass = Pass::start();
    for batch in due {
        if now_ms() < state.send_after_ms || pass.over() {
            return;
        }
        let send_id = batch[0].sent_as.clone().unwrap_or_else(|| {
            let ids: Vec<&str> = batch.iter().map(|q| q.wake.send_id.as_str()).collect();
            match ids.as_slice() {
                [one] => (*one).to_owned(),
                _ => bundle_send_id(&ids),
            }
        });
        let first = &batch[0].wake;
        // An earlier send of this pass may have opened the conversation.
        if batch[0].sent_as.is_none()
            && first.conversation.is_none()
            && state.opening(&first.bot, &first.thread_id)
        {
            continue;
        }
        let attempt = batch[0].attempt.clone().unwrap_or_else(|| {
            let fresh = first.conversation.is_none() && routes.fresh_for(&first.bot);
            Attempt::new(Target::pick(
                state,
                &first.bot,
                &first.thread_id,
                first.conversation.as_deref(),
                fresh,
            ))
        });
        // The text belongs to the send ID, so a bundle is repeated whole while any of its stops stands.
        if attempt.unanswered > 0 && batch.iter().all(|q| dealt_with(mcp, state, q)) {
            state
                .outbox
                .retain(|q| q.sent_as.as_ref() != Some(&send_id));
            for queued in &batch {
                log!(
                    "send bot={} dropped thread={}: its stop no longer stands",
                    queued.wake.bot,
                    queued.wake.thread_id
                );
                state.add_wake(WakeRecord {
                    acted: Some(true),
                    recovery: None,
                    ..record(queued, now_ms(), Some(Phase::Waiting))
                });
            }
            continue;
        }
        let title = match attempt.target.conversation {
            None if !config.dry_run => new_title(mcp, &first.thread_id),
            _ => String::new(),
        };
        // The reads above can be slow.
        if pass.over() {
            return;
        }
        let in_flight = match boundary::checkpoint_batch(config, state, batch, send_id, attempt) {
            Ok(in_flight) => in_flight,
            Err(why) => {
                log!("cannot save state before send: {why}");
                return;
            }
        };
        if config.dry_run {
            in_flight.finish_dry_run();
            continue;
        }
        let bot = in_flight.first().bot.clone();
        let send_id = in_flight.send_id().to_owned();
        let text = in_flight.text();
        let sent = in_flight.deliver(state, || title, |task| send(&bot, task, &send_id, &text));
        pass.sent.set(true);
        match sent {
            Ok(conversation) => in_flight.record_delivered(state, &conversation, now_ms()),
            Err(why) if cli::unanswered(&why) => {
                in_flight.requeue_unanswered(state, now_ms(), &why);
            }
            Err(why) => in_flight.finish_refused(state, routes, &why),
        }
    }
}

fn dealt_with(mcp: &Mcp, state: &mut State, queued: &Queued) -> bool {
    let stop = record(queued, now_ms(), Some(Phase::Waiting));
    acted(mcp, &mut state.activity, &stop).unwrap_or_else(|why| {
        log!(
            "send thread={} unreadable, sending anyway: {why}",
            stop.thread_id
        );
        false
    })
}

const MAX_OVERDUE_MS: i64 = 4 * HOUR_MS;

fn flush_held(config: &Config, mcp: &Mcp, routes: &Routes, state: &mut State) {
    if config.dry_run {
        return;
    }
    let now = now_ms();
    for mut held in state.take_due_held(now - HOUR_MS) {
        let wake = &mut held.wake;
        let kind = wake.kind.as_str();
        if wake.kind != WakeKind::Approval && routes.ignore_projects.contains(&wake.project_id) {
            log!(
                "cap thread={} bot={} ignored held {kind}",
                wake.thread_id,
                wake.bot
            );
            continue;
        }
        if now - held.event_ms > MAX_OVERDUE_MS {
            delivery_failed(
                state,
                &Queued {
                    wake: held.wake,
                    event_ms: held.event_ms,
                    notice: false,
                    attempts: 0,
                    sent_as: None,
                    attempt: None,
                },
                Phase::Unresolved("held wake expired".into()),
            );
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
        if wake.project_id.is_empty()
            && let Some(project) = thread.project_id
        {
            wake.project_id = project;
        }
        let stands = match wake.request_id.as_deref() {
            Some(id) => match mcp.still_waiting(&wake.thread_id, &mut state.activity, id) {
                Ok(waiting) => waiting,
                Err(why) => {
                    log!(
                        "cap thread={} held {kind} will retry: {why}",
                        wake.thread_id
                    );
                    state.held.push(held);
                    continue;
                }
            },
            _ => {
                held_still_stands(wake, thread.run_count, thread.pending_request_count)
                    && !wake
                        .run_id
                        .as_ref()
                        .zip(thread.latest_run_id.as_ref())
                        .is_some_and(|(run, latest)| run != latest)
            }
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
            attempt: None,
        });
    }
}

fn wants_snapshot(outcome: &Outcome) -> bool {
    matches!(
        outcome,
        Outcome::Completed | Outcome::ChecksDone(_) | Outcome::Failed
    )
}

fn is_checks_done(event: &Event) -> bool {
    matches!(
        event.kind,
        EventKind::RunSettled {
            outcome: Outcome::ChecksDone(_),
            ..
        }
    )
}

fn give_up_or_retry(
    state: &mut State,
    attempts: &mut HashMap<String, u32>,
    id: &str,
    thread_id: &str,
    why: &str,
) -> StopOutcome {
    let tries = attempts.entry(id.to_owned()).or_insert(0);
    *tries += 1;
    log!("event {id} thread={thread_id} {why} (attempt {tries}/{MAX_ATTEMPTS})");
    if *tries < MAX_ATTEMPTS {
        return StopOutcome::Deferred;
    }
    log!("giving up on event {id}");
    state.count_today(now_ms()).send_failed += 1;
    attempts.remove(id);
    StopOutcome::GaveUp
}

fn delivery_failed(state: &mut State, queued: &Queued, phase: Phase) {
    let now = now_ms();
    // A repeat was late because of the outage, and its stop was checked just before it.
    let repeated = queued.attempt.as_ref().is_some_and(|a| a.unanswered > 0);
    let phase = match phase {
        Phase::Escalate(reason)
            if queued.wake.kind == WakeKind::Approval
                || queued.wake.project_id.is_empty()
                || (!repeated && now - queued.event_ms > MAX_OVERDUE_MS) =>
        {
            Phase::Unresolved(reason)
        }
        other => other,
    };
    log!(
        "delivery failed kind={} thread={} bot={} reason={phase:?}",
        queued.wake.kind.as_str(),
        queued.wake.thread_id,
        queued.wake.bot
    );
    state.count_today(now).send_failed += 1;
    state.add_wake(record(queued, now, Some(phase)));
}

fn record(queued: &Queued, sent_ms: i64, failure: Option<Phase>) -> WakeRecord {
    let Queued {
        wake,
        notice,
        event_ms,
        ..
    } = queued;
    let undelivered = failure.is_some();
    let recovery = (undelivered
        || (wake.kind != WakeKind::Approval && (*notice || wake.kind == WakeKind::Failed)))
        .then(|| Recovery {
            project_id: wake.project_id.clone(),
            run_id: wake.run_id.clone(),
            conversation: wake.conversation.clone(),
            retries: 0,
            next_ms: sent_ms + FOLLOWUP_MS,
            phase: failure.unwrap_or(Phase::Waiting),
            attempt: None,
        });
    WakeRecord {
        send_id: wake.send_id.clone(),
        thread_id: wake.thread_id.clone(),
        kind: if *notice { "cap" } else { wake.kind.as_str() }.to_owned(),
        bot: wake.bot.clone(),
        run_ordinal: wake
            .run_id
            .as_deref()
            .and_then(|r| decide::run_ordinal(r).parse().ok()),
        request_id: wake.request_id.clone(),
        event_ms: *event_ms,
        sent_ms,
        notice: *notice,
        acted: undelivered.then_some(false),
        undelivered,
        recovery,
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

impl Target {
    fn pick(
        state: &State,
        bot: &str,
        thread_id: &str,
        driver_conversation: Option<&str>,
        fresh: bool,
    ) -> Self {
        let saved = || state.conversation_for(bot, thread_id, now_ms());
        let (to, conversation) = match driver_conversation {
            _ if fresh => (To::Fresh, None),
            Some(id) => (To::Driver, Some(id)),
            None => saved().map_or((To::New, None), |id| (To::Saved, Some(id))),
        };
        Self {
            bot: bot.to_owned(),
            to,
            conversation: conversation.map(str::to_owned),
        }
    }

    fn describe(&self) -> String {
        match &self.conversation {
            Some(id) => format!("to={} conv={id}", self.to.as_str()),
            None => format!("to={}", self.to.as_str()),
        }
    }
}

mod boundary {
    use super::*;

    pub(super) struct Checkpointed {
        target: Target,
    }

    #[must_use]
    pub(super) struct InFlightBatch {
        batch: Vec<Queued>,
        send_id: String,
        attempt: Attempt,
        checkpointed: Checkpointed,
    }

    impl InFlightBatch {
        pub(super) fn send_id(&self) -> &str {
            &self.send_id
        }

        pub(super) fn first(&self) -> &Wake {
            &self.batch[0].wake
        }

        pub(super) fn text(&self) -> String {
            let texts: Vec<&str> = self.batch.iter().map(|q| q.wake.text.as_str()).collect();
            bundle_text(&texts)
        }

        pub(super) fn deliver(
            &self,
            state: &mut State,
            title: impl FnOnce() -> String,
            send: impl FnOnce(Task) -> Result<String, String>,
        ) -> Result<String, String> {
            deliver_checkpointed(
                state,
                &self.checkpointed,
                &self.first().thread_id,
                title,
                send,
            )
        }

        pub(super) fn record_delivered(self, state: &mut State, conversation: &str, sent_ms: i64) {
            let to = self.attempt.target.to.as_str();
            let count = self.batch.len();
            for queued in &self.batch {
                let wake = &queued.wake;
                log!(
                    "wake sent kind={} thread={} bot={} via={} conv={conversation} to={to} latency_ms={} bundle={count}",
                    if queued.notice {
                        "cap"
                    } else {
                        wake.kind.as_str()
                    },
                    wake.thread_id,
                    wake.bot,
                    wake.via.map_or("approval", Via::as_str),
                    sent_ms - queued.event_ms,
                );
                state.add_wake(record(queued, sent_ms, None));
            }
        }

        pub(super) fn requeue_unanswered(mut self, state: &mut State, now: i64, why: &str) {
            state.no_answer(&self.send_id, &mut self.attempt, now);
            log!(
                "send bot={} wakes={} failed: {why}, retry in {}s",
                self.batch[0].wake.bot,
                self.batch.len(),
                (self.attempt.retry_ms - now) / 1_000
            );
            for mut queued in self.batch {
                queued.sent_as = Some(self.send_id.clone());
                queued.attempt = Some(self.attempt.clone());
                state.queue(queued);
            }
        }

        pub(super) fn finish_refused(self, state: &mut State, routes: &Routes, why: &str) {
            let original_bot = self.batch[0].wake.bot.clone();
            log!(
                "send bot={original_bot} wakes={} failed: {why}",
                self.batch.len()
            );
            for mut queued in self.batch {
                queued.sent_as = Some(self.send_id.clone());
                queued.attempts += 1;
                if routes.escalation.is_some() || queued.wake.kind == WakeKind::Approval {
                    delivery_failed(state, &queued, Phase::Escalate("delivery failed".into()));
                    continue;
                }
                if queued.attempts >= FALLBACK_AFTER
                    && cli::refused(why)
                    && routes.fall_back(&mut queued.wake)
                {
                    log!(
                        "send bot={original_bot} refused thread={}, sending to the default bot instead",
                        queued.wake.thread_id
                    );
                    queued.attempts = 0;
                    queued.attempt = None;
                }
                if queued.attempts >= MAX_ATTEMPTS {
                    delivery_failed(
                        state,
                        &queued,
                        Phase::Unresolved("delivery exhausted".into()),
                    );
                } else {
                    state.queue(queued);
                }
            }
        }

        pub(super) fn finish_dry_run(self) {
            log!(
                "dry-run would send bot={} id={} wakes={} {}",
                self.batch[0].wake.bot,
                self.send_id,
                self.batch.len(),
                self.attempt.target.describe()
            );
        }
    }

    pub(super) fn prepare_due(state: &mut State, now: i64, routes: &Routes) -> Vec<Vec<Queued>> {
        let due = state.take_due(now, routes);
        // Unsent batches stay ahead of newer wakes across pauses and restarts.
        state.outbox.splice(0..0, due.iter().flatten().cloned());
        due
    }

    pub(super) fn checkpoint_batch(
        config: &Config,
        state: &mut State,
        batch: Vec<Queued>,
        send_id: String,
        attempt: Attempt,
    ) -> Result<InFlightBatch, String> {
        let mut previous = Vec::with_capacity(batch.len());
        for (idx, q) in state.outbox.iter_mut().enumerate() {
            if batch
                .iter()
                .any(|member| member.wake.send_id == q.wake.send_id)
            {
                previous.push((idx, q.sent_as.clone(), q.attempt.clone()));
                q.sent_as = Some(send_id.clone());
                q.attempt = Some(attempt.clone());
            }
        }
        if previous.len() != batch.len() {
            for (idx, sent_as, prev_attempt) in previous {
                state.outbox[idx].sent_as = sent_as;
                state.outbox[idx].attempt = prev_attempt;
            }
            return Err("batch missing from outbox before checkpoint".into());
        }
        if !config.dry_run
            && let Err(why) = state.save(&config.state_path, now_ms())
        {
            for (idx, sent_as, prev_attempt) in previous {
                state.outbox[idx].sent_as = sent_as;
                state.outbox[idx].attempt = prev_attempt;
            }
            return Err(format!("bot={}: {why}", batch[0].wake.bot));
        }
        state
            .outbox
            .retain(|q| q.sent_as.as_ref() != Some(&send_id));
        let checkpointed = Checkpointed {
            target: attempt.target.clone(),
        };
        Ok(InFlightBatch {
            batch,
            send_id,
            attempt,
            checkpointed,
        })
    }

    pub(super) fn checkpoint_recovery(
        config: &Config,
        state: &mut State,
        index: usize,
        phase: &Phase,
        base: &Recovery,
        attempt: &Attempt,
    ) -> Result<Checkpointed, String> {
        let previous = state.wakes[index].recovery.clone();
        state.wakes[index].recovery = Some(Recovery {
            phase: phase.clone(),
            attempt: Some(attempt.clone()),
            ..base.clone()
        });
        if let Err(why) = state.checkpoint(&config.state_path) {
            state.wakes[index].recovery = previous;
            return Err(why.to_string());
        }
        Ok(Checkpointed {
            target: attempt.target.clone(),
        })
    }

    pub(super) fn deliver_checkpointed(
        state: &mut State,
        checkpointed: &Checkpointed,
        thread_id: &str,
        title: impl FnOnce() -> String,
        send: impl FnOnce(Task) -> Result<String, String>,
    ) -> Result<String, String> {
        deliver(state, &checkpointed.target, thread_id, title, send)
    }

    pub(super) fn deliver_alert(
        state: &mut State,
        target: &Target,
        title: impl FnOnce() -> String,
        send: impl FnOnce(Task) -> Result<String, String>,
    ) -> Result<String, String> {
        deliver(state, target, ALERT_THREAD, title, send)
    }

    fn deliver(
        state: &mut State,
        target: &Target,
        thread_id: &str,
        title: impl FnOnce() -> String,
        send: impl FnOnce(Task) -> Result<String, String>,
    ) -> Result<String, String> {
        let sent = match &target.conversation {
            Some(id) => send(Task::Existing(id)),
            None => send(Task::New { title: &title() }),
        };
        if sent.is_ok() || sent.as_ref().is_err_and(|why| cli::answered(why)) {
            state.unanswered.clear();
        }
        let conversation = sent.map_err(|why| format!("{why} ({})", target.describe()))?;
        if target.to != To::Driver {
            state.remember_conversation(Conversation {
                bot: target.bot.clone(),
                thread_id: thread_id.to_owned(),
                conversation_id: conversation.clone(),
                used_ms: now_ms(),
                single_use: target.to == To::Fresh,
            });
        }
        Ok(conversation)
    }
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

fn alert_auth(
    config: &Config,
    routes: &Routes,
    state: &mut State,
    send: impl Fn(&str, Task, &str, &str) -> Result<String, String>,
) {
    let today = day_of(now_ms());
    let Some(bot) = routes
        .escalation
        .as_ref()
        .or(routes.approval.as_ref())
        .or(routes.default.as_ref())
    else {
        return;
    };
    if config.dry_run
        || state.last_auth_alert_day.as_deref() == Some(&today)
        || now_ms() < state.send_after_ms
        || state
            .auth_alert
            .as_ref()
            .is_some_and(|(_, attempt)| now_ms() < attempt.retry_ms)
    {
        return;
    }
    let id = decide::send_id(WakeKind::Approval, "t3-wake-auth", &today);
    let text = "[t3-wake] T3 rejected the t3-wake token (401). No wakes until it is reissued: t3 auth session issue --scope orchestration:read --subject mcp-client, then replace ~/.config/t3-wake/token.";
    let repeated = state
        .auth_alert
        .take()
        .filter(|(sent_as, _)| *sent_as == id);
    let mut attempt = repeated.map_or_else(
        || {
            let fresh = routes.fresh_for(bot);
            Attempt::new(Target::pick(state, bot, ALERT_THREAD, None, fresh))
        },
        |(_, attempt)| attempt,
    );
    let target = attempt.target.clone();
    let (current, bot) = (bot, &target.bot);
    let sent = boundary::deliver_alert(
        state,
        &target,
        || "T3: t3-wake alerts".to_owned(),
        |task| send(bot, task, &id, text),
    );
    if let Err(why) = &sent
        && cli::unanswered(why)
    {
        log!("auth alert bot={bot} not sent, will retry: {why}");
        state.failed_auth_alert = Some(bot.clone());
        state.no_answer(&id, &mut attempt, now_ms());
        state.auth_alert = Some((id, attempt));
        return;
    }
    if let Err(why) = &sent
        && bot != current
    {
        log!("auth alert bot={bot} not sent, trying bot={current} next: {why}");
        state.count_today(now_ms()).send_failed += 1;
        return;
    }
    state.last_auth_alert_day = Some(today);
    match sent {
        Ok(_) => {
            log!("auth alert sent bot={bot}");
            state.failed_auth_alert = None;
        }
        Err(why) => {
            log!("auth alert bot={bot} not sent: {why}");
            state.failed_auth_alert = Some(bot.clone());
            state.count_today(now_ms()).send_failed += 1;
        }
    }
}

impl Recovery {
    fn due(&self, now: i64, unavailable: bool) -> Option<Phase> {
        match &self.phase {
            Phase::Escalated(_) | Phase::Unresolved(_) => None,
            _ if self.attempt.is_none() && now - self.next_ms > MAX_OVERDUE_MS => {
                Some(Phase::Unresolved("expired before follow-up".into()))
            }
            // The reason is part of the text, so a repeat must keep it.
            Phase::Escalate(_) => Some(self.phase.clone()),
            _ if unavailable => Some(Phase::Escalate("destination unavailable".into())),
            Phase::Waiting if now < self.next_ms => None,
            Phase::Waiting if self.retries < 2 => Some(Phase::Waiting),
            Phase::Waiting => Some(Phase::Escalate("no action after two retries".into())),
        }
    }
}

fn acted(mcp: &Mcp, scans: &mut mcp::Activity, record: &WakeRecord) -> Result<bool, McpError> {
    let thread = mcp.thread_state(&record.thread_id)?;
    // T3 settles a finished thread by itself. That says nothing about a message nobody received:
    // the wake, its reminder or its escalation. A stored attempt never got an answer, and a stored
    // `Escalate` follows a refusal.
    let unheard = record.undelivered
        || record
            .recovery
            .as_ref()
            .is_some_and(|r| r.attempt.is_some() || matches!(r.phase, Phase::Escalate(_)));
    if thread.archived || (thread.settled && !unheard) {
        return Ok(true);
    }
    if let Some(request) = &record.request_id {
        if !decide::is_card_request(request) && thread.pending_request_count == 0 {
            return Ok(true);
        }
        return Ok(!mcp.still_waiting(&record.thread_id, scans, request)?);
    }
    let run = record.recovery.as_ref().and_then(|r| r.run_id.as_deref());
    Ok(thread.active_run_id.is_some()
        || record
            .run_ordinal
            .is_some_and(|ordinal| thread.run_count > ordinal)
        || run
            .zip(thread.latest_run_id.as_deref())
            .is_some_and(|(id, latest)| id != latest))
}

fn follow_up(
    config: &Config,
    mcp: &Mcp,
    routes: &Routes,
    state: &mut State,
    bots: &Directory,
    send: impl Fn(&str, Task, &str, &str) -> Result<String, String>,
) {
    follow_up_on(config, mcp, routes, state, bots, send, |_| true);
}

fn follow_up_on(
    config: &Config,
    mcp: &Mcp,
    routes: &Routes,
    state: &mut State,
    bots: &Directory,
    send: impl Fn(&str, Task, &str, &str) -> Result<String, String>,
    wanted: impl Fn(&WakeRecord) -> bool,
) {
    if config.dry_run {
        return;
    }
    let now = now_ms();
    let mut order: Vec<usize> = (0..state.wakes.len())
        .filter(|&index| wanted(&state.wakes[index]))
        .collect();
    // The longest wait goes first. A repeat moves back with every try, so a few of them cannot take
    // every try of an outage until an escalation that was never tried expires.
    order.sort_by_key(|&index| {
        let w = &state.wakes[index];
        match &w.recovery {
            Some(r) => match &r.attempt {
                Some(attempt) => attempt.retry_ms,
                None if w.undelivered => w.sent_ms,
                None => r.next_ms,
            },
            None => w.sent_ms + FOLLOWUP_MS,
        }
    });
    let pass = Pass::start();
    for index in order {
        if now_ms() < state.send_after_ms || pass.over() {
            return;
        }
        let w = &mut state.wakes[index];
        // Old records only contribute to the daily measure. Never backfill retries from acted=false.
        let phase = match &w.recovery {
            None if w.acted.is_none() && now - w.sent_ms >= FOLLOWUP_MS => None,
            Some(r) if r.attempt.as_ref().is_some_and(|a| now < a.retry_ms) => continue,
            Some(r) if matches!(r.phase, Phase::Waiting | Phase::Escalate(_)) => {
                if routes.ignore_projects.contains(&r.project_id) || w.acted == Some(true) {
                    log!(
                        "recovery skipped thread={} bot={} ignored or resolved",
                        w.thread_id,
                        w.bot
                    );
                    w.recovery = None;
                    continue;
                }
                let unavailable = routes.escalation.is_some() && bots.unavailable(&w.bot);
                let Some(step) = r.due(now, unavailable) else {
                    continue;
                };
                Some(step)
            }
            _ => continue,
        };
        match acted(mcp, &mut state.activity, w) {
            Ok(true) => {
                log!("follow-up thread={} bot={} acted", w.thread_id, w.bot);
                w.acted = Some(true);
                w.recovery = None;
                continue;
            }
            Ok(false) => {}
            Err(McpError::Deferred) if phase.is_none() => continue,
            Err(why) => {
                log!(
                    "follow-up thread={} bot={} unreadable: {why}",
                    w.thread_id,
                    w.bot
                );
                // Only an actual delivery failure overrides an unknown action state.
                if w.recovery.is_some()
                    && !w.undelivered
                    && !matches!(phase, Some(Phase::Unresolved(_)))
                    && !(routes.escalation.is_some() && bots.unavailable(&w.bot))
                {
                    continue;
                }
                if phase.is_none() && now - w.sent_ms < MAX_OVERDUE_MS {
                    continue;
                }
            }
        }
        // Reading the thread can be slow.
        if phase.is_some() && pass.over() {
            return;
        }
        w.acted = Some(false);
        let mut step = phase;
        while let Some(phase) = step {
            if pass.over() {
                return;
            }
            step = recover(
                config,
                routes,
                state,
                index,
                phase,
                bots,
                |bot, task, id, text| {
                    pass.sent.set(true);
                    send(bot, task, id, text)
                },
            );
        }
    }
}

/// Sends one reminder or escalation. Returns the escalation that follows a refused reminder.
fn recover(
    config: &Config,
    routes: &Routes,
    state: &mut State,
    index: usize,
    mut phase: Phase,
    bots: &Directory,
    send: impl Fn(&str, Task, &str, &str) -> Result<String, String>,
) -> Option<Phase> {
    let w = state.wakes[index].clone();
    let mut r = w.recovery.expect("only tracked stops recover");
    if r.phase != phase {
        r.attempt = None;
    }
    let mut next = None;
    'stage: {
        let repeated = r.attempt.take();
        let (bot, stage, conversation, reason) = match &phase {
            Phase::Waiting => (
                w.bot.as_str(),
                format!("retry-{}", r.retries + 1),
                r.conversation.as_deref(),
                "no action observed",
            ),
            Phase::Escalate(reason) => {
                let current = || {
                    let bot = routes.escalation.as_deref();
                    bot.filter(|b| !b.trim().is_empty() && !bots.same_bot(&w.bot, b))
                };
                let sent_to = repeated.as_ref().map(|a| a.target.bot.as_str());
                let Some(bot) = sent_to.or_else(current) else {
                    phase = Phase::Unresolved(format!("{reason}, no distinct escalation bot"));
                    break 'stage;
                };
                (bot, "escalation".to_owned(), None, reason.as_str())
            }
            _ => break 'stage,
        };
        let mut attempt = repeated.clone().unwrap_or_else(|| {
            let fresh = routes.fresh_for(bot);
            Attempt::new(Target::pick(state, bot, &w.thread_id, conversation, fresh))
        });
        if repeated.is_none() && attempt.target.to == To::New && state.opening(bot, &w.thread_id) {
            break 'stage;
        }
        let checkpointed =
            match boundary::checkpoint_recovery(config, state, index, &phase, &r, &attempt) {
                Ok(checkpointed) => checkpointed,
                Err(why) => {
                    log!(
                        "cannot save recovery thread={} bot={bot}: {why}",
                        w.thread_id
                    );
                    return None;
                }
            };
        let id = format!("{}-{stage}", w.send_id);
        let run = w
            .run_ordinal
            .map(|n| format!(" run {n}"))
            .unwrap_or_default();
        let text = format!(
            "[t3-wake] {stage} for {} on thread {}{run} ({reason}). Check the current stop. Preserve model and effort locks. Report a blocked provider without switching models.",
            w.kind,
            w.thread_id.lines().next().unwrap_or_default()
        );
        let sent = boundary::deliver_checkpointed(
            state,
            &checkpointed,
            &w.thread_id,
            || "T3: wake recovery".into(),
            |task| send(bot, task, &id, &text),
        );
        match sent {
            Err(why) if cli::unanswered(&why) => {
                let now = now_ms();
                state.no_answer(&id, &mut attempt, now);
                state.outbox_first = now < state.send_after_ms;
                log!(
                    "recovery failed thread={} bot={bot} stage={stage}: {why}, retry in {}s",
                    w.thread_id,
                    (attempt.retry_ms - now) / 1_000
                );
                r.attempt = Some(attempt);
            }
            Ok(_) => {
                log!(
                    "recovery sent kind={} thread={} bot={bot} stage={stage}",
                    w.kind,
                    w.thread_id
                );
                if phase == Phase::Waiting {
                    r.retries += 1;
                    r.next_ms = now_ms() + FOLLOWUP_MS;
                } else {
                    phase = Phase::Escalated(bot.into());
                }
            }
            Err(why) => {
                log!(
                    "recovery failed thread={} bot={bot} stage={stage}: {why}",
                    w.thread_id
                );
                state.count_today(now_ms()).send_failed += 1;
                // A refused reminder leads to the escalation. A refused escalation is final.
                if phase == Phase::Waiting {
                    phase = Phase::Escalate("retry delivery failed".into());
                    next = Some(phase.clone());
                } else {
                    phase = Phase::Unresolved(format!("escalation to {bot} failed"));
                }
            }
        }
    }
    if let Phase::Unresolved(why) = &phase {
        log!(
            "recovery unresolved thread={} bot={}: {why}",
            w.thread_id,
            w.bot
        );
    }
    r.phase = phase;
    state.wakes[index].recovery = Some(r);
    next
}

const ARCHIVE_EVERY_MS: i64 = 10 * 60_000;
const ARCHIVE_BATCH: usize = 10;
// Wakes wait for a pass, so every step gets only the time left until these.
const ARCHIVE_READS: Duration = Duration::from_secs(5);
const ARCHIVE_PASS: Duration = Duration::from_secs(10);
// A batch takes about 3 s. One started later would be cut off.
const ARCHIVE_LAST_START: Duration = Duration::from_secs(7);

// Hash order differs between passes, so one cut short does not skip the same threads every time.
fn archive_finished(
    config: &Config,
    mcp: &Mcp,
    state: &mut State,
    run: impl Fn(&[&str], Duration) -> Result<String, String>,
) {
    let started = Instant::now();
    let mcp = mcp.until(started + ARCHIVE_READS);
    let left = || ARCHIVE_PASS.saturating_sub(started.elapsed());
    let run = |args: &[&str]| run(args, left());
    let threads: HashSet<&str> = state
        .conversations
        .iter()
        .map(|c| c.thread_id.as_str())
        .filter(|thread| *thread != ALERT_THREAD)
        .collect();
    let mut finished = HashSet::new();
    let mut unreadable = Vec::new();
    for thread in threads {
        if started.elapsed() >= ARCHIVE_READS {
            break;
        }
        match mcp.thread_state(thread) {
            Ok(t) if !t.settled && !t.archived => {}
            Ok(_) | Err(McpError::ThreadNotFound) => {
                finished.insert(thread);
            }
            Err(why) => unreadable.push(why),
        }
    }
    if let Some(why) = unreadable.last() {
        log!("archive unreadable threads={}: {why}", unreadable.len());
    }
    let needed: HashSet<&str> = state
        .conversations
        .iter()
        .filter(|c| !finished.contains(c.thread_id.as_str()))
        .map(|c| c.conversation_id.as_str())
        .collect();
    let mut ready: HashMap<&str, HashSet<&str>> = HashMap::new();
    for c in &state.conversations {
        if !needed.contains(c.conversation_id.as_str()) {
            ready.entry(&c.bot).or_default().insert(&c.conversation_id);
        }
    }
    if ready.is_empty() {
        return;
    }
    let api = Api::find(run);
    let mut done: HashSet<String> = HashSet::new();
    for (bot, ids) in ready {
        if started.elapsed() >= ARCHIVE_LAST_START {
            break;
        }
        let standings = match openmausbot::standings(bot, now_ms(), api.as_ref(), left, run) {
            Ok(standings) => standings,
            Err(why) => {
                log!("archive bot={bot} unreadable: {why}");
                continue;
            }
        };
        let (mut idle, mut gone) = (Vec::new(), 0);
        for id in ids {
            match standings.get(id) {
                Some(Standing::Idle) => idle.push(id),
                Some(Standing::InUse) => {}
                Some(Standing::Archived) | None => {
                    gone += 1;
                    done.insert(id.to_owned());
                }
            }
        }
        if config.dry_run {
            log!(
                "dry-run would archive bot={bot} conversations={}",
                idle.len()
            );
            continue;
        }
        let mut archived = 0;
        for batch in idle.chunks(ARCHIVE_BATCH) {
            if started.elapsed() >= ARCHIVE_LAST_START {
                break;
            }
            match openmausbot::archive(bot, batch, run) {
                Ok(()) => {
                    archived += batch.len();
                    done.extend(batch.iter().map(|id| (*id).to_owned()));
                }
                Err(why) => log!("archive bot={bot} failed: {why}"),
            }
        }
        if archived + gone > 0 {
            log!("archived bot={bot} conversations={archived} already_gone={gone}");
        }
    }
    if !config.dry_run {
        state
            .conversations
            .retain(|c| !done.contains(&c.conversation_id));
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
        state.remember_conversation(Conversation {
            bot: "bot-e".into(),
            thread_id: "t-1".into(),
            conversation_id: "conv-saved".into(),
            used_ms: now_ms(),
            single_use: false,
        });
        let normal = Target::pick(&state, "bot-e", "t-1", Some("conv-driver"), false);
        assert_eq!(normal.conversation.as_deref(), Some("conv-driver"));
        let saved = Target::pick(&state, "bot-e", "t-1", None, false);
        assert_eq!(saved.conversation.as_deref(), Some("conv-saved"));
        let fresh = Target::pick(&state, "bot-e", "t-1", Some("conv-driver"), true);
        assert_eq!((fresh.to, fresh.conversation), (To::Fresh, None));
    }
    const RUN: &str = "run:thread:t-1:ordinal:3";

    struct FakeT3 {
        url: String,
        up: Arc<AtomicBool>,
        truncated: Arc<AtomicBool>,
        just_settled: Arc<AtomicBool>,
        stuck_activity: Arc<AtomicBool>,
    }

    fn fake_t3() -> FakeT3 {
        fake_t3_with_request("user_input_request", None)
    }

    fn fake_t3_with_request(kind: &'static str, at: Option<i64>) -> FakeT3 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        let (up, truncated, just_settled) = (
            Arc::new(AtomicBool::new(true)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        );
        let stuck_activity = Arc::new(AtomicBool::new(false));
        let stuck = stuck_activity.clone();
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
                        stuck.load(Ordering::SeqCst),
                        kind,
                        at,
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
            stuck_activity,
        }
    }

    fn answer(
        request: &Value,
        truncated: bool,
        just_settled: bool,
        stuck: bool,
        kind: &str,
        at: Option<i64>,
    ) -> Value {
        let tool_text =
            |value: Value| json!({"content": [{"type": "text", "text": value.to_string()}]});
        let settled_at =
            format_iso(at.unwrap_or_else(|| now_ms() - if just_settled { 0 } else { 60_000 }));
        let params = &request["params"];
        let args = &params["arguments"];
        let thread = args["threadId"].as_str().unwrap_or_default();
        let report_thread = matches!(thread, "full-report" | "cut-report");
        if thread == "t-slow" {
            thread::sleep(Duration::from_secs(1));
        }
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
                "t3_thread_read"
                    if args["view"] == "activity"
                        && thread == "t-2"
                        && (args["beforePosition"].is_null() || stuck) =>
                {
                    tool_text(json!({
                        "hasMore":false,"earlierPosition":1,"items":[
                            {"position":1,"type":"user_input_request","itemId":"turn-item:other",
                             "status":"completed","text":"Wrong question"}
                        ]
                    }))
                }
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
                "t3_thread_read" if matches!(thread, "t-deleted" | ALERT_THREAD) => {
                    let failure = json!({"_tag": "OrchestratorMcpFailure", "code": "thread_not_found",
                        "message": format!("Thread {thread} is no longer available.")});
                    json!({"content": [{"type": "text", "text": failure.to_string()}], "isError": true})
                }
                name if name == "list_thread_pull_requests" || thread == "t-unreadable" => {
                    json!({"content": [{"type": "text", "text": "unavailable"}], "isError": true})
                }
                _ => {
                    let activity = args["view"] == "activity";
                    let item = if thread == "t-driven" && args["afterPosition"] == -1 {
                        json!({"position": 0, "type": "user_message", "text": "driver: driver/conv-t-settled"})
                    } else if activity {
                        json!({"position": 0, "type": kind, "status": "waiting", "itemId": "turn-item:runtime-request:runtime-request%3Aprovider%3Ar1", "text": "[{\"question\":\"A or B?\"}]", "updatedAt": settled_at})
                    } else {
                        json!({"type": "assistant_message", "runId": RUN, "text": "Two questions for the owner."})
                    };
                    tool_text(
                        json!({"hasMore": false, "thread": {"threadId": "t-1", "projectId": "p-1", "title": "Job", "status": "completed", "latestRunId": RUN, "activeRunId": null, "pendingRequestCount": 0, "pendingBackgroundTasks": [], "blockedOnThreadWait": false, "pullRequests": [], "runCount": 3, "settled": thread == "t-settled", "archived": thread == "t-archived"}, "recentRuns": [{"runId": RUN, "status": "completed", "completedAt": settled_at}], "items": [item]}),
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
        state.activity.begin_tick();
        reconcile_gap(mcp, &routes(), state, &mut HashMap::new(), now_ms()).unwrap();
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
    fn gap_requests_outlive_the_settled_run_window() {
        let updated = 1_700_000_000_000;
        let from = updated - 10_000;
        let routes = Routes {
            approval: Some("bot-approval".into()),
            ..routes()
        };
        let config = scratch("gap-requests");
        for (kind, expected, bot) in [
            ("user_input_request", WakeKind::Question, "bot-lead"),
            ("approval_request", WakeKind::Approval, "bot-approval"),
        ] {
            let t3 = fake_t3_with_request(kind, Some(updated));
            let mcp = Mcp::new(t3.url, "token".into());
            for age in [
                24 * HOUR_MS - 1,
                24 * HOUR_MS,
                24 * HOUR_MS + 1,
                25 * HOUR_MS,
            ] {
                let mut state = State::default();
                state.mark_gap(from);
                let now = updated + age;
                let read = |state: &mut State| {
                    reconcile_gap(&mcp, &routes, state, &mut HashMap::new(), now).unwrap();
                };
                t3.stuck_activity.store(true, Ordering::SeqCst);
                read(&mut state);
                assert_eq!(state.gap_from_ms, Some(from));
                state.save(&config.state_path, now).unwrap();
                let mut state = State::load(&config.state_path).unwrap();
                t3.stuck_activity.store(false, Ordering::SeqCst);
                read(&mut state);
                assert_eq!(state.gap_from_ms, None);
                let mut want = vec![];
                if age <= 24 * HOUR_MS {
                    want.push((WakeKind::Parked, "t-1", "bot-lead"));
                }
                want.push((expected, "t-2", bot));
                assert_eq!(queued(&state), want, "{kind} at age {age}");
            }
            let mut state = State::default();
            state.mark_gap(updated + 1);
            reconcile_gap(
                &mcp,
                &routes,
                &mut state,
                &mut HashMap::new(),
                updated + HOUR_MS,
            )
            .unwrap();
            assert_eq!(queued(&state), [(WakeKind::Parked, "t-1", "bot-lead")]);
        }
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn gap_request_receipts_survive_retention_only_until_the_gap_closes() {
        let config = scratch("gap-retention");
        let from = 1_700_000_000_000;
        let now = from + 9 * 24 * HOUR_MS;
        let mut state = State::default();
        state.mark_gap(from);
        for (id, request, sent) in [
            ("before", Some("old"), from - 1),
            ("stop", None, from),
            ("question", Some("q"), from),
            ("approval", Some("a"), from + 1),
        ] {
            state.add_wake(WakeRecord {
                send_id: id.into(),
                request_id: request.map(str::to_owned),
                sent_ms: sent,
                event_ms: sent,
                ..WakeRecord::default()
            });
        }
        state.save(&config.state_path, now).unwrap();
        let mut state = State::load(&config.state_path).unwrap();
        assert_eq!(state.wakes.len(), 2);
        assert!(state.already_sent("question") && state.already_sent("approval"));
        state.gap_from_ms = None;
        state.save(&config.state_path, now).unwrap();
        assert!(state.wakes.is_empty());
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn stalled_activity_keeps_the_gap_until_the_exact_question_can_be_recovered() {
        let t3 = fake_t3();
        let mcp = Mcp::new(t3.url, "token".into());
        let mut state = State::default();
        let mut attempts = HashMap::new();
        let since = now_ms() - 600_000;
        state.mark_gap(since);
        t3.stuck_activity.store(true, Ordering::SeqCst);
        for _ in 0..=MAX_ATTEMPTS {
            state.activity.begin_tick();
            reconcile_gap(&mcp, &routes(), &mut state, &mut attempts, now_ms()).unwrap();
            assert_eq!(state.gap_from_ms, Some(since));
            assert_eq!(queued(&state), [(WakeKind::Parked, "t-1", "bot-lead")]);
        }
        t3.stuck_activity.store(false, Ordering::SeqCst);
        reconcile_now(&mcp, &mut state);
        assert_eq!(state.gap_from_ms, None);
        assert_eq!(state.outbox.len(), 2);
        assert!(state.outbox[1].wake.text.contains("A or B?"));
        assert!(!state.outbox[1].wake.text.contains("Wrong question"));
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
                assert!(
                    handle(&mcp, &routes(), &mut state, &mut HashMap::new(), &event)
                        .unwrap()
                        .advance_cursor()
                );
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
        let mut fail = || {
            give_up_or_retry(&mut state, &mut attempts, "e-1", "t-1", "unreadable").advance_cursor()
        };
        assert!((0..10).any(|_| fail()));
    }

    fn scratch(label: &str) -> Config {
        let dir = env::temp_dir().join(format!("t3-wake-{label}-{}", std::process::id()));
        Config {
            config_dir: dir.clone(),
            state_path: dir.join("state.json"),
            heartbeat_path: dir.join("heartbeat"),
            url: String::new(),
            dry_run: false,
            once: true,
        }
    }

    fn pending(thread: &str, project: Option<&str>) -> Queued {
        // Old state has neither a project ID nor an attempt marker.
        let mut wake = json!({
            "kind":"Failed", "thread_id":thread, "run_id":RUN, "via":"Driver",
            "bot":"bot-driver", "conversation":"conv-old", "send_id":format!("stop-{thread}"), "text":"stop"
        });
        if let Some(id) = project {
            wake["project_id"] = json!(id);
        }
        serde_json::from_value(
            json!({"event_ms":now_ms()-store::BUNDLE_MS, "notice":false, "wake":wake}),
        )
        .unwrap()
    }

    #[test]
    fn restart_routes_before_grouping_and_only_freezes_the_batch_being_sent() {
        let config = scratch("batch");
        let routes = Routes {
            escalation: Some("bot-alert".into()),
            approval: Some("bot-approval".into()),
            ignore_projects: HashSet::from(["ignore".into()]),
            bots: HashMap::from([("driver".into(), "bot-driver".into())]),
            ..routes()
        };
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let mut state = State::default();
        for (thread, project) in [
            ("legacy", None),
            ("current", Some("other")),
            ("ignored", Some("ignore")),
        ] {
            state.queue(pending(thread, project));
        }
        let mut approval = pending("approval", Some("ignore"));
        approval.wake.kind = WakeKind::Approval;
        approval.wake.run_id = None;
        approval.wake.request_id = Some("request".into());
        state.queue(approval);
        let mut legacy_attempt = pending("attempted", None);
        legacy_attempt.attempts = 1;
        state.queue(legacy_attempt);
        let mut attempted = pending("one", Some("p-1"));
        attempted.sent_as = Some("stable-batch".into());
        let mut second = pending("two", Some("other"));
        second.sent_as = attempted.sent_as.clone();
        state.outbox.extend([attempted, second]);
        state.checkpoint(&config.state_path).unwrap();
        let mut state = State::load(&config.state_path).unwrap();
        let at_first = std::cell::OnceCell::new();
        let calls = std::cell::RefCell::new(Vec::new());
        flush_outbox(&config, &mcp, &routes, &mut state, |bot, task, id, _| {
            at_first.get_or_init(|| State::load(&config.state_path).unwrap());
            if id == "stable-batch" || id == "stop-attempted" {
                assert_eq!(task, Task::Existing("conv-old"));
            } else {
                assert!(matches!(task, Task::New { .. }));
            }
            calls.borrow_mut().push((bot.to_owned(), id.to_owned()));
            Ok("conv-new".into())
        });
        assert_eq!(
            calls.into_inner(),
            [
                ("bot-lead".into(), "stop-legacy".into()),
                ("bot-default".into(), "stop-current".into()),
                ("bot-approval".into(), "stop-approval".into()),
                ("bot-driver".into(), "stop-attempted".into()),
                ("bot-driver".into(), "stable-batch".into()),
            ]
        );
        assert_eq!(state.wakes.len(), 6);
        assert!(state.outbox.is_empty());
        let mut restart = at_first.into_inner().unwrap();
        let mut changed = routes;
        changed.projects.clear();
        changed.default = Some("bot-next".into());
        changed.fresh.push("bot-driver".into());
        flush_outbox(&config, &mcp, &changed, &mut restart, |bot, task, id, _| {
            assert_eq!(
                bot,
                match id {
                    "stop-legacy" => "bot-lead",
                    "stop-current" => "bot-next",
                    "stop-approval" => "bot-approval",
                    "stable-batch" | "stop-attempted" => {
                        assert_eq!(task, Task::Existing("conv-old"));
                        "bot-driver"
                    }
                    _ => panic!("changed send ID"),
                }
            );
            Ok("conv-new".into())
        });
        assert_eq!(restart.wakes.len(), 6);
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn held_work_uses_the_current_route_and_skips_ignored_projects() {
        let config = scratch("held-route");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        for project in [None, Some("p-1")] {
            for ignore in [false, true] {
                let mut routes = Routes {
                    escalation: Some("bot-alert".into()),
                    ..routes()
                };
                if ignore {
                    routes.ignore_projects.insert("p-1".into());
                }
                let mut state = State::default();
                let q = pending("t-1", project);
                state.hold(q.wake, q.event_ms);
                flush_held(&config, &mcp, &routes, &mut state);
                flush_outbox(&config, &mcp, &routes, &mut state, |bot, task, _, _| {
                    assert_eq!(bot, "bot-lead");
                    assert!(matches!(task, Task::New { .. }));
                    Ok("conv-lead".into())
                });
                assert_eq!(state.wakes.len(), usize::from(!ignore));
                assert!(state.held.is_empty() && state.outbox.is_empty());
            }
        }
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn paused_destination_after_restart_escalates_without_waiting_for_a_retry() {
        let config = scratch("pause");
        let routes = Routes {
            default: Some("bot-paused".into()),
            escalation: Some("bot-alert".into()),
            ..Routes::default()
        };
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let bots = Directory::fixture();
        let mut state = State::default();
        state.queue(pending("t-1", Some("p-1")));
        flush_outbox(&config, &mcp, &routes, &mut state, |bot, _, _, _| {
            assert_eq!(bot, "bot-paused");
            Ok("conv-lead".into())
        });
        state.checkpoint(&config.state_path).unwrap();
        let mut state = State::load(&config.state_path).unwrap();
        let sends = std::cell::Cell::new(0);
        for _ in 0..2 {
            follow_up(
                &config,
                &mcp,
                &routes,
                &mut state,
                &bots,
                |bot, task, id, text| {
                    assert_eq!(bot, "bot-alert");
                    assert!(matches!(task, Task::New { .. }));
                    assert_eq!(id, "stop-t-1-escalation");
                    assert!(text.contains("destination unavailable"));
                    assert!(text.contains("Preserve model and effort locks"));
                    sends.set(sends.get() + 1);
                    Ok("conv-alert".into())
                },
            );
        }
        assert_eq!(sends.get(), 1);
        assert_eq!(state.wakes[0].recovery.as_ref().unwrap().retries, 0);
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn an_unknown_project_or_removed_route_never_uses_the_old_destination() {
        let config = scratch("no-route");
        let t3 = fake_t3();
        t3.up.store(false, Ordering::SeqCst);
        let mcp = Mcp::new(t3.url, "token".into());
        let routes = Routes {
            escalation: Some("bot-alert".into()),
            ..Routes::default()
        };
        let mut state = State::default();
        state.queue(pending("unknown", None));
        state.queue(pending("removed", Some("p-1")));
        let mut approval = pending("approval", None);
        approval.wake.kind = WakeKind::Approval;
        state.queue(approval);
        flush_outbox(&config, &mcp, &routes, &mut state, |_, _, _, _| {
            panic!("stale delivery")
        });
        state.checkpoint(&config.state_path).unwrap();
        let saved = State::load(&config.state_path).unwrap();
        assert_eq!(saved.wakes.len(), 3);
        assert!(
            saved
                .wakes
                .iter()
                .all(|w| matches!(w.recovery.as_ref().unwrap().phase, Phase::Unresolved(_)))
        );
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn failed_and_cap_recover_once_per_boundary_even_after_restart() {
        let config = scratch("recover");
        let routes = Routes {
            escalation: Some("bot-alert".into()),
            ..routes()
        };
        let bots = Directory::fixture();
        let mcp = Mcp::new(fake_t3().url, "token".into());
        for (project, notice, exclude) in [
            (None, false, false),
            (None, true, true),
            (Some("other"), false, true),
            (Some("other"), true, false),
        ] {
            let mut routes = routes.clone();
            routes.projects.clear();
            if exclude {
                routes.ignore_projects.insert("ignore".into());
            }
            let mut queued = pending("t-1", project);
            if project.is_some() {
                queued.wake.via = Some(if notice { Via::Lead } else { Via::Default });
                queued.wake.conversation = None;
            }
            queued.notice = notice;
            let mut state = State::default();
            state.queue(queued);
            state.checkpoint(&config.state_path).unwrap();
            let mut state = State::load(&config.state_path).unwrap();
            flush_outbox(&config, &mcp, &routes, &mut state, |bot, task, _, _| {
                assert_eq!(bot, "bot-default");
                assert!(matches!(task, Task::New { .. }));
                Ok("conv".into())
            });
            assert_eq!(state.wakes[0].kind, if notice { "cap" } else { "failed" });
            let r = state.wakes[0].recovery.as_ref().unwrap();
            assert_eq!(r.project_id, project.unwrap_or("p-1"));
            assert!(r.conversation.is_none());
            let ids = std::cell::RefCell::new(Vec::new());
            let send = |bot: &str, task: Task, id: &str, text: &str| {
                assert_ne!(task, Task::Existing("conv-old"));
                assert!(text.contains("Preserve model and effort locks"));
                ids.borrow_mut().push((bot.to_owned(), id.to_owned()));
                Ok("conv".into())
            };
            for (step, bot) in ["bot-default", "bot-default", "bot-alert"]
                .into_iter()
                .enumerate()
            {
                let r = state.wakes[0].recovery.as_mut().unwrap();
                assert_eq!(r.due(r.next_ms - 1, false), None);
                assert!(r.due(r.next_ms, false).is_some());
                assert!(matches!(r.due(0, true), Some(Phase::Escalate(_))));
                r.next_ms = now_ms();
                let before = now_ms();
                follow_up(&config, &mcp, &routes, &mut state, &bots, send);
                if step < 2 {
                    let next = state.wakes[0].recovery.as_ref().unwrap().next_ms;
                    assert!((before + FOLLOWUP_MS..=now_ms() + FOLLOWUP_MS).contains(&next));
                }
                assert_eq!(ids.borrow().len(), step + 1);
                assert_eq!(ids.borrow()[step].0, bot);
                // Simulate a crash after the CLI accepted the message, before saving its result.
                let mut replay = State::load(&config.state_path).unwrap();
                follow_up(&config, &mcp, &routes, &mut replay, &bots, |_, _, id, _| {
                    assert_eq!(id, ids.borrow()[step].1);
                    Ok("conv".into())
                });
                state.save(&config.state_path, now_ms()).unwrap();
                state = State::load(&config.state_path).unwrap();
                follow_up(&config, &mcp, &routes, &mut state, &bots, send);
                assert_eq!(ids.borrow().len(), step + 1);
            }
            assert_eq!(
                ids.into_inner()
                    .into_iter()
                    .map(|(_, id)| id)
                    .collect::<HashSet<_>>()
                    .len(),
                3
            );
            assert_eq!(state.wakes.len(), 1);
            let r = state.wakes[0].recovery.as_ref().unwrap();
            assert_eq!(r.retries, 2);
            assert_eq!(r.due(r.next_ms + FOLLOWUP_MS, true), None);
        }
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn a_refused_escalation_is_durable_and_never_uses_the_approval_route() {
        let config = scratch("unresolved");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let routes = Routes {
            escalation: Some("bot-alert".into()),
            approval: Some("bot-approval".into()),
            ..routes()
        };
        let mut state = State::default();
        let mut event = settled("stop", "t-1", 3);
        event.occurred_at_ms = now_ms() - store::BUNDLE_MS;
        event.kind = EventKind::RunSettled {
            run_id: RUN.into(),
            outcome: Outcome::Failed,
        };
        assert_eq!(
            handle(&mcp, &routes, &mut state, &mut HashMap::new(), &event).unwrap(),
            StopOutcome::Queued
        );
        flush_outbox(&config, &mcp, &routes, &mut state, |bot, _, _, _| {
            assert_eq!(bot, "bot-default");
            Err("openmausbot exited exit status: 5: not allowed".into())
        });
        let bots = Directory::fixture();
        let called = std::cell::Cell::new(false);
        follow_up(&config, &mcp, &routes, &mut state, &bots, |bot, _, _, _| {
            assert_eq!(bot, "bot-alert");
            assert!(!called.replace(true));
            Err("openmausbot exited exit status: 5: not allowed".into())
        });
        assert!(called.get());
        state
            .save(&config.state_path, now_ms() + 10 * 86_400_000)
            .unwrap();
        let mut state = State::load(&config.state_path).unwrap();
        assert!(matches!(
            state.wakes[0].recovery.as_ref().unwrap().phase,
            Phase::Unresolved(_)
        ));
        follow_up(&config, &mcp, &routes, &mut state, &bots, |_, _, _, _| {
            panic!("terminal")
        });
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    const UNREACHABLE: &str = "openmausbot exited exit status: 5: cannot reach OpenMausBot";

    /// OpenMausBot as t3-wake sees it: a repeated send ID returns the conversation it opened before.
    #[derive(Default)]
    struct FakeServer {
        /// The answers to the next sends that get lost. `true` when the message itself arrived.
        lost: std::cell::RefCell<Vec<bool>>,
        calls: std::cell::RefCell<Vec<(String, String)>>,
        opened: std::cell::RefCell<Vec<String>>,
    }

    impl FakeServer {
        fn losing(arrived: &[bool]) -> Self {
            let lost = arrived.iter().rev().copied().collect();
            Self {
                lost: std::cell::RefCell::new(lost),
                ..Self::default()
            }
        }

        fn send(&self, bot: &str, task: Task, id: &str, text: &str) -> Result<String, String> {
            let call = (format!("{bot} {id}"), format!("{task:?} {text}"));
            self.calls.borrow_mut().push(call);
            let lost = self.lost.borrow_mut().pop();
            if lost == Some(false) {
                return Err(UNREACHABLE.into());
            }
            let mut opened = self.opened.borrow_mut();
            let conversation = match task {
                Task::Existing(id) => id.to_owned(),
                Task::New { .. } => format!("conv-{id}"),
            };
            if !opened.contains(&conversation) {
                opened.push(conversation.clone());
            }
            match lost {
                Some(_) => Err("openmausbot timed out after 60s".into()),
                None => Ok(conversation),
            }
        }

        fn sent_to(&self) -> Vec<String> {
            let calls = self.calls.borrow();
            calls.iter().map(|(to, _)| to.clone()).collect()
        }
    }

    /// A restart from the state on disk, once every wait before a retry is over.
    fn restarted_later(config: &Config, state: &mut State) -> State {
        fn end_waits(value: &mut Value) {
            match value {
                Value::Object(fields) => {
                    for (name, value) in fields {
                        if matches!(name.as_str(), "retry_ms" | "send_after_ms") {
                            *value = json!(0);
                        }
                        end_waits(value);
                    }
                }
                Value::Array(items) => items.iter_mut().for_each(end_waits),
                _ => {}
            }
        }
        state.save(&config.state_path, now_ms()).unwrap();
        let mut saved =
            serde_json::from_str(&fs::read_to_string(&config.state_path).unwrap()).unwrap();
        end_waits(&mut saved);
        fs::write(&config.state_path, saved.to_string()).unwrap();
        State::load(&config.state_path).unwrap()
    }

    fn escalating() -> Routes {
        Routes {
            escalation: Some("bot-alert".into()),
            ..routes()
        }
    }

    fn stop(thread: &str, kind: WakeKind) -> Queued {
        let mut queued = pending(thread, Some("p-1"));
        queued.wake.via = Some(Via::Lead);
        queued.wake.bot = "bot-lead".into();
        queued.wake.conversation = None;
        queued.wake.kind = kind;
        queued
    }

    #[test]
    fn an_unanswered_first_send_is_repeated_across_restarts_into_one_conversation() {
        let config = scratch("unanswered-first");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let bots = Directory::fixture();
        for routes in [routes(), escalating()] {
            for arrived in [[false, false], [false, true], [true, true]] {
                let server = FakeServer::losing(&arrived);
                let send =
                    |bot: &str, task: Task, id: &str, text: &str| server.send(bot, task, id, text);
                let mut state = State::default();
                state.queue(stop("t-1", WakeKind::Failed));
                for _ in 0..4 {
                    flush_outbox(&config, &mcp, &routes, &mut state, send);
                    follow_up(&config, &mcp, &routes, &mut state, &bots, send);
                    state = restarted_later(&config, &mut state);
                }
                assert_eq!(server.sent_to(), ["bot-lead stop-t-1"; 3], "{arrived:?}");
                let calls = server.calls.borrow();
                assert!(calls.iter().all(|call| *call == calls[0]), "{calls:?}");
                assert_eq!(*server.opened.borrow(), ["conv-stop-t-1"]);
                assert_eq!(conversations(&state), ["conv-stop-t-1"]);
                assert!(state.outbox.is_empty());
                assert_eq!(state.wakes.len(), 1);
                assert!(!state.wakes[0].undelivered);
            }
        }
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn an_unanswered_reminder_or_escalation_is_repeated_across_restarts_into_one_conversation() {
        let config = scratch("unanswered-recovery");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let bots = Directory::fixture();
        for (phase, retries, to) in [
            (Phase::Waiting, 0, "bot-lead stop-t-1-retry-1"),
            (Phase::Waiting, 2, "bot-alert stop-t-1-escalation"),
            (
                Phase::Escalate("delivery failed".into()),
                0,
                "bot-alert stop-t-1-escalation",
            ),
        ] {
            let server = FakeServer::losing(&[false, true]);
            let mut wake = record(&stop("t-1", WakeKind::Failed), now_ms(), Some(phase));
            let recovery = wake.recovery.as_mut().unwrap();
            recovery.retries = retries;
            recovery.next_ms = now_ms();
            let mut state = State::default();
            state.add_wake(wake);
            for _ in 0..4 {
                follow_up(
                    &config,
                    &mcp,
                    &escalating(),
                    &mut state,
                    &bots,
                    |bot, task, id, text| server.send(bot, task, id, text),
                );
                state = restarted_later(&config, &mut state);
            }
            assert_eq!(server.sent_to(), [to; 3]);
            let calls = server.calls.borrow();
            assert!(calls.iter().all(|call| *call == calls[0]), "{calls:?}");
            assert_eq!(server.opened.borrow().len(), 1);
            let recovery = state.wakes[0].recovery.as_ref().unwrap();
            if to.starts_with("bot-alert") {
                assert_eq!(recovery.phase, Phase::Escalated("bot-alert".into()));
            } else {
                assert_eq!((&recovery.phase, recovery.retries), (&Phase::Waiting, 1));
            }
        }
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn an_unanswered_message_is_dropped_once_its_stop_no_longer_stands() {
        let config = scratch("unanswered-stale");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let bots = Directory::fixture();
        let mut newer_run = stop("t-1", WakeKind::Parked);
        newer_run.wake.run_id = Some("run:thread:t-1:ordinal:2".into());
        let mut answered = stop("t-1", WakeKind::Question);
        answered.wake.run_id = None;
        answered.wake.request_id = Some("r-1".into());
        let mut settled_answered = answered.clone();
        settled_answered.wake.thread_id = "t-settled".into();
        for (case, queued, tries) in [
            ("standing", stop("t-1", WakeKind::Parked), 2),
            ("newer run", newer_run, 1),
            ("settled", stop("t-settled", WakeKind::Parked), 2),
            ("settled and answered", settled_answered, 1),
            ("archived", stop("t-archived", WakeKind::Parked), 1),
            ("answered", answered, 1),
        ] {
            let server = FakeServer::losing(&[false]);
            let send =
                |bot: &str, task: Task, id: &str, text: &str| server.send(bot, task, id, text);
            let mut state = State::default();
            let send_id = queued.wake.send_id.clone();
            state.queue(queued);
            for _ in 0..3 {
                flush_outbox(&config, &mcp, &escalating(), &mut state, send);
                follow_up(&config, &mcp, &escalating(), &mut state, &bots, send);
                state = restarted_later(&config, &mut state);
            }
            let want = vec![format!("bot-lead {send_id}"); tries];
            assert_eq!(server.sent_to(), want, "{case}");
            assert!(state.outbox.is_empty(), "{case}");
            assert!(state.already_sent(&send_id), "{case}: a replay wakes again");
        }
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn a_refused_send_still_escalates_even_after_a_long_outage() {
        let config = scratch("refused");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let bots = Directory::fixture();
        for refusal in [
            "openmausbot exited exit status: 5: not allowed",
            "openmausbot exited exit status: 2: no bot or room named",
            "destination unavailable",
        ] {
            for outage in [false, true] {
                let calls = std::cell::RefCell::new(Vec::new());
                let send = |bot: &str, _: Task, id: &str, _: &str| {
                    calls.borrow_mut().push(format!("{bot} {id}"));
                    match (bot, calls.borrow().len()) {
                        ("bot-alert", _) => Ok("conv-alert".into()),
                        (_, 1) if outage => Err(UNREACHABLE.into()),
                        _ => Err(refusal.into()),
                    }
                };
                let mut queued = stop("t-1", WakeKind::Parked);
                if outage {
                    queued.event_ms -= MAX_OVERDUE_MS;
                }
                let mut state = State::default();
                state.queue(queued);
                for _ in 0..3 {
                    flush_outbox(&config, &mcp, &escalating(), &mut state, send);
                    follow_up(&config, &mcp, &escalating(), &mut state, &bots, send);
                    state = restarted_later(&config, &mut state);
                }
                let mut want = vec!["bot-lead stop-t-1"; 1 + usize::from(outage)];
                want.push("bot-alert stop-t-1-escalation");
                assert_eq!(*calls.borrow(), want, "{refusal}");
            }
        }
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn three_messages_without_an_answer_in_a_row_pause_the_rest_for_a_minute() {
        let config = scratch("unanswered-pause");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let bots = Directory::fixture();
        let server = FakeServer::losing(&[false; 4]);
        let send = |bot: &str, task: Task, id: &str, text: &str| server.send(bot, task, id, text);
        let mut state = State::default();
        for thread in ["one", "two", "three", "four", "five"] {
            state.queue(stop(thread, WakeKind::Failed));
        }
        let mut reminder = record(&stop("t-1", WakeKind::Failed), now_ms(), None);
        reminder.recovery.as_mut().unwrap().next_ms = now_ms() + 30_000;
        state.add_wake(reminder);
        for _ in 0..2 {
            flush_outbox(&config, &mcp, &escalating(), &mut state, send);
            follow_up(&config, &mcp, &escalating(), &mut state, &bots, send);
            assert_eq!(
                server.sent_to(),
                [
                    "bot-lead stop-one",
                    "bot-lead stop-two",
                    "bot-lead stop-three"
                ]
            );
            assert!(state.next_due_in(now_ms()).unwrap() > 50_000);
        }
        // Until something is answered, one try is enough to pause again.
        let mut state = restarted_later(&config, &mut state);
        flush_outbox(&config, &mcp, &escalating(), &mut state, send);
        assert_eq!(server.sent_to()[3..], ["bot-lead stop-four"]);
        assert!(state.next_due_in(now_ms()).unwrap() > 50_000);
        // The next pass starts with the message that has not been tried yet.
        let mut state = restarted_later(&config, &mut state);
        flush_outbox(&config, &mcp, &escalating(), &mut state, send);
        assert_eq!(
            server.sent_to()[4..],
            [
                "bot-lead stop-five",
                "bot-lead stop-one",
                "bot-lead stop-two",
                "bot-lead stop-three",
                "bot-lead stop-four"
            ]
        );
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn a_refused_wake_escalates_even_when_t3_settled_its_thread() {
        let config = scratch("refused-settled");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let bots = Directory::fixture();
        for (thread, told) in [("t-settled", true), ("t-archived", false)] {
            let calls = std::cell::RefCell::new(Vec::new());
            let send = |bot: &str, _: Task, id: &str, _: &str| {
                calls.borrow_mut().push(format!("{bot} {id}"));
                match bot {
                    "bot-alert" => Ok("conv-alert".into()),
                    _ => Err("openmausbot exited exit status: 5: not allowed".into()),
                }
            };
            let mut state = State::default();
            state.queue(stop(thread, WakeKind::Parked));
            flush_outbox(&config, &mcp, &escalating(), &mut state, send);
            follow_up(&config, &mcp, &escalating(), &mut state, &bots, send);
            let mut want = vec![format!("bot-lead stop-{thread}")];
            want.extend(told.then(|| format!("bot-alert stop-{thread}-escalation")));
            assert_eq!(*calls.borrow(), want);
        }
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn a_delivered_wake_needs_no_reminder_once_its_thread_is_settled() {
        let config = scratch("delivered-settled");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let mut wake = record(&stop("t-settled", WakeKind::Failed), now_ms(), None);
        wake.recovery.as_mut().unwrap().next_ms = now_ms();
        let mut state = State::default();
        state.add_wake(wake);
        follow_up(
            &config,
            &mcp,
            &escalating(),
            &mut state,
            &Directory::fixture(),
            |_, _, _, _| panic!("a reminder for a settled thread"),
        );
        assert_eq!(state.wakes[0].acted, Some(true));
    }

    /// Everything one tick sends, with the feed's three streams.
    fn tick(
        config: &Config,
        mcp: &Mcp,
        state: &mut State,
        send: impl Fn(&str, Task, &str, &str) -> Result<String, String> + Copy,
    ) {
        let bots = Directory::fixture();
        for _ in 0..=STREAMS.len() {
            send_due(config, mcp, &escalating(), state, &bots, send);
        }
        follow_up(config, mcp, &escalating(), state, &bots, send);
        let wait = state.next_due_in(now_ms()).unwrap_or(i64::MAX);
        clock::skip_ms(wait.clamp(5_000, 30_000));
    }

    #[test]
    fn one_unanswered_send_in_five_never_grows_the_queue() {
        let config = scratch("steady-loss");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        for seed in 1..=3_u64 {
            let random = std::cell::Cell::new(seed);
            let send = |_: &str, _: Task, id: &str, _: &str| {
                let next = random
                    .get()
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1);
                random.set(next);
                if (next >> 33) % 5 == 0 {
                    clock::skip_ms(60_000);
                    return Err("openmausbot timed out after 60s".into());
                }
                clock::skip_ms(1_500);
                Ok(format!("conv-{id}"))
            };
            let mut state = State::default();
            let started = now_ms();
            let (mut stops, mut most) = (0, 0);
            while now_ms() - started < 95 * 60_000 {
                // 2.6 stops a minute.
                while started + stops * 23_000 <= now_ms() {
                    let mut queued = stop(&format!("t-{stops}"), WakeKind::Parked);
                    queued.event_ms = started + stops * 23_000;
                    state.queue(queued);
                    stops += 1;
                }
                tick(&config, &mcp, &mut state, send);
                most = most.max(state.outbox.len());
            }
            println!(
                "seed {seed}: at most {most} waited, {} left",
                state.outbox.len()
            );
            assert!(stops > 240 && most <= 25, "{most} of {stops} stops waited");
        }
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn one_message_that_never_gets_an_answer_holds_up_no_other() {
        let config = scratch("one-dead");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let tries = std::cell::Cell::new(0);
        let send = |_: &str, _: Task, id: &str, _: &str| {
            if id == "stop-dead" {
                tries.set(tries.get() + 1);
                return Err(UNREACHABLE.into());
            }
            Ok(format!("conv-{id}"))
        };
        let mut state = State::default();
        state.queue(stop("dead", WakeKind::Parked));
        for n in 1..=6 {
            while tries.get() < n {
                tick(&config, &mcp, &mut state, send);
            }
            let id = format!("next-{n}");
            state.queue(stop(&id, WakeKind::Parked));
            tick(&config, &mcp, &mut state, send);
            assert!(
                state.wakes.iter().any(|w| w.thread_id == id),
                "a wake waited after try {n} of another one"
            );
        }
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn an_escalation_does_not_wait_behind_a_busy_queue() {
        let config = scratch("busy-escalation");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let escalated = std::cell::Cell::new(None);
        let send = |bot: &str, _: Task, id: &str, _: &str| {
            clock::skip_ms(25_000);
            if bot == "bot-alert" {
                escalated.set(Some(now_ms()));
            }
            match id {
                "stop-refused" => Err("openmausbot exited exit status: 5: not allowed".into()),
                _ => Ok(format!("conv-{id}")),
            }
        };
        let mut state = State::default();
        state.queue(stop("refused", WakeKind::Parked));
        for n in 0..40 {
            state.queue(stop(&format!("t-{n}"), WakeKind::Parked));
        }
        let started = now_ms();
        while escalated.get().is_none() {
            tick(&config, &mcp, &mut state, send);
        }
        let waited = (escalated.get().unwrap() - started) / 1_000;
        assert!(waited < 180, "the escalation waited {waited}s");
        while !state.outbox.is_empty() {
            tick(&config, &mcp, &mut state, send);
        }
        assert_eq!(state.wakes.iter().filter(|w| !w.undelivered).count(), 40);
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn escalations_and_queued_wakes_all_arrive_after_a_five_hour_outage() {
        let config = scratch("long-outage");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let down = std::cell::Cell::new(true);
        let server = FakeServer::default();
        let send = |bot: &str, task: Task, id: &str, text: &str| {
            if down.get() {
                clock::skip_ms(60_000);
                return Err("openmausbot timed out after 60s".into());
            }
            server.send(bot, task, id, text)
        };
        let mut state = State::default();
        for n in 0..8 {
            let refused = stop(&format!("refused-{n}"), WakeKind::Parked);
            let phase = Phase::Escalate("delivery failed".into());
            state.add_wake(record(&refused, now_ms(), Some(phase)));
            state.queue(stop(&format!("queued-{n}"), WakeKind::Parked));
        }
        let started = now_ms();
        while now_ms() - started < 5 * HOUR_MS {
            tick(&config, &mcp, &mut state, send);
        }
        down.set(false);
        for _ in 0..60 {
            tick(&config, &mcp, &mut state, send);
        }
        let mut sent = server.sent_to();
        sent.sort();
        let mut want: Vec<String> = (0..8)
            .flat_map(|n| {
                [
                    format!("bot-alert stop-refused-{n}-escalation"),
                    format!("bot-lead stop-queued-{n}"),
                ]
            })
            .collect();
        want.sort();
        assert_eq!(sent, want);
        assert!(state.outbox.is_empty());
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn escalations_that_never_get_an_answer_do_not_take_every_try() {
        let config = scratch("dead-escalations");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let delivered = std::cell::Cell::new(false);
        let send = |bot: &str, _: Task, _: &str, _: &str| {
            if bot == "bot-alert" {
                clock::skip_ms(60_000);
                return Err("openmausbot timed out after 60s".into());
            }
            delivered.set(true);
            Ok("conv".into())
        };
        let mut state = State::default();
        for n in 0..8 {
            let refused = stop(&format!("refused-{n}"), WakeKind::Parked);
            let phase = Phase::Escalate("delivery failed".into());
            state.add_wake(record(&refused, now_ms(), Some(phase)));
        }
        let started = now_ms();
        while now_ms() - started < HOUR_MS / 2 {
            tick(&config, &mcp, &mut state, send);
        }
        state.queue(stop("t-1", WakeKind::Parked));
        let queued = now_ms();
        while !delivered.get() && now_ms() - queued < HOUR_MS {
            tick(&config, &mcp, &mut state, send);
        }
        let waited = (now_ms() - queued) / 1_000;
        assert!(waited < 400, "the wake waited {waited}s");
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn a_wake_in_the_same_pass_waits_for_the_conversation_an_unanswered_one_may_have_opened() {
        let config = scratch("same-pass-order");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let server = FakeServer::losing(&[true]);
        let send = |bot: &str, task: Task, id: &str, text: &str| server.send(bot, task, id, text);
        // An approval never shares a message with a stop, so the pair is two sends.
        let mut approval = stop("t-1", WakeKind::Approval);
        approval.wake.send_id = "approval".into();
        approval.wake.request_id = Some("r-1".into());
        approval.wake.run_id = None;
        let routes = Routes {
            approval: Some("bot-lead".into()),
            ..escalating()
        };
        let mut state = State::default();
        state.queue(stop("t-1", WakeKind::Failed));
        state.queue(approval);
        flush_outbox(&config, &mcp, &routes, &mut state, send);
        assert_eq!(server.sent_to(), ["bot-lead stop-t-1"]);
        let mut state = restarted_later(&config, &mut state);
        flush_outbox(&config, &mcp, &routes, &mut state, send);
        flush_outbox(&config, &mcp, &routes, &mut state, send);
        assert_eq!(
            server.sent_to()[1..],
            ["bot-lead stop-t-1", "bot-lead approval"]
        );
        assert_eq!(*server.opened.borrow(), ["conv-stop-t-1"]);
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    /// A delivered wake whose reminder or escalation is due.
    fn recovering(thread: &str, retries: u8, phase: Phase) -> WakeRecord {
        let mut wake = record(&stop(thread, WakeKind::Failed), now_ms(), None);
        let recovery = wake.recovery.as_mut().unwrap();
        recovery.retries = retries;
        recovery.phase = phase;
        recovery.next_ms = now_ms();
        wake
    }

    #[test]
    fn an_unanswered_reminder_or_escalation_is_repeated_even_when_t3_settled_its_thread() {
        let config = scratch("follow-up-settled");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let bots = Directory::fixture();
        for (retries, to) in [
            (0, "bot-lead stop-t-1-retry-1"),
            (2, "bot-alert stop-t-1-escalation"),
        ] {
            for (case, tries) in [
                ("settled", 2),
                ("settled after a crash", 2),
                ("archived", 1),
                ("newer run", 1),
                ("answered", 1),
            ] {
                let server = FakeServer::losing(&[false]);
                let send =
                    |bot: &str, task: Task, id: &str, text: &str| server.send(bot, task, id, text);
                let mut state = State::default();
                state.add_wake(recovering("t-1", retries, Phase::Waiting));
                follow_up(&config, &mcp, &escalating(), &mut state, &bots, send);
                let mut state = restarted_later(&config, &mut state);
                let wake = &mut state.wakes[0];
                wake.thread_id = if case == "archived" {
                    "t-archived".into()
                } else {
                    "t-settled".into()
                };
                match case {
                    "settled after a crash" => {
                        let recovery = wake.recovery.as_mut().unwrap();
                        recovery.attempt.as_mut().unwrap().unanswered = 0;
                    }
                    "newer run" => wake.run_ordinal = Some(2),
                    "answered" => wake.request_id = Some("r-1".into()),
                    _ => {}
                }
                follow_up(&config, &mcp, &escalating(), &mut state, &bots, send);
                follow_up(&config, &mcp, &escalating(), &mut state, &bots, send);
                assert_eq!(server.sent_to(), vec![to; tries], "{case}");
                let calls = server.calls.borrow();
                let same = |text: &str| text.replace("t-settled", "t-1");
                assert!(calls.iter().all(|c| same(&c.1) == calls[0].1), "{calls:?}");
                let ended = state.wakes[0].acted == Some(true);
                assert_eq!(ended, tries == 1, "{case}");
            }
        }
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn an_escalation_after_a_slow_refused_reminder_waits_for_the_next_pass_and_still_goes_out() {
        let config = scratch("slow-refusal");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let bots = Directory::fixture();
        let calls = std::cell::RefCell::new(Vec::new());
        let send = |bot: &str, _: Task, id: &str, _: &str| {
            clock::skip_ms(61_000);
            calls.borrow_mut().push(format!("{bot} {id}"));
            match bot {
                "bot-alert" => Ok("conv-alert".into()),
                _ => Err("openmausbot exited exit status: 5: not allowed".into()),
            }
        };
        let mut state = State::default();
        state.add_wake(recovering("t-1", 0, Phase::Waiting));
        follow_up(&config, &mcp, &escalating(), &mut state, &bots, send);
        assert_eq!(*calls.borrow(), ["bot-lead stop-t-1-retry-1"]);
        let mut state = restarted_later(&config, &mut state);
        state.wakes[0].thread_id = "t-settled".into();
        follow_up(&config, &mcp, &escalating(), &mut state, &bots, send);
        assert_eq!(calls.borrow()[1..], ["bot-alert stop-t-1-escalation"]);
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn a_slow_read_does_not_let_a_send_start_after_the_minute() {
        let config = scratch("slow-read");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let bots = Directory::fixture();
        let calls = std::cell::RefCell::new(Vec::new());
        let send = |_: &str, _: Task, id: &str, _: &str| {
            clock::skip_ms(59_500);
            calls.borrow_mut().push(id.to_owned());
            Ok(format!("conv-{id}"))
        };
        // Reading t-slow takes the second that was left.
        let mut state = State::default();
        for thread in ["t-1", "t-slow"] {
            state.queue(stop(thread, WakeKind::Parked));
        }
        flush_outbox(&config, &mcp, &escalating(), &mut state, send);
        assert_eq!(*calls.borrow(), ["stop-t-1"]);
        assert_eq!(
            state.outbox[0].sent_as, None,
            "it may still take a new route"
        );
        flush_outbox(&config, &mcp, &escalating(), &mut state, send);
        assert_eq!(calls.take(), ["stop-t-1", "stop-t-slow"]);

        let mut state = State::default();
        for thread in ["t-1", "t-slow"] {
            state.add_wake(recovering(thread, 0, Phase::Waiting));
        }
        follow_up(&config, &mcp, &escalating(), &mut state, &bots, send);
        assert_eq!(*calls.borrow(), ["stop-t-1-retry-1"]);
        follow_up(&config, &mcp, &escalating(), &mut state, &bots, send);
        assert_eq!(calls.take(), ["stop-t-1-retry-1", "stop-t-slow-retry-1"]);
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn the_follow_up_that_is_due_the_longest_goes_first() {
        let config = scratch("follow-up-order");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let bots = Directory::fixture();
        let server = FakeServer::default();
        let mut state = State::default();
        let mut add = |thread: &str, due: i64, repeat: bool| {
            let mut wake = recovering(thread, 0, Phase::Waiting);
            let recovery = wake.recovery.as_mut().unwrap();
            recovery.next_ms = now_ms() - due * 60_000;
            if repeat {
                recovery.next_ms -= HOUR_MS;
                recovery.attempt = Some(Attempt {
                    target: Target::pick(&State::default(), "bot-lead", thread, None, false),
                    unanswered: 1,
                    retry_ms: now_ms() - due * 60_000,
                });
            }
            state.add_wake(wake);
        };
        add("new", 1, false);
        add("repeat", 9, true);
        add("old", 20, false);
        // Refused five minutes ago. Its next_ms is still in the future.
        let refused = stop("refused", WakeKind::Parked);
        let phase = Phase::Escalate("delivery failed".into());
        state.add_wake(record(&refused, now_ms() - 5 * 60_000, Some(phase)));
        let send = |bot: &str, task: Task, id: &str, text: &str| server.send(bot, task, id, text);
        follow_up(&config, &mcp, &escalating(), &mut state, &bots, send);
        assert_eq!(
            server.sent_to(),
            [
                "bot-lead stop-old-retry-1",
                "bot-lead stop-repeat-retry-1",
                "bot-alert stop-refused-escalation",
                "bot-lead stop-new-retry-1"
            ]
        );
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn an_unanswered_auth_alert_keeps_its_bot_when_the_route_changes_unless_that_bot_refuses() {
        let config = scratch("auth-route");
        let changed = Routes {
            default: Some("bot-next".into()),
            ..routes()
        };
        for (refused, want) in [
            (false, vec!["bot-default", "bot-default"]),
            (true, vec!["bot-default", "bot-default", "bot-next"]),
        ] {
            let bots = std::cell::RefCell::new(Vec::new());
            let send = |bot: &str, _: Task, _: &str, _: &str| {
                bots.borrow_mut().push(bot.to_owned());
                match bots.borrow().len() {
                    1 => Err(UNREACHABLE.into()),
                    2 if refused => Err("openmausbot exited exit status: 7: no such bot".into()),
                    _ => Ok("conv-alert".into()),
                }
            };
            let mut state = State::default();
            alert_auth(&config, &routes(), &mut state, send);
            for _ in 0..3 {
                state = restarted_later(&config, &mut state);
                alert_auth(&config, &changed, &mut state, send);
            }
            assert_eq!(*bots.borrow(), want);
            assert_eq!(state.failed_auth_alert, None);
        }
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn a_later_wake_waits_for_the_conversation_an_unanswered_one_may_have_opened() {
        let config = scratch("unanswered-order");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let server = FakeServer::losing(&[true, true]);
        let send = |bot: &str, task: Task, id: &str, text: &str| server.send(bot, task, id, text);
        let mut state = State::default();
        state.queue(stop("t-1", WakeKind::Failed));
        flush_outbox(&config, &mcp, &escalating(), &mut state, send);
        let mut later = stop("t-1", WakeKind::Failed);
        later.wake.send_id = "stop-later".into();
        state.outbox.insert(0, later);
        for _ in 0..3 {
            state = restarted_later(&config, &mut state);
            flush_outbox(&config, &mcp, &escalating(), &mut state, send);
        }
        assert_eq!(
            server.sent_to(),
            [
                "bot-lead stop-t-1",
                "bot-lead stop-t-1",
                "bot-lead stop-t-1",
                "bot-lead stop-later"
            ]
        );
        assert_eq!(*server.opened.borrow(), ["conv-stop-t-1"]);
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn an_unanswered_auth_alert_is_repeated_the_same_day_with_the_same_id() {
        let config = scratch("unanswered-auth");
        let server = FakeServer::losing(&[false, true]);
        let mut state = State::default();
        for _ in 0..4 {
            for _ in 0..2 {
                alert_auth(&config, &routes(), &mut state, |bot, task, id, text| {
                    server.send(bot, task, id, text)
                });
            }
            state = restarted_later(&config, &mut state);
        }
        let calls = server.calls.borrow();
        assert_eq!(calls.len(), 3);
        assert!(calls.iter().all(|call| *call == calls[0]), "{calls:?}");
        assert_eq!(server.opened.borrow().len(), 1);
        assert_eq!(state.failed_auth_alert, None);
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn an_unanswered_wake_in_a_state_file_from_before_the_streak_was_counted_is_repeated_as_it_was()
    {
        let config = scratch("old-unanswered");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let waited = now_ms() - 1_000;
        // As written by 7373ed58 after one unanswered send.
        let old = json!({"cursors": {}, "wakes": [], "last_logged_day": null, "last_auth_alert_day": null,
            "failed_auth_alert": null, "counts": {}, "held": [], "conversations": [], "watches": {},
            "outbox": [{"wake": {"project_id": "p-1", "bot": "bot-lead", "via": "Lead", "kind": "Parked",
                    "thread_id": "t-1", "run_id": RUN, "request_id": null, "send_id": "stop-old",
                    "text": "old text", "conversation": null},
                "event_ms": waited, "notice": false, "attempts": 0, "sent_as": "stop-old",
                "attempt": {"target": {"bot": "bot-lead", "to": "new", "conversation": null},
                    "unanswered": 1, "retry_ms": waited}}],
            "send_after_ms": waited, "synced_ms": 1, "gap_from_ms": null});
        fs::create_dir_all(&config.config_dir).unwrap();
        fs::write(&config.state_path, old.to_string()).unwrap();
        let mut state = State::load(&config.state_path).unwrap();
        // The route changed meanwhile. The repeat keeps the first bot.
        let mut routes = escalating();
        routes.projects.clear();
        let server = FakeServer::default();
        flush_outbox(&config, &mcp, &routes, &mut state, |bot, task, id, text| {
            assert!(matches!(task, Task::New { .. }));
            assert_eq!(text, "old text");
            server.send(bot, task, id, text)
        });
        assert_eq!(server.sent_to(), ["bot-lead stop-old"]);
        assert_eq!(conversations(&state), ["conv-stop-old"]);
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn a_record_an_older_version_left_unresolved_loads_and_stays_that_way() {
        let config = scratch("old-unresolved");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let old = json!({"cursors": {}, "counts": {}, "last_logged_day": null, "last_auth_alert_day": null,
            "wakes": [{"send_id": "stop-t-1", "thread_id": "t-1", "kind": "parked", "bot": "bot-lead",
                "run_ordinal": 3, "request_id": null, "event_ms": 1, "sent_ms": 1, "notice": false,
                "acted": false, "undelivered": true, "recovery": {"project_id": "p-1", "run_id": RUN,
                    "conversation": null, "retries": 0, "next_ms": 1,
                    "phase": {"Unresolved": "escalation to bot-alert failed"}}}]});
        fs::create_dir_all(&config.config_dir).unwrap();
        fs::write(&config.state_path, old.to_string()).unwrap();
        let mut state = State::load(&config.state_path).unwrap();
        let before = state.wakes.clone();
        follow_up(
            &config,
            &mcp,
            &escalating(),
            &mut state,
            &Directory::fixture(),
            |_, _, _, _| panic!("an old record was sent"),
        );
        let state = restarted_later(&config, &mut state);
        assert_eq!(state.wakes, before);
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn a_fresh_conversation_is_never_reused_and_all_but_the_drivers_are_archived() {
        let config = scratch("fresh");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let mut routes = routes();
        routes.bots.insert("driver".into(), "bot-driver".into());
        routes.fresh.push("bot-lead".into());
        let mut state = State::default();
        let opened = std::cell::Cell::new(0);
        let wake = |state: &mut State, routes: &Routes, via: Via| {
            let mut queued = pending("t-settled", Some("p-1"));
            queued.wake.via = Some(via);
            if via == Via::Lead {
                queued.wake.bot = "bot-lead".into();
                queued.wake.conversation = None;
            }
            state.queue(queued);
            flush_outbox(&config, &mcp, routes, state, |_, task, _, _| match task {
                Task::Existing(id) => Ok(id.to_owned()),
                Task::New { .. } => {
                    opened.set(opened.get() + 1);
                    Ok(format!("conv-{}", opened.get()))
                }
            });
        };
        wake(&mut state, &routes, Via::Driver);
        wake(&mut state, &routes, Via::Lead);
        wake(&mut state, &routes, Via::Lead);
        routes.fresh.clear();
        wake(&mut state, &routes, Via::Lead);
        wake(&mut state, &routes, Via::Lead);
        assert_eq!(
            conversations(&state),
            ["conv-1", "conv-2", "conv-3"],
            "one per fresh wake, then one shared by the last two"
        );

        let bot = FakeBot::new(["conv-old", "conv-1", "conv-2", "conv-3"].map(task));
        bot.pass(&config, &mut state);
        assert_eq!(bot.archived(), ["conv-1", "conv-2", "conv-3"]);
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    struct FakeBot {
        tasks: std::cell::RefCell<Vec<Value>>,
        batches: std::cell::RefCell<Vec<usize>>,
        archive_fails: std::cell::Cell<bool>,
        limits: std::cell::RefCell<Vec<Duration>>,
        cli_reads: std::cell::Cell<usize>,
        whoami: Option<Value>,
    }

    fn task(id: &str) -> Value {
        json!({"threadId": id, "activity": "idle", "busy": false, "waitingForTeammates": false,
            "updatedAt": now_ms() - FOLLOWUP_MS, "title": "T3: Job"})
    }

    impl FakeBot {
        fn new(tasks: impl IntoIterator<Item = Value>) -> Self {
            Self {
                tasks: std::cell::RefCell::new(tasks.into_iter().collect()),
                batches: std::cell::RefCell::default(),
                archive_fails: std::cell::Cell::new(false),
                limits: std::cell::RefCell::default(),
                cli_reads: std::cell::Cell::default(),
                whoami: None,
            }
        }

        fn behind_api(tasks: &[Value], url: String) -> Self {
            Self {
                whoami: Some(json!({"url": url, "session": {"kind": "loopback"}})),
                ..Self::new(tasks.iter().cloned())
            }
        }

        fn run(&self, args: &[&str], limit: Duration) -> Result<String, String> {
            self.limits.borrow_mut().push(limit);
            thread::sleep(Duration::from_millis(20));
            match args {
                ["whoami", "--json"] => self
                    .whoami
                    .as_ref()
                    .map(Value::to_string)
                    .ok_or_else(|| "openmausbot exited exit status: 2".into()),
                ["bots", "get", bot, "--json"]
                    if bot.starts_with('-')
                        || bot.chars().all(|c| " \t\u{feff}\u{3000}".contains(c)) =>
                {
                    Err("openmausbot exited exit status: 2".into())
                }
                ["bots", "get", "bot-deleted", "--json"] => {
                    Err("openmausbot exited exit status: 7".into())
                }
                ["bots", "get", bot, "--json"] => {
                    self.cli_reads.set(self.cli_reads.get() + 1);
                    Ok(json!({"id": bot, "tasks": *self.tasks.borrow()}).to_string())
                }
                ["threads", "archive", _, ids @ .., "--json"] => {
                    self.batches.borrow_mut().push(ids.len());
                    if self.archive_fails.get() {
                        return Err("openmausbot timed out after 10s".into());
                    }
                    for task in self.tasks.borrow_mut().iter_mut() {
                        if ids.contains(&task["threadId"].as_str().unwrap()) {
                            task["archivedAt"] = json!(1);
                        }
                    }
                    Ok(json!({"ok": true}).to_string())
                }
                _ => panic!("unexpected command {args:?}"),
            }
        }

        fn archived(&self) -> Vec<String> {
            let tasks = self.tasks.borrow();
            let archived = tasks.iter().filter(|t| !t["archivedAt"].is_null());
            archived
                .map(|t| t["threadId"].as_str().unwrap().to_owned())
                .collect()
        }

        fn pass(&self, config: &Config, state: &mut State) {
            let mcp = Mcp::new(fake_t3().url, "token".into());
            archive_finished(config, &mcp, state, |args, limit| self.run(args, limit));
        }
    }

    fn opened(threads: &[&str]) -> State {
        let mut state = State::default();
        for thread in threads {
            state.remember_conversation(Conversation {
                bot: "bot-lead".into(),
                thread_id: (*thread).to_owned(),
                conversation_id: format!("conv-{thread}"),
                used_ms: now_ms(),
                single_use: true,
            });
        }
        state
    }

    fn fake_api(replies: Vec<(&'static str, u16, String)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut request = Vec::new();
                let mut buf = [0u8; 4096];
                while !request.ends_with(b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(n) if n > 0 => request.extend_from_slice(&buf[..n]),
                        _ => break,
                    }
                }
                let request = String::from_utf8_lossy(&request);
                let path = request.split(' ').nth(1).unwrap_or("");
                let (status, body) = replies
                    .iter()
                    .find(|(at, ..)| *at == path)
                    .map_or((404, "{}"), |(_, status, body)| (*status, body.as_str()));
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        url
    }

    const LEAD: &str = "/api/bots/bot-lead?messages=0";
    const LISTING: &str = "/api/bots?messages=0&threads=page";

    #[test]
    fn a_local_servers_api_leads_to_the_same_archiving_as_the_cli() {
        let threads = ["t-settled", "t-archived", "t-deleted", "t-1"];
        let mut tasks = threads.map(|t| task(&format!("conv-{t}")));
        tasks[1]["busy"] = json!(true);
        tasks[2]["archivedAt"] = json!(1);
        let record = json!({"bot": {"id": "bot-lead", "name": "Lead Bot", "tasks": tasks}});
        let listing = json!({"bots": [
            {"id": "bot-lead", "name": "\u{feff} Lead Bot\u{a0}", "tasks": []},
            {"id": "bot-other", "name": "Other", "tasks": []},
        ]});
        for bot_name in [
            "bot-lead",
            " bot-lead ",
            "\u{feff}bot-lead",
            " \u{feff}\tbot-lead\u{3000}\u{feff} ",
            " lead bot",
            "\u{feff}LEAD BOT\u{2028}",
        ] {
            let url = fake_api(vec![
                (LEAD, 200, record.to_string()),
                (LISTING, 200, listing.to_string()),
            ]);
            for (cli_reads, bot) in [
                (1, FakeBot::new(tasks.clone())),
                (0, FakeBot::behind_api(&tasks, url)),
            ] {
                let mut state = opened(&threads);
                for c in &mut state.conversations {
                    c.bot = bot_name.into();
                }
                bot.pass(&scratch("api"), &mut state);
                assert_eq!(*bot.batches.borrow(), [1]);
                assert_eq!(bot.archived(), ["conv-t-settled", "conv-t-deleted"]);
                assert_eq!(conversations(&state), ["conv-t-archived", "conv-t-1"]);
                assert_eq!(bot.cli_reads.get(), cli_reads);
            }
        }
    }

    #[test]
    fn a_bot_the_api_does_not_list_is_forgotten_but_an_unclear_answer_keeps_its_conversations() {
        let bots = |bots: Value| (LISTING, 200, json!({ "bots": bots }).to_string());
        let lead = json!({"id": "bot-lead", "name": "Lead"});
        let twins = json!([{"id": "a", "name": "bot-lead"}, {"id": "b", "name": "Bot-Lead"}]);
        let whole = json!({"bot": {"tasks": [task("conv-t-settled")]}}).to_string();
        for (case, replies, kept) in [
            ("deleted", vec![bots(json!([]))], 0),
            ("no such route", vec![], 1),
            ("listed without a record", vec![bots(json!([lead]))], 1),
            ("two bots of that name", vec![bots(twins)], 1),
            ("broken", vec![(LEAD, 500, "{}".into())], 1),
            (
                "cut off",
                vec![(LEAD, 200, whole[..whole.len() - 2].into())],
                1,
            ),
        ] {
            let mut state = opened(&["t-settled"]);
            let bot = FakeBot::behind_api(&[task("conv-t-settled")], fake_api(replies));
            bot.pass(&scratch("api-unclear"), &mut state);
            assert_eq!(state.conversations.len(), kept, "{case}");
            assert!(bot.batches.borrow().is_empty(), "{case}");
            assert_eq!(bot.cli_reads.get(), 0, "{case}");
        }
    }

    #[test]
    fn a_bot_the_cli_refuses_to_read_keeps_its_conversations() {
        let listing = json!({"bots": [{"id": "bot-lead", "name": "Lead"}]}).to_string();
        let tasks = [task("conv-t-settled")];
        for refused in ["", " \t", "\u{feff}", " \u{feff}\u{3000}", "-x"] {
            for bot in [
                FakeBot::new(tasks.clone()),
                FakeBot::behind_api(&tasks, fake_api(vec![(LISTING, 200, listing.clone())])),
            ] {
                let mut state = opened(&["t-settled"]);
                state.conversations[0].bot = refused.into();
                bot.pass(&scratch("refused"), &mut state);
                assert_eq!(conversations(&state), ["conv-t-settled"], "{refused:?}");
                assert!(bot.batches.borrow().is_empty(), "{refused:?}");
            }
        }
    }

    #[test]
    fn only_a_confirmed_local_owner_reads_the_api_because_others_see_different_bots() {
        let lead = json!({"id": "bot-lead", "name": "Lead"});
        let mut busy = task("conv-t-settled");
        busy["busy"] = json!(true);
        let local_views = [
            ("Lead", json!([lead, {"id": "bot-hidden", "name": "Lead"}])),
            ("Lead", json!([])),
            ("bot-lead", json!([lead])),
        ];
        for session in [
            json!({"kind": "session"}),
            json!({"kind": "something-new"}),
            json!({}),
            Value::Null,
        ] {
            for (saved, bots) in &local_views {
                let record = json!({"bot": {"tasks": [busy]}}).to_string();
                let url = fake_api(vec![
                    (LEAD, 200, record),
                    (LISTING, 200, json!({ "bots": bots }).to_string()),
                ]);
                let mut state = opened(&["t-settled"]);
                state.conversations[0].bot = (*saved).into();
                let mut bot = FakeBot::new([task("conv-t-settled")]);
                bot.whoami = Some(json!({"url": url, "session": session}));
                bot.pass(&scratch("signed-in"), &mut state);
                assert_eq!(bot.archived(), ["conv-t-settled"], "{session} {bots}");
                assert!(state.conversations.is_empty(), "{session} {bots}");
            }
        }
    }

    #[test]
    fn a_next_line_character_is_part_of_the_name_as_in_the_cli() {
        let lead = json!({"bot": {"tasks": [task("conv-t-settled")]}}).to_string();
        for (saved, listed) in [
            ("\u{85}bot-lead", "Lead"),
            ("\u{85}lead", "Lead"),
            ("lead", "Lead\u{85}"),
        ] {
            let listing = json!({"bots": [{"id": "bot-lead", "name": listed}]}).to_string();
            let url = fake_api(vec![(LEAD, 200, lead.clone()), (LISTING, 200, listing)]);
            let mut state = opened(&["t-settled"]);
            state.conversations[0].bot = saved.into();
            let bot = FakeBot::behind_api(&[task("conv-t-settled")], url);
            bot.pass(&scratch("next-line"), &mut state);
            assert!(bot.batches.borrow().is_empty(), "{saved:?} {listed:?}");
            assert!(state.conversations.is_empty(), "{saved:?} {listed:?}");
        }
    }

    #[test]
    fn a_server_that_is_remote_or_wants_a_sign_in_is_still_read_through_the_cli() {
        for url in [
            "https://bots.example".into(),
            "http://127.0.0.1.example:8799".into(),
            fake_api(vec![(LEAD, 401, "{}".into())]),
            fake_api(vec![(LEAD, 403, "{}".into())]),
        ] {
            let mut state = opened(&["t-settled"]);
            let bot = FakeBot::behind_api(&[task("conv-t-settled")], url);
            bot.pass(&scratch("remote"), &mut state);
            assert_eq!(bot.archived(), ["conv-t-settled"]);
        }
    }

    #[test]
    fn a_finished_threads_conversation_is_archived_and_an_open_or_unreadable_ones_is_kept() {
        let threads = [
            "t-settled",
            "t-archived",
            "t-deleted",
            "t-1",
            "t-unreadable",
        ];
        let mut state = opened(&threads);
        let bot = FakeBot::new(threads.map(|t| task(&format!("conv-{t}"))));
        bot.pass(&scratch("finished"), &mut state);
        assert_eq!(
            bot.archived(),
            ["conv-t-settled", "conv-t-archived", "conv-t-deleted"]
        );
        assert_eq!(conversations(&state), ["conv-t-1", "conv-t-unreadable"]);
    }

    #[test]
    fn a_conversation_also_named_as_the_driver_of_an_open_thread_is_kept_until_that_finishes_too() {
        let config = scratch("shared");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        for fresh in [false, true] {
            let mut routes = routes();
            routes.bots.insert("driver".into(), "bot-lead".into());
            if fresh {
                routes.fresh.push("bot-lead".into());
            }
            let mut state = opened(&["t-settled"]);
            state.conversations[0].single_use = fresh;
            let stop = Event {
                thread_id: "t-driven".into(),
                ..settled("e-1", "t-1", 3)
            };
            for _ in 0..2 {
                assert!(
                    handle(&mcp, &routes, &mut state, &mut HashMap::new(), &stop)
                        .unwrap()
                        .advance_cursor()
                );
            }
            assert_eq!(
                conversations(&state),
                ["conv-t-settled"; 2],
                "once per thread"
            );
            assert_eq!(
                state.conversation_for("bot-lead", "t-driven", now_ms()),
                None,
                "an approval still gets a conversation of its own"
            );
            let bot = FakeBot::new([task("conv-t-settled")]);
            bot.pass(&config, &mut state);
            assert!(bot.archived().is_empty());

            state.conversations[1].thread_id = "t-archived".into();
            bot.pass(&config, &mut state);
            assert_eq!(*bot.batches.borrow(), [1]);
            assert!(state.conversations.is_empty());
        }
    }

    #[test]
    fn a_hung_thread_read_is_cut_off_and_tried_again_in_the_next_pass() {
        let hung = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mcp = Mcp::new(
            format!("http://{}", hung.local_addr().unwrap()),
            "token".into(),
        );
        let mut state = opened(&["t-settled", "t-archived"]);
        let bot = FakeBot::new([]);
        let started = Instant::now();
        archive_finished(&scratch("hung"), &mcp, &mut state, |args, limit| {
            bot.run(args, limit)
        });
        assert!(started.elapsed() < ARCHIVE_READS + Duration::from_secs(1));
        assert_eq!(state.conversations.len(), 2);
        assert!(bot.limits.borrow().is_empty());
    }

    #[test]
    fn each_command_gets_only_what_is_left_of_the_pass() {
        let mut state = opened(&["t-settled"]);
        let bot = FakeBot::new([task("conv-t-settled")]);
        bot.pass(&scratch("limits"), &mut state);
        let limits = bot.limits.borrow();
        let [_, get, archive] = limits[..] else {
            panic!("{limits:?}")
        };
        assert!(get <= ARCHIVE_PASS);
        assert!(archive <= get - Duration::from_millis(20));
    }

    #[test]
    fn a_conversation_in_use_is_archived_only_once_it_is_idle() {
        for (field, value) in [
            ("activity", json!("waiting-on-you")),
            ("busy", json!(true)),
            ("waitingForTeammates", json!(true)),
            ("waitingForTeammates", Value::Null),
            ("updatedAt", json!(now_ms() - FOLLOWUP_MS + 60_000)),
            ("updatedAt", Value::Null),
        ] {
            let mut state = opened(&["t-settled"]);
            let mut in_use = task("conv-t-settled");
            in_use[field] = value;
            let bot = FakeBot::new([in_use]);
            bot.pass(&scratch("in-use"), &mut state);
            assert!(bot.archived().is_empty(), "{field}");
            assert_eq!(conversations(&state), ["conv-t-settled"], "{field}");

            bot.tasks.replace(vec![task("conv-t-settled")]);
            bot.pass(&scratch("in-use"), &mut state);
            assert_eq!(bot.archived(), ["conv-t-settled"], "{field}");
            assert!(state.conversations.is_empty(), "{field}");
        }
    }

    #[test]
    fn a_failed_archive_is_tried_again_and_one_done_before_a_crash_is_just_forgotten() {
        let config = scratch("retry");
        let mut state = opened(&["t-settled"]);
        let bot = FakeBot::new([task("conv-t-settled")]);
        bot.archive_fails.set(true);
        bot.pass(&config, &mut state);
        assert_eq!(conversations(&state), ["conv-t-settled"]);

        bot.archive_fails.set(false);
        let mut crashed = opened(&["t-settled"]);
        bot.pass(&config, &mut state);
        assert_eq!(bot.archived(), ["conv-t-settled"]);
        assert!(state.conversations.is_empty());

        bot.pass(&config, &mut crashed);
        assert_eq!(*bot.batches.borrow(), [1, 1], "not archived a second time");
        assert!(crashed.conversations.is_empty());
    }

    #[test]
    fn a_conversation_that_no_longer_exists_is_forgotten() {
        let mut state = opened(&["t-settled", "t-archived"]);
        state.conversations[1].bot = "bot-deleted".into();
        let bot = FakeBot::new([task("conv-other")]);
        bot.pass(&scratch("gone"), &mut state);
        assert!(bot.batches.borrow().is_empty());
        assert!(state.conversations.is_empty());
    }

    #[test]
    fn many_conversations_are_archived_in_batches_of_ten() {
        let mut state = State::default();
        for n in 0..25 {
            state.remember_conversation(Conversation {
                conversation_id: format!("conv-{n}"),
                ..opened(&["t-settled"]).conversations.remove(0)
            });
        }
        let bot = FakeBot::new((0..25).map(|n| task(&format!("conv-{n}"))));
        bot.pass(&scratch("batches"), &mut state);
        assert_eq!(*bot.batches.borrow(), [10, 10, 5]);
        assert_eq!(bot.archived().len(), 25);
        assert!(state.conversations.is_empty());
    }

    #[test]
    fn a_dry_run_archives_and_forgets_nothing() {
        let mut state = opened(&["t-settled", "t-archived"]);
        let bot = FakeBot::new([task("conv-t-settled")]);
        let config = Config {
            dry_run: true,
            ..scratch("dry-archive")
        };
        bot.pass(&config, &mut state);
        assert!(bot.batches.borrow().is_empty());
        assert_eq!(state.conversations.len(), 2);
    }

    #[test]
    fn the_auth_alerts_conversation_is_never_archived() {
        let config = scratch("alert");
        for fresh in [false, true] {
            let mut routes = routes();
            if fresh {
                routes.fresh.push("bot-default".into());
            }
            let mut state = State::default();
            alert_auth(&config, &routes, &mut state, |_, _, _, _| {
                Ok("conv-alert".into())
            });
            let bot = FakeBot::new([task("conv-alert")]);
            bot.pass(&config, &mut state);
            assert!(bot.archived().is_empty());
            assert_eq!(conversations(&state), ["conv-alert"]);
        }
    }

    fn conversations(state: &State) -> Vec<&str> {
        let ids = state.conversations.iter();
        ids.map(|c| c.conversation_id.as_str()).collect()
    }

    #[test]
    fn a_message_is_on_disk_before_it_is_sent_and_a_drivers_conversation_is_never_stored() {
        let config = scratch("flush");
        let mut state = State::default();
        state.queue(Queued {
            wake: Wake {
                project_id: "p-1".into(),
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
            attempt: None,
        });
        let mcp = Mcp::new(String::new(), String::new());
        let mut routes = routes();
        routes.bots.insert("driver".into(), "bot-b".into());
        flush_outbox(&config, &mcp, &routes, &mut state, |_, _, send_id, _| {
            let saved = State::load(&config.state_path).unwrap();
            let ids: Vec<_> = saved.outbox.iter().map(|q| q.sent_as.as_deref()).collect();
            assert_eq!(
                ids,
                [Some(send_id)],
                "a crash after the send must resend this id"
            );
            assert_eq!(
                saved.outbox[0]
                    .attempt
                    .as_ref()
                    .map(|a| a.target.bot.as_str()),
                Some("bot-b"),
                "a crash after the send must keep the exact target"
            );
            Ok("conv-d".into())
        });
        assert_eq!(state.wakes.len(), 1);
        assert!(state.conversations.is_empty());
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    fn serve_mcp(handler: impl Fn(Value) -> Value + Send + 'static) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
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
                let parsed: Value = serde_json::from_str(&body).unwrap_or_default();
                let result = handler(parsed);
                let reply = json!({"jsonrpc": "2.0", "id": 1, "result": result}).to_string();
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                );
            }
        });
        url
    }

    fn run_tick(
        config: &Config,
        mcp: &Mcp,
        routes: &Routes,
        state: &mut State,
        bots: &Directory,
        send: impl Fn(&str, Task, &str, &str) -> Result<String, String>,
    ) {
        let env = TickEnv {
            config,
            mcp,
            routes,
            revision: "rev-1",
            bots,
        };
        let mut runtime = Runtime {
            archive_due_ms: i64::MAX,
            ..Runtime::default()
        };
        super::tick(&env, state, &mut runtime, send, |_, _| {
            Err("archive unused".into())
        });
    }

    #[test]
    fn tick_reconciles_a_feed_gap_without_dropping_a_newer_run_behind_a_delayed_wake() {
        let config = scratch("tick-gap-reconcile");
        let now = now_ms();
        let run3 = "run:thread:t-1:ordinal:3";
        let settled_ms = now - 90_000;
        let settled_at = format_iso(settled_ms);
        let tool_text = |v: Value| json!({"content": [{"type": "text", "text": v.to_string()}]});
        let url = serve_mcp(move |req| {
            let params = &req["params"];
            let args = &params["arguments"];
            match req["method"].as_str().unwrap_or_default() {
                "events/poll" => {
                    let truncated =
                        params["name"] == "thread.run_settled" && params["cursor"] == "c1";
                    json!({"cursor": "c2", "events": [], "truncated": truncated, "hasMore": false, "nextPollMs": 30000})
                }
                _ => match params["name"].as_str().unwrap_or_default() {
                    "t3_thread_list" if args["statuses"][0] == "completed" => tool_text(json!({
                        "threads": [{
                            "threadId": "t-1", "projectId": "p-1", "status": "completed",
                            "latestRunId": run3, "updatedAt": settled_at,
                            "relationshipToParent": null, "itemCount": 2
                        }]
                    })),
                    "t3_thread_list" => tool_text(json!({"threads": []})),
                    "list_thread_pull_requests" => tool_text(json!({"pullRequests": []})),
                    _ => tool_text(json!({
                        "hasMore": false,
                        "thread": {
                            "threadId": "t-1", "projectId": "p-1", "title": "Job",
                            "status": "completed", "latestRunId": run3, "activeRunId": null,
                            "pendingRequestCount": 0, "pendingBackgroundTasks": [],
                            "blockedOnThreadWait": false, "pullRequests": [], "runCount": 3
                        },
                        "recentRuns": [{"runId": run3, "status": "completed", "completedAt": settled_at}],
                        "items": [{"position": 1, "type": "assistant_message", "runId": run3, "text": "Run 3 done."}]
                    })),
                },
            }
        });
        let mcp = Mcp::new(url, "token".into());
        let mut state = State {
            synced_ms: Some(now - 600_000),
            ..State::default()
        };
        state
            .cursors
            .insert("thread.run_settled".into(), "c1".into());
        state.add_wake(WakeRecord {
            send_id: decide::send_id(WakeKind::Parked, "t-1", "run:thread:t-1:ordinal:2"),
            thread_id: "t-1".into(),
            kind: "parked".into(),
            bot: "bot-lead".into(),
            run_ordinal: Some(2),
            event_ms: now - 180_000,
            sent_ms: now - 10_000,
            ..WakeRecord::default()
        });
        state.add_wake(WakeRecord {
            send_id: decide::send_id(WakeKind::Approval, "t-1", "a-1"),
            thread_id: "t-1".into(),
            kind: "approval".into(),
            bot: "bot-approval".into(),
            request_id: Some("a-1".into()),
            event_ms: now - 20_000,
            sent_ms: now - 10_000,
            ..WakeRecord::default()
        });
        let sent = std::cell::RefCell::new(Vec::new());
        run_tick(
            &config,
            &mcp,
            &routes(),
            &mut state,
            &Directory::fixture(),
            |bot, _, id, _| {
                sent.borrow_mut().push((bot.to_owned(), id.to_owned()));
                Ok("conv-1".into())
            },
        );
        let want_id = decide::send_id(WakeKind::Parked, "t-1", run3);
        assert_eq!(*sent.borrow(), [("bot-lead".into(), want_id.clone())]);
        assert_eq!(state.gap_from_ms, None);
        assert!(state.already_sent(&want_id));
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn tick_recovers_unacted_failures_and_escalates_paused_outbox_wakes() {
        let config = scratch("tick-recovery-paused");
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let bots = Directory::fixture();
        let mut routes = escalating();
        routes.projects.insert(
            "p-paused".into(),
            Route {
                bot: "bot-paused".into(),
                name: Some("Paused".into()),
            },
        );
        let mut state = State::default();
        let mut unacted = record(&stop("t-1", WakeKind::Failed), now_ms() - FOLLOWUP_MS, None);
        unacted.recovery.as_mut().unwrap().next_ms = now_ms() - 1;
        state.add_wake(unacted);

        let mut paused_queued = stop("t-paused", WakeKind::Parked);
        paused_queued.wake.project_id = "p-paused".into();
        paused_queued.wake.bot = "bot-paused".into();
        paused_queued.event_ms = now_ms();
        state.queue(paused_queued);

        let sent = std::cell::RefCell::new(Vec::new());
        run_tick(
            &config,
            &mcp,
            &routes,
            &mut state,
            &bots,
            |bot, _, id, _| {
                sent.borrow_mut().push((bot.to_owned(), id.to_owned()));
                Ok("conv-rec".into())
            },
        );
        assert_eq!(
            *sent.borrow(),
            [
                ("bot-lead".into(), "stop-t-1-retry-1".into()),
                ("bot-alert".into(), "stop-t-paused-escalation".into()),
            ]
        );
        assert!(state.outbox.is_empty());
        assert_eq!(state.wakes[0].recovery.as_ref().unwrap().retries, 1);
        assert_eq!(
            state.wakes[1].recovery.as_ref().unwrap().phase,
            Phase::Escalated("bot-alert".into())
        );
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn tick_resumes_a_long_card_activity_scan_across_state_restarts() {
        let config = scratch("tick-card-restart");
        let now = now_ms();
        let at = format_iso(now - 90_000);
        let total = 12_i64;
        let tool_text = |v: Value| json!({"content": [{"type": "text", "text": v.to_string()}]});
        let url = serve_mcp(move |req| {
            let params = &req["params"];
            let args = &params["arguments"];
            match req["method"].as_str().unwrap_or_default() {
                "events/poll" => {
                    json!({"cursor": "c1", "events": [], "truncated": false, "hasMore": false, "nextPollMs": 30000})
                }
                _ => match params["name"].as_str().unwrap_or_default() {
                    "t3_thread_list" => tool_text(json!({
                        "threads": [{
                            "threadId": "t-card", "projectId": "p-1", "status": "running",
                            "latestRunId": RUN, "updatedAt": at,
                            "relationshipToParent": null, "itemCount": total
                        }]
                    })),
                    "t3_thread_read" if args["view"] == "activity" => {
                        let before = args["beforePosition"].as_i64();
                        let pos = before.unwrap_or(total) - 1;
                        let item = if pos == 0 {
                            json!({
                                "position": 0, "type": "secret_request", "status": "waiting",
                                "itemId": "turn-item:secret-request:t-card:1",
                                "title": "Job service key", "runId": RUN, "updatedAt": at
                            })
                        } else {
                            json!({"position": pos, "type": "tool_call", "status": "completed"})
                        };
                        tool_text(json!({
                            "thread": {"threadId": "t-card", "title": "Card Job", "itemCount": total},
                            "hasMore": before.is_some(),
                            "items": [item],
                            "earlierPosition": (pos > 0).then_some(pos),
                            "nextPosition": pos
                        }))
                    }
                    _ => tool_text(json!({
                        "hasMore": false,
                        "thread": {"threadId": "t-card", "projectId": "p-1", "title": "Card Job", "runCount": 1},
                        "items": [{"position": 0, "type": "assistant_message", "runId": RUN, "text": "Need key."}],
                        "nextPosition": 0
                    })),
                },
            }
        });
        let mcp = Mcp::new(url, "token".into());
        let sent = std::cell::RefCell::new(Vec::new());
        for _ in 0..3 {
            let mut state = State::load(&config.state_path).unwrap();
            run_tick(
                &config,
                &mcp,
                &routes(),
                &mut state,
                &Directory::fixture(),
                |bot, _, id, text| {
                    sent.borrow_mut()
                        .push((bot.to_owned(), id.to_owned(), text.to_owned()));
                    Ok("conv-card".into())
                },
            );
        }
        let calls = sent.borrow();
        assert_eq!(
            calls.len(),
            1,
            "buried card must be found once across restarts"
        );
        assert_eq!(calls[0].0, "bot-lead");
        assert!(calls[0].2.contains("Job service key"));
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn tick_wakes_a_reused_thread_whose_earlier_pr_was_merged() {
        let config = scratch("tick-reused-thread");
        let now = now_ms();
        let started_at = format_iso(now - 120_000);
        let settled_at = format_iso(now - 90_000);
        let run4 = "run:thread:t-reused:ordinal:4";
        let tool_text = |v: Value| json!({"content": [{"type": "text", "text": v.to_string()}]});
        let url = serve_mcp(move |req| {
            let params = &req["params"];
            match req["method"].as_str().unwrap_or_default() {
                "events/poll"
                    if params["name"] == "thread.run_settled" && params["cursor"].is_null() =>
                {
                    json!({
                        "cursor": "c2",
                        "events": [{
                            "eventId": "ev-reused", "name": "thread.run_settled",
                            "data": {
                                "threadId": "t-reused", "projectId": "p-1",
                                "runId": run4, "outcome": "completed", "occurredAt": settled_at
                            }
                        }],
                        "truncated": false, "hasMore": false, "nextPollMs": 30000
                    })
                }
                "events/poll" => {
                    json!({"cursor": "c2", "events": [], "truncated": false, "hasMore": false, "nextPollMs": 30000})
                }
                _ => match params["name"].as_str().unwrap_or_default() {
                    "t3_thread_list" => tool_text(json!({"threads": []})),
                    "list_thread_pull_requests" => tool_text(json!({
                        "pullRequests": [{"repository": "org/repo", "number": 7, "state": "merged"}]
                    })),
                    _ => tool_text(json!({
                        "hasMore": false,
                        "thread": {
                            "threadId": "t-reused", "projectId": "p-1", "title": "Reused",
                            "latestRunId": run4, "activeRunId": null,
                            "pendingRequestCount": 0, "pendingBackgroundTasks": [],
                            "blockedOnThreadWait": false, "pullRequests": [], "runCount": 4
                        },
                        "recentRuns": [{"runId": run4, "status": "completed", "startedAt": started_at, "completedAt": settled_at}],
                        "items": [{"position": 1, "type": "assistant_message", "runId": run4, "text": "Fresh follow-up report.", "textTruncated": false}],
                        "nextPosition": 1
                    })),
                },
            }
        });
        let mcp = Mcp::new(url, "token".into());
        let mut state = State::default();
        let sent = std::cell::RefCell::new(Vec::new());
        run_tick(
            &config,
            &mcp,
            &routes(),
            &mut state,
            &Directory::fixture(),
            |bot, _, id, text| {
                sent.borrow_mut()
                    .push((bot.to_owned(), id.to_owned(), text.to_owned()));
                Ok("conv-reused".into())
            },
        );
        assert_eq!(sent.borrow().len(), 1);
        assert!(sent.borrow()[0].2.contains("Fresh follow-up report."));
        fs::remove_dir_all(config.config_dir).unwrap();
    }

    #[test]
    fn drain_does_not_report_caught_up_when_ten_pages_leave_more_events() {
        let pages = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = pages.clone();
        let url = serve_mcp(move |_| {
            let n = count.fetch_add(1, Ordering::SeqCst) + 1;
            json!({"cursor": format!("c{n}"), "events": [], "truncated": false, "hasMore": true, "nextPollMs": 30000})
        });
        let mcp = Mcp::new(url, "token".into());
        let mut state = State::default();
        let (_, done) = poll_run_settled(&mcp, &mut state).unwrap();
        assert_eq!(pages.load(Ordering::SeqCst), 10);
        assert!(!done, "unread pages remain beyond the 10-page cap");
    }

    #[test]
    fn failed_pre_send_save_leaves_outbox_and_recovery_unmarked() {
        let config = scratch("save-fail");
        fs::create_dir_all(config.state_path.with_extension("tmp")).unwrap();
        let mcp = Mcp::new(fake_t3().url, "token".into());
        let mut state = State::default();
        state.queue(stop("t-1", WakeKind::Failed));
        flush_outbox(&config, &mcp, &escalating(), &mut state, |_, _, _, _| {
            panic!("send must not run when checkpoint save fails")
        });
        assert_eq!(state.outbox.len(), 1);
        assert_eq!(state.outbox[0].sent_as, None);
        assert_eq!(state.outbox[0].attempt, None);

        let mut wake = record(&stop("t-2", WakeKind::Failed), now_ms(), None);
        wake.recovery.as_mut().unwrap().next_ms = now_ms();
        let mut state = State::default();
        state.add_wake(wake);
        follow_up(
            &config,
            &mcp,
            &escalating(),
            &mut state,
            &Directory::fixture(),
            |_, _, _, _| panic!("recovery send must not run when checkpoint fails"),
        );
        assert_eq!(state.wakes[0].recovery.as_ref().unwrap().attempt, None);
        fs::remove_dir_all(config.config_dir).unwrap();
    }
}
