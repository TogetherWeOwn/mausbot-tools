//! t3-wake: tell the bot that drives a T3 thread when the thread stops.
//!
//! It polls T3's MCP Events feed with a read-only token, decides in plain code whether a bot must
//! hear about each event, and sends one message with `openmausbot send`. It runs no model, never
//! sends to a thread, and never nudges: a stop is reported once (the send id makes a repeat a no-op).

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
use mcp::{Mcp, McpError};
use openmausbot::Task;
use store::{FOLLOWUP_MS, Queued, State, WakeRecord, days_to_log, summarize};

// Questions first: a settled run's facts can take seconds to read, and a question must not wait.
const STREAMS: [&str; 3] = [
    "thread.needs_input",
    "thread.run_settled",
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
    loop {
        match config.routes() {
            Ok(fresh) => routes = fresh,
            Err(why) => log!("routes unreadable, keeping the last good copy: {why}"),
        }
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
                Ok(ms) => {
                    next_poll_ms = next_poll_ms.min(ms);
                    flush_outbox(&config, &mcp, &mut state);
                }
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
        match scan_cards(&mcp, &routes, &mut state, &mut attempts, &mut quiet) {
            Ok(()) => {}
            Err(McpError::Unauthorized) => alert_auth(&config, &routes, &mut state),
            Err(why) => log!("card scan failed: {why}"),
        }
        flush_held(&config, &mcp, &mut state);
        flush_outbox(&config, &mcp, &mut state);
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
        let next_send_ms = state
            .next_due_in(now_ms())
            .map_or(u64::MAX, |ms| u64::try_from(ms).unwrap_or(0));
        thread::sleep(Duration::from_millis(
            next_poll_ms.min(next_send_ms).clamp(5_000, 120_000),
        ));
    }
}

/// A live thread's item count at the last tick, and whether its activity was read at that count.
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

/// Polls one stream until it is empty. The cursor only moves after every event in a batch is done.
fn drain(
    mcp: &Mcp,
    routes: &Routes,
    state: &mut State,
    attempts: &mut HashMap<String, u32>,
    decided: &mut HashSet<String>,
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
        let done = run_batch(&poll.events, decided, |event| {
            handle(mcp, routes, state, attempts, event)
        })?;
        if !done {
            return Ok(next_poll_ms);
        }
        state.cursors.insert(stream.to_owned(), poll.cursor);
        if !poll.has_more {
            break;
        }
    }
    Ok(next_poll_ms)
}

/// What identifies one decision: a settled run of a thread, or else the event.
fn decided_key(event: &Event) -> String {
    match &event.kind {
        EventKind::RunSettled { run_id, .. } => format!("{}|{run_id}", event.thread_id),
        _ => event.id.clone(),
    }
}

/// Decides each event of one polled batch. `Ok(false)` means the batch must be polled again, and
/// an event decided in an earlier pass over it, a skip included, is not decided or logged again.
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

/// `Ok(true)`: done with this event. `Ok(false)`: try the whole batch again next tick.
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
    if let Decision::Wake(wake) = &decision {
        if !routes.bots.is_empty() && wake.kind != WakeKind::Approval {
            match mcp.driver(&event.thread_id) {
                Ok(driver) => snapshot.driver = driver,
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
        add_facts(mcp, event, &mut snapshot.facts);
        decision = decide(event, &snapshot, routes);
    }
    log_decision(event, &decision);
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

/// Reads what the wake says beyond the snapshot. A fact that cannot be read is left out and
/// logged; it never holds a wake back.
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
                    if let Err(why) = github::refresh(&mut prs) {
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

/// Sends each conversation's due wakes as one message. A send that fails is retried next tick,
/// and given up after `MAX_ATTEMPTS`.
fn flush_outbox(config: &Config, mcp: &Mcp, state: &mut State) {
    for mut batch in state.take_due(now_ms()) {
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
            );
            log!(
                "dry-run would send bot={} id={send_id} wakes={} {}",
                first.bot,
                batch.len(),
                target.describe()
            );
            continue;
        }
        // Saved before the send, so a crash after it resends this message under the same id.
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
            &first.bot,
            &first.thread_id,
            first.conversation.as_deref(),
            &send_id,
            &text,
            || new_title(mcp, &first.thread_id),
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

/// A held stop is given up on after this long, so one that cannot be sent never lingers.
const HELD_GIVE_UP_MS: i64 = 4 * HOUR_MS;

/// Sends each stop the hourly cap held back, once its thread has room in the hour window and the
/// stop still stands. A stop that cannot be checked or sent stays held and is tried next tick.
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

/// Where one message goes: the driver's own conversation, the one t3-wake made for this bot and
/// thread, or (`conversation` empty) a new one.
struct Target {
    to: &'static str,
    conversation: Option<String>,
}

impl Target {
    fn pick(state: &State, bot: &str, thread_id: &str, driver_conversation: Option<&str>) -> Self {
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

/// Sends one message and returns the conversation it landed in and which target was used. A
/// conversation t3-wake made is remembered; the driver's own is never stored.
fn deliver(
    state: &mut State,
    bot: &str,
    thread_id: &str,
    driver_conversation: Option<&str>,
    send_id: &str,
    text: &str,
    title: impl FnOnce() -> String,
) -> Result<(String, &'static str), String> {
    let target = Target::pick(state, bot, thread_id, driver_conversation);
    let sent = match &target.conversation {
        Some(id) => openmausbot::send(bot, Task::Existing(id), send_id, text),
        None => {
            let title = title();
            openmausbot::send(bot, Task::New { title: &title }, send_id, text)
        }
    };
    let conversation = sent.map_err(|why| format!("{why} ({})", target.describe()))?;
    if target.to != "driver" {
        state.remember_conversation(bot, thread_id, &conversation, now_ms());
    }
    Ok((conversation, target.to))
}

/// `T3: ` and the first line of the thread's title, or its id when T3 gives no title.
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
    let sent = deliver(state, bot, "t3-wake", None, &id, text, || {
        "T3: t3-wake alerts".to_owned()
    });
    match sent {
        Ok(_) => state.last_auth_alert_day = Some(today),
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn a_batch_polled_again_decides_each_run_once_and_forgets_it_when_done() {
        let batch = [
            settled("e1", "t1", 2),
            settled("e2", "t1", 3),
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
}
