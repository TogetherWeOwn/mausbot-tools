# Questions and approvals

Questions reach the driver in the original conversation. Approval requests reach the approval bot. Resolving a question wakes nobody.

## Sub-features

- `request-question` uses the driver line in the first message.
- `request-approval` routes an approval separately.
- `request-resolved` marks the question answered without another send.

## How to get to it (user POV)

Set `bots.sample` and `approval` in `routes.json`. Start `ask` with `driver: sample/conv-1`. Request user input there and approval in `confirm`, then resolve the question. Use `t3-wake --dry-run --once` to inspect routing or `t3-wake --once` to deliver.

## Driving it with verify.cjs

Preconditions: The batch contains question `q1`, approval `a1` and the resolution of `q1`.

- **Preview.** Run `"$verify" doctor`. Check `wake(question)` for `q1`, `wake(approval)` for `a1` and `skip(InputResolved)` for the answer.
- **Deliver.** Run `"$verify" restart`. Check one `send bot-driver --task conv-1` and one `send bot-approval --task new`. The saved question has `acted` set to true.

## Gotchas

The resolution arrives in a separate stream. Check both the resolution decision and the cumulative sender calls to exclude a second wake.
