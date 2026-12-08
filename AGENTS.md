# Mausbot Tools

Mausbot Tools is a Cargo workspace of small internal operations tools, one crate per tool under `crates/`. Each crate builds its own binary and owns its own docs and tests. The first crate is `t3-wake`, a deterministic daemon that wakes a bot when a T3 Code thread stops. It makes no model calls.

## What makes Mausbot Tools special?

- Deterministic first. A tool here reacts to events with plain code. It never calls a model to decide what to do.
- Reliable and quiet. One wake per stop, no duplicates, no silent misses, and a log line for every decision.
- Small. One purpose per crate, few dependencies, no framework.
- Safe to publish. No secret, token, private id, or personal data ever lands in the repository.

## A note from the maintainer

I like ambitious ideas, simple systems, and software that feels obvious. Do not preserve complexity just because it already exists. Do not introduce machinery because it looks architecturally impressive. Understand the real constraint, then fight for the smallest model that makes the correct behavior unsurprising.

Channel both "measure twice, cut once" and "yagni". Fight scope creep. Try to honor the dev's intent in both a minimal and realistic fashion.

The rest of this document is meant to help you navigate the codebase and make changes effectively. Think of these instructions less as "hard rules", more as "good defaults". The developer's preferences should be able to override anything here.

Config and secrets never live in this repo. `t3-wake` reads its `routes.json` and its token from `~/.config/t3-wake/` on the machine that runs it. The repo ships only `crates/t3-wake/routes.example.json`, with placeholder values. Never commit a real route, token, thread id, bot id, or hostname, in code, tests, fixtures, docs, or PR text.

## Terminology

Say "the maintainer" for the person who runs and owns the tools, and "the bot" for the automated agent a tool wakes. Do not put personal names, handles, or emails in code or docs.
- Domain terms (thread, stop, route, bot, wake): [00_glossary.md](docs/internals/00_glossary.md).

## The ways to hurt yourself

1. **Killing by pattern.** Never `pkill -f`, `pgrep | kill`, or `kill` a PID you found by matching a name, path, or worktree string. Your own agent process has this worktree's path in its argv, and this machine runs several other dev servers at once. Kill only a PID you captured at spawn, or the owner of your port from `ss -H -ltnp` after confirming `/proc/<pid>/cwd` is your worktree.
1. **Secrets in the repo.** A token, a route, or a real id in a test or example is a leak once the repo is public. Use placeholders in `routes.example.json` and in fixtures, and read real values only from `~/.config/t3-wake/` at run time.
2. **Model calls.** `t3-wake` is deterministic by design. Do not add a model call, a prompt, or a heuristic that guesses. If a decision needs judgment, it belongs in the bot that gets woken.
3. **Double wakes.** A stop event can be seen more than once. Keep waking idempotent: the same stop wakes a bot once.

## Hit every surface

The most common defect in this repo is a change that works on the path you tested and is missing everywhere else. Before calling tool work done, walk this list and say which entries applied:

- **Example config.** A change to the config shape updates `crates/t3-wake/routes.example.json` and the crate's docs together.
- **Logs.** Every decision a tool makes (woke, skipped, failed) has a log line that names the route, never a secret.
- **Workspace.** A new crate also joins the release version files, the glossary if it adds a term, and the table under "Where code lives".
- **Docs.** Check whether the change makes existing guidance inaccurate. Follow [Documentation](#documentation).

## Dev servers and test data

See [00_development.md](docs/operations/00_development.md) for toolchain, config, and running a tool locally. Agent-specific rules:

- **Config:** Run tools against a scratch config directory (set `T3_WAKE_CONFIG_DIR` to a temp dir), never your real `~/.config/t3-wake/`.
- **Process lifecycle:** Start dev servers, and builds from your own shell so they exit with your session—never detach with `systemd-run`, `nohup`, `setsid`, or `tmux` unless asked. Stop background tasks with your harness's own stop.
- **Network:** Tests never reach a real T3 Code host. Point `T3_WAKE_URL` at a local fake server on an ephemeral port.
- **Extra checkouts:** Put `git worktree add` next to this worktree, not in `/tmp`, and remove it when done.

## Verifying

- Before you push, run `cargo fmt --check`, `cargo clippy -p <crate> --all-targets -- -D warnings`, and `cargo test -p <crate>` for each crate you touched. **Do not run workspace-wide checks** (`cargo clippy --workspace`, `cargo test --workspace`) unless asked—CI owns the full suite.
- Iterate with `cargo test -p <crate> <name>` for one test and `cargo check -p <crate>` for the type check.
- Proof of a fix is not automatically a permanent test: commit a new test only when it clears the keep bar in [15_testing.md](docs/internals/15_testing.md) (zero new tests is valid, and almost never add a new standalone test file for a single bug fix). Follow [15_testing.md](docs/internals/15_testing.md).
- Give user-visible tool changes one integrated pass in a real client: `test-t3-wake` (primary agent only; subagents do not launch dev servers). Inspect the rendered result and walk the flow as a user using the feature—checking layout, visual hierarchy, and ergonomics—and fix anything rough until you are satisfied before handing back. Report the exact command you ran, the config you used (placeholders only), and the log lines it produced.

## Pull requests

- Never make a PR unless the developer explicitly asks you to do so.
- Conventional commit titles, plain language: `fix(t3-wake): wake a route once per stop`.
- Body: the problem in a sentence or two, then how you fixed it. In Verification, list your proof (including ephemeral repro output or captures); `Tests kept: none` is normal when a fix does not clear the keep bar. End with the model and harness that did the work.
- UI changes need before/after images; motion or timing needs a short video. Upload PR evidence to GitHub—never commit PR-only screenshots or assets.
- One request is one PR. Split only when asked. Outside contributions follow [CONTRIBUTING.md](CONTRIBUTING.md#one-problem).
- When babysitting: watch the PR with your forge tooling and end your turn. Do not poll or sleep. Verify each bot finding against the source, fix real ones, dismiss false positives with a written reason. Stay quiet when nothing is new; stop when bots are green on the latest commit.

## Documentation

Most code changes do not need an internal documentation change. Agents can read the code.

- `docs/internals/` is for architectural decisions and their reasons, constraints that span components, and implementation traps that are hard to discover from the source. Before adding a paragraph, ask what a maintainer would get wrong without it. If reading the relevant code answers the question, leave it out.
- Do not document every feature, enumerate fields, methods, constants, timeouts, or migration numbers, narrate control flow, maintain file catalogs, or append PR summaries. Anything that can drift will drift; types, tests, and code already record the implementation. The glossary defines shared vocabulary; it is not a feature index.
- A local reason the code can't show goes in a short nearby code comment. Use an internal doc when the reasoning crosses boundaries or needs context the code cannot carry well. Link to the relevant source instead of copying it.
- When a documented decision or constraint changes, rewrite or remove the affected text. Do not append another account of the new behavior. A new internal page needs a distinct, durable reason to exist.
- `docs/user/` helps users accomplish tasks in the shipped product's voice, without implementation details or contributor tooling. Focus on what a feature does, how to start, and anything unintuitive—not descriptions of buttons, layouts, or UI tweaks.
- `docs/operations/` holds maintainer setup, release, and debugging runbooks. Keep end-user server instructions in `docs/user/`.

## Plans and work artifacts

- Do not commit implementation plans, research notes, or agent scratch files (keep temporary material outside the worktree).
- Track active maintainer work in its GitHub issue or project item; external proposals belong in Ideas discussions. A merged PR is the implementation record.

## Where code lives

- `crates/`: one crate per tool. Each has its own `Cargo.toml`, `src/`, and docs. Start with `crates/t3-wake`.
- `crates/t3-wake/routes.example.json`: the config shape with placeholder values. The real config lives in `~/.config/t3-wake/`, never here.
- `docs/`: `user/` for people who run the tools, `internals/` for decisions, `operations/` for development and release runbooks.
- `.github/`: CI, release, and contributor workflows. `.github/scripts/` holds the tested release and policy scripts.
- `scripts/`: repository scripts for setup and the scoped local check.
- `legacy/t3-handoff-bin/`: the inventory of the server's T3 operations scripts and the plan to replace them. The scripts themselves live in a private mirror repository, never here.

### Internal docs by area

Read the matching doc before changing code in that area; code review enforces them.

| Area | Read first |
| ---- | ---------- |
| Architecture | [00_glossary.md](docs/internals/00_glossary.md), [01_architecture.md](docs/internals/01_architecture.md) |
| Testing | [15_testing.md](docs/internals/15_testing.md) |
| Scripts | [17_scripts.md](docs/internals/17_scripts.md) |
| Config and secrets | [01_architecture.md](docs/internals/01_architecture.md) |

## Taste

- Each tool is one binary crate with a small pure core and a thin edge for I/O. Put decisions in pure functions that tests can call, and keep the clock, the filesystem, and the network at the edge.
- Share code between tools only after the second tool needs it. Until then, copy a few lines instead of adding a shared crate.
- Inferred types over annotations. `unwrap()` and `unsafe` are the enemy.
- Default to no comment. Write one only for a constraint, external quirk, or invariant the code can't show (1–4 lines max; reviewers enforce this).
- Security matters, but do not over-index on dev-mode or maintainer-only features. Read [SECURITY.md](SECURITY.md) before auditing or triaging reports.
- If a rule here fights the task in front of you, say so loudly and get a human sign-off before breaking it.
