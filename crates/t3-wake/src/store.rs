//! What t3-wake remembers between ticks, and the daily measure computed from it.
//! One JSON file, written to a temporary path and renamed into place.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::clock::{day_end_ms, day_of};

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

    pub fn count_today(&mut self, now_ms: i64) -> &mut DayCounts {
        self.counts.entry(day_of(now_ms)).or_default()
    }

    pub fn wakes_for_thread_since(&self, thread_id: &str, since_ms: i64) -> usize {
        self.wakes
            .iter()
            .filter(|w| w.thread_id == thread_id && w.sent_ms >= since_ms)
            .count()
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

    pub fn already_sent(&self, send_id: &str) -> bool {
        self.wakes.iter().any(|w| w.send_id == send_id)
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
        assert!(state.conversations.is_empty());
    }

    #[test]
    fn missing_state_file_is_a_fresh_start() {
        let state = State::load(Path::new("/nonexistent/t3-wake/state.json")).unwrap();
        assert!(state.cursors.is_empty() && state.wakes.is_empty());
    }
}
