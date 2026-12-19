use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use chrono::DateTime;
use percent_encoding::{NON_ALPHANUMERIC, percent_encode};
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;

use crate::Check;
use crate::target::{Id, Target, id};

const INVALID: &str = "state_probe_unavailable";

// Include live runs even on settled or archived threads. A run with no thread
// must surface as an unreadable row, never disappear in an inner join.
const THREADS: &str = "
    WITH live AS (
        SELECT DISTINCT thread_id, 1 AS busy FROM orchestration_v2_projection_runs
        WHERE status IS NULL OR status NOT IN
            ('completed', 'interrupted', 'failed', 'cancelled', 'rolled_back')
    )
    SELECT t.payload_json, p.workspace_root, live.busy IS NOT NULL, t.archived_at, t.deleted_at
    FROM orchestration_v2_projection_threads AS t
    FULL JOIN live ON live.thread_id = t.thread_id
    LEFT JOIN projection_projects AS p ON p.project_id = t.project_id";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Thread {
    worktree_path: serde_json::Value,
    settled_at: Option<String>,
}

// SQLite accepts partial times and normalizes impossible dates. Check every
// marker before letting any one of them remove a workspace from consideration.
fn inactive(busy: bool, markers: [Option<String>; 3]) -> Check<bool> {
    for stamp in markers.iter().flatten() {
        let time = DateTime::parse_from_rfc3339(stamp).map_err(|_| INVALID)?;
        // T3 uses a literal T and ordinary seconds. Chrono also accepts a
        // space separator and represents second 60 with excess nanoseconds.
        if !stamp.is_ascii()
            || stamp.as_bytes().get(10) != Some(&b'T')
            || time.timestamp_subsec_nanos() >= 1_000_000_000
        {
            return Err(INVALID);
        }
    }
    Ok(!busy && markers.iter().any(Option::is_some))
}

pub struct State {
    db: Connection,
    original: PathBuf,
    path: PathBuf,
    key: Id,
    version: i64,
}

fn version(db: &Connection) -> Check<i64> {
    db.query_row("PRAGMA data_version", [], |row| row.get(0))
        .map_err(|_| INVALID)
}

fn database_file(path: &Path, target: &Target) -> Check<Id> {
    let meta = fs::symlink_metadata(path).map_err(|_| INVALID)?;
    // A second name for the database could bypass its WAL.
    if !meta.is_file() || meta.nlink() != 1 || target.contains(path, id(&meta)) {
        return Err(INVALID);
    }
    Ok(id(&meta))
}

impl State {
    pub fn open(path: &Path, target: &Target) -> Check<Self> {
        let original = path.to_owned();
        let path = path.canonicalize().map_err(|_| INVALID)?;
        let key = database_file(&path, target)?;
        // SQLite can create sidecars even on a read-only connection. Never use
        // immutable=1 here: that would silently ignore committed WAL records.
        let mut header = [0; 20];
        File::open(&path)
            .and_then(|mut f| f.read_exact(&mut header))
            .map_err(|_| INVALID)?;
        if header[18..].contains(&2) {
            for suffix in ["-wal", "-shm"] {
                let mut sidecar = path.as_os_str().to_owned();
                sidecar.push(suffix);
                database_file(Path::new(&sidecar), target)?;
            }
        }
        let encoded = percent_encode(path.as_os_str().as_bytes(), NON_ALPHANUMERIC);
        let db = Connection::open_with_flags(
            format!("file:{encoded}?mode=ro&readonly_shm=1"),
            OpenFlags::SQLITE_OPEN_READ_ONLY
                | OpenFlags::SQLITE_OPEN_URI
                | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .map_err(|_| INVALID)?;
        db.execute_batch("PRAGMA temp_store=MEMORY; PRAGMA trusted_schema=OFF;")
            .map_err(|_| INVALID)?;
        let version = version(&db)?;
        Ok(Self {
            db,
            original,
            path,
            key,
            version,
        })
    }

    pub fn worktrees(&self, target: &Target) -> Check<HashSet<(PathBuf, Id)>> {
        let mut roots = HashSet::new();
        let mut stmt = self.db.prepare(THREADS).map_err(|_| INVALID)?;
        let mut rows = stmt.query([]).map_err(|_| INVALID)?;
        while let Some(row) = rows.next().map_err(|_| INVALID)? {
            let payload: String = row.get(0).map_err(|_| INVALID)?;
            let thread: Thread = serde_json::from_str(&payload).map_err(|_| INVALID)?;
            let busy: bool = row.get(2).map_err(|_| INVALID)?;
            let archived = row.get(3).map_err(|_| INVALID)?;
            let deleted = row.get(4).map_err(|_| INVALID)?;
            if inactive(busy, [archived, deleted, thread.settled_at])? {
                continue;
            }
            let path = match thread.worktree_path {
                serde_json::Value::String(p) => p,
                serde_json::Value::Null => row.get(1).map_err(|_| INVALID)?,
                _ => return Err(INVALID),
            };
            let path = Path::new(&path);
            if !path.is_absolute() {
                return Err(INVALID);
            }
            let root = path.canonicalize().map_err(|_| INVALID)?;
            let meta = root.metadata().map_err(|_| INVALID)?;
            if !meta.is_dir() {
                return Err(INVALID);
            }
            if target.overlaps(&root, id(&meta)) {
                return Err("active_t3_worktree_overlap");
            }
            roots.insert((root, id(&meta)));
        }
        if self.original.canonicalize().map_err(|_| INVALID)? != self.path
            || database_file(&self.path, target)? != self.key
            || version(&self.db)? != self.version
        {
            return Err("evidence_changed");
        }
        Ok(roots)
    }
}
