---
name: test-t3-wake
description: Verify a change to a tool in this workspace by running it against a scratch config and a local fake server. Use after changing t3-wake behavior, config parsing, or wake logic.
---

# Test t3-wake

1. Build the tool with `cargo build -p t3-wake`.
2. Make a scratch directory. Copy `crates/t3-wake/routes.example.json` there as `routes.json`, fill it with fake values, and add a fake `token` file. Never use your real config.
3. Run the binary with `T3_WAKE_CONFIG_DIR=<scratch dir>`, `T3_WAKE_URL` pointing at a local fake server on an ephemeral port, and `--dry-run --once`, then trigger a thread stop on the fake server.
4. Check the log: one wake per stop, no duplicate, no skipped stop, no secret in any line.
5. Delete the scratch directory when you are done.

Report the command, the placeholder config, and the log lines.
