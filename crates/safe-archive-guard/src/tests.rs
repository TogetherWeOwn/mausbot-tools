use std::fs::{self, File};
use std::os::unix::fs::symlink;
use std::process::Command;
use std::time::Duration;

use rusqlite::Connection;
use serde_json::json;
use tempfile::tempdir;

use super::*;

fn settle(path: &Path) {
    File::open(path)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(7200))
        .unwrap();
}

fn fixture(path: &Path) -> Connection {
    let db = Connection::open(path).unwrap();
    db.execute_batch(
        "
        CREATE TABLE projection_projects(project_id TEXT, workspace_root TEXT);
        CREATE TABLE orchestration_v2_projection_threads(
            thread_id TEXT, project_id TEXT, payload_json TEXT, deleted_at TEXT, archived_at TEXT);
        CREATE TABLE orchestration_v2_projection_runs(thread_id TEXT, status TEXT);
    ",
    )
    .unwrap();
    db
}

#[test]
fn active_worktrees_protect_parents_and_children_even_through_aliases() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let project = root.join("project");
    let deps = project.join("deps");
    let binary = deps.join("test-program");
    let sibling = root.join("project-old");
    fs::create_dir_all(&deps).unwrap();
    fs::write(&binary, b"fixture").unwrap();
    fs::create_dir(&sibling).unwrap();
    symlink(&deps, root.join("alias")).unwrap();
    for path in [&binary, &deps, &project, &sibling] {
        settle(path);
    }

    let path = root.join("state?#.sqlite");
    let db = fixture(&path);
    db.execute(
        "INSERT INTO projection_projects VALUES('p', ?)",
        [project.to_str()],
    )
    .unwrap();
    let payload = json!({"worktreePath": root.join("alias"), "settledAt": null});
    db.execute(
        "INSERT INTO orchestration_v2_projection_threads VALUES('t','p',?,NULL,NULL)",
        [payload.to_string()],
    )
    .unwrap();
    let check = |target: &Path| verify(&path, target, |_| Ok(Default::default()));
    let overlap = Err("active_t3_worktree_overlap");
    for target in [&project, &deps, &binary] {
        assert_eq!(check(target), overlap);
    }
    assert_eq!(check(&sibling), Ok(()));
    db.execute(
        "UPDATE orchestration_v2_projection_threads SET payload_json = ?",
        [json!({"worktreePath": null, "settledAt":"2020-01-01T00:00:00Z"}).to_string()],
    )
    .unwrap();
    assert_eq!(check(&binary), Ok(()));
    db.execute_batch("INSERT INTO orchestration_v2_projection_runs VALUES('t','running')")
        .unwrap();
    assert_eq!(check(&binary), overlap);
    db.execute_batch(
        "UPDATE orchestration_v2_projection_threads SET archived_at = '2020-01-01T00:00:00Z'",
    )
    .unwrap();
    assert_eq!(check(&binary), overlap);
    db.execute_batch("UPDATE orchestration_v2_projection_runs SET status = 'completed'")
        .unwrap();
    assert_eq!(check(&binary), Ok(()));
}

#[test]
fn all_lifecycle_timestamps_must_be_valid_before_a_worktree_can_be_idle() {
    let dir = tempdir().unwrap();
    let target = dir.path().join("project");
    fs::create_dir(&target).unwrap();
    settle(&target);
    let path = dir.path().join("statev2.sqlite");
    let db = fixture(&path);
    let check = |[archived, deleted, settled]: [Option<&str>; 3]| {
        db.execute_batch("DELETE FROM orchestration_v2_projection_threads")
            .unwrap();
        let payload = json!({"worktreePath": target, "settledAt": settled});
        db.execute(
            "INSERT INTO orchestration_v2_projection_threads VALUES('t','p',?,?,?)",
            (payload.to_string(), deleted, archived),
        )
        .unwrap();
        verify(&path, &target, |_| Ok(Default::default()))
    };

    let overlap = Err("active_t3_worktree_overlap");
    let invalid = Err("state_probe_unavailable");
    let valid = Some("2024-02-29T23:59:59.000Z");
    assert_eq!(check([None; 3]), overlap);
    for (column, bad) in ["0", "12:34", "2026-02-31T23:59:59.000Z"]
        .into_iter()
        .enumerate()
    {
        let mut times = [None; 3];
        times[column] = Some(bad);
        assert_eq!(check(times), invalid, "{bad}");
        times[column] = valid;
        assert_eq!(check(times), Ok(()));

        // A valid marker must never hide a malformed one in the same row.
        let mut mixed = [valid; 3];
        for malformed in [
            "2025-02-29T12:34:56Z",
            "2024-02-29T12:34:56",
            "2024-02-29T24:00:00Z",
            "2024-02-29 12:34:56Z",
            "2024-02-29T12:34:60Z",
            "2024-02-29T12:34:56Zjunk",
        ] {
            mixed[column] = Some(malformed);
            assert_eq!(check(mixed), invalid, "{mixed:?}");
        }
    }
    assert_eq!(
        check([None, Some("2024-03-01T00:30:00+01:00"), None]),
        Ok(())
    );
    assert_eq!(check([valid; 3]), Ok(()));
    db.execute_batch("INSERT INTO orchestration_v2_projection_runs VALUES('t','running')")
        .unwrap();
    assert_eq!(check([valid; 3]), overlap);
    assert_eq!(check([valid, valid, Some("0")]), invalid);
}

#[test]
fn missing_or_partial_state_never_means_idle() {
    let dir = tempdir().unwrap();
    let target = dir.path().join("idle");
    fs::write(&target, b"fixture").unwrap();
    settle(&target);
    let path = dir.path().join("statev2.sqlite");
    let check = || verify(&path, &target, |_| Ok(Default::default()));
    let denied = Err("state_probe_unavailable");
    assert_eq!(check(), denied);
    assert!(!path.exists());
    let db = fixture(&path);
    for payload in [
        "{",
        "{}",
        r#"{"worktreePath":null}"#,
        r#"{"worktreePath":"relative"}"#,
    ] {
        db.execute(
            "INSERT INTO orchestration_v2_projection_threads VALUES('t','p',?,NULL,NULL)",
            [payload],
        )
        .unwrap();
        assert_eq!(check(), denied);
        db.execute_batch("DELETE FROM orchestration_v2_projection_threads")
            .unwrap();
    }
    db.execute_batch("INSERT INTO orchestration_v2_projection_runs VALUES('missing','running')")
        .unwrap();
    assert_eq!(check(), denied);
    db.execute_batch("DROP TABLE orchestration_v2_projection_runs")
        .unwrap();
    assert_eq!(check(), denied);
}

#[test]
fn a_live_binary_needs_neither_a_matching_cwd_nor_an_open_descriptor() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let deps = root.join("deps");
    let proc = root.join("proc");
    fs::create_dir(&deps).unwrap();
    fs::create_dir(&proc).unwrap();
    let binary = deps.join("test-program");
    fs::copy("/bin/sleep", &binary).unwrap();
    let alias = root.join("other-name");
    fs::hard_link(&binary, &alias).unwrap();
    settle(&binary);
    settle(&deps);
    let mut child = Command::new(&binary)
        .arg("60")
        .current_dir(&proc)
        .spawn()
        .unwrap();
    // Only expose the process we started to the probe.
    let link = proc.join(child.id().to_string());
    let result = symlink(format!("/proc/{}", child.id()), &link);
    let inspect =
        |path| Target::inspect(path, SystemTime::now()).and_then(|t| processes::scan(&proc, &t));
    let tree = inspect(&deps);
    let hard_link = inspect(&alias);
    child.kill().unwrap();
    child.wait().unwrap();
    result.unwrap();
    assert_eq!(tree, Err("live_executable"));
    assert_eq!(hard_link, Err("live_executable"));
    assert_eq!(inspect(&deps), Err("process_probe_unavailable"));
}

fn idle_task(task: &Path, cwd: &Path) {
    fs::create_dir_all(task.join("fd")).unwrap();
    symlink(cwd, task.join("cwd")).unwrap();
    symlink(std::env::current_exe().unwrap(), task.join("exe")).unwrap();
}

#[test]
fn worker_only_descriptors_and_working_directories_protect_the_target() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let proc = root.join("proc");
    let pid = proc.join("1");
    let deps = root.join("deps");
    let file = deps.join("file");
    let worker = pid.join("task/2");
    idle_task(&pid, &proc);
    idle_task(&pid.join("task/1"), &proc);
    idle_task(&worker, &proc);
    fs::write(pid.join("status"), "Threads:\t2\n").unwrap();
    fs::create_dir(&deps).unwrap();
    fs::write(&file, b"fixture").unwrap();
    settle(&file);
    settle(&deps);
    let target = Target::inspect(&deps, SystemTime::now()).unwrap();
    let scan = || processes::scan(&proc, &target);
    assert!(scan().is_ok());
    symlink(&file, worker.join("fd/3")).unwrap();
    assert_eq!(scan(), Err("open_file_descriptor"));
    fs::remove_file(worker.join("fd/3")).unwrap();
    fs::remove_file(worker.join("cwd")).unwrap();
    assert_eq!(scan(), Err("process_probe_unavailable"));
    symlink(root, worker.join("cwd")).unwrap();
    assert_eq!(scan(), Err("active_process_cwd"));
    fs::remove_dir_all(&worker).unwrap();
    fs::write(pid.join("status"), "Threads:\t1\n").unwrap();
    assert!(scan().is_ok());
}

#[test]
fn partial_task_lists_or_changes_between_scans_never_clear_a_target() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let proc = root.join("proc");
    let pid = proc.join("1");
    let leader = pid.join("task/1");
    let worker = pid.join("task/2");
    let status = pid.join("status");
    let file = root.join("file");
    fs::write(&file, b"fixture").unwrap();
    settle(&file);
    let path = root.join("statev2.sqlite");
    fixture(&path);
    let check = || verify(&path, &file, |target| processes::scan(&proc, target));
    let invalid = Err("process_probe_unavailable");
    fs::create_dir_all(&pid).unwrap();
    fs::write(&status, "Threads:\t1\n").unwrap();
    assert_eq!(check(), invalid);
    idle_task(&worker, &proc);
    assert_eq!(check(), invalid); // missing leader
    fs::write(&status, "Threads:\t2\n").unwrap();
    idle_task(&leader, &proc);
    assert_eq!(check(), Ok(()));
    // Both scans see the same threads and neither sees a target overlap.
    // A worker changing just its own descriptor table still invalidates the scan.
    let fd = worker.join("fd/4");
    let changed = verify(&path, &file, |target| {
        let snapshot = processes::scan(&proc, target)?;
        if !fd.exists() {
            symlink(&path, &fd).unwrap();
        }
        Ok(snapshot)
    });
    assert_eq!(changed, Err("evidence_changed"));
    let changed = verify(&path, &file, |target| {
        let snapshot = processes::scan(&proc, target)?;
        if worker.exists() {
            fs::remove_dir_all(&worker).unwrap();
            fs::write(&status, "Threads:\t1\n").unwrap();
        }
        Ok(snapshot)
    });
    assert_eq!(changed, Err("evidence_changed"));
    fs::write(&status, "Threads:\t2\n").unwrap();
    assert_eq!(check(), invalid); // incomplete list
    idle_task(&worker, &proc);
    symlink(root.join("gone"), worker.join("fd/4")).unwrap();
    assert_eq!(check(), invalid);
    fs::remove_dir_all(worker.join("fd")).unwrap();
    assert_eq!(check(), invalid);
}

#[test]
fn recent_descendants_and_symlinks_are_never_skipped() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let child = root.join("child");
    let file = child.join("file");
    fs::create_dir(&child).unwrap();
    fs::write(&file, b"fixture").unwrap();
    settle(root);
    let inspect = |path: &Path| Target::inspect(path, SystemTime::now());
    assert_eq!(inspect(root), Err("recently_modified"));
    settle(&child);
    assert_eq!(inspect(root), Err("recently_modified"));
    settle(&file);
    assert!(inspect(root).is_ok());
    let alias = root.join("alias");
    symlink(&child, &alias).unwrap();
    settle(root);
    assert_eq!(inspect(root), Err("target_unavailable"));
    assert_eq!(inspect(&alias.join("file")), Err("target_unavailable"));
    fs::remove_file(&file).unwrap();
    assert_eq!(inspect(&file), Err("target_unavailable"));
}

#[test]
fn changes_between_probes_invalidate_the_decision_even_with_old_mtimes() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("statev2.sqlite");
    let db = fixture(&path);
    let file = dir.path().join("target");
    fs::write(&file, b"fixture").unwrap();
    settle(&file);
    let changed = Err("evidence_changed");
    let mut replacement = Some(dir.path().join("replacement"));
    let result = verify(&path, &file, |_| {
        if let Some(other) = replacement.take() {
            fs::copy(&file, &other).unwrap();
            settle(&other);
            fs::rename(other, &file).unwrap();
        }
        Ok(Default::default())
    });
    assert_eq!(result, changed);
    assert_eq!(
        verify(&path, &file, |_| {
            db.execute_batch("INSERT INTO projection_projects VALUES('p','unused')")
                .unwrap();
            Ok(Default::default())
        }),
        changed
    );
}

#[test]
fn committed_wal_rows_count_and_missing_sidecars_are_never_created() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("statev2.sqlite");
    let file = dir.path().join("file");
    fs::write(&file, b"fixture").unwrap();
    settle(&file);
    let db = fixture(&path);
    db.execute_batch("PRAGMA journal_mode=WAL").unwrap();
    db.execute(
        "INSERT INTO orchestration_v2_projection_threads VALUES('t','p',?,NULL,NULL)",
        [json!({"worktreePath": dir.path()}).to_string()],
    )
    .unwrap();
    let check = || verify(&path, &file, |_| Ok(Default::default()));
    assert_eq!(check(), Err("active_t3_worktree_overlap"));
    drop(db);
    assert_eq!(check(), Err("state_probe_unavailable"));
    for suffix in ["wal", "shm"] {
        assert!(!dir.path().join(format!("statev2.sqlite-{suffix}")).exists());
    }
}
