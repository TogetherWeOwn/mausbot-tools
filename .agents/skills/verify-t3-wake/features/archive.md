# Archiving finished conversations

Once a T3 thread is finished, the conversations t3-wake opened for it are archived. The driver's conversation stays.

## Sub-features

- `archive-finished` archives idle conversations of settled threads and forgets them.

## How to get to it (user POV)

Let a woken thread settle, wait until its conversation has gone 30 minutes without a wake, then run `t3-wake --once`.

## Driving it with verify.cjs

Preconditions: Ticks 1 and 2 of the restart check delivered the wakes. The helper then settles the threads and dates the conversations back.

- **Archive.** Run `"$verify" restart`. Tick 3 adds one `whoami` call, then one `GET /api/bots/<bot>?messages=0` and one `threads archive` call each for `bot-lead` and `bot-approval`. `conversations` in `state.json` is empty afterwards.
- **Keep.** On ticks 1 and 2 both conversations are listed there and no archive call appears. No call ever names `conv-1`, the driver's conversation, except its `send`.

## Gotchas

The stub always reports an idle conversation and a CLI that is not signed in. The Rust tests cover conversations in use, failed calls and unreadable threads.
