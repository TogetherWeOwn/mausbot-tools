# safe-archive-guard

Run this read-only Linux check immediately before archiving **and again before deleting** a local file or directory. It never performs either operation.

```sh
cargo build --locked --release -p safe-archive-guard
target/release/safe-archive-guard --state-db "$T3_STATE_DB" "$TARGET"
```

Set `T3_STATE_DB` to the authoritative local T3 Code `statev2.sqlite`. A stale copy can miss live work. Use a working directory that neither contains the target nor sits inside it. The guard must see every process and mount using the target. A container that hides host processes cannot clear a host path.

Proceed only on exit **0** with `{"allow":true,"reason":"safe_idle_target"}`. Exit **1** means refusal. Treat any other failure, missing output, or unexpected response as refusal too. For example, an old binary can still return `{"allow":false,"reason":"live_executable"}`.

The target and every descendant must be at least one hour old. The guard refuses symlinks in the target path or tree, special files, inaccessible entries, and any overlap in either direction with an active T3 workspace or a thread’s working directory. An executable or open file in the tree also blocks the operation, including through a hard link. Linux worker threads can have their own working directories and open files, so the guard needs visibility into every thread.

An unsettled, unarchived, undeleted thread protects its worktree, or its project root if it has no separate worktree. A nonterminal run protects that workspace even if the thread is settled or archived. The guard needs the T3 v2 thread and run projections and project table. A database in WAL mode needs its existing WAL and shared-memory files.

A process working at the filesystem root overlaps every local path. Missing or changing evidence also blocks the operation, including restricted procfs, an unreadable process, or a kernel that cannot enforce symlink-free lookup with `openat2`. Resolve the cause and run the guard again. Never filter processes to get an allow.

**An allow expires immediately.** Two scans can detect changes between observations, but they cannot lock the path or prevent another process from starting, opening a file, or swapping a directory after a probe. Recheck the exact path before each action, including after any wait. If concurrent changes are possible, quiesce the writers and coordinate exclusive access through the operation. Otherwise leave the target alone.
