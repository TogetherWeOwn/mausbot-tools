mod automation;
mod hygiene;
mod routing;

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

const RESET: u64 = 1_796_947_200_000; // 2026-12-11 00:00 UTC
const DAY: u64 = 86_400_000;
type Error = &'static str;
type Map<T> = BTreeMap<String, T>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    default: String,
    approval: String,
    #[serde(default)]
    projects: Map<String>,
    superseded: Map<String>,
}

impl Policy {
    fn validate(&self) -> Result<(), Error> {
        if self.default.trim().is_empty()
            || self.approval.trim().is_empty()
            || self.default == self.approval
            || self.superseded.is_empty()
            || self.superseded.iter().any(|(old, new)| old == new)
            || self
                .projects
                .iter()
                .chain(&self.superseded)
                .any(|(key, value)| key.trim().is_empty() || value.trim().is_empty())
        {
            return Err("invalid doctor policy");
        }
        Ok(())
    }
}

// Only static descriptions, counts and one-based positions can cross the output boundary.
#[derive(Default, Serialize)]
struct Check {
    examined: usize,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    observations: BTreeMap<&'static str, usize>,
    issues: BTreeMap<&'static str, Vec<usize>>,
    history: BTreeMap<&'static str, usize>,
    unavailable: BTreeMap<Error, Vec<usize>>,
}

impl Check {
    fn note(&mut self, what: &'static str) {
        *self.observations.entry(what).or_default() += 1;
    }

    fn issue(&mut self, rule: &'static str, row: usize) {
        self.issues.entry(rule).or_default().push(row);
    }

    fn unknown(&mut self, why: Error, row: usize) {
        self.unavailable.entry(why).or_default().push(row);
    }

    fn incident(&mut self, current: bool, rule: &'static str, row: usize) {
        if current {
            self.issue(rule, row);
        } else {
            *self.history.entry(rule).or_default() += 1;
        }
    }

    fn input<T>(&mut self, result: Result<T, Error>) -> Option<T> {
        result.map_err(|why| self.unknown(why, 0)).ok()
    }
}

#[derive(Clone, Copy)]
struct Window {
    now: u64,
    since: u64,
}

impl Window {
    fn valid(self, ms: u64) -> bool {
        // Reject seconds accidentally supplied in place of Unix milliseconds.
        (1_000_000_000_000..=self.now).contains(&ms)
    }
}

fn read(path: &Path) -> Result<String, Error> {
    let metadata = fs::metadata(path).map_err(|_| "missing or inaccessible")?;
    if !metadata.is_file() {
        return Err("expected regular file");
    }
    fs::read_to_string(path).map_err(|_| "unreadable or invalid UTF-8")
}

fn load<T: DeserializeOwned>(path: &Path) -> Result<T, Error> {
    serde_json::from_str(&read(path)?).map_err(|_| "invalid JSON or schema")
}

fn millis(time: SystemTime) -> Option<u64> {
    time.duration_since(UNIX_EPOCH)
        .ok()?
        .as_millis()
        .try_into()
        .ok()
}

fn activity<T: DeserializeOwned>(path: &Path, window: Window, check: &mut Check) -> Option<T> {
    let modified = fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(millis);
    let data = check.input(load(path))?;
    if !modified.is_some_and(|ms| (window.now - DAY..=window.now).contains(&ms)) {
        check.unknown("activity file stale or timestamp invalid", 0);
    }
    Some(data)
}

#[derive(Deserialize)]
struct Settings {
    quiet: Quiet,
}

#[derive(Deserialize)]
struct Quiet {
    omb_max_busy_threads: i64,
}

fn audit(omb: &Path, settings: &Path, config: &Path, state: &Path, window: Window) -> ExitCode {
    let mut results = BTreeMap::new();
    let mut policy_check = Check::default();
    let policy = policy_check.input(load::<Policy>(&config.join("doctor.json")).and_then(|p| {
        p.validate()?;
        Ok(p)
    }));
    policy_check.examined = usize::from(policy.is_some());
    results.insert("doctor", policy_check);

    let mut routes = Check::default();
    if let Some(data) = routes.input(load(&config.join("routes.json"))) {
        routing::routes(data, policy.as_ref(), &mut routes);
    }
    results.insert("routes", routes);

    let mut wakes = Check::default();
    if let Some(data) = wakes.input(load(&state.join("state.json"))) {
        routing::wakes(data, window, &mut wakes);
    }
    results.insert("wakes", wakes);
    let mut heartbeat = Check::default();
    if let Some(ms) = heartbeat.input(
        read(&state.join("heartbeat"))
            .and_then(|s| s.trim().parse().map_err(|_| "invalid heartbeat")),
    ) {
        heartbeat.examined = 1;
        routing::fresh(ms, window, &mut heartbeat);
    }
    results.insert("heartbeat", heartbeat);

    let mut updater = Check::default();
    if let Some(data) = updater.input(load::<Settings>(settings)) {
        updater.examined = 1;
        if data.quiet.omb_max_busy_threads != 0 {
            updater.issue("set quiet.omb_max_busy_threads to zero", 1);
        }
    }
    results.insert("updater", updater);

    let mut routines = Check::default();
    if let Some(data) = activity(&omb.join("routines.json"), window, &mut routines) {
        automation::routines(data, window, &mut routines);
    }
    results.insert("routines", routines);
    let events = omb.join("routines-events.json");
    if !matches!(events.try_exists(), Ok(false)) {
        let mut check = Check::default();
        if let Some(data) = activity(&events, window, &mut check) {
            automation::routines(data, window, &mut check);
        }
        results.insert("event_routines", check);
    }

    let mut hooks = Check::default();
    if let Some(data) = activity(&omb.join("webhooks.json"), window, &mut hooks) {
        let events = omb.join("webhooks-events.json");
        let extra = if matches!(events.try_exists(), Ok(false)) {
            None
        } else {
            hooks.input(load(&events))
        };
        automation::webhooks(data, extra, window, &mut hooks);
    }
    results.insert("webhooks", hooks);

    let mut memory = Check::default();
    if let Some(data) = memory.input(load(&omb.join("team-memory.json"))) {
        hygiene::memory(data, window, &mut memory);
    }
    results.insert("team_memory", memory);
    let mut bots = Check::default();
    if let Some(data) = bots.input(load(&omb.join("bots.json"))) {
        hygiene::bots(data, &mut bots);
    }
    results.insert("bots", bots);
    results.insert("skills", hygiene::skills(omb, policy.as_ref()));

    let (status, code) = if results.values().any(|c| !c.unavailable.is_empty()) {
        ("incomplete", 3)
    } else if results.values().any(|c| !c.issues.is_empty()) {
        ("defects", 2)
    } else {
        ("clean", 0)
    };
    let report = serde_json::json!({
        "checked_at_ms": window.now, "since_ms": window.since,
        "all_ok": code == 0, "status": status, "results": results,
    });
    if writeln!(io::stdout().lock(), "{report:#}").is_err() {
        return ExitCode::from(3);
    }
    ExitCode::from(code)
}

fn main() -> ExitCode {
    let args: Vec<PathBuf> = env::args_os().skip(1).map(PathBuf::from).collect();
    let usage = "Usage: omb-doctor OMB_DIR UPDATER_SETTINGS\nSet T3_WAKE_CONFIG_DIR and T3_WAKE_STATE_DIR to the input directories.";
    if args == [Path::new("--help")] {
        println!("{usage}");
        return ExitCode::SUCCESS;
    }
    let dir = |name| {
        env::var_os(name)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    };
    let ([omb, settings], Some(config), Some(state)) = (
        args.as_slice(),
        dir("T3_WAKE_CONFIG_DIR"),
        dir("T3_WAKE_STATE_DIR"),
    ) else {
        eprintln!("{usage}");
        return ExitCode::from(1);
    };
    if omb.as_os_str().is_empty() || settings.as_os_str().is_empty() {
        eprintln!("{usage}");
        return ExitCode::from(1);
    }
    let Some(now) = millis(SystemTime::now()).filter(|&t| t >= RESET) else {
        eprintln!("Clock predates the audit baseline");
        return ExitCode::from(3);
    };
    audit(
        omb,
        settings,
        &config,
        &state,
        Window {
            now,
            since: (now - DAY).max(RESET),
        },
    )
}

#[cfg(test)]
mod tests;
