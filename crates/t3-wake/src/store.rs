use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::clock::{day_end_ms, day_of};
use crate::decide::{Cap, Routes, Wake, WakeKind, WatchedPrs, cap};

pub const FOLLOWUP_MS: i64 = 30 * 60_000;
const KEEP_MS: i64 = 8 * 86_400_000;
const REUSE_MS: i64 = KEEP_MS;
pub const ALERT_THREAD: &str = "t3-wake";
const RETRY_MS: i64 = 60_000;
const RETRY_MAX_MS: i64 = 10 * 60_000;
/// One dead message or a few slow answers say little about the server. This many do.
const PAUSE_AFTER: usize = 3;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum To {
    Fresh,
    Driver,
    Saved,
    New,
}

impl To {
    pub fn as_str(self) -> &'static str {
        match self {
            To::Fresh => "fresh",
            To::Driver => "driver",
            To::Saved => "saved",
            To::New => "new",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Target {
    pub bot: String,
    pub to: To,
    pub conversation: Option<String>,
}

/// A send that may have reached the server. Every repeat keeps its target, send ID and text, so
/// the server returns the first conversation instead of opening a second one.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Attempt {
    pub target: Target,
    pub unanswered: u32,
    pub retry_ms: i64,
}

impl Attempt {
    pub fn new(target: Target) -> Self {
        Self {
            target,
            unanswered: 0,
            retry_ms: 0,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct WakeRecord {
    pub send_id: String,
    pub thread_id: String,
    pub kind: String,
    pub bot: String,
    pub run_ordinal: Option<u64>,
    pub request_id: Option<String>,
    pub event_ms: i64,
    pub sent_ms: i64,
    pub notice: bool,
    pub acted: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<Recovery>,
    #[serde(default)]
    pub undelivered: bool,
}

// Only newly issued wakes carry this state. Historical acted=false is telemetry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Recovery {
    pub project_id: String,
    pub run_id: Option<String>,
    pub conversation: Option<String>,
    pub retries: u8,
    pub next_ms: i64,
    pub phase: Phase,
    /// The reminder or escalation of this phase that has no answer yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<Attempt>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum Phase {
    Waiting,
    Escalate(String),
    Escalated(String),
    Unresolved(String),
}

/// A finished run whose thread only waits on pull request watches.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Watch {
    pub run_id: String,
    pub pull_requests: WatchedPrs,
    pub checked_ms: i64,
    pub checks: WatchedChecks,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum WatchedChecks {
    /// Some are pending, or their state is unknown.
    Unfinished,
    DoneSince(i64),
    /// The run was decided. Nothing about it is read again.
    Decided,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HeldWake {
    pub wake: Wake,
    pub event_ms: i64,
}

pub const BUNDLE_MS: i64 = 60_000;
pub const BUNDLE_MAX: usize = 10;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Queued {
    pub wake: Wake,
    pub event_ms: i64,
    pub notice: bool,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default)]
    pub sent_as: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<Attempt>,
}

impl Queued {
    pub fn destination(&self) -> (&str, String) {
        let conversation = match &self.wake.conversation {
            Some(id) => format!("conversation:{id}"),
            None => format!("thread:{}", self.wake.thread_id),
        };
        (&self.wake.bot, conversation)
    }

    fn urgent(&self) -> bool {
        matches!(self.wake.kind, WakeKind::Question | WakeKind::Approval)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Conversation {
    pub bot: String,
    pub thread_id: String,
    pub conversation_id: String,
    pub used_ms: i64,
    #[serde(default)]
    pub single_use: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DayCounts {
    pub send_failed: u32,
    pub truncated: u32,
    pub malformed: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub activity: crate::mcp::Activity,
    pub cursors: HashMap<String, String>,
    pub wakes: Vec<WakeRecord>,
    pub last_logged_day: Option<String>,
    pub last_auth_alert_day: Option<String>,
    pub failed_auth_alert: Option<String>,
    pub counts: BTreeMap<String, DayCounts>,
    #[serde(default)]
    pub conversations: Vec<Conversation>,
    #[serde(default)]
    pub held: Vec<HeldWake>,
    /// By thread ID.
    #[serde(default)]
    pub watches: BTreeMap<String, Watch>,
    #[serde(default)]
    pub outbox: Vec<Queued>,
    /// No message goes out before this. Set once several messages in a row got no answer.
    #[serde(default)]
    pub send_after_ms: i64,
    /// The send IDs without an answer since the last answer, at most `PAUSE_AFTER`.
    #[serde(default)]
    pub unanswered: Vec<String>,
    /// The pause came from a reminder or escalation, so the outbox gets the next try.
    #[serde(default)]
    pub outbox_first: bool,
    /// The send ID and try of an auth alert that has no answer yet.
    #[serde(default)]
    pub auth_alert: Option<(String, Attempt)>,
    #[serde(default)]
    pub synced_ms: Option<i64>,
    #[serde(default)]
    pub gap_from_ms: Option<i64>,
}

impl State {
    pub fn load(path: &Path) -> io::Result<Self> {
        match fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).map_err(io::Error::other),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    pub fn save(&mut self, path: &Path, now_ms: i64) -> io::Result<()> {
        self.wakes.retain(|w| {
            now_ms - w.sent_ms < KEEP_MS
                // An incomplete pass can rediscover requests sent earlier in the same gap.
                || (w.request_id.is_some() && self.gap_from_ms.is_some_and(|from| w.sent_ms >= from))
                || w.recovery
                    .as_ref()
                    .is_some_and(|r| !matches!(r.phase, Phase::Escalated(_)))
        });
        self.conversations
            .retain(|c| c.thread_id != ALERT_THREAD || now_ms - c.used_ms < KEEP_MS);
        let keep_from = day_of(now_ms - KEEP_MS);
        self.counts.retain(|day, _| *day >= keep_from);
        self.checkpoint(path)
    }

    pub fn checkpoint(&self, path: &Path) -> io::Result<()> {
        write_atomic(
            path,
            &serde_json::to_vec_pretty(self).map_err(io::Error::other)?,
        )
    }

    pub fn mark_gap(&mut self, now_ms: i64) {
        self.gap_from_ms
            .get_or_insert(self.synced_ms.unwrap_or(now_ms));
    }

    pub fn count_today(&mut self, now_ms: i64) -> &mut DayCounts {
        self.counts.entry(day_of(now_ms)).or_default()
    }

    pub fn wakes_for_thread_since(&self, thread_id: &str, since_ms: i64) -> usize {
        let sent = self
            .wakes
            .iter()
            .filter(|w| w.kind != "approval" && w.thread_id == thread_id && w.sent_ms >= since_ms)
            .count();
        sent + self
            .outbox
            .iter()
            .filter(|q| q.wake.kind != WakeKind::Approval && q.wake.thread_id == thread_id)
            .count()
    }

    pub fn queue(&mut self, queued: Queued) {
        self.outbox.push(queued);
    }

    /// Each repeat of one message waits longer.
    pub fn no_answer(&mut self, send_id: &str, attempt: &mut Attempt, now_ms: i64) {
        let wait = RETRY_MS << attempt.unanswered.min(4);
        attempt.unanswered += 1;
        attempt.retry_ms = now_ms + wait.min(RETRY_MAX_MS);
        self.count_no_answer(send_id, now_ms);
    }

    /// Different messages without an answer mean the server is down. All sends then wait a minute,
    /// so an outage neither blocks polling nor starts a process every few seconds.
    fn count_no_answer(&mut self, send_id: &str, now_ms: i64) {
        self.count_today(now_ms).send_failed += 1;
        if self.unanswered.len() < PAUSE_AFTER && !self.unanswered.iter().any(|id| id == send_id) {
            self.unanswered.push(send_id.to_owned());
        }
        if self.unanswered.len() >= PAUSE_AFTER {
            self.send_after_ms = now_ms + RETRY_MS;
        }
    }

    /// Whether an unanswered send may have opened this bot's conversation for the thread. Its ID is
    /// unknown until the repeat, so another message would open a second one.
    pub fn opening(&self, bot: &str, thread_id: &str) -> bool {
        let queued = self
            .outbox
            .iter()
            .map(|q| (&q.wake.thread_id, q.attempt.as_ref()));
        let recovering = self.wakes.iter().map(|w| {
            let attempt = w.recovery.as_ref().and_then(|r| r.attempt.as_ref());
            (&w.thread_id, attempt)
        });
        queued.chain(recovering).any(|(thread, attempt)| {
            thread == thread_id
                && attempt.is_some_and(|a| a.target.to == To::New && a.target.bot == bot)
        })
    }

    /// `None` while the message waits for another one to learn their conversation.
    fn due_ms(&self, queued: &Queued) -> Option<i64> {
        let wake = &queued.wake;
        if queued.sent_as.is_some() {
            Some(queued.attempt.as_ref().map_or(0, |a| a.retry_ms))
        } else if wake.conversation.is_none() && self.opening(&wake.bot, &wake.thread_id) {
            None
        } else if queued.urgent() {
            Some(0)
        } else {
            Some(queued.event_ms + BUNDLE_MS)
        }
    }

    pub fn take_due(&mut self, now_ms: i64, routes: &Routes) -> Vec<Vec<Queued>> {
        let due: Vec<bool> = self
            .outbox
            .iter()
            .map(|q| self.due_ms(q).is_some_and(|ms| ms <= now_ms))
            .collect();
        let mut batches: Vec<(bool, Vec<Queued>)> = Vec::new();
        for (queued, due) in std::mem::take(&mut self.outbox).into_iter().zip(due) {
            match batches.iter_mut().find(|(_, batch)| {
                if queued.sent_as.is_some() {
                    return batch[0].sent_as == queued.sent_as;
                }
                batch[0].sent_as.is_none()
                    && !routes.fresh_for(&queued.wake.bot)
                    && (batch[0].wake.kind == WakeKind::Approval)
                        == (queued.wake.kind == WakeKind::Approval)
                    && batch[0].destination() == queued.destination()
            }) {
                Some((any_due, batch)) => {
                    *any_due |= due;
                    batch.push(queued);
                }
                None => batches.push((due, vec![queued])),
            }
        }
        let mut ready = Vec::new();
        for (due, mut batch) in batches {
            batch.sort_by_key(|q| q.event_ms);
            if due {
                let rest = batch.split_off(batch.len().min(BUNDLE_MAX));
                self.outbox.extend(rest);
                ready.push(batch);
            } else {
                self.outbox.extend(batch);
            }
        }
        ready
    }

    pub fn next_due_in(&self, now_ms: i64) -> Option<i64> {
        let first = self.outbox.iter().filter_map(|q| self.due_ms(q)).min()?;
        Some((first.max(self.send_after_ms) - now_ms).max(0))
    }

    pub fn add_wake(&mut self, record: WakeRecord) {
        if record.kind != "approval" {
            self.held
                .retain(|h| h.wake.thread_id != record.thread_id || h.event_ms > record.event_ms);
        }
        self.wakes.push(record);
    }

    pub fn hold(&mut self, wake: Wake, event_ms: i64) {
        if self
            .held
            .iter()
            .any(|h| h.wake.thread_id == wake.thread_id && h.event_ms >= event_ms)
        {
            return;
        }
        self.held.retain(|h| h.wake.thread_id != wake.thread_id);
        self.held.push(HeldWake { wake, event_ms });
    }

    pub fn take_due_held(&mut self, since_ms: i64) -> Vec<HeldWake> {
        let (due, waiting): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.held).into_iter().partition(|h| {
                cap(self.wakes_for_thread_since(&h.wake.thread_id, since_ms)) == Cap::Send
            });
        self.held = waiting;
        due.into_iter()
            .filter(|h| !self.already_sent(&h.wake.send_id) && !self.covered_by_notice(&h.wake))
            .collect()
    }

    pub fn conversation_for(&self, bot: &str, thread_id: &str, now_ms: i64) -> Option<&str> {
        self.conversations
            .iter()
            .find(|c| {
                !c.single_use
                    && c.bot == bot
                    && c.thread_id == thread_id
                    && now_ms - c.used_ms < REUSE_MS
            })
            .map(|c| c.conversation_id.as_str())
    }

    pub fn remember_conversation(&mut self, used: Conversation) {
        match self
            .conversations
            .iter_mut()
            .find(|c| c.conversation_id == used.conversation_id && c.thread_id == used.thread_id)
        {
            Some(known) => known.used_ms = used.used_ms,
            None => self.conversations.push(used),
        }
    }

    /// A bot may start a thread from a conversation t3-wake opened for another one. The
    /// conversation then serves both, and is finished once both are.
    pub fn share_conversation(&mut self, id: &str, thread_id: &str) {
        let serves = |c: &&Conversation| c.conversation_id == id;
        let Some(opened) = self.conversations.iter().find(serves) else {
            return;
        };
        let shared = Conversation {
            thread_id: thread_id.to_owned(),
            single_use: true,
            ..opened.clone()
        };
        let mut known = self.conversations.iter().filter(serves);
        if !known.any(|c| c.thread_id == thread_id) {
            self.conversations.push(shared);
        }
    }

    // Older cap notices were keyed by hour, so a replay cannot find them by stop ID.
    pub fn covered_by_notice(&self, wake: &Wake) -> bool {
        let ordinal = wake
            .run_id
            .as_deref()
            .and_then(|id| crate::decide::run_ordinal(id).parse::<u64>().ok());
        self.wakes.iter().any(|w| {
            w.notice
                && w.thread_id == wake.thread_id
                && ((ordinal.is_some() && w.run_ordinal == ordinal)
                    || (wake.request_id.is_some() && w.request_id == wake.request_id))
        })
    }

    pub fn already_sent(&self, send_id: &str) -> bool {
        self.wakes.iter().any(|w| w.send_id == send_id)
            || self.outbox.iter().any(|q| q.wake.send_id == send_id)
    }

    pub fn run_covered(&self, thread_id: &str, run_id: &str, settled_ms: i64) -> bool {
        let ordinal = crate::decide::run_ordinal(run_id).parse::<u64>().ok();
        self.wakes.iter().any(|w| {
            if w.thread_id != thread_id || w.kind == "approval" || w.undelivered {
                return false;
            }
            if w.notice && w.run_ordinal.is_none() {
                return w.sent_ms >= settled_ms;
            }
            ordinal
                .zip(w.run_ordinal)
                .is_some_and(|(cur, seen)| seen >= cur)
                || w.event_ms >= settled_ms
        })
    }
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)
}

#[derive(Debug, PartialEq)]
pub struct Daily {
    pub day: String,
    pub wakes: usize,
    pub median_latency_ms: Option<i64>,
    pub acted: usize,
    pub checked: usize,
}

impl Daily {
    pub fn line(&self, counts: &DayCounts) -> String {
        let latency = self.median_latency_ms.map_or_else(
            || "n/a".to_owned(),
            |ms| format!("{:.1}s", ms as f64 / 1000.0),
        );
        let share = (self.acted * 100)
            .checked_div(self.checked)
            .map_or_else(|| "n/a".to_owned(), |percent| format!("{percent}%"));
        format!(
            "daily day={} wakes={} median_latency={latency} acted={}/{} ({share}) send_failed={} truncated={} malformed={}",
            self.day,
            self.wakes,
            self.acted,
            self.checked,
            counts.send_failed,
            counts.truncated,
            counts.malformed
        )
    }
}

pub fn summarize(day: &str, wakes: &[WakeRecord]) -> Daily {
    let of_day: Vec<&WakeRecord> = wakes
        .iter()
        .filter(|w| !w.undelivered && !w.notice && day_of(w.sent_ms) == day)
        .collect();
    let mut latencies: Vec<i64> = of_day
        .iter()
        .map(|w| (w.sent_ms - w.event_ms).max(0))
        .collect();
    latencies.sort_unstable();
    let checked: Vec<&&WakeRecord> = of_day.iter().filter(|w| w.acted.is_some()).collect();
    Daily {
        day: day.to_owned(),
        wakes: of_day.len(),
        median_latency_ms: median(&latencies),
        acted: checked.iter().filter(|w| w.acted == Some(true)).count(),
        checked: checked.len(),
    }
}

fn median(sorted: &[i64]) -> Option<i64> {
    match sorted.len() {
        0 => None,
        n if n % 2 == 1 => Some(sorted[n / 2]),
        n => Some((sorted[n / 2 - 1] + sorted[n / 2]) / 2),
    }
}

pub fn days_to_log(last_logged: &str, now_ms: i64) -> Vec<String> {
    let mut days = Vec::new();
    let mut day = last_logged.to_owned();
    while let Some(end) = day_end_ms(&day) {
        let next = day_of(end);
        let Some(next_end) = day_end_ms(&next) else {
            break;
        };
        if next_end + FOLLOWUP_MS + 300_000 > now_ms {
            break;
        }
        days.push(next.clone());
        day = next;
    }
    days
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::parse_iso_ms;

    fn wake(sent: &str, latency_ms: i64, acted: Option<bool>) -> WakeRecord {
        let sent_ms = parse_iso_ms(sent).unwrap();
        WakeRecord {
            sent_ms,
            event_ms: sent_ms - latency_ms,
            acted,
            ..WakeRecord::default()
        }
    }

    #[test]
    fn daily_measure_counts_wakes_median_latency_and_action_share() {
        let wakes = [
            wake("2026-12-07T10:00:00Z", 4_000, Some(true)),
            wake("2026-12-07T11:00:00Z", 8_000, Some(false)),
            wake("2026-12-07T12:00:00Z", 6_000, Some(true)),
            wake("2026-12-07T13:00:00Z", 2_000, None),
            wake("2026-12-08T01:00:00Z", 1_000, Some(true)),
            WakeRecord {
                notice: true,
                ..wake("2026-12-07T14:00:00Z", 0, None)
            },
        ];
        let daily = summarize("2026-12-07", &wakes);
        assert_eq!(
            daily,
            Daily {
                day: "2026-12-07".into(),
                wakes: 4,
                median_latency_ms: Some(5_000),
                acted: 2,
                checked: 3
            }
        );
        assert_eq!(
            daily.line(&DayCounts::default()),
            "daily day=2026-12-07 wakes=4 median_latency=5.0s acted=2/3 (66%) send_failed=0 truncated=0 malformed=0"
        );
    }

    #[test]
    fn empty_day_logs_zero_wakes() {
        let daily = summarize("2026-12-07", &[]);
        assert!(
            daily
                .line(&DayCounts::default())
                .contains("wakes=0 median_latency=n/a acted=0/0 (n/a)")
        );
    }

    #[test]
    fn a_finished_day_is_logged_once_after_the_followup_window() {
        let at = |t: &str| parse_iso_ms(t).unwrap();
        assert!(days_to_log("2026-12-06", at("2026-12-07T23:59:00Z")).is_empty());
        assert!(days_to_log("2026-12-06", at("2026-12-08T00:10:00Z")).is_empty());
        assert_eq!(
            days_to_log("2026-12-06", at("2026-12-08T00:40:00Z")),
            ["2026-12-07"]
        );
        assert_eq!(
            days_to_log("2026-12-05", at("2026-12-08T00:40:00Z")),
            ["2026-12-06", "2026-12-07"]
        );
    }

    #[test]
    fn state_survives_a_save_and_load_and_leaves_no_temp_file() {
        let dir = std::env::temp_dir().join(format!("t3-wake-test-{}", std::process::id()));
        let path = dir.join("state.json");
        let mut state = State::default();
        state
            .cursors
            .insert("thread.run_settled".into(), "abc.1".into());
        state.wakes.push(wake("2026-12-07T10:00:00Z", 1, None));
        state
            .save(&path, parse_iso_ms("2026-12-07T10:01:00Z").unwrap())
            .unwrap();
        let loaded = State::load(&path).unwrap();
        assert_eq!(loaded.cursors["thread.run_settled"], "abc.1");
        assert_eq!(loaded.wakes.len(), 1);
        assert!(!path.with_extension("tmp").exists());
        fs::create_dir(path.with_extension("tmp")).unwrap();
        state.cursors.clear();
        assert!(state.save(&path, 0).is_err());
        let kept = State::load(&path).unwrap();
        assert_eq!(
            kept.cursors["thread.run_settled"], "abc.1",
            "a failed write leaves the old file whole"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    fn opened(thread: &str, id: &str, used_ms: i64) -> Conversation {
        Conversation {
            bot: "bot-a".into(),
            thread_id: thread.into(),
            conversation_id: id.into(),
            used_ms,
            single_use: false,
        }
    }

    #[test]
    fn a_dedicated_conversation_is_reused_per_bot_and_thread_only() {
        let mut state = State::default();
        state.remember_conversation(opened("t1", "conv-1", 10));
        assert_eq!(state.conversation_for("bot-a", "t1", 20), Some("conv-1"));
        assert_eq!(state.conversation_for("bot-a", "t2", 20), None);
        assert_eq!(state.conversation_for("bot-b", "t1", 20), None);
        state.remember_conversation(opened("t1", "conv-1", 20));
        assert_eq!(state.conversations, [opened("t1", "conv-1", 20)]);
    }

    #[test]
    fn a_long_unused_conversation_is_not_reused_but_stays_known_until_it_is_archived() {
        let dir = std::env::temp_dir().join(format!("t3-wake-ledger-{}", std::process::id()));
        let path = dir.join("state.json");
        let mut state = State::default();
        state.remember_conversation(opened("t1", "conv-1", 0));
        state.remember_conversation(opened(ALERT_THREAD, "conv-alert", 0));
        state.save(&path, KEEP_MS - 1).unwrap();
        assert_eq!(state.conversations.len(), 2);

        state.save(&path, KEEP_MS).unwrap();
        let mut state = State::load(&path).unwrap();
        assert_eq!(state.conversations, [opened("t1", "conv-1", 0)]);
        assert_eq!(state.conversation_for("bot-a", "t1", KEEP_MS), None);
        state.remember_conversation(opened("t1", "conv-2", KEEP_MS));
        assert_eq!(
            state.conversation_for("bot-a", "t1", KEEP_MS),
            Some("conv-2")
        );
        assert_eq!(state.conversations.len(), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_state_file_from_before_conversations_still_loads() {
        let old = r#"{"cursors":{},"wakes":[],"last_logged_day":null,"last_auth_alert_day":null,"counts":{}}"#;
        let state: State = serde_json::from_str(old).unwrap();
        assert!(state.conversations.is_empty() && state.held.is_empty());
    }

    #[test]
    fn a_conversation_saved_before_fresh_ones_were_recorded_is_still_reused() {
        let old = r#"{"cursors":{},"wakes":[],"last_logged_day":null,"last_auth_alert_day":null,"counts":{},
            "conversations":[{"bot":"bot-a","thread_id":"t1","conversation_id":"conv-1","used_ms":10}]}"#;
        let state: State = serde_json::from_str(old).unwrap();
        assert_eq!(state.conversation_for("bot-a", "t1", 20), Some("conv-1"));
    }

    fn held_wake(thread: &str, ordinal: u32) -> Wake {
        Wake {
            project_id: "p-1".into(),
            bot: "bot-a".into(),
            via: Some(crate::decide::Via::Lead),
            kind: crate::decide::WakeKind::Parked,
            thread_id: thread.into(),
            run_id: Some(format!("run:thread:{thread}:ordinal:{ordinal}")),
            request_id: None,
            send_id: format!("send-{thread}-{ordinal}"),
            text: "text".into(),
            conversation: None,
        }
    }

    fn sent(thread: &str, send_id: &str, sent_ms: i64) -> WakeRecord {
        WakeRecord {
            thread_id: thread.into(),
            send_id: send_id.into(),
            sent_ms,
            event_ms: sent_ms,
            ..WakeRecord::default()
        }
    }

    #[test]
    fn a_held_stop_is_released_once_when_the_hour_window_has_room() {
        let mut state = State::default();
        for n in 0..7 {
            state
                .wakes
                .push(sent("t1", &format!("s{n}"), 1_000 * (n + 1)));
        }
        state.hold(held_wake("t1", 8), 9_000);
        state.hold(held_wake("t1", 9), 9_500);
        assert_eq!(state.held.len(), 1, "newest stop per thread wins");
        assert!(state.take_due_held(0).is_empty(), "7 sends in the window");
        assert_eq!(state.held.len(), 1, "still held");
        let due = state.take_due_held(2_500);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].wake.send_id, "send-t1-9");
        assert!(state.take_due_held(2_500).is_empty(), "released once");
    }

    #[test]
    fn a_newer_send_replaces_the_held_stop() {
        let mut state = State::default();
        state.hold(held_wake("t1", 8), 9_000);
        state.hold(held_wake("t2", 3), 9_000);
        state.add_wake(sent("t1", "newer", 10_000));
        assert_eq!(state.held.len(), 1);
        assert_eq!(state.held[0].wake.thread_id, "t2");
    }

    #[test]
    fn a_held_stop_that_was_already_sent_is_dropped() {
        let mut state = State::default();
        state.hold(held_wake("t1", 8), 9_000);
        state.wakes.push(sent("t1", "send-t1-8", 9_500));
        assert!(state.take_due_held(0).is_empty());
        assert!(state.held.is_empty());
    }

    #[test]
    fn a_held_stop_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("t3-wake-held-{}", std::process::id()));
        let path = dir.join("state.json");
        let mut state = State::default();
        state.hold(held_wake("t1", 8), 9_000);
        state
            .save(&path, parse_iso_ms("2026-12-07T10:01:00Z").unwrap())
            .unwrap();
        let loaded = State::load(&path).unwrap();
        assert_eq!(loaded.held, state.held);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_state_file_is_a_fresh_start() {
        let state = State::load(Path::new("/nonexistent/t3-wake/state.json")).unwrap();
        assert!(state.cursors.is_empty() && state.wakes.is_empty());
    }
    fn queued(
        thread: &str,
        conversation: Option<&str>,
        kind: crate::decide::WakeKind,
        event_ms: i64,
    ) -> Queued {
        Queued {
            wake: Wake {
                kind,
                conversation: conversation.map(str::to_owned),
                send_id: format!("send-{thread}-{event_ms}"),
                ..held_wake(thread, 1)
            },
            event_ms,
            notice: false,
            attempts: 0,
            sent_as: None,
            attempt: None,
        }
    }

    #[test]
    fn fresh_wakes_on_one_thread_go_out_separately() {
        let mut state = State::default();
        let routes = Routes {
            fresh: vec!["bot-a".into()],
            ..Routes::default()
        };
        state.queue(queued("t1", None, WakeKind::Parked, 0));
        state.queue(queued("t1", None, WakeKind::Failed, 1));
        let due = state.take_due(BUNDLE_MS + 1, &routes);
        assert_eq!(due.iter().map(Vec::len).collect::<Vec<_>>(), [1, 1]);
    }

    #[test]
    fn stops_for_one_conversation_within_a_minute_go_out_as_one_message() {
        use crate::decide::WakeKind::{Failed, Parked};
        let mut state = State::default();
        state.queue(queued("t1", Some("conv-1"), Parked, 0));
        state.queue(queued("t2", Some("conv-1"), Failed, 20_000));
        state.queue(queued("t3", None, Parked, 10_000));
        assert!(
            state.take_due(BUNDLE_MS - 1, &Routes::default()).is_empty(),
            "nothing is a minute old yet"
        );
        assert_eq!(state.next_due_in(30_000), Some(BUNDLE_MS - 30_000));
        let due = state.take_due(BUNDLE_MS, &Routes::default());
        assert_eq!(due.len(), 1);
        let threads: Vec<&str> = due[0].iter().map(|q| q.wake.thread_id.as_str()).collect();
        assert_eq!(threads, ["t1", "t2"], "same conversation, oldest first");
        assert_eq!(
            state.outbox.len(),
            1,
            "another conversation keeps its own minute"
        );
        assert_eq!(
            state.take_due(BUNDLE_MS + 10_000, &Routes::default()).len(),
            1
        );
        assert!(state.outbox.is_empty());
    }

    #[test]
    fn a_question_goes_out_at_once_and_takes_what_waits_for_its_conversation() {
        use crate::decide::WakeKind::{Parked, Question};
        let mut state = State::default();
        state.queue(queued("t1", Some("conv-1"), Parked, 1_000));
        state.queue(queued("t2", Some("conv-1"), Question, 2_000));
        assert_eq!(state.next_due_in(2_000), Some(0));
        let due = state.take_due(2_000, &Routes::default());
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].len(), 2);
        assert!(state.outbox.is_empty());
    }

    #[test]
    fn a_waiting_wake_counts_toward_the_cap_blocks_a_repeat_and_survives_a_restart() {
        use crate::decide::WakeKind::Parked;
        let mut state = State::default();
        state.queue(queued("t1", Some("conv-1"), Parked, 1_000));
        assert_eq!(state.wakes_for_thread_since("t1", 0), 1);
        state.add_wake(WakeRecord {
            thread_id: "t1".into(),
            notice: true,
            ..WakeRecord::default()
        });
        assert_eq!(
            state.wakes_for_thread_since("t1", 0),
            2,
            "a sent notice counts too"
        );
        assert!(state.already_sent("send-t1-1000"));
        let dir = std::env::temp_dir().join(format!("t3-wake-outbox-{}", std::process::id()));
        let path = dir.join("state.json");
        state.save(&path, 2_000).unwrap();
        assert_eq!(State::load(&path).unwrap().outbox, state.outbox);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn one_message_carries_at_most_bundle_max_wakes() {
        use crate::decide::WakeKind::Parked;
        let mut state = State::default();
        for n in 0..(BUNDLE_MAX as i64 + 2) {
            state.queue(queued(&format!("t{n}"), Some("conv-1"), Parked, n));
        }
        let due = state.take_due(BUNDLE_MS + 100, &Routes::default());
        assert_eq!(due[0].len(), BUNDLE_MAX);
        assert_eq!(
            state.take_due(BUNDLE_MS + 100, &Routes::default())[0].len(),
            2
        );
    }

    #[test]
    fn a_retry_keeps_the_original_bundle_even_after_fallback() {
        use crate::decide::WakeKind::Parked;
        let mut state = State::default();
        state.queue(queued("t1", Some("conv-1"), Parked, 0));
        state.queue(queued("t2", Some("conv-1"), Parked, 1_000));
        let mut tried = state
            .take_due(BUNDLE_MS + 1_000, &Routes::default())
            .remove(0);
        for q in &mut tried {
            q.sent_as = Some("bundle-1".into());
        }
        state.outbox.extend(tried);
        state.queue(queued("t3", Some("conv-1"), Parked, 0));
        let mut due = state.take_due(BUNDLE_MS + 2_000, &Routes::default());
        let threads: Vec<Vec<&str>> = due
            .iter()
            .map(|b| b.iter().map(|q| q.wake.thread_id.as_str()).collect())
            .collect();
        assert_eq!(threads, [vec!["t1", "t2"], vec!["t3"]]);

        let routes = Routes {
            default: Some("bot-b".into()),
            ..Routes::default()
        };
        let mut bundle = due.remove(0);
        for queued in &mut bundle {
            assert!(routes.fall_back(&mut queued.wake));
        }
        state.outbox.extend(bundle.clone());
        assert_eq!(state.take_due(BUNDLE_MS + 3_000, &routes), [bundle]);
    }

    #[test]
    fn a_delayed_earlier_wake_or_approval_never_covers_a_newer_settled_run() {
        let mut state = State::default();
        let run3 = "run:thread:t1:ordinal:3";
        state.add_wake(WakeRecord {
            thread_id: "t1".into(),
            kind: "parked".into(),
            run_ordinal: Some(2),
            event_ms: 1_000,
            sent_ms: 90_000,
            ..WakeRecord::default()
        });
        state.add_wake(WakeRecord {
            thread_id: "t1".into(),
            kind: "approval".into(),
            event_ms: 80_000,
            sent_ms: 90_000,
            ..WakeRecord::default()
        });
        state.add_wake(WakeRecord {
            thread_id: "t1".into(),
            kind: "question".into(),
            event_ms: 80_000,
            sent_ms: 90_000,
            undelivered: true,
            ..WakeRecord::default()
        });
        assert!(!state.run_covered("t1", run3, 40_000));

        state.add_wake(WakeRecord {
            thread_id: "t1".into(),
            kind: "parked".into(),
            run_ordinal: Some(4),
            event_ms: 50_000,
            sent_ms: 55_000,
            ..WakeRecord::default()
        });
        assert!(state.run_covered("t1", run3, 40_000));

        let mut legacy = State::default();
        legacy.add_wake(WakeRecord {
            thread_id: "t1".into(),
            kind: "cap".into(),
            notice: true,
            sent_ms: 45_000,
            ..WakeRecord::default()
        });
        assert!(legacy.run_covered("t1", run3, 40_000));
        legacy.wakes[0].undelivered = true;
        assert!(!legacy.run_covered("t1", run3, 40_000));
    }
}
