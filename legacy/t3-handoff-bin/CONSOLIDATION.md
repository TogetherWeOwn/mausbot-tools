# Consolidation plan: t3-handoff/bin into one Rust binary

This is a plan only. No Rust gets written until the owner approves the keep and dead lists in [INVENTORY.md](INVENTORY.md).

## Goal

Replace the live T3 and GitHub operations scripts with one small, tested, deterministic binary, and change nothing the scripts do today except the bugs INVENTORY.md lists. The 42 dead scripts and their 21 tests are not ported.

## Recording server edits until the port is done (proposal, not installed)

The scripts' history now lives in the private repository TogetherWeOwn/t3-ops-scripts. Its first import was pushed straight to `main`, which was safe because there was nothing to review against. From now on, every change to `$T3_HANDOFF/bin` should land there by itself:

- **A sync job.** A no-AI cron job, `t3-ops-sync`, every 10 minutes under its own `flock`, does four things:
  - Rsyncs `$T3_HANDOFF/bin` into a dedicated clone of the private repo, with the same exclusions as the import.
  - Runs gitleaks on the staged change. If it finds anything, it commits nothing and logs the file name, never the value.
  - Commits any difference as one commit per run, with a message listing the changed files and their server mtimes, then pushes to a `server-sync` branch.
  - Opens or updates one standing PR from `server-sync` to `main`, so each edit is reviewable.

  No change means no commit. The job only reads the server folder and only writes its own clone.
- **One rule for agents.** An agent that edits a server script names that script and the PR in its report. The sync job makes this auditable instead of relying on memory.
- **Rollback.** Delete the cron line. The server scripts are unaffected because the job never writes to them.

This is a proposal only. It goes in after the owner approves the keep and dead list. It is small enough to be the first `t3ops` subcommand (`t3ops sync`), or a 20-line shell script until then.

## Decision: a new crate `crates/t3ops`, not folded into `t3-wake`

`t3ops` is a new crate under `crates/`, one binary with subcommands, started by cron exactly as the scripts are today.

| | New crate `t3ops` | Fold into `t3-wake` |
|---|---|---|
| Purpose | Batch jobs: admission, reconcile, CI routing, disk. One run, one decision set, exit. | A long-running daemon that turns stops into wakes. |
| Blast radius | A bug in reconcile fails one cron tick. | A bug in reconcile can stop every wake, the "no silent misses" promise. |
| Repo rules | "One purpose per crate" holds. | Breaks it. |
| Shared code | The T3 MCP client, the `gh` edge and the `openmausbot send` edge already exist in `t3-wake` (`mcp.rs`, `github.rs`, `openmausbot.rs`). `t3ops` is the second user, which is when AGENTS.md allows a shared crate. | No sharing needed, at the cost above. |

`t3ops` therefore starts by moving those three edges into a small shared crate, used by both binaries. That move is the first PR of the port, with no behaviour change to `t3-wake`.

## What goes in, and what stays out

Only scripts with status LIVE (or UNSURE, if the owner says keep) and verdict keep. Some live files are not T3 operations, so they stay as they are or move to the repo they serve:

- **Stay as scripts.**
  - Build shims called by cargo or other tools: `rustc-hostcap` (cargo's `rustc-wrapper`), `worker-build-shim`.
  - Tiny credential wrappers: `mercury-api`, `stripe-api`, `stripe-key-import`, `gh-app-token-readonly`.
  - The `page-read` symlink.
  - `home-line-shape`.
  - The Python library `brief_standard.py` while the agent guard imports it.

  Port any of these only if it causes trouble.
- **Move to the product repo.** The NNTune tools (`nntune-seed-feeder-key`, `nntune-ready-check`, `nntune-live-e2e`, `nntune-signin-link`) are NNTune operations, not T3 operations.
- **Port last, or not at all.** `t3-boat-pr-overflow` plus `boat_workflow_exec.py` (about 6,500 lines and 340 tests) re-implement GitHub Actions on Boat.
  - Rewriting that in Rust is the riskiest item here, for the smallest gain.
  - Keep it in Python and revisit once the T3 core is ported.
  - Ask first whether Blacksmith's free allowance or the private runner pool removes the need for it.
- **Not ported (dead).** These include `t3-slotfill`, `t3-prwatch`, `t3-second-opinion`, `t3-session-lost-heal`, `t3-sol-outage-defaults`, `t3-bypass-merge`, `t3-owner-waits`, `dispatch-claim`, `model-ladder`, `model-probe` and all `lead-tick-*`.
  - T3's own `watch_pull_request` now delivers PR events.
  - `t3-wake` delivers stops, secret cards and stalls.

**Pushback on the requested rebuild order.** The brief lists admit, slotfill, prwatch, reconcile, status-brief. Slotfill and prwatch are dead: they have been off since 12-06, and T3 and `t3-wake` now do their jobs. Porting them would rebuild retired machinery. The order below drops them.

## Subcommand layout

```
t3ops admit   start|send|drain|status|list|cancel   <- t3-admit, t3-admit.caps.json (config stays outside the repo)
t3ops reconcile [--product P | --skip-product P | --nonpr-only]   <- t3-reconcile
t3ops brief   [PRODUCT] [--rows KEY]                <- t3-status-brief
t3ops lead-do PRODUCT --settle|--row|--add-row|--resolve-blocker|--log   <- t3-lead-do
t3ops ci      tick                                  <- supersede-cancel, release-priority, deploy-supersede,
                                                       mergegroup-orphan-cancel, critical-renew (one pass, see below)
t3ops ci      cancel-run|rerun-run|runner-switch    <- t3-cancel-run, t3-rerun-run + rerun_policy.py, ci-heavy-runner-switch
t3ops gh      identity|quota                        <- t3-github-app-identity, t3-github-quota (+ gh_etag_cache.py as a library)
t3ops disk    autoclean|prune-deps|remove-settled|shallow-check   <- t3-disk-*, t3-worktree-*, t3-git-shallow-check
t3ops records archive|housekeep                     <- t3-ledger-archive, t3-housekeep
t3ops check   prereview|retired-gates|selfmerge|pr-text|agent-guard|souls   <- t3-prereview-check, t3-retired-gate-guard,
                                                       t3-selfmerge-check, pr-text-check, agent-guard-wired, omb-soul-guard
t3ops settings sync                                 <- t3-agent-settings
t3ops caps    build|can-do|owner-gate               <- t3-capmap (and its two symlinks)
t3ops trace   REF                                   <- t3-trace
t3ops parity | prodfacts | codeindex                <- t3-project-parity, t3-prodfacts, t3-codeindex (only if apply.sh keeps importing parity)
t3ops runners pool                                  <- private-runner-pool
t3ops cliproxy priority                             <- cliproxy-reset-priority (only if CLIProxy still serves Claude requests)
```

Design points, each fixing a finding in INVENTORY.md:

- **One `ci tick` instead of five cron jobs.** Today five scripts each read every repo's runs on their own, about 92,000 GitHub calls a day. `ci tick` reads each repo's runs once per tick, with ETags, and applies the supersede, release-priority, deploy-supersede, orphan and critical-path rules as pure functions over that snapshot. The decisions are data, so a test feeds a snapshot and asserts the cancel and rerun list.
- **One lock for queue, blocker and log files.** Every writer of `progress/<product>.{queue,blockers}.md` and `<product>.log` takes `progress/<product>.records.lock` (Safety 10).
- **Freshness is part of the input type.** Any input produced by another job carries its timestamp. A consumer given a stale input logs it and makes no decision, instead of acting on old data (Safety 1 and 3).
- **T3 only through official surfaces.** Reads use `t3 thread list|show --json` and writes use T3's MCP endpoint, as the scripts do now. No `statev2.sqlite`, no websocket.
- **Every decision is logged.** Each decision (acted, skipped, failed) gets one log line naming the product and thread, never a secret, matching `t3-wake`.
- **Config and state stay out of the repo.** `t3-admit.caps.json`, `launch.json`, `retired-gates.json` and the `progress/` state are read from the server paths, overridable by environment variable for tests. The repo ships only a placeholder example of each config shape.

## Before porting anything (subtract first)

1. The owner approves the dead list and answers the 13 UNSURE script rows.
2. Fix the live hazards in the Python, so the port starts from a correct spec:
   - the handoff sentence at `t3-reconcile:3300`;
   - the prod-lag staleness in `t3-reconcile` and `t3-lead-do`;
   - the seven `claude-cliproxy` queued items;
   - the `t3-ledger-archive` product list.
3. Remove the dead cron lines:
   - 116, the date gate that is always false;
   - 105, the job that fails every run;
   - every `#BASICS` line whose script is dead.

   Move the dead scripts to `t3-handoff/retired/` with a README, as was done for the statev2 readers. The owner said not to delete them yet, so this step waits for that approval.

## Rebuild order

The busiest and most central tools come first. Each step is one PR and ends with its own cutover before the next starts.

1. **The shared edge crate**, moved out of `t3-wake` (no behaviour change).
2. **`admit`**, which every start and resume goes through. 2,003 lines, 80 tests.
3. **`reconcile`**, every 2 to 10 minutes on three cron lines. 4,679 lines, 84 test functions. Port only the live paths: settle rules, release pin, auto-snooze, cancelled-CI rerun, non-PR watcher, 300-item handoff, the Release Reviewer handoff and the stale-base retest (`stale_base.py`, LIVE). Leave out the merge window (no caller since 12-05) and the stall nudge (`STALL_NUDGE_ENABLED = False`). Both are dead paths, so leaving them out changes no live behaviour.
4. **`brief` and `lead-do`**, which the Engineering lead runs every wake. 808 + 413 lines, 11 + 21 tests.
5. **`ci tick`**, the biggest saving in GitHub quota. About 1,250 lines across five scripts, about 100 test cases. Then `ci cancel-run|rerun-run|runner-switch`.
6. **`disk`, `records` and `gh`.** These have small surfaces and run often.
7. **`check`, `settings`, `caps`, `trace`, `runners` and `cliproxy`.**
8. **`parity`, `prodfacts` and `codeindex`**, only if `apply.sh` still imports parity at that point.

## Per-tool cutover

Each tool goes through the same five steps. Nothing moves to the next tool until its own step 5 is done.

1. **Port its tests first.**
   - Translate the Python tests into Rust tests against the pure decision functions, keeping the same fixtures. The `T3_OFFICIAL_FAKE` thread fixtures, queue files and GitHub JSON snapshots become test data.
   - A Python test that only pins an implementation detail is not ported (see `docs/internals/15_testing.md`).
   - The Rust tests must pass before any shadow run.
2. **Add a dry-run mode.** `t3ops <tool> --dry-run --json` prints the decision list (what it would send, settle, cancel or delete, and why) and changes nothing. The Python script gets the same output from its existing `--json` or a log parser. If neither exists, compare the actions the Python logged.
3. **Shadow-run beside the Python.**
   - Add a second cron line that runs `t3ops <tool> --dry-run --json` one minute after the Python run, against the same inputs.
   - A small comparer writes each disagreement to `progress/t3ops-shadow/<tool>.diff.jsonl`.
   - Exit bar: 3 days, or 300 ticks for the every-minute tools, with zero unexplained diffs. Every explained diff is a known Python bug from INVENTORY.md, listed in the PR.
4. **Switch.**
   - Back up the crontab to `progress/backups/t3ops-<tool>-<UTC>/crontab.bak`.
   - Replace the Python cron line with the `t3ops` line, using the same schedule, lock file and timeout.
   - Remove the shadow line.
   - Watch the tool's log and the inputs downstream jobs consume for one day.
5. **Roll back if needed, then retire.**
   - Rollback puts back only that tool's Python line from `progress/backups/t3ops-<tool>-<UTC>/crontab.bak` and removes the `t3ops` line. It does not restore the whole crontab, which would undo unrelated edits made since the backup.
   - The Python file stays in place for 7 days after the switch. Only then does it move to `t3-handoff/retired/`.
   - Any regression found later goes back to step 1 as a new test.

## Out of scope for this plan

- Rewriting the Boat executor.
- Changing T3 settings.
- Changing what any tool decides, except the bugs listed in INVENTORY.md.
- Merging the NNTune tools into NNTune's repo. That is NNTune's own work.
