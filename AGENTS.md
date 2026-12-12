# Mausbot Tools

A Cargo workspace of small internal operations tools, one binary crate per tool under `crates/`. The first is `t3-wake`, a daemon that wakes a bot when a T3 Code thread stops. Domain terms are in the [glossary](docs/internals/00_glossary.md); the rest of the docs are indexed in [docs/README.md](docs/README.md).

## A note from the maintainer

I like ambitious ideas, simple systems, and software that feels obvious. Do not preserve complexity just because it already exists. Do not introduce machinery because it looks architecturally impressive. Understand the real constraint, then fight for the smallest model that makes the correct behavior unsurprising.

Channel both "measure twice, cut once" and "yagni". Fight scope creep. Try to honor the dev's intent in both a minimal and realistic fashion.

These instructions are good defaults, not hard rules. The developer's preferences override anything here. If a rule fights the task in front of you, say so loudly and get a human sign-off before breaking it.

## Rules a check enforces

| Rule | Enforced by |
| --- | --- |
| No real bot, conversation or thread id (a UUID), no `/home/<user>/` path, and no `routes.json` or `token` in a tracked file | `.github/scripts/private-data.test.cjs` |
| `rust-toolchain.toml` alone picks the Rust toolchain, for CI and releases too | `.github/scripts/workflow-policy.test.cjs` |
| Actions pinned to a commit SHA, permissions declared, secrets only in steps | `.github/scripts/workflow-policy.test.cjs` |
| `routes.example.json` sets every config field | `the_example_config_sets_every_field` in `crates/t3-wake/src/decide.rs` |
| One wake per stop | `same_event_twice_gives_the_same_send_id`, `a_truncated_poll_is_reconciled_into_the_stop_and_question_it_dropped_once`, and the outbox tests in `store.rs` |
| A retry keeps the original bundle even when the default bot takes over | `a_retry_keeps_the_original_bundle_even_after_fallback` in `store.rs` |
| A merge can suppress a wake only after reading the complete final report | `a_truncated_report_beyond_the_first_page_still_wakes_after_merge` in `main.rs` |
| No `unsafe`, no `unwrap()` outside tests | `unsafe_code = "forbid"` and clippy `unwrap_used` under `-D warnings` |
| PR evidence is uploaded to GitHub, never committed | CI Lint, "Reject repository-owned PR assets" |

CI runs all of them. `make check-changed` runs all but the last one locally. When a correction comes back a second time, add a check and a row here instead of a paragraph.

## Judgment calls no check catches

- **Deterministic.** A tool never calls a model, sends a prompt, or runs a heuristic that guesses. A decision that needs judgment belongs in the bot that gets woken.
- **Nothing private in the repo.** Real config and the token live only in `~/.config/t3-wake/` on the machine that runs the tool. No token, route, hostname, or personal data goes in code, tests, fixtures, docs, or PR text; use placeholders. Say "the maintainer" and "the bot", never a person's name, handle, or email.
- **No silent misses.** Woke, skipped, and failed each get a log line that names the route and never a secret.
- **Hit every surface.** A change that works on the path you tested is often missing elsewhere. A config change updates the crate README too. A new crate joins `RELEASE_VERSION_FILES` in `.github/scripts/set-release-version.cjs`, and the glossary if it adds a term.

## Working on this machine

1. **Never kill by pattern.** Never `pkill -f`, `pgrep | kill`, or `kill` a PID you found by matching a name, path, or worktree string. Your own agent process has this worktree's path in its argv, and this machine runs several other dev servers at once. Kill only a PID you captured at spawn, or the owner of your port from `ss -H -ltnp` after confirming `/proc/<pid>/cwd` is your worktree.
2. **Scratch config.** Run a tool with `T3_WAKE_CONFIG_DIR` and `T3_WAKE_STATE_DIR` set to a temp dir, never your real `~/.config/t3-wake/`.
3. **No real hosts.** Tests never reach a real T3 Code host or bot. Point `T3_WAKE_URL` at a local fake server on an ephemeral port.
4. **Processes end with your session.** Start dev servers and builds from your own shell. Never detach with `systemd-run`, `nohup`, `setsid`, or `tmux` unless asked. Stop background tasks with your harness's own stop.
5. **Extra checkouts.** Put `git worktree add` next to this worktree, not in `/tmp`, and remove it when done.

## Verifying

- Run `make check-changed` before you push.
- Commit a new test only when it clears the keep bar in [15_testing.md](docs/internals/15_testing.md). Zero new tests is a valid answer for a fix, and a single bug fix almost never earns a new test file.
- Give a change to how `t3-wake` behaves one real run with the `test-t3-wake` skill (primary agent only; subagents do not launch dev servers). Report the exact command, the placeholder config, and the log lines it produced.

## Pull requests

- Never make a PR unless the developer explicitly asks you to do so.
- Conventional commit titles, plain language: `fix(t3-wake): wake a route once per stop`.
- Body: the problem in a sentence or two, then how you fixed it. In Verification, list your proof (including ephemeral repro output); `Tests kept: none` is normal when a fix does not clear the keep bar. End with the model and harness that did the work.
- One request is one PR. Split only when asked. Outside contributions follow [CONTRIBUTING.md](CONTRIBUTING.md#one-problem).
- When babysitting: watch the PR with your forge tooling and end your turn. Do not poll or sleep. Verify each bot finding against the source, fix real ones, dismiss false positives with a written reason. Stay quiet when nothing is new; stop when bots are green on the latest commit.

## Documentation

Most code changes need no documentation change. Agents can read the code.

- `docs/internals/` holds architectural decisions and their reasons, constraints that span components, and traps that are hard to find from the source. Before adding a paragraph, ask what a maintainer would get wrong without it. If reading the code answers the question, leave it out.
- Do not enumerate fields, methods, constants, or timeouts, narrate control flow, keep file catalogs, or append PR summaries. Anything that can drift will drift. The glossary defines shared vocabulary; it is not a feature index.
- When a documented decision changes, rewrite or remove the affected text. Do not append another account of the new behavior.
- `docs/user/` helps users get a task done, in the shipped product's voice, without implementation details. `docs/operations/` holds maintainer setup, release, and debugging runbooks.
- Do not commit implementation plans, research notes, or agent scratch files. Track active work in its GitHub issue; external proposals belong in Ideas discussions.

## Taste

- Each tool is a small pure core with a thin edge for I/O. Decisions are pure functions that tests can call; the clock, the filesystem, and the network stay at the edge.
- One purpose per crate, few dependencies, no framework. Share code between tools only after the second tool needs it. Until then, copy a few lines.
- Inferred types over annotations.
- Security matters, but do not over-index on dev-mode or maintainer-only features. Read [SECURITY.md](SECURITY.md) before auditing or triaging reports.
