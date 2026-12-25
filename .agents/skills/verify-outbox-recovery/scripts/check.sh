#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/../../../.."
mkdir -p target
work=$(mktemp -d "$PWD/target/outbox-check.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT

crate="$work/crates/t3-wake"
mkdir -p "$crate/src"
cp Cargo.toml Cargo.lock "$work/"
cp crates/t3-wake/Cargo.toml "$crate/"
cp .agents/skills/verify-outbox-recovery/scripts/check.rs "$crate/src/main.rs"
export T3_WAKE_SOURCE="$PWD/crates/t3-wake/src/main.rs"
export T3_WAKE_CONFIG_DIR="$work" T3_WAKE_STATE_DIR="$work"

cargo test --offline --quiet --manifest-path "$work/Cargo.toml" --target-dir "$work/target" \
  -p t3-wake --bin t3-wake -- \
  outbox_recovery opening_and_restart_conservation feed_cursor_gap_replay recovery_checkpoint_and_restart \
  --exact --nocapture > "$work/test.log"
grep -F 'test result: ok. 4 passed;' "$work/test.log"
