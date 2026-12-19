# t3-dispatch

Run one command per operation. The command owns the MCP write and returns its result.
Every sender for one T3 environment must use the same private directory and lock.
Keep the credential, registry, policy, executable and environment under the control of
the trusted dispatcher. Only accept operation arguments from jobs.

## Calling it

Build with `cargo build --locked --release -p t3-dispatch`. Bind the supplied Node
caller once with absolute paths. Store the returned revision with the job, including
queued work. Use the revision the job was given, even after a restart.

```js
import { dispatcher } from "./caller.mjs";
const d = dispatcher(binary, directory);
const { result, revision } = await d.launch({
  title: "Test", projectId: "project-a", clientRequestId: "request-a",
  runtimeMode: "full-access", message: "/poteto-mode test",
  modelSelection: { instanceId: "provider-a", model: "model-a", options: { reasoningEffort: "high" } },
});
await d.send({ threadId: result.threadId, revision, message: "test" });
```

Use `followUp` for the bot handling a wake and `recover` for automated retries. Both
use the same send operation. A send can include a selection assertion. T3 inherits
the actual selection, so dispatch reads it back before sending and strips the assertion
and revision from the wire. Use `configure({threadId, revision, modelSelection})` to
change selection. Pass its new revision to subsequent jobs.

Other callers can set `T3_DISPATCH_DIR` to the absolute directory and pipe one JSON
object to `t3-dispatch` on stdin. Use the same arguments as above and the corresponding
tool name, e.g. `{"name":"t3_thread_send","arguments":{"threadId":"thread-a","revision":1,"message":"test"}}`.
Success prints `{revision, result}` as JSON. On nonzero exit stop and report stderr.
Never retry through another provider or a raw tool. A transport failure can mean
delivery is uncertain. Reconcile with T3 before retrying.

## Preparing state

Use a private local directory per environment. Provision an empty `dispatch.lock`,
a `url` file for a trusted loopback HTTP MCP endpoint, a `token` file, and two JSON
files. Stop dispatch or take the same exclusive file lock before importing records
or replacing policy. Never replace the lock file.

Start `registry.json` with `{}` for new launches. Launch records the returned thread
as locked at revision 1. Import existing threads from verified owner decisions and
current T3 settings. For example, an explicitly unpinned thread can keep its current
default or use configure to change it.

```json
{"thread-a":{"revision":1,"locked":false,"modelSelection":{"instanceId":"provider-a","model":"model-a","options":{"reasoningEffort":"high"}}}}
```

Supply a short-lived availability snapshot in `policy.json`. Replace the expired
example timestamp with an expiry in Unix seconds. Include exact available selections
with one effort option (`reasoningEffort`, `effort` or `thinkingLevel`). Leave out
unavailable selections. Missing, stale or ambiguous data stops dispatch.

```json
{
  "validUntil": 0,
  "available": [
    {"instanceId":"provider-a","model":"model-a","options":{"reasoningEffort":"high"}},
    {"instanceId":"provider-b","model":"model-b","options":{"effort":"high"}}
  ],
  "changes": []
}
```

For an explicit owner change on a locked thread, add one entry to `changes` with
`threadId`, current `revision`, and the exact old and new selections in `from` and
`to`. Only configure can apply it. The new revision remains locked. Remove spent
approvals when refreshing policy. Policy also defaults to refusing Sonnet and the
local-only instruction phrases. Only set `allowSonnet` or `allowLocalOnly` for an
approved scope. They apply to the entire directory until expiry.

## Cutover and rollback

1. Run `cargo test --locked -p t3-dispatch` with Node installed. It exercises the
   supplied caller and a loopback fake. Confirm the target MCP adapter exposes
   `threadId` and `modelSelection` on launch and configure reads and writes.
2. Run `node crates/t3-dispatch/check-callers.cjs` from the repository root for tracked code.
   Pass explicit external sender files as arguments to check them too. It flags
   literal operations. Inspect aliases, generated calls, delegates, batch launches,
   UI actions and scheduled jobs separately.
3. Pause senders. Back up state, import locks, connect the availability publisher
   and switch launch, send, configure, wake consumers and recovery together. Remove
   direct write access before resuming. Out-of-band changes can race the read and
   send or affect queued work. This repository does not install a server-side gate.
4. To roll back, pause writers, keep the current registry and restore the preceding
   compatible command and caller. Reconcile unknown launches and pending changes
   against T3 and owner decisions before resuming. Advance revisions when repairing
   state. Keep writes paused if no compatible gate exists.
