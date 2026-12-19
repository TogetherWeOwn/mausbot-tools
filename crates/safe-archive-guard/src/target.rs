use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{File, Metadata};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rustix::fs::{CWD, Dir, Mode, OFlags, ResolveFlags, openat2};

use crate::Check;

const IDLE: Duration = Duration::from_secs(3600);
const INVALID: &str = "target_unavailable";

pub type Id = (u64, u64);

pub fn id(meta: &Metadata) -> Id {
    (meta.dev(), meta.ino())
}

#[derive(Debug, PartialEq)]
pub struct Target {
    root: PathBuf,
    parents: HashSet<Id>,
    members: HashSet<Id>,
    entries: HashMap<PathBuf, Stamp>,
}

#[derive(Debug, PartialEq)]
struct Stamp {
    id: Id,
    modified: SystemTime,
    changed: (i64, i64),
    size: u64,
}

fn settled(now: SystemTime, modified: SystemTime) -> bool {
    now.duration_since(modified).is_ok_and(|age| age >= IDLE)
}

// Apply the no-symlink rule to every path component, including during descent.
fn open(path: &Path, flags: OFlags) -> Check<File> {
    openat2(
        CWD,
        path,
        flags | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::NO_SYMLINKS,
    )
    .map(File::from)
    .map_err(|_| INVALID)
}

impl Target {
    pub fn inspect(path: &Path, now: SystemTime) -> Check<Self> {
        let root_file = open(path, OFlags::PATH)?;
        let root = path.canonicalize().map_err(|_| INVALID)?;
        let mut parents = HashSet::new();
        for parent in root.ancestors().skip(1) {
            parents.insert(id(&parent.metadata().map_err(|_| INVALID)?));
        }
        let mut target = Self {
            root: root.clone(),
            parents,
            members: HashSet::new(),
            entries: HashMap::new(),
        };
        let mut pending = vec![root];
        while let Some(entry) = pending.pop() {
            let file = open(&entry, OFlags::PATH)?;
            let meta = file.metadata().map_err(|_| INVALID)?;
            let modified = meta.modified().map_err(|_| INVALID)?;
            if !settled(now, modified) {
                return Err("recently_modified");
            }
            let key = id(&meta);
            if !target.members.insert(key) && meta.is_dir() {
                return Err(INVALID);
            }
            if meta.is_dir() {
                let dir = open(&entry, OFlags::DIRECTORY | OFlags::NOATIME)?;
                if id(&dir.metadata().map_err(|_| INVALID)?) != key {
                    return Err("evidence_changed");
                }
                for child in Dir::new(dir).map_err(|_| INVALID)? {
                    let child = child.map_err(|_| INVALID)?;
                    let name = child.file_name().to_bytes();
                    if !matches!(name, b"." | b"..") {
                        pending.push(entry.join(OsStr::from_bytes(name)));
                    }
                }
            } else if !meta.is_file() {
                return Err(INVALID);
            }
            target.entries.insert(
                entry,
                Stamp {
                    id: key,
                    modified,
                    changed: (meta.ctime(), meta.ctime_nsec()),
                    size: meta.len(),
                },
            );
        }
        if target.entries[&target.root].id != id(&root_file.metadata().map_err(|_| INVALID)?) {
            return Err("evidence_changed");
        }
        Ok(target)
    }

    pub fn contains(&self, path: &Path, key: Id) -> bool {
        path.starts_with(&self.root) || self.members.contains(&key)
    }

    pub fn overlaps(&self, path: &Path, key: Id) -> bool {
        self.contains(path, key) || self.root.starts_with(path) || self.parents.contains(&key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_boundary_is_idle_but_future_times_never_are() {
        let now = SystemTime::now();
        assert!(settled(now, now - IDLE));
        assert!(!settled(now, now - IDLE + Duration::from_nanos(1)));
        assert!(!settled(now, now + IDLE));
    }
}
