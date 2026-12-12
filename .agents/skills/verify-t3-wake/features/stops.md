# Thread stops

When two runs of a thread finish in one poll, the project lead gets one wake for the latest parked run.

## Sub-features

- `stop-preview` identifies the superseded run and previews one wake.
- `stop-delivery` opens a conversation for the project lead.

## How to get to it (user POV)

Map project `p-1` to `bot-lead` in `routes.json`. Let runs 1 and 2 of `job` finish before the next poll. Preview with `t3-wake --dry-run --once` or process the batch with `t3-wake --once`.

## Driving it with verify.cjs

Preconditions: The helper supplies both completions, no driver line for `job` and no pending work.

- **Preview.** Run `"$verify" doctor`. Look for `run=1` with `skip(Superseded)`, `run=2` with `wake(parked)` and one `bot=bot-lead` preview with `wakes=1 to=new`.
- **Deliver.** Run `"$verify" restart`. The sender records one `send bot-lead --task new`. The parked wake in `state.json` names run 2 on both ticks.

## Gotchas

Fresh completions can wait for another poll or a bundle. The fixture dates them 90 seconds in the past so one tick can deliver them.
