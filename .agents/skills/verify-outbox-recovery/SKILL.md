---
name: verify-outbox-recovery
description: Check for lost t3-wake outbox entries if the process stops during a flush. Use when changing batching, send retries, cursor advancement or saved wake state.
---

# Verify outbox recovery

At every send, the saved outbox and wake records together must contain each original wake ID exactly once.
Once the saved cursor passes a request, a missing wake can leave the bot unaware of it after restart.

## Run from the repository root

Use Bash, [Rust 1.98.1](../../../rust-toolchain.toml) and the cached dependencies in [Cargo.lock](../../../Cargo.lock).

```bash
.agents/skills/verify-outbox-recovery/scripts/check.sh
```

The [runner](scripts/check.sh) builds a temporary test crate under `target/` offline, with the locked dependency versions.
The [checker](scripts/check.rs) includes the working tree's Rust source so it can call the real flush and reload its files.
Only the sender is simulated. The check needs no host, bot or credentials.

## Read the result

The checker enumerates every ordered queue of one to four questions on distinct threads for one driver bot.
Each question targets one of four conversations. Each starts with a unique ID and zero attempts.
For each send, the checker tries every sequence of successes and timeouts on earlier sends. Three timeouts in a row end a flush, so the checker flushes again until every batch was tried once.
It reads the file on entry to the sender, before the sender returns. Each queued message must have the send ID used for its conversation if a send has started. Later batches must still have no send ID so they can use updated routes after a restart.

There are 340 queues. A queue with `k` distinct conversations has `2^k - 1` possible send boundaries across all earlier outcomes.
A pass requires zero violations across all 1,948 cases. It proves ID conservation and attempt marking only within those bounds.
Assume one writer, successful atomic saves, a cursor past the batch and no feed replay.
The check excludes power loss, other crash points, repeats of a timed-out send, routing and actual delivery.

Before the fix, 804 cases lost a pending question. The shortest trace queued questions for `a` and `b`.
The advanced cursor and the first batch were saved together, leaving the question for `b` off disk.
The check now passes because every due batch is included before the first send.

## Check for drift

Last checked against `26e8082c31006a015879fb8ac81fc049850de11c`. Compare the working tree with this commit.

- In [main.rs](../../../crates/t3-wake/src/main.rs), check `flush_outbox` and `deliver`. Confirm that `drain` and `run` still advance the cursor before flushing. The checker supplies that starting state.
- In [store.rs](../../../crates/t3-wake/src/store.rs), check `State::queue`, `take_due`, `add_wake`, `save`, `load` and `write_atomic`.

If grouping or cursor assumptions fail, trace the new ordering first. For an ID mismatch, follow the printed queue and earlier replies through the save.
Report a reachable loss. If the contract changed intentionally, update the inputs or property with the reason and rerun.

To check sensitivity in a disposable copy, remove `state.outbox.splice(0..0, due.iter().flatten().cloned());` before the save in `flush_outbox`.
The checker must then lose even a single question. Drop that edit and confirm the original result returns.
Move the sync commit forward only after verifying the correspondence and rerunning on that revision.
Use `/maintain-formal-verification-skill` for changes that skipped this check.
