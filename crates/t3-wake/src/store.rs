//! What t3-wake remembers between ticks, and the daily measure computed from it.
//! One JSON file, written to a temporary path and renamed into place.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::clock::{day_end_ms, day_of};
use crate::decide::{Cap, Wake, WakeKind, cap};

/// A wake counts as "followed by an action" if the thread moved on within this window.
pub const FOLLOWUP_MS: i64 = 30 * 60_000;
const KEEP_MS: i64 = 8 * 86_400_000;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct WakeRecord {
    pub send_id: String,
    pub thread_id: String,
    pub kind: String,
    pub bot: String,
    /// Ordinal of the run that stopped, for run wakes.
    pub run_ordinal: Option<u64>,
    pub request_id: Option<String>,
    pub event_ms: i64,
    pub sent_ms: i64,
    /// A cap notice: counts toward the hourly cap, not toward the daily measure.
    pub notice: bool,
    /// `None` until the follow-up check has run.
    pub acted: Option<bool>,
}

/// The latest stop of a thread that the hourly cap held back. It is sent once the thread's hour
/// window has room, unless a newer stop was sent first or the stop no longer stands.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HeldWake {
    pub wake: Wake,
    pub event_ms: i64,
}

/// How long the first stop for a conversation waits, counted from the stop itself, for others to
/// join it in one message. A question or an approval never waits: it goes out at once and takes
/// whatever is waiting for its conversation along.
pub const BUNDLE_MS: i64 = 60_000;
/// At most this many wakes go into one message; the rest go in the next one.
pub const BUNDLE_MAX: usize = 10;

/// A decided wake waiting to go out, alone or with others for the same conversation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Queued {
    pub wake: Wake,
    pub event_ms: i64,
    /// A cap notice standing in for the stop.
    pub notice: bool,
    /// Failed sends so far.
    #[serde(default)]
    pub attempts: u32,
    /// The message id it was first tried under. A retry resends exactly that message, so the
    /// receiver's send-id check can drop a copy that already arrived.
    #[serde(default)]
    pub sent_as: Option<String>,
}

impl Queued {
    /// The conversation it goes to: the driver's, else the one t3-wake keeps for the bot and thread.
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

/// The small conversation t3-wake made for one thread of one bot, reused for every later wake.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Conversation {
    pub bot: String,
    pub thread_id: String,
    pub conversation_id: String,
    pub used_ms: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DayCounts {
    pub send_failed: u32,
    pub truncated: u32,
    pub malformed: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct State {
    pub cursors: HashMap<String, String>,
    pub wakes: Vec<WakeRecord>,
    pub last_logged_day: Option<String>,
    pub last_auth_alert_day: Option<String>,
    pub counts: BTreeMap<String, DayCounts>,
    #[serde(default)]
    pub conversations: Vec<Conversation>,
    #[serde(default)]
    pub held: Vec<HeldWake>,
    #[serde(default)]
    pub outbox: Vec<Queued>,
    /// Start of the last tick that polled every stream and lost nothing.
    #[serde(default)]
    pub synced_ms: Option<i64>,
    /// Set when T3's feed may have dropped events, to the last clean tick. Cleared by a full reconcile.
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
        self.wakes.retain(|w| now_ms - w.sent_ms < KEEP_MS);
        self.conversations.retain(|c| now_ms - c.used_ms < KEEP_MS);
        let keep_from = day_of(now_ms - KEEP_MS);
        self.counts.retain(|day, _| *day >= keep_from);
        write_atomic(
            path,
            &serde_json::to_vec_pretty(self).map_err(io::Error::other)?,
        )
    }

    /// Notes that events may be missing, keeping the earliest start of the gap.
    pub fn mark_gap(&mut self, now_ms: i64) {
        self.gap_from_ms
            .get_or_insert(self.synced_ms.unwrap_or(now_ms));
    }

    pub fn count_today(&mut self, now_ms: i64) -> &mut DayCounts {
        self.counts.entry(day_of(now_ms)).or_default()
    }

    /// Messages sent for the thread since `since_ms`, plus those still waiting in the outbox.
    pub fn wakes_for_thread_since(&self, thread_id: &str, since_ms: i64) -> usize {
        let sent = self
            .wakes
            .iter()
            .filter(|w| w.thread_id == thread_id && w.sent_ms >= since_ms)
            .count();
        sent + self
            .outbox
            .iter()
            .filter(|q| q.wake.thread_id == thread_id)
            .count()
    }

    pub fn queue(&mut self, queued: Queued) {
        self.outbox.push(queued);
    }

    /// Removes and returns the wakes that go out now, one batch per conversation, oldest first. A
    /// conversation is due once its oldest stop is `BUNDLE_MS` old or it has a question or approval.
    pub fn take_due(&mut self, now_ms: i64) -> Vec<Vec<Queued>> {
        let mut batches: Vec<Vec<Queued>> = Vec::new();
        for queued in std::mem::take(&mut self.outbox) {
            match batches.iter_mut().find(|batch| {
                batch[0].destination() == queued.destination() && batch[0].sent_as == queued.sent_as
            }) {
                Some(batch) => batch.push(queued),
                None => batches.push(vec![queued]),
            }
        }
        let mut due = Vec::new();
        for mut batch in batches {
            batch.sort_by_key(|q| q.event_ms);
            if batch[0].sent_as.is_some() {
                due.push(batch);
            } else if batch.iter().any(Queued::urgent) || now_ms - batch[0].event_ms >= BUNDLE_MS {
                let rest = batch.split_off(batch.len().min(BUNDLE_MAX));
                self.outbox.extend(rest);
                due.push(batch);
            } else {
                self.outbox.extend(batch);
            }
        }
        due
    }

    /// Milliseconds until the next batch is due, if anything is waiting.
    pub fn next_due_in(&self, now_ms: i64) -> Option<i64> {
        self.outbox
            .iter()
            .map(|q| {
                if q.urgent() {
                    0
                } else {
                    (q.event_ms + BUNDLE_MS - now_ms).max(0)
                }
            })
            .min()
    }

    /// Records a sent message. A newer send for the thread replaces whatever the cap was holding.
    pub fn add_wake(&mut self, record: WakeRecord) {
        self.held.retain(|h| h.wake.thread_id != record.thread_id);
        self.wakes.push(record);
    }

    /// Keeps one held stop per thread; the newest wins.
    pub fn hold(&mut self, wake: Wake, event_ms: i64) {
        self.held.retain(|h| h.wake.thread_id != wake.thread_id);
        self.held.push(HeldWake { wake, event_ms });
    }

    /// Removes and returns the held stops whose thread has room in the hour window that starts at
    /// `since_ms`. A stop that was already sent is dropped.
    pub fn take_due_held(&mut self, since_ms: i64) -> Vec<HeldWake> {
        let (due, waiting): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.held).into_iter().partition(|h| {
                cap(self.wakes_for_thread_since(&h.wake.thread_id, since_ms)) == Cap::Send
            });
        self.held = waiting;
        due.into_iter()
            .filter(|h| !self.already_sent(&h.wake.send_id))
            .collect()
    }

    pub fn conversation_for(&self, bot: &str, thread_id: &str) -> Option<&str> {
        self.conversations
            .iter()
            .find(|c| c.bot == bot && c.thread_id == thread_id)
            .map(|c| c.conversation_id.as_str())
    }

    pub fn remember_conversation(&mut self, bot: &str, thread_id: &str, id: &str, now_ms: i64) {
        match self
            .conversations
            .iter_mut()
            .find(|c| c.bot == bot && c.thread_id == thread_id)
        {
            Some(known) => {
                known.conversation_id = id.to_owned();
                known.used_ms = now_ms;
            }
            None => self.conversations.push(Conversation {
                bot: bot.to_owned(),
                thread_id: thread_id.to_owned(),
                conversation_id: id.to_owned(),
                used_ms: now_ms,
            }),
        }
    }

    /// Sent, or waiting in the outbox to be sent.
    pub fn already_sent(&self, send_id: &str) -> bool {
        self.wakes.iter().any(|w| w.send_id == send_id)
            || self.outbox.iter().any(|q| q.wake.send_id == send_id)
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
        .filter(|w| !w.notice && day_of(w.sent_ms) == day)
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

/// The days that are over and have waited out the follow-up window, and are not yet logged.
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
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_dedicated_conversation_is_reused_per_bot_and_thread_only() {
        let mut state = State::default();
        state.remember_conversation("bot-a", "t1", "conv-1", 10);
        assert_eq!(state.conversation_for("bot-a", "t1"), Some("conv-1"));
        assert_eq!(state.conversation_for("bot-a", "t2"), None);
        assert_eq!(state.conversation_for("bot-b", "t1"), None);
        state.remember_conversation("bot-a", "t1", "conv-1", 20);
        assert_eq!(state.conversations.len(), 1);
        assert_eq!(state.conversations[0].used_ms, 20);
    }

    #[test]
    fn a_state_file_from_before_conversations_still_loads() {
        let old = r#"{"cursors":{},"wakes":[],"last_logged_day":null,"last_auth_alert_day":null,"counts":{}}"#;
        let state: State = serde_json::from_str(old).unwrap();
        assert!(state.conversations.is_empty() && state.held.is_empty());
    }

    fn held_wake(thread: &str, ordinal: u32) -> Wake {
        Wake {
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
        // Two sends age out of the window: 5 left, so there is room again.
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
        }
    }

    #[test]
    fn stops_for_one_conversation_within_a_minute_go_out_as_one_message() {
        use crate::decide::WakeKind::{Failed, Parked};
        let mut state = State::default();
        state.queue(queued("t1", Some("conv-1"), Parked, 0));
        state.queue(queued("t2", Some("conv-1"), Failed, 20_000));
        state.queue(queued("t3", None, Parked, 10_000));
        assert!(
            state.take_due(BUNDLE_MS - 1).is_empty(),
            "nothing is a minute old yet"
        );
        assert_eq!(state.next_due_in(30_000), Some(BUNDLE_MS - 30_000));
        let due = state.take_due(BUNDLE_MS);
        assert_eq!(due.len(), 1);
        let threads: Vec<&str> = due[0].iter().map(|q| q.wake.thread_id.as_str()).collect();
        assert_eq!(threads, ["t1", "t2"], "same conversation, oldest first");
        assert_eq!(
            state.outbox.len(),
            1,
            "another conversation keeps its own minute"
        );
        assert_eq!(state.take_due(BUNDLE_MS + 10_000).len(), 1);
        assert!(state.outbox.is_empty());
    }

    #[test]
    fn a_question_goes_out_at_once_and_takes_what_waits_for_its_conversation() {
        use crate::decide::WakeKind::{Parked, Question};
        let mut state = State::default();
        state.queue(queued("t1", Some("conv-1"), Parked, 1_000));
        state.queue(queued("t2", Some("conv-1"), Question, 2_000));
        assert_eq!(state.next_due_in(2_000), Some(0));
        let due = state.take_due(2_000);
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
        let due = state.take_due(BUNDLE_MS + 100);
        assert_eq!(due[0].len(), BUNDLE_MAX);
        assert_eq!(state.take_due(BUNDLE_MS + 100)[0].len(), 2);
    }

    #[test]
    fn a_retry_resends_the_same_message_and_a_newer_stop_waits_for_the_next() {
        use crate::decide::WakeKind::Parked;
        let mut state = State::default();
        state.queue(queued("t1", Some("conv-1"), Parked, 0));
        state.queue(queued("t2", Some("conv-1"), Parked, 1_000));
        let mut tried = state.take_due(BUNDLE_MS + 1_000).remove(0);
        for q in &mut tried {
            q.sent_as = Some("bundle-1".into());
        }
        state.outbox.extend(tried);
        state.queue(queued("t3", Some("conv-1"), Parked, 0));
        let due = state.take_due(BUNDLE_MS + 2_000);
        let threads: Vec<Vec<&str>> = due
            .iter()
            .map(|b| b.iter().map(|q| q.wake.thread_id.as_str()).collect())
            .collect();
        assert_eq!(threads, [vec!["t1", "t2"], vec!["t3"]]);
    }
}
