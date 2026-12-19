use std::collections::HashMap;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::Check;
use crate::target::{Id, Target, id};

const INVALID: &str = "process_probe_unavailable";

pub type Snapshot = HashMap<PathBuf, (PathBuf, Id)>;

pub fn inspect(target: &Target) -> Check<Snapshot> {
    let proc = Path::new("/proc");
    let mounts = fs::read_to_string("/proc/self/mounts").map_err(|_| INVALID)?;
    let visible = mounts.lines().any(|line| {
        let mut fields = line.split_whitespace();
        fields.nth(1) == Some("/proc")
            && fields.next() == Some("proc")
            && fields.next().is_some_and(|s| {
                !s.split(',')
                    .any(|o| o.starts_with("hidepid=") && o != "hidepid=0")
            })
    });
    if !visible {
        return Err(INVALID);
    }
    let snapshot = scan(proc, target)?;
    for pid in [1, std::process::id()] {
        if !snapshot.contains_key(&proc.join(pid.to_string())) {
            return Err(INVALID);
        }
    }
    Ok(snapshot)
}

pub fn scan(proc: &Path, target: &Target) -> Check<Snapshot> {
    let mut snapshot = HashMap::new();
    for entry in fs::read_dir(proc).map_err(|_| INVALID)? {
        let entry = entry.map_err(|_| INVALID)?;
        if !entry.file_name().as_bytes().iter().all(u8::is_ascii_digit) {
            continue;
        }
        let pid = entry.path();
        snapshot.insert(
            pid.clone(),
            (PathBuf::new(), id(&entry.metadata().map_err(|_| INVALID)?)),
        );
        // A worker can unshare its descriptor table or filesystem state.
        // The task list includes the leader, so inspect each thread exactly once.
        let tasks = pid.join("task");
        let expected = thread_count(&pid)?;
        let mut seen = 0;
        for task in fs::read_dir(&tasks).map_err(|_| INVALID)? {
            let task = task.map_err(|_| INVALID)?;
            let meta = task.metadata().map_err(|_| INVALID)?;
            if !meta.is_dir() || !task.file_name().as_bytes().iter().all(u8::is_ascii_digit) {
                return Err(INVALID);
            }
            let path = task.path();
            if snapshot
                .insert(path.clone(), (PathBuf::new(), id(&meta)))
                .is_some()
            {
                return Err(INVALID);
            }
            scan_task(&path, target, &mut snapshot)?;
            seen += 1;
        }
        if !snapshot.contains_key(&tasks.join(entry.file_name()))
            || seen != expected
            || thread_count(&pid)? != expected
        {
            return Err(INVALID);
        }
    }
    if snapshot.is_empty() {
        return Err(INVALID);
    }
    Ok(snapshot)
}

fn thread_count(pid: &Path) -> Check<usize> {
    let status = fs::read_to_string(pid.join("status")).map_err(|_| INVALID)?;
    status
        .lines()
        .find_map(|line| line.strip_prefix("Threads:"))
        .and_then(|value| value.trim().parse().ok())
        .ok_or(INVALID)
}

fn scan_task(task: &Path, target: &Target, snapshot: &mut Snapshot) -> Check<()> {
    for (link, reason) in [("cwd", "active_process_cwd"), ("exe", "live_executable")] {
        let path = task.join(link);
        let (resolved, key) = resolve(&path, false).map_err(|_| INVALID)?;
        if target.overlaps(&resolved, key) {
            return Err(reason);
        }
        snapshot.insert(path, (resolved, key));
    }
    // Keep the iterator alive while inspecting our own directory descriptor.
    for fd in fs::read_dir(task.join("fd")).map_err(|_| INVALID)? {
        let path = fd.map_err(|_| INVALID)?.path();
        let (resolved, key) = resolve(&path, true).map_err(|_| INVALID)?;
        if target.contains(&resolved, key) {
            return Err("open_file_descriptor");
        }
        snapshot.insert(path, (resolved, key));
    }
    Ok(())
}

fn resolve(link: &Path, descriptor: bool) -> io::Result<(PathBuf, Id)> {
    let dest = fs::read_link(link)?;
    let key = id(&link.metadata()?);
    if descriptor
        && [b"pipe:[".as_slice(), b"socket:[", b"anon_inode:"]
            .iter()
            .any(|prefix| dest.as_os_str().as_bytes().starts_with(prefix))
    {
        return Ok((dest, key));
    }
    if !dest.is_absolute() || dest.as_os_str().as_bytes().ends_with(b" (deleted)") {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let resolved = dest.canonicalize()?;
    // The spelling may now refer to a replacement or to another mount namespace.
    if id(&resolved.metadata()?) != key {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok((resolved, key))
}
