use std::fs;
use std::path::Path;

use serde::Deserialize;

use crate::{Check, Map, Policy, RESET, Window, read};

#[derive(Deserialize)]
pub struct Memory {
    version: u32,
    sections: Map<Section>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Section {
    List(Vec<Entry>),
    Wrapped { entries: Vec<Entry> },
}

#[derive(Deserialize)]
struct Entry {
    status: String,
    #[serde(default)]
    detail: String,
    #[serde(rename = "updatedAt")]
    updated_at: u64,
}

pub fn memory(memory: Memory, window: Window, check: &mut Check) {
    if !matches!(memory.version, 1 | 2) {
        check.unknown("unsupported memory store", 0);
        return;
    }
    for section in memory.sections.values() {
        let (Section::List(entries) | Section::Wrapped { entries }) = section;
        for entry in entries {
            check.examined += 1;
            if !window.valid(entry.updated_at)
                || !matches!(
                    entry.status.as_str(),
                    "accepted" | "proposed" | "superseded" | "deleted"
                )
            {
                check.unknown("invalid memory status or timestamp", check.examined);
            } else if entry.status == "accepted" {
                if entry.updated_at < RESET {
                    check.issue("review accepted memory from before reset", check.examined);
                }
                if ephemeral(&entry.detail) {
                    check.issue("replace temporary memory path", check.examined);
                }
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
pub enum Bots {
    List(Vec<Bot>),
    Wrapped { bots: Vec<Bot> },
}

#[derive(Deserialize)]
pub struct Bot {
    id: String,
    #[serde(default)]
    soul: String,
}

pub fn bots(data: Bots, check: &mut Check) {
    let (Bots::List(bots) | Bots::Wrapped { bots }) = data;
    if bots.is_empty() {
        check.unknown("empty bot inventory", 0);
    }
    check.examined = bots.len();
    for (i, bot) in bots.iter().enumerate() {
        if bot.id.trim().is_empty() {
            check.unknown("missing bot identity", i + 1);
        }
        if ephemeral(&bot.soul) {
            check.issue("replace temporary path in bot instructions", i + 1);
        }
    }
}

pub fn ephemeral(text: &str) -> bool {
    fn uuid(bytes: &[u8]) -> bool {
        bytes.iter().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => *b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
    }
    text.match_indices("task-workspaces/").any(|(at, prefix)| {
        let rest = &text.as_bytes()[at + prefix.len()..];
        rest.len() >= 73 && uuid(&rest[..36]) && rest[36] == b'/' && uuid(&rest[37..73])
    })
}

pub fn skills(omb: &Path, policy: Option<&Policy>) -> Check {
    let mut check = Check::default();
    let mut copies = Map::new();
    for root in [
        "skills-library/skills",
        "skills-for-all-bots/mine/skills",
        "workspace-skills/skills",
    ] {
        let dir = omb.join(root);
        if root == "workspace-skills/skills" && matches!(dir.try_exists(), Ok(false)) {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            check.unknown("skill root unavailable", 0);
            continue;
        };
        let mut files = Vec::new();
        for entry in entries {
            match entry {
                Ok(e) if e.path().is_dir() => files.push(e.path()),
                Ok(e) if e.path().is_file() => {}
                _ => check.unknown("unreadable skill directory", 0),
            }
        }
        files.sort();
        for path in files {
            check.examined += 1;
            let row = check.examined;
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                check.unknown("invalid skill name", row);
                continue;
            };
            let Ok(text) = read(&path.join("SKILL.md")) else {
                check.unknown("unreadable skill", row);
                continue;
            };
            if text.trim().is_empty() {
                check.unknown("empty skill", row);
            }
            if ephemeral(&text) {
                check.issue("replace temporary skill path", row);
            }
            if let Some((_, first)) = copies.get(name) {
                if first != &text {
                    check.issue("reconcile divergent skill copy", row);
                } else {
                    check.note("identical skill copy");
                }
            } else {
                copies.insert(name.to_owned(), (row, text));
            }
        }
    }
    if copies.is_empty() {
        check.unknown("empty skill inventory", 0);
    }
    if let Some(policy) = policy {
        for (old, new) in &policy.superseded {
            if let Some((row, _)) = copies.get(old)
                && copies.contains_key(new)
            {
                check.issue("retire superseded skill", *row);
            }
        }
    } else {
        check.unknown("skill replacement policy unavailable", 0);
    }
    check
}
