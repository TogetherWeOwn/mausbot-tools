---
name: verify-outbox-recovery
description: Check t3-wake stop conservation, pre-send durability, single-conversation guarantees, and feed-gap replay across crashes and unanswered sends. Use when changing feed polling, gap reconciliation, batching, pre-send checkpoints, send retries, recovery, or saved wake state.
---

# Verify outbox recovery

Every reportable stop must end in one delivered message or one recorded reason, and a non-fresh `(bot, thread)` pair must never open two conversations.
A missing wake, an uncheckpointed send attempt, or a lost feed gap can leave a bot unaware of a stop or create a duplicate conversation after a restart.

## Run the real-code check

Run from the repository root with Bash, [Rust 1.98.1](../../../rust-toolchain.toml), and the cached dependencies in [Cargo.lock](../../../Cargo.lock).

```bash
.agents/skills/verify-outbox-recovery/scripts/check.sh
```

The [runner](scripts/check.sh) builds a temporary crate under `target/` offline against the locked dependencies.
The [checker](scripts/check.rs) includes the working tree source and runs `drain`, `reconcile_gap`, `flush_outbox`, `follow_up`, `recover`, `State::save`, and `State::load` against a loopback fake T3 server and a simulated idempotent OpenMausBot.
It needs no live host, bot, network access, or credentials.

## Check the TLA+ lifecycle model

The abstract protocol model lives in [StopLifecycle.tla](model/StopLifecycle.tla) with config [StopLifecycle.cfg](model/StopLifecycle.cfg) and view [StopLifecycle.view.mjs](model/StopLifecycle.view.mjs).
Check it with the `/statechart` skill whenever you change the order of feed reads, cursor saves, gap reconciliation, pre-send checkpoints, restarts, or wire answers.
`/statechart` reports shortest counterexamples in plain words when an invariant breaks and draws the state graph when every invariant holds.

To run TLC directly, set `TLA2TOOLS` to the absolute path of the tools jar and run from the repository root.

```bash
(cd .agents/skills/verify-outbox-recovery/model && java -cp "$TLA2TOOLS" tlc2.TLC -workers 1 StopLifecycle)
```

TLC checks the types, deadlocks and four safety invariants for two stops on one thread for one non-fresh bot.
The model abstracts away retry times and scheduling. The Rust tests cover pause thresholds, pass limits and order.

- `NoSilentDrop` requires each stop to remain ahead of `diskCursor`, covered by `diskGap`, present in `diskOutbox`, or recorded in `diskWake`.
- `AtMostOneConversation` requires `serverConvs <= 1` across unanswered sends, crashes, and restarts.
- `PreSendDurable` requires any in-flight send to have its `opening` or `saved` attempt state already on disk.
- `NoGhostDelivery` requires every delivered stop to have reached OpenMausBot and no recorded stop to remain in `diskOutbox`.

## Read the real-code result

`scripts/check.sh` passes only when all four checks report zero violations.

1. `outbox_recovery` enumerates all 340 ordered queues of 1 to 4 driver-conversation questions across 1,948 send boundaries and earlier timeout sequences. It reloads `state.json` on entry to the sender and checks wake ID conservation, `sent_as`, and `attempt` presence for attempted batches while later batches remain unmarked. After three consecutive timeouts on distinct messages the checker resumes flushing after the pause.
2. `opening_and_restart_conservation` checks 50 two-stop scenarios on one non-fresh `(bot, thread)` across split batches, second-poll arrivals, crashes before post-send save, lost answers, unreachable sends, and refusals. A simulated crash exhausts the pass budget so a later batch cannot save the accepted delivery before restart. It requires wake ID conservation on disk before every send, a persisted `attempt` matching the `Task`, at most one opened conversation, identical `(bot, task, text)` on repeats, and a delivered or recorded outcome for every stop.
3. `feed_cursor_gap_replay` checks cursor-held replay after restart, 503 poll errors, and truncated polls behind a delayed earlier wake. It requires no duplicate send on replay and recovery of the missed run into one conversation.
4. `recovery_checkpoint_and_restart` checks 15 recovery scenarios across reminder and escalation stages under crashes, lost answers, unreachable sends, and refusals. It requires a persisted `recovery.attempt` on disk before every send, at most one opened conversation per bot, and a terminal phase or retry advance.

## Scope and assumptions

Assume one writer, atomic file renames, and an idempotent OpenMausBot `--send-id` endpoint.
These checks exclude power loss mid-fsync, multi-writer races, GitHub check polling (`watch_replay`), activity pagination (`mcp.rs` tests), and archiving.

## Check for drift

Last checked against `1e6af70e603f94faf5cbc185e9f12e9d87778e8d`. Compare the working tree with this commit.

- In [main.rs](../../../crates/t3-wake/src/main.rs), check `tick`, `send_due`, `Pass::over`, `drain`, `reconcile_gap`, `reconcile`, `flush_outbox`, `boundary::prepare_due`, `boundary::checkpoint_batch`, `boundary::checkpoint_recovery`, `boundary::deliver_checkpointed`, `follow_up`, and `recover`.
- In [store.rs](../../../crates/t3-wake/src/store.rs), check `State::queue`, `opening`, `take_due`, `add_wake`, `run_covered`, `save`, `checkpoint`, `load`, and `write_atomic`.

To check sensitivity in a disposable copy, apply any one of these edits and confirm `scripts/check.sh` fails.

- Remove `state.outbox.splice(0..0, due.iter().flatten().cloned());` in `boundary::prepare_due`.
- Omit `q.attempt = Some(attempt.clone());` in `boundary::checkpoint_batch`.
- Skip `state.checkpoint(&config.state_path)` in `boundary::checkpoint_recovery`.
- Return `false` from `State::opening`.
- Omit `state.mark_gap(now)` on `poll.truncated` in `drain`.

Drop the scratch edit and confirm all four checks pass again.
Move the sync commit forward only after confirming correspondence with the real Rust code and rerunning both `scripts/check.sh` and `/statechart`.
Use `/maintain-formal-verification-skill` for changes that skipped this check.
