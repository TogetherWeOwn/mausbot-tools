# Restart after delivery

Restarting with saved state resumes the event streams. Repeated events produce no duplicate sends.

## Sub-features

- `restart-save` records delivered wakes, cursors and a heartbeat.
- `restart-replay` resumes each stream and suppresses repeat delivery.

## How to get to it (user POV)

Run `t3-wake --once` twice with the same state directory while the feed repeats a batch.

## Driving it with verify.cjs

Preconditions: Start with empty state. Keep the first tick's files for the second tick.

- **Save.** Run `"$verify" restart`. Tick 1 polls without cursors. Check three sender calls, three saved wakes, an empty outbox and a numeric heartbeat.
- **Replay.** In tick 2 of the same command, match each poll cursor to the saved value. The same three calls remain in the cumulative log. No new `wake sent` line appears.

## Gotchas

Decisions can repeat on replay. Count sends. Running the helper a second time creates a new directory and starts the scenario over.
