//! Runs the replay in `watch_replay.cjs` against the binary cargo just built. Its stubs are shell scripts.
#![cfg(unix)]

use std::process::Command;

#[test]
fn a_finished_thread_that_only_watches_its_pull_requests_wakes_its_driver() {
    let replay = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/watch_replay.cjs");
    let status = Command::new("node")
        .args([replay, env!("CARGO_BIN_EXE_t3-wake")])
        .status()
        .expect("node runs");
    assert!(status.success());
}
