# OpenMausBot does not answer

A message without an answer is sent again with the same bot and send ID until it arrives, unless its stop was dealt with meanwhile.

## Sub-features

- `outage-repeat` keeps the message across restarts and repeats it.
- `outage-pause` tries one message, then lets the others wait while polling goes on.
- `outage-stale` drops a question that was answered during the outage.

## How to get to it (user POV)

Stop OpenMausBot, let a thread stop, then start OpenMausBot again. Each `t3-wake --once` on the same state directory is a restart.

## Driving it with verify.cjs

Preconditions: `escalation` is set, so any escalation would show up as a send to `bot-alert`. The helper ends the waits in `state.json` before ticks 3 and 4.

- **Repeat.** Run `"$verify" outage`. Tick 1 tries the question and tick 3 the approval. Both log `cannot reach OpenMausBot` and `retry in 60s`. Tick 4 sends the approval again under the same ID.
- **Pause.** Tick 2 starts at once and sends nothing, but still polls.
- **Stale.** Tick 4 logs `dropped thread=ask`. The question is never sent a second time.

## Gotchas

The stub puts the scratch token into its error. The helper fails if the token reaches the output.
