---
name: verify-t3-wake
description: Verify the t3-wake CLI against local fakes. Use to check stop routing, questions, approvals, dry-run side effects, duplicate sends after restart, sends during an outage or archiving.
---

# Verify t3-wake

## Launch

Run as the primary agent from the repository root in one Bash session. Use Linux with Node.js, util-linux `/usr/bin/script`, the pinned Rust toolchain and cached Cargo dependencies.

```bash
set -euo pipefail
verify=.agents/skills/verify-t3-wake/scripts/verify.cjs
cargo build --frozen -p t3-wake --target-dir target
proof=$(mktemp -d target/verify-t3-wake.XXXXXXXX)
echo "$proof"
git rev-parse HEAD > "$proof/revision"
sha256sum target/debug/t3-wake > "$proof/build.sha256"
```

Rebuild after source edits. Each helper invocation starts its own loopback MCP server on an ephemeral port. It creates a private home, placeholder routes and token, and empty state. Only the recording `openmausbot` stub is on the child's `PATH`. Runs can share a build.

## Doctor

Run this read-only check first and whenever the CLI looks unhealthy.

```bash
sha256sum --check "$proof/build.sha256"
"$verify" doctor 2>&1 | tee "$proof/doctor.log"
```

Wait for `doctor passed`. The real `t3-wake --dry-run --once` must authenticate to the fake, poll all three streams and preview the expected routes. A failed poll can still exit zero.

## Drive

Read the [feature map](features/README.md). The doctor covers the previews. Run the delivery and replay check once for all affected features.

```bash
"$verify" restart 2>&1 | tee "$proof/restart.log"
```

Expect `restart passed`. The helper starts `t3-wake --once` three times in separate terminals with the same scratch state. It replays the batch even when a later process supplies saved cursors. Before the third start it settles the threads and dates their conversations half an hour back.

For changes to sending or recovery, also run the outage check.

```bash
"$verify" outage 2>&1 | tee "$proof/outage.log"
```

Expect `outage passed`. The stub answers as if the server were unreachable for three ticks, then takes messages again.

## Evidence

Report the command, placeholder routes, relevant CLI lines, exit status and proof directory. Keep both transcripts. Each includes the input batch, MCP requests, terminal output, sender calls and state directory listing. Compare the saved state with the calls on every tick.

The preview still reads MCP. Require `sender calls [] state files []` there and actual stub calls on delivery. Treat a missing entry point or leaked placeholder token as a failure. Never substitute a live host or bot.

## Cleanup

Each CLI exits after one tick. The helper closes its server and removes its scratch directory on success or failure. Keep the proof under the ignored `target/` directory. Check it after teardown.

```bash
grep -Fx 'doctor passed' "$proof/doctor.log"
grep -Fx 'restart passed' "$proof/restart.log"
grep -Fx 'outage passed' "$proof/outage.log"  # when you ran it
```

## Helpers

Use [verify.cjs](scripts/verify.cjs) through the commands above. It needs no npm install. For decisions outside the map, also run the existing [Rust tests](../../../docs/internals/15_testing.md) with `cargo test --frozen -p t3-wake`.
