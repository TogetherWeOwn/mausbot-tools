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

The [runner](scripts/check.sh) builds a temporary test crate under `target/` with frozen dependencies.
The [checker](scripts/check.rs) includes the working tree's Rust source so it can call the real flush and reload its files.
Only the sender is simulated. The check needs no host, bot or credentials.

## Read the result

The checker enumerates every ordered queue of one to four questions on distinct threads for one driver bot.
Each question targets one of four conversations. Each starts with a unique ID and zero attempts.
For each send in one flush, the checker tries every sequence of successes and timeouts on earlier sends.
It reads the file on entry to the sender, before the sender returns.

There are 340 queues. A queue with `k` distinct conversations has `2^k - 1` possible send boundaries across all earlier outcomes.
A pass requires zero violations across all 1,948 cases. It proves ID conservation only within those bounds.
Assume one writer, successful atomic saves, a cursor past the batch and no feed replay.
The check excludes power loss, other crash points, later flushes, routing and actual delivery.

At the sync commit the check fails in 804 cases. The shortest trace queues questions for `a` and `b`.
`take_due` removes both batches. Before sending to `a`, `flush_outbox` saves only the first batch and the advanced cursor.
Restarting then loses the question for `b`. Keep the failure visible until the code satisfies the property.

## Check for drift

Last checked against `9c6d08974650682d1721b90106d9edbe7c08defa`. Compare the working tree with this commit.

- In [main.rs](../../../crates/t3-wake/src/main.rs), check `flush_outbox` and `deliver`. Confirm that `drain` and `run` still advance the cursor before flushing. The checker supplies that starting state.
- In [store.rs](../../../crates/t3-wake/src/store.rs), check `State::queue`, `take_due`, `add_wake`, `save`, `load` and `write_atomic`.

If grouping or cursor assumptions fail, trace the new ordering first. For an ID mismatch, follow the printed queue and earlier replies through the save.
Report a reachable loss. If the contract changed intentionally, update the inputs or property with the reason and rerun.

To check sensitivity in a disposable copy, remove `state.outbox.extend(batch.iter().cloned());` before the save in `flush_outbox`.
The checker must then lose even a single question. Drop that edit and confirm the original result returns.
Move the sync commit forward only after verifying the correspondence and rerunning on that revision.
Use `/maintain-formal-verification-skill` for changes that skipped this check.
