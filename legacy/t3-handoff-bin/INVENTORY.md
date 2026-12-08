# t3-handoff/bin inventory

This page inventories the T3 operations scripts on the ops server: `$T3_HANDOFF/bin` and `bin/tests/`, as of 2026-12-08 at about 23:15Z.

The scripts are not copied here. They hold real server paths, ids and personal data, which this repository never carries. A byte-for-byte copy is in the private repository TogetherWeOwn/t3-ops-scripts, `bin/`, at commit `6ef2aae`. Caches and backup copies (`__pycache__`, `.pytest_cache`, `*.bak*`, `*.pre-*`) were left out of that copy.

- Every `file:line` below refers to that commit.
- `$T3_HANDOFF` stands for the server's t3-handoff folder and `$OPS` for its ops folder. `~` is the server user's home. `<id>` replaces a T3, thread or bot id.
- Nothing runs from either copy: cron, n8n and systemd still call the server files.

Each file has one row below with a status:

- **LIVE**: something still runs or calls it. That can be an uncommented cron line, an active n8n workflow, a systemd path unit, a live script that calls or imports it, or a current rule that tells agents to run it, with use in the last 3 days.
- **DEAD**: it has no trigger and no live caller, or it only serves retired things. Retired things are per-project leads, the Operator, Sol fallbacks, standalone Drive, Paperclip, statev2 readers and per-account Claude engines.
- **UNSURE**: the evidence does not settle it. The row says what would.

Tests take the status of the script they test. "Off since BASICS" means the cron line was commented out by the owner's 2026-12-06 "back to basics" order (tags `#BASICS-20261206` and `#BASICS2-20261206`).

Nothing on the server was changed to build this: no file, cron line, timer or workflow. T3 was read only through `t3` CLI help and file reads, never `statev2.sqlite`.

## Summary for the owner

- There are 197 files: 114 scripts, helpers and config files, plus 83 test files.
- Of the 114 scripts, 59 are live, 42 are dead and 13 need your call. Most of the dead ones were switched off by the 12-06 "back to basics" order, or they only served the deleted project leads and the old Sol and Drive setups.
- **Biggest risk 1:** some tools were switched off, but other tools still trust their last output.
  - Release threads are judged on a release report frozen since 12-06. Because of that, a release thread the lead had already closed was reopened today.
  - When a long thread is handed to a fresh one, the new thread is told its pull requests are watched by a tool that is off, and told not to watch them itself. Nothing watches them.
- **Biggest risk 2:** a few tools can do serious damage if anyone runs them again.
  - The old emergency-merge tool loosens the merge protection for the whole organisation for a moment.
  - The Sol tool would move every project back to Sol after 12-12.
  - A staging setup job has failed every 5 minutes since 12-04, and each run changes a database password.
  - The old key that leaked in agent output on 12-05 is still accepted.
- **Biggest risk 3:** five clean-up jobs that cancel GitHub runs made about 92,000 GitHub calls today. Two of them have had nothing to do for two days.
- **Recommendation:** approve the dead list, then keep only the live tools in one program, rebuilt one tool at a time with the old one still running beside it.
  - First, fix the two "trusts a switched-off tool" problems above.
  - Answer the 13 "your call" rows. Most are "do you still want this check?" questions.

## Counts

| | LIVE | DEAD | UNSURE | Total |
|---|---:|---:|---:|---:|
| Scripts, helpers, config, symlinks | 59 | 42 | 13 | 114 |
| Tests | 56 | 21 | 6 | 83 |
| **All files** | 115 | 63 | 19 | 197 |

By group (scripts only, tests excluded):

| Group | LIVE | DEAD | UNSURE |
|---|---:|---:|---:|
| Admission and dispatch | 6 | 7 | 0 |
| Reconcile, PR watch, status | 3 | 2 | 0 |
| PR and release tools | 5 | 2 | 2 |
| CI routing and GitHub | 16 | 6 | 1 |
| Boat, Blacksmith and build | 6 | 3 | 0 |
| Guards, disk and housekeeping | 10 | 4 | 1 |
| Optimisation loops and capability map | 7 | 6 | 5 |
| Lead tick, NNTune and money helpers | 6 | 12 | 4 |

## Safety

These are things that write T3 state, bypass T3's own queue or PR watching, race another script or T3, hold conflicting locks, or touch production and credentials. Line numbers refer to the private mirror at commit `6ef2aae`.

**No file writes T3's database or uses its websocket or internal RPC.** A grep for `statev2`, `sqlite3.connect`, `websocket` and `ws://` across bin/ finds only comments saying statev2 is retired, test assertions that it is not used, and read-only opens of OpenMausBot's `messages.db` (`t3-owner-waits:138`, `lead-tick-ledger:88`, `lead-tick-replay-build:113`). T3 writes all go through the official surfaces:
- the `t3` CLI (`t3 thread start|send`, `t3-admit:1258-1260`);
- T3's MCP endpoint over HTTP JSON-RPC (`mcp_call` in `t3-reconcile:488`, copied in `t3-lead-do`), with `t3_thread_organize` settle/unsettle/pin/snooze (`t3-reconcile:570,1669,1723,1902`), `t3_thread_configure` and `link_pull_request` (`t3-reconcile:3320`);
- `t3_project_update` (`t3-sol-outage-defaults:112`).

### Acting on stale data from a switched-off producer (live today)

1. **Release threads judged on a frozen report.** `t3-prod-lag` (cron line 58) is off since BASICS, and `progress/prod-lag/*.json` is frozen at 2026-12-06 02:20Z.
   - `t3-reconcile:1261-1275` (`release_thread_live`) treats a stale file as "not live", so it pins open release threads and never lets them settle.
   - `t3-reconcile:1672` (`reopen_autosettled_release_threads`) reopened a Sonari release thread on 12-08 at 19:30Z that the lead had settled at 07:36Z (`progress/sonari.log`).
   - `t3-lead-do:125-139` (`release_hold`) has no freshness check, so it refuses release settles on frozen "behind" counts.
   - **Fix:** turn prod-lag back on, or make both consumers ignore a stale file.
2. **Handed-off PRs are watched by nothing.** `t3-reconcile:3300` writes into every 300-item handoff brief: "t3-prwatch now watches them for this thread; link each with link_pull_request (do not call watch_pull_request)".
   - `t3-prwatch` (cron line 21) is off since BASICS, and every product has `prwatch: false` in `t3-admit.caps.json`.
   - The successor thread is told not to use T3's own watch. Handoffs ran six times today.
   - **Fix:** change that sentence to "call watch_pull_request".
3. **Stale status shown as current.**
   - `t3-status-brief:719-731` prints the 69-hour-old `project-parity.json` with no age check.
   - `t3-critical-renew` (cron line 137, live) still renews the 12-05 music-launch rows. As a result, `t3-ci-release-priority` treats every queued run on those branches, including all of sonari, as a release.
4. **Queued starts on a removed engine.** Seven held items in `progress/admit/{orvyn,two-web-next,velmora}.pending.jsonl` name `claude-cliproxy`, which was removed 2026-12-08. `t3-admit:885` keeps any explicit non-Sol provider, so these starts fail once `pauseNew` lifts.

### Bypasses of T3 or GitHub protections

5. **`t3-bypass-merge`** (DEAD; last use 2026-12-05 21:55Z) loosens merge protection org-wide.
   - It PUTs an `OrganizationAdmin` bypass actor onto every gating ruleset, org rulesets included (`:160-162`, `:171`, `:258`), then runs `gh pr merge --admin` (`:259`).
   - Inside a T3 thread, the `gh` wrapper refuses the merge only after the rulesets are already widened.
   - `T3-WORKING-MODEL.md` §2 step 5 still names it, which contradicts step 6 (only the Release Reviewer merges). `agent_guard.py:1005` still auto-approves it.
6. **Boat posts required checks.** `t3-boat-pr-overflow:1778-1797` posts `success` check runs under required check names, then cancels GitHub's queued run (`:2560-2575`). Its gates fail closed:
   - trusted same-repo author;
   - head re-read just before posting;
   - gitleaks passed;
   - every required check of the workflow passed;
   - checks pinned to a specific app are refused.

   The remaining risk is that `boat_workflow_exec.py` re-implements GitHub Actions. A construct it evaluates wrongly could pass a head GitHub would fail.
7. **Closing and reopening PRs to force a retest.** `t3-reconcile:4081-4082` (`stale_base_refresh`, LIVE) PATCHes the PR to `closed`, then to `open`. T3's own PR watch sees the close. `t3-standards-refresh:138-152` did the same and is DEAD.
8. **Delayed PR wakes.** `t3-admit` holds PR-watch sends while a thread is busy (up to 900 s, `BUSY_HOLD_MAX_S`, `:256`).
9. **Sends that skip the slot cap.** `t3-session-lost-heal:300,326` (DEAD) sends `t3_thread_send` straight to threads, outside `t3-admit`.

### Races and lock conflicts

10. **Two lock families on the same files.**
    - `t3-reconcile`, `t3-prod-lag`, `t3-ledger-archive` and `nntune-ready-check` lock `progress/<p>.records.lock` (`t3-reconcile:474`).
    - `t3-lead-do` (`:186,247,295`) and `t3-slotfill` (`:780`) lock `<file>.lock`.
    - `t3-lead-do --log` appends with no lock at all (`:406`).
    - `t3-optloop:787-801`, `t3-codepass:316-330`, `t3-climb:938-951` and `t3-pqc-tls-guard:129-148` write queue files with no lock.

    A lead edit and a reconcile rewrite of the same queue file can lose one update. The last four scripts are off today.
11. **`t3-reconcile` cron 43 can be killed mid-relay.** It runs on a 110 s timeout and can wait behind lines 38 and 39 for the blocking `.nonpr-watch.lock`. Its state is written only at the end (`t3-reconcile:2751`), and `t3-admit` dedupes only `prwatch-*` labels. A killed pass can therefore relay a `nonpr-run-*` item twice. No duplicate has been seen.
12. **Same run cancelled by two jobs.** `t3-ci-supersede-cancel` (line 25), `t3-ci-release-priority` (line 107) and `t3-boat-pr-overflow` (line 34) can pick the same queued PR run. They share no lock, but each re-reads the run attempt just before cancelling, and a double cancel returns HTTP 409, which `ci_uncancellable.py` remembers. No fight loop was found.
13. **Production deploys are safe from the cancellers.**
    - The automatic cancellers skip deploy, release and prod names, except `t3-deploy-supersede`, which cancels production deploys only when two runs share one commit.
    - The manual `t3-cancel-run:103` can cancel a queued production deploy: its pin list (`ci-release-pins.txt`) has only expired lines.
14. **Deleting worktrees and dependencies.**
    - `t3-worktree-remove-settled` (started by `t3-disk-autoclean:105` whenever `/home` is at 82% or more; it is at 84% now) deletes whole worktrees of settled threads, read through the `t3` CLI. It does not subtract busy threads, so a settled-but-running thread is protected only by the process-cwd and idle checks. It also deletes gitignored files such as `.env.local` with the tree.
    - `t3-worktree-prune-deps` deletes `node_modules` and `target/` from open threads idle for 30 minutes.
    - T3's own `storageCleanup` setting overlaps this.
15. **Doubled prune runs.** Cron lines 23 and 24 both run `t3-worktree-prune-deps` and fire together at :00 and :30. The script's own `/tmp/t3-worktree-prune.lock` makes the second run exit.

### Production, credentials and money

16. **A failing job that rotates a password.** `ps-two-bot-lanes-control` (cron line 105, every 5 min) has failed with `must be able to SET ROLE "two_bot_row_control"` 1,193 times since 12-04. Each run first runs `ALTER ROLE ... PASSWORD` (`:40`) to a value it never stores, and calls PlanetScale.
17. **The leaked key is still accepted.** `cliproxy-key0-revoke` was never applied, so the CLIProxy key shown in agent output on 12-05 is still in its config (checked by hash; nothing printed).
18. **Sol comes back after 12-12.** `t3-sol-outage-defaults:112` would set Sol as every project's default model after 2026-12-12 00:05Z, or on `--restore`. Its state lists 13 projects. `t3-second-opinion:56-59,102-103` would start Sol threads from 12-12. Both are DEAD; never re-enable them.
19. **The bot token can vanish silently.** `t3-github-app-identity:84` (cron line 19) removes the bot account from `~/.config/gh/hosts.yml` on any token-mint failure. T3's PR tools then use the maintainer's personal gh account until the next tick.
20. **Unguarded money and production writes.**
    - `stripe-api:11` sends any HTTP method with a full live secret key.
    - `mercury-api:12` forwards arbitrary curl arguments. Only the read-only, IP-locked token stops a write.
    - `nntune-seed-feeder-key` (cron line 164) writes real NNTune production requests, throttled to 8 open requests and one per 60 s.
    - `nntune-signin-link` uses an account-wide Cloudflare credential to read the owner's mailbox.
21. **A script that rewrites the whole crontab.** `lead-tokens-remeasure:24` does this (DEAD; never re-add it).
22. **Lost alerts.** `t3-selfmerge-check:149-151,185` marks a finding as seen even when `openmausbot send` fails, so that alert is lost.
23. **GitHub API burn.** Today's `progress/gh-calls/20261208.tsv` shows:
    - supersede-cancel: 29,903 calls;
    - mergegroup-orphan-cancel: 28,020 calls (last real cancel 12-06);
    - release-priority: 17,919 calls (idle 45 h);
    - deploy-supersede: 10,080 calls (last real cancel 12-07);
    - ci-heavy-runner-switch: 6,071 calls.
24. **An AI call in a "no AI" job.** `t3-invented-gate-guard:763-837`, `t3-codepass:243-282` and `t3-climb` screen call Workers AI. All three are off.

## Order

These are the live scheduled jobs from `crontab -l` at 23:12Z (line numbers refer to that crontab). 30 lines are active and 36 are commented out (66 in all). No systemd timer calls bin/. Two systemd path units do, each fed by an n8n queue: `git-shallow-heal.path`, which runs `t3-git-shallow-check --heal` and is triggered by the active n8n workflow "T3 repos: heal shallow git clones", and `codeql-dispatch.path`, which runs `codeql-control-dispatch`.

```
every minute   20  t3-admit drain (6 ticks of 10 s)        <- delivers what reconcile and the lead queue
               117 private-runner-pool                      (8 self-hosted runner containers)
               151 t3-agent-settings sync                   (no lock; 50 s timeout)
every 2 min    34  t3-boat-pr-overflow tick                 -> writes boat-pool/queued-demand.json, covered.jsonl
               43  t3-reconcile --nonpr-only                (shares .nonpr-watch.lock with 38/39)
               116 t3-ci-preempt-running                    DEAD: date gate false since 12-07 06:00Z
every 3 min    25  t3-ci-supersede-cancel
               28  ci-heavy-runner-switch
               119 t3-mergegroup-orphan-cancel
every 5 min    19  t3-github-app-identity                   (no lock; edits gh hosts.yml)
               24  t3-worktree-prune-deps (only if <60G free; also :00/:30 via line 23)
               78  cliproxy-reset-priority
               96  t3-disk-autoclean -> prune-deps, worktree-remove-settled (at >=82%)
               105 ps-two-bot-lanes-control                 FAILING every run since 12-04
               107 t3-ci-release-priority  <- reads ci-critical-path.txt (from 137) and covered.jsonl (from 34)
               108 t3-deploy-supersede
               110 boat_pool.py sweep      <- reads queued-demand.json (from 34)
               137 t3-critical-renew       <- reads queue.md rows; writes ci-critical-path.txt
               164 nntune-seed-feeder-key  (one run holds the lock up to 24 h)
every 10 min   38  t3-reconcile (all but two-web-next)  \ same minute, separate locks, split products
               39  t3-reconcile (two-web-next)          /  -> t3-admit send/start; reads prod-lag (STALE)
               167 t3-selfmerge-check      <- reads merge-audit.log, release-reviews.log
hourly         :15 165 nntune-ready-check   (writes nntunev2.blockers.md under records.lock)
               :17 148 t3-housekeep --bak-sweep-only
twice hourly   :07/:37 169 omb-soul-guard;  :12/:42 170 agent-guard-wired
daily          02:15 40 t3-ledger-archive -> 02:25 48 t3-housekeep (separate locks, no overlap)
```

Wrong order, double runs and missing producers:

- **Consumers live, producers off:**
  - `t3-prod-lag` (58) feeds `t3-reconcile` and `t3-lead-do`. See Safety 1.
  - `t3-prwatch` (21) is promised by the handoff brief and by working model §2 step 5 and §4a.18b. See Safety 2.
  - `model-ladder` (130) wrote `model-ladder/mapping.json`, which `t3-admit`, the agent guard and `omb-usage-guard` read. It is frozen at 12-05 and fine as static config.
  - `t3-codeindex` (56) and `t3-prodfacts --record` (57) feed `t3-project-parity`, which `mausbot-ops/team/apply.sh` imports. A new project can't clear parity until they run.
  - `ci-release-pins.txt` has no writer left.
- **Policy says it runs, crontab says it doesn't:**
  - `t3-slotfill` (76) and `t3-second-opinion`: working model §0, §4 and §2p, and BRIEF-STANDARD.
  - `omb-usage-guard` (41) and `t3-invented-gate-guard` (42): §0 and §4a.1.
  - `ci-workflow-allowlist` (32): §4a.17a.
  - `t3-owner-decisions` (93): §4.
  - `dispatch-claim`: §4a.16, no caller.
  - `t3-disk-alert` (77): off, while `/home` is at 84% and the alert line is 85%.
- **Runs that achieve nothing:**
  - line 116 (date gate always false);
  - line 105 (fails every run);
  - `t3-ledger-archive` exits 1 every night on `two-web-next.queue.md` being over its 30 KB cap. Nobody reads that exit code. Its product list also skips `sonari` and `riaklo` and still lists retired `drive-and-other` (`:28`).
  - `t3-boat-pr-overflow` re-picks three heads that are about 150,000 s old every ~6 minutes, and each worker exits without starting a box.
- **Twice on the same minute:**
  - lines 23 and 24 (`t3-worktree-prune-deps`): the lock covers it;
  - lines 38, 39 and 43 (`t3-reconcile`): products are split and the shared watcher is locked;
  - lines 48 and 148 (`t3-housekeep`): same lock.
- **Crontab names scripts that are gone:** `agent-runs-baseline-7d`, `lead-tick-p2b-watchdog` and `lead-tick-remeasure-p2b` were moved to `retired/20261207-statev2-readers/`. Their lines are commented out.

## Inventory

Columns: file, kind, status, verdict, trigger, purpose. Full rows (when, callers, reads/writes, touchpoints, order, evidence, safety, official alternative) follow under Details.

### Admission and dispatch

| File | Kind | Status | Verdict | Trigger | Purpose |
|---|---|---|---|---|---|
| `active_products.py` | lib | **LIVE** | keep | none | Returns the active product list: launch.json minus the retired set (only drive-and-other). Tests read it so a new project is covered everywhere without a hard-coded list. |
| `brief_standard.py` | lib | **LIVE** | keep | library: none of its own. Cron lines 145-147 (`brief_standard.py measure`, 24h/48h/7d re-measure) are commented #BASICS-20261206. | The standard task-brief rules as code: scores a brief for Complaint / Baseline / Target / Proof / full-stop / not-feasible lines, appends the product footer, refuses a start that lacks the lines (only when progress/brief-standard/ENFORCE exists), carries the lines into handoff briefs, and has a `measure` re-measure CLI. |
| `dispatch-claim` | script | **DEAD** | drop | none | Per-product start claim: a lead wake takes a claim (TTL up to 900 s) before counting free slots and starting threads, so two wakes of one lead cannot both fill the same slots. acquire/release/status. |
| `model-ladder` | script | **DEAD** | drop | cron line 130 '10 6 * * *' commented #BASICS2-20261206 | Builds the Claude model/effort ladder from Artificial Analysis leaderboard data (public page scrape, one fetch per UTC day) and writes model-ladder/mapping.json: job -> model+effort (default = Sonnet 5.5 high, plan/review = Opus 5.5 medium, t0/release = Opus 5.5 high). No model call. |
| `model-probe` | script | **DEAD** | drop | cron line 131 '*/15' and line 132 '20 2,10,18' both commented #BASICS2-20261206 | Detects a Claude lane silently served by a newer hidden model: `scan` logs requested vs answered model from Claude Code logs, `probe` runs two community check prompts through `claude -p` on CLIProxy (127.0.0.1:8317) for Sonnet and Opus, `status` prints the verdict (probe/verdict.json). |
| `t3-admit` | script | **LIVE** | keep | cron line 20 '* * * * *' active (t3-admit drain --all --every 10 --for 52, flock -n progress/admit/.drain.lock) | Atomic slot admission for every lead/bot-made T3 start and resume. Under one flock per product it counts working threads (t3 CLI), adds reservations for sends T3 has not shown running, and either sends at once or appends to a durable FIFO (progress/admit/<product>.pending.jsonl). `drain` starts queued items into free slots; also freeze, promote, coalesce, cancel, status. Applies caps, burst/team pool, server guard (load15>48 or <24 GiB), pauseNew, brief-standard check, continuation hand-offs past N items, session-lost continuations, and (patched today) prepends /pstack:poteto-mode to a new start. |
| `t3-admit.caps.json` | config | **LIVE** | keep | none (data file read by the live drain every 10 s) | Per-product admission config for t3-admit: T3 project ids, cap, burstCap, exclude list, defaultProvider (claude-auto), pauseNew + pauseAllowRe, noFreeze, ladderDefaultStarts, continuationItems (nntunev2), retired flag for drive-and-other, plus long audit notes. |
| `t3-agent-settings` | script | **LIVE** | keep | cron line 151 '* * * * *' active (timeout 50 python3 -I t3-agent-settings sync >> progress/p2a/agent-settings.log) | Writes a git-ignored .claude/settings.local.json into every product checkout and T3 worktree (ultracode off, three unused plugins off, unused tools/MCP servers denied, optional compaction window A/B) so Claude task threads start with less context. Refuses to overwrite a file it did not write (SHA allow-list); `remove` rolls back. |
| `t3-second-opinion` | script | **DEAD** | drop | none of its own; only via t3-slotfill (cron line 76 commented #BASICS-20261206) | Finds top-level task threads whose final report claims a floor or 'not feasible' without a `Second opinion:` line and starts ONE fresh second-model thread through `t3-admit start` (Opus 5.5 high; Sol after 2026-12-12). Records state in progress/second-opinion; max 2 per run, 3 per product per day. |
| `t3-server-busy` | script | **DEAD** | drop | none | Exit 0 when the server is busy (load1>48 and load15>48 and CPU idle<25%, or MemAvailable<24 GiB) so heavy builds go to Boat; `--json` prints the numbers; T3_SERVER_BUSY=0\|1 forces it. |
| `t3-slotfill` | script | **DEAD** | drop | cron line 76 '*/10 * * * *' commented #BASICS-20261206; n8n 'Lead tick: wake MausBot project leads' (inactive) | Idle-slot filler. Per active product: resumes a thread parked on a PR that merged (A), nudges a thread whose last turn is a plain status (B) through `t3-admit send`, wakes that product's lead with a list of ready queue rows or parked threads needing the lead (C), alerts MausBot when free slots plus ready work sit idle >90 min (D), watches the Velmora merge owner (V), then runs t3-second-opinion. |
| `t3-sol-outage-defaults` | script | **DEAD** | drop | none (no cron line; docstring says it was cron-driven, the line is gone) | During a Sol usage-limit outage, sets every T3 project whose default model is Sol to the ladder default (Sonnet 5.5 high, else Opus 5.5 medium) via the T3 MCP tools, remembers which it flipped, and flips them back to Sol 6.2 high when the outage ends (or with --restore). |
| `t3_official.py` | lib | **LIVE** | keep | library: none of its own | Shared reader of T3 state through the official `t3` CLI (`t3 thread list\|show --json`): per-project list with a flock + 15 s cache (stale up to 120 s while another process refreshes), thread show, is_closed/is_subagent helpers, worktree ownership map, list_everything. |
| `test_brief_standard.py` | test | **LIVE** | keep | none | 45 tests for brief_standard.py, the live brief footers (R5 footer lines) and the full-stop/council skills; uses T3_OFFICIAL_FAKE fixtures. |
| `test_model_ladder.py` | test | **DEAD** | drop | none | 5 unittest cases for model-ladder's rung and dominance logic using canned AA rows. |
| `test_t3_admit.py` | test | **LIVE** | keep | none | 80 pytest tests (1,605 lines) for t3-admit against the file-backed fake (T3_ADMIT_FAKE): slots, reservation, FIFO, freeze, caps/burst pool, server guard, continuations, session-lost, Sol outage, ladder, and a source assertion that t3-admit has no sqlite3 (:1327-1329). |
| `test_t3_agent_settings.py` | test | **LIVE** | keep | none | 12 unittest cases for t3-agent-settings: write/refresh/remove, foreign file never overwritten, symlink guards, pstack never disabled, tab indent for Kofra repos, compaction arms. |
| `test_t3_second_opinion.py` | test | **DEAD** | drop | none | 39 pytest tests: about 27 for t3-second-opinion (claim detection, once-only start, caps, Sol after 12-12, OFF switch) and about 12 for the live brief-standard hooks in t3-admit and t3-reconcile (refuse, footer, launch-critical bypass, fail-open, deadline). |
| `test_t3_slotfill.py` | test | **DEAD** | drop | none | 67 tests (986 lines) replaying the 2026-12-02 idle stretch against t3-slotfill with T3_SLOTFILL_FAKE. |
| `test_t3_sol_outage_defaults.py` | test | **DEAD** | drop | none | 5 unittest cases for t3-sol-outage-defaults: flip to the ladder default during an outage, restore on end, stale verdict ignored, cursor paging. |

### Reconcile, PR watch, status

| File | Kind | Status | Verdict | Trigger | Purpose |
|---|---|---|---|---|---|
| `t3-lead-do` | script | **LIVE** | keep | none (invoked by the Engineering lead bot; not cron, not n8n) | One-call bookkeeping tool for the Engineering lead: settles T3 threads, updates or adds queue rows, marks blockers RESOLVED and appends a log line in a single Bash step, to save tokens per wake. |
| `t3-prwatch` | script | **DEAD** | drop | cron line 21 '* * * * *' commented (#BASICS-20261206) | Slot-gated PR watcher: it adopted every T3 native PR watch, switched T3's watch off (unwatch_pull_request), read GitHub GraphQL each minute, and delivered check/comment/merge events through t3-admit's FIFO so idle threads could not exceed the project cap. Built because T3 0.1.11's own PullRequestWatchReactor wakes a thread with no project limit. |
| `t3-reconcile` | script | **LIVE** | keep | cron line 38 '*/10' active (all products except two-web-next); cron line 39 '*/10' active (two-web-next only); cron line 43 '*/2' active (--nonpr-only --quiet-idle, all products). n8n 'Lead tick: wake MausBot project leads' inactive. | Zero-AI reconciler for T3 task threads. Each pass, per product, it settles threads whose linked PRs are all closed, updates queue/blocker markdown, reruns cancelled CI, resumes GitHub-quota pauses, auto-snoozes date/release-gated threads, hands idle 300+ item threads to a fresh successor, relays finished GitHub Actions runs and captures BLOCKED/credential lines, pins/reopens production-release threads, and sends green T1/T2 PRs to the Release Reviewer bot (it no longer merges). |
| `t3-session-lost-heal` | script | **DEAD** | drop | cron line 138 '2-59/5 * * * *' commented (#BASICS-20261206) | Every-5-min healer for failed or interrupted Claude threads: resends once on the same model when a run failed with 'could not find this conversation' (plain or fresh context) or a provider quota/capacity stop; settles quota-stopped review children and tells their parent to re-delegate. |
| `t3-status-brief` | script | **LIVE** | keep | none (invoked by the Engineering lead and other bots on demand; cron line 143 is only the replay suite it reads) | Zero-AI status brief: per active product it prints slots used, queued/active threads with PR state, SETTLE-READY marks, open blockers, recent log lines and a 'Do:' line that names the exact t3-admit or t3-lead-do command; --rows KEY prints full queue rows. |
| `test_t3_lead_do.py` | test | **LIVE** | keep | none | 21 unittest cases for t3-lead-do (settle, row update, add-row validation, blocker resolve, release hold, locking) against fake dirs. |
| `test_t3_prwatch.py` | test | **DEAD** | drop | none | 46 test functions for t3-prwatch (adopt, deliver, coalesce, evaluate checks and comments, stop/move/release) using T3_PRWATCH_FAKE. |
| `test_t3_prwatch_fp.py` | test | **DEAD** | drop | none | Script-style test (no test_ functions) of t3-prwatch's GraphQL fingerprint gate: unchanged PRs reuse the last full read. |
| `test_t3_reconcile.py` | test | **LIVE** | keep | none | 84 test functions (about 220 KB) for t3-reconcile: settle rules, queue reconcile, blocker capture, nonpr relay, handoff, release pin/reopen, merge-window, stale-base, credential notice, no-model-switch guard. |
| `test_t3_session_lost_heal.py` | test | **DEAD** | drop | none | 29 test functions for t3-session-lost-heal: plain vs fresh resend, quota resend limits, stop-on-purpose, review child settle. |
| `test_t3_status_brief.py` | test | **LIVE** | keep | none | 11 test functions for t3-status-brief: slice output, SETTLE-READY and not-settle rules, Do: line, rows, replay line. |

### PR and release tools

| File | Kind | Status | Verdict | Trigger | Purpose |
|---|---|---|---|---|---|
| `gh_etag_cache.py` | lib | **LIVE** | keep | none (library; its importer t3-reconcile runs from cron lines 38, 39, 43 active) | Shared conditional-GET (ETag) cache for GitHub REST reads: sends If-None-Match via `gh api -i` and serves the cached body on a 304, which GitHub does not count against the hourly quota. Falls back to None so callers make the normal call. |
| `pr-text-check` | script | **LIVE** | keep | none (on-demand tool) | Runs a repo's own pr_standards.py and check-pr-conventions.py against a PR title and a body read from stdin, with a minimal environment, and prints the body's byte count and sha256. |
| `stale_base.py` | lib | **LIVE** | keep | none itself; imported by t3-reconcile (cron 38, 39 active) | Stale-base merge gate: decides fresh/stale/unverified by comparing the PR's tested ci.yml run time with main commits that touched the same path group (web, ci-contract, rust-shared, migrations, containers, workers/<x>). Unknown fails closed. |
| `t3-bypass-merge` | script | **DEAD** | drop | none (on-demand) | Merges a priority-fix PR past required checks that are only waiting for a runner or fail for an unrelated named cause: temporarily adds an OrganizationAdmin bypass actor to each gating ruleset, runs `gh pr merge --squash --admin --match-head-commit`, then restores and verifies the rulesets. |
| `t3-owner-decisions` | script | **UNSURE** | keep (owner call) | cron line 93 '4-59/10 * * * *' commented (#BASICS-20261206) | Register (progress/owner-approvals.json) of owner approvals that must be proven live: re-adds or reopens a queue row if it is dropped or marked done before the outcome is live, probes a production URL, closes the entry when proven, and auto-registers owner approvals it sees in lead logs. |
| `t3-owner-waits` | script | **DEAD** | drop | cron line 62 '*/10 * * * *' commented (#BASICS-20261206) | Sweeps for anything parked on the owner (open T3 request cards, OpenMausBot threads resting on the person, blocker lines that NEED the owner, bots that can still use person tools), classes each (cleared/not-owner/stale/open) and wakes MausBot once per changed set. |
| `t3-prereview-check` | script | **LIVE** | keep | none (on-demand, enforced by a guard) | Deterministic pre-review readiness check: clean tree, HEAD pushed, diff free of conflict markers/private keys/retired gates, fast static checks only, optional --pr state, then writes a receipt keyed (repoRoot, headSha, lane) that the agent guard requires before a review child may be spawned. |
| `t3-prod-lag` | script | **UNSURE** | keep (owner call) | cron line 58 '6-59/10 * * * *' commented (#BASICS-20261206) | Is production behind main? Reads the live commit (version/readyz endpoint or GitHub Deployment), lists first-parent main commits not live (ignoring docs/tests/CI paths), wakes the lead (then Head of Engineering) when lag passes 3 h, and flips queue rows between done and 'merged, NOT live'/'done (live <sha>)'. |
| `t3-selfmerge-check` | script | **LIVE** | keep | cron line 167 '*/10 * * * *' active | Reports PRs merged by anyone other than the Release Reviewer: reads progress/merge-audit.log (written by the gh wrapper) for t3:<thread> or other callers, and GitHub merged PRs by an App with no Release Reviewer 'merged' record; --notify sends each new finding once to the Release Reviewer. |
| `test_stale_base.py` | test | **LIVE** | keep | none | Unit tests for stale_base.classify/fetch_freshness/gate_reason with fake api functions (7 tests). |
| `test_t3_bypass_merge.py` | test | **DEAD** | drop | none | Tests t3-bypass-merge against a file-backed fake gh (21 tests): waiver rules, refusals, restore-after-merge-failure. |
| `test_t3_owner_decisions.py` | test | **UNSURE** | keep (owner call) | none | Tests t3-owner-decisions in a temp progress dir with fake send and probe (10 tests). |
| `test_t3_owner_waits.py` | test | **DEAD** | drop | none | Tests t3-owner-waits classification and notify with fixture items (cases 8c-NNT, Facebook, PlanetScale, T3 secret card; 11 tests). |
| `test_t3_prereview_check.py` | test | **LIVE** | keep | none | Unit tests for t3-prereview-check (13 tests) via SourceFileLoader and fake gh JSON env. |
| `test_t3_prod_lag.py` | test | **UNSURE** | keep (owner call) | none | Tests t3-prod-lag with T3_PROD_LAG_FAKE fixtures (10 tests): lag trip, wake ladder, queue row flips. |
| `tests/test_pr_text_check.py` | test | **LIVE** | keep | none | Tests pr-text-check stdin handling, env isolation and exit codes (7 tests). |

### CI routing and GitHub

| File | Kind | Status | Verdict | Trigger | Purpose |
|---|---|---|---|---|---|
| `ci-blacksmith-guard` | script | **DEAD** | drop | cron line 30 '*/2' commented (#BASICS2-20261206); n8n 'CI backlog alert: wake Head of Engineering' inactive (name match only) | Sets org Actions variables CI_BLACKSMITH_2VCPU/4VCPU to the Blacksmith runner label while this cycle's free Blacksmith minutes remain, else to ubuntu-latest, so new jobs fall back to GitHub runners at the cap. Never touches running jobs. |
| `ci-concurrency-sample` | script | **DEAD** | drop | cron line 29 '*/30' commented (#BASICS2-20261206); comment says 'no reader of the csv' | Appends one CSV row per repo (running jobs, queued jobs, queued/pending runs, Boat jobs) plus a TOTAL row to progress/ci-concurrency.csv, to answer 'is it GitHub's limit?'. |
| `ci-heavy-runner-switch` | script | **LIVE** | keep | cron line 28 '*/3' active | Sets org variable CI_HEAVY_RUNNER to 'boat' while GitHub's queued runs across 12 repos reach 40 (back to ubuntu-latest at 10 or fewer) and Boat says it can start, so opted-in jobs overflow to Boat's runners. |
| `ci-workflow-allowlist` | script | **DEAD** | drop | cron line 32 '3,18,33,48' commented (#BASICS2-20261206) | Disables any GitHub workflow that starts automatically but has no entry in ci-allowlist/<repo>.json naming the failure class it catches and its consumer; reports stale entries; tells the lead in the product log. Never cancels runs or blocks releases. |
| `ci-workflow-guard` | script | **UNSURE** | keep (owner call) | none | Static checker for repo workflow files: requires a '# guards:' header, no 'edited' PR types, retarget-only predicate, per-event concurrency group isolation (rules 1-6); prints one finding per line, exit 1 on any. |
| `ci_sweep_guard.py` | lib | **LIVE** | keep | none (library) | Shared guard: protect_reason() says when a queued run must not be cancelled by a sweep, same_attempt() re-verifies the exact attempt before a cancel POST, preserve_required_pr_run() lists required native runs never touched. |
| `ci_uncancellable.py` | lib | **LIVE** | keep | none (library) | Remembers (repo, run, attempt) that GitHub refused to cancel (HTTP 409 'has not yet queued') for 25 h so no canceller retries it every tick. |
| `codeql-control-dispatch` | script | **LIVE** | keep | n8n 'TWO bot CodeQL: dispatch control scan on PR push (no AI)' active; systemd codeql-dispatch.path (active, waiting) -> codeql-dispatch.service -> /usr/local/sbin/codeql-dispatch-drain (--cmd default is this script) | Dispatches TogetherWeOwn/two-bot-codeql-control scan.yml on main for one TWO bot PR head, after verifying the head sha is still current and open, using a short-lived App token limited to actions:write on that repo only (revoked on exit). |
| `gh-app-token-checks` | script | **DEAD** | drop | none | Mints a 1-hour togetherweown[bot] token limited to checks:write + metadata:read on two-bot-next only, as an interim credential for the external CodeQL canary publisher. |
| `gh-app-token-readonly` | script | **LIVE** | keep | none (called by cron-run t3-boat-pr-overflow line 34) | Mints a 1-hour App token limited to metadata:read (optionally plus pull_requests:read) on one repo, using the per-project App's key when ~/.config/gh-router/repo-identity.tsv names one. |
| `private-runner-pool` | script | **LIVE** | keep | cron line 117 '* * * * *' active | Keeps 8 ephemeral self-hosted GitHub runner containers (label twoops-private, runner group 13) running on this server for opted-in private repos, minting a just-in-time config per container and pruning offline registrations. |
| `rerun_policy.py` | lib | **LIVE** | keep | none (library) | Shared re-run rules: never re-run green jobs (rerun_path), skip PR runs Boat already passed (boat_covered) or is running (boat_inflight), repeat-failure and cross-head flake memory, waiver ledger. |
| `staging-lane` | script | **DEAD** | drop | none | Leases one of a project's parallel staging lanes (claim/release/renew/list) from staging-lanes/<project>.json and a lease file, under a file lock. |
| `t3-cancel-run` | script | **LIVE** | keep | none (manual, agent-invoked) | The sanctioned manual way to cancel GitHub Actions runs: refuses pinned commits, default-branch runs with started jobs, and PR runs on the current head with passed jobs; logs to progress/cancel-run.log. |
| `t3-ci-preempt-running` | script | **DEAD** | drop | cron line 116 '*/2' active in crontab but date-gated '[ $(date -u +%Y%m%d%H) -lt 2026120706 ]', so it cannot run after 2026-12-07 06:00Z | Cancels RUNNING non-critical PR CI (and Trusted CodeQL dispatches) to free hosted runners when release/critical-path jobs wait over 7 min, then re-runs the victims once nothing is starving; writes lines to product ledgers when a re-run is refused. |
| `t3-ci-release-priority` | script | **LIVE** | keep | cron line 107 '*/5' active (timeout 290) | When a release (default-branch release/deploy run, merge-queue run, or critical-path PR) has queued 5+ min, cancels older still-fully-queued PR runs and re-runs them so they rejoin the back of GitHub's shared queue and the release goes first. Defers re-runs for runs Boat covers. |
| `t3-ci-supersede-cancel` | script | **LIVE** | keep | cron line 25 '*/3' active (timeout 170) | Cancels pull_request runs that can no longer matter: queued advisory runs on superseded heads or closed PRs, duplicates, and (v8) queued or running PR runs whose PR head moved, after two snapshots agree and a live PR re-read confirms. Uses force-cancel for running ones. |
| `t3-critical-renew` | script | **LIVE** | keep | cron line 137 '*/5' active; also the gate of date-dead cron line 116; commented line 140 (#BASICS2, one-shot 2026-12-07 04:00Z) | Pushes the expiry of tagged lines in progress/ci-critical-path.txt out to now+2h while any tagged queue row (e.g. nntunev2:171-PROD-KEY, two-bot-next:MUSIC-GOLIVE-2) is open in progress/<product>.queue.md; --active exits 0 if any listed row is open. |
| `t3-deploy-supersede` | script | **LIVE** | keep | cron line 108 '*/5' active (timeout 600) | Cancels older, fully waiting deploy runs: for staging/test-site/preview workflows on the default branch keeps only the newest; for any deploy workflow (production included) cancels only duplicate waiting runs of the same commit. Never touches dispatch/schedule/PR runs, started runs, or pinned commits. |
| `t3-github-app-identity` | script | **LIVE** | keep | cron line 19 '*/5' active | Every 5 min mints installation tokens from the org GitHub Apps (task-threads App if present, else the shared, ci-routing and standards-refresh Apps), picks the one with most GraphQL/core headroom, and stores it as the gh account togetherweown[bot] in ~/.config/gh/hosts.yml, which T3 reads for its PR tools and watches. |
| `t3-github-quota` | script | **LIVE** | keep | none (called by cron-run t3-reconcile) | Prints T3's own GitHub rate-limit buckets by reading the latest github.ratelimit headers in T3's server trace logs; exit 0 if all buckets are at or above --min percent, 1 if low, 2 if no recent reading. |
| `t3-mergegroup-orphan-cancel` | script | **LIVE** | keep | cron line 119 '*/3' active (timeout 170) | Cancels non-finished merge_group runs whose gh-readonly-queue branch now returns HTTP 404 (dead merge-queue groups) across 12 repos; any other answer leaves the run alone. |
| `t3-rerun-run` | script | **LIVE** | keep | none (manual, agent-invoked) | The sanctioned manual way to re-run a GitHub Actions run: re-runs only failed/cancelled jobs, and refuses live runs, all-green runs, superseded PR heads, Boat-covered heads, repeat flakes, and cross-head known flakes (one owner-approved waiver per flake per 24 h). |
| `test_ci_concurrency_sample.sh` | test | **DEAD** | drop | none | One regression test: ci-concurrency-sample must not crash on a GitHub error reply (the '{: syntax error' mistake of 2026-12-05); stubs gh. |
| `test_ci_uncancellable.py` | test | **LIVE** | keep | none | 3 tests for the 409 hold: held/refused/mark, key per attempt, expiry. |
| `test_git_lazyfetch_guard.sh` | test | **LIVE** | keep | none | Tests t3-git-shallow-check (flags and heals shallow clones, none in t3-work) and that a bounded blob:none clone of the real nntunev2 does not run away (uses sudo systemd-run scope and clones ~/t3-work/nntunev2). |
| `test_private_runner_pool.py` | test | **LIVE** | keep | none | 4 tests: top-up count, full pool, off switch, group 13 + label twoops-private. |
| `test_t3_cancel_run.py` | test | **LIVE** | keep | none | 7 tests for refuse_reason: pins, started default-branch runs, current-head PR runs with passed jobs. |
| `test_t3_ci_preempt_running.py` | test | **DEAD** | drop | none | 17 tests for starving jobs, targets, victim selection, drain/re-run caps and ledger lines of preempt. |
| `test_t3_ci_release_priority_budget.py` | test | **LIVE** | keep | none | 3 tests for the v2i per-tick wall-clock budget. |
| `test_t3_ci_release_priority_livehead.py` | test | **LIVE** | keep | none | 10 tests that deferred re-runs target a PR's live head and skip Boat-covered/inflight. |
| `test_t3_ci_release_priority_mergegroup.py` | test | **LIVE** | keep | none | 3 tests that live merge-queue runs count as releases and are never cancelled. |
| `test_t3_ci_release_priority_stagewait.py` | test | **LIVE** | keep | none | 3 tests that a release's current stage wait sets the cutoff. |
| `test_t3_ci_release_priority_stranded.py` | test | **LIVE** | keep | none | 7 tests for finishing stranded preemptions. |
| `test_t3_critical_renew.py` | test | **LIVE** | keep | none | 7 tests for renew and --active against temp queue files. |
| `test_t3_deploy_supersede.py` | test | **LIVE** | keep | none | 4 tests of jobs_started (finished non-gate deploy jobs count as started). |
| `test_t3_github_app_identity.py` | test | **LIVE** | keep | none | 5 tests of the headroom-based token choice. |
| `test_t3_mergegroup_orphan_cancel.py` | test | **LIVE** | keep | none | 3 tests that only 404 queue refs are picked for cancel. |
| `test_t3_rerun_run.py` | test | **LIVE** | keep | none | 34 tests for decide(), repeat/known-flake memory, waiver ledger and rerun_policy. |
| `tests/test-t3-ci-supersede-cancel.sh` | test | **LIVE** | keep | none | 50 synthetic fixture cases (--fixture) for supersede-cancel v2-v8 selection, e.g. the #2086 stale-snapshot mistake. |
| `tests/test_ci_release_priority.py` | test | **LIVE** | keep | none | 10 selection tests for release-priority (releases first, HARD_DENY, merge_group never touched, critical lines). |
| `tests/test_ci_sweep_guard.py` | test | **LIVE** | keep | none | About 54 assertions replaying the 2026-11-26 queue-clear-owner-0243 sequence through protect_reason/same_attempt. |
| `tests/test_t3_deploy_supersede.py` | test | **LIVE** | keep | none | 6 select() tests: staging newest wins, pins kept, started/dispatch/waiting untouched, same-sha production duplicates collapse, different-commit production kept. |

### Boat, Blacksmith and build

| File | Kind | Status | Verdict | Trigger | Purpose |
|---|---|---|---|---|---|
| `boat_pool.py` | lib | **LIVE** | keep | cron line 110 '*/5' active (flock /tmp/boat-pool-sweep.lock, timeout 280, python3 -I boat_pool.py sweep) | Warm Boat box pool: leases an idle box of the right size per repo/kind (flock per box name), starts a new box only when all are busy, trims surplus on release, and `sweep` deletes stopped and surplus free pool boxes and stops finished Boat-native CI boxes. |
| `boat_workflow_exec.py` | script | **LIVE** | keep | none (no cron/n8n; runs inside Boat boxes started by t3-boat-pr-overflow, whose cron line 34 is active) | In-sandbox deterministic GitHub Actions workflow DAG executor: runs a repo's workflow YAML (jobs, matrices, services, reusable workflows, many actions) inside one Boat box after a mandatory base-pinned gitleaks scan and prints a JSON verdict between markers. It reimplements Actions semantics; it does not run on this server. |
| `check-no-velmora-build-deps` | script | **DEAD** | drop | none | One-shot 2026-11-29 migration check: fails if cron, user systemd units, or the Velmora ops scripts still reference the old ~/velmora-build directory. |
| `check-shared-cargo-bin` | script | **DEAD** | keep | cron line 49 '*/5' commented (#BASICS2-20261206) | Guard that no lane has overwritten the shared cargo bin: both cargo homes must default `cargo install` to ~/.cargo-tools/stray, and ~/.cargo/bin/worker-build and worker-codegen must be byte-identical to worker-build-shim. With --fix it restores the config line and the shim, logs it, exits 1 if anything was wrong. |
| `ps-two-bot-lanes-control` | script | **DEAD** | drop | cron line 105 '*/5' active | STUCK one-shot (Operator, 2026-12-04, TWO bot staging-lanes): on the PlanetScale branch two-production/ts-two-bot-lanes it creates login role + database two_bot_row_control, writes its URL to secure-drop and sets GitHub env row-staging-control secret ROW_DB_CONTROL_URL plus vars ROW_DB_HOST/ROW_DB_BRANCH on TogetherWeOwn/two-bot-next. It is meant to delete its own cron line when done. |
| `rustc-hostcap` | script | **LIVE** | keep | none (not cron/n8n); wired as build.rustc-wrapper in ~/.cargo/config.toml:4 (always on) | Host-wide cap on concurrent Rust compiles: used as cargo's rustc-wrapper, each real compile takes one of N (default 14, RUSTC_HOSTCAP) flock slots in /tmp/rustc-hostcap, waits on one slot with a blocking `flock -w` instead of polling, then runs sccache. Probes (-vV, --version, --crate-name ___) skip the cap. |
| `t3-boat-offload` | script | **LIVE** | keep | cron line 35 '*/15' active (flock /tmp/t3-boat-offload-sweep.lock, timeout 300, `sweep --json`) | Guarded Boat compute-offload helper for T3 task threads and bots: `run` (one-shot heavy job on a warm pool 'ofl' box or a fresh deleted box, local low-priority fallback if Boat refuses), `session start\|push\|exec\|stop\|delete\|list` (reusable box with TTL/idle limits), `sweep` (delete expired sessions and orphaned t3-offload-* boxes), `status` telemetry. |
| `t3-boat-pr-overflow` | script | **LIVE** | keep | cron line 34 '*/2' active (flock /tmp/t3-boat-pr-overflow-tick.lock, timeout 900, GH_APP_IDENTITY=ci-routing, `tick --json`); line 27 is a PAUSED comment superseded by it | Deterministic Boat PR-test overflow watcher (no AI): every 2 min `tick` finds open trusted-author same-repo PR heads (and main pushes / merge-queue SHAs) whose required checks are missing or queued too long, claims each head once, spawns a detached worker that runs the repo's workflows in a Boat box through boat_workflow_exec.py, and if every required check passes it posts success check-runs under the exact required names and cancels the still-queued GitHub run. Also `run-pr`, `worker`, `status`. |
| `worker-build-shim` | script | **LIVE** | keep | none (not cron); installed by copy at ~/.cargo/bin/worker-build and ~/.cargo/bin/worker-codegen (cmp identical, mtime 2026-12-05 18:05Z) | Version shim installed as ~/.cargo/bin/worker-build and worker-codegen: finds the `worker` crate version in the nearest Cargo.lock (or WORKER_BUILD_VERSION), installs that worker-build once under ~/.cargo-tools/worker-build-<ver> (locked) and execs it; sets BINARYEN_CORES=8 to stop wasm-opt using 32 threads per build. |
| `test-check-shared-cargo-bin` | test | **DEAD** | keep | none | Bash test for check-shared-cargo-bin: builds a temp cargo home, replays the 2026-11-29 mistake (real binary replaces the shim, redirect missing) and checks detect, --fix repair, and log text (7 checks). |
| `test-rustc-hostcap` | test | **LIVE** | keep | none | Bash test for rustc-hostcap: 12 jobs under cap 3 all finish and max concurrency <=3, exit code 7 passes through, probes bypass a full cap, queued compile waits without polling (flock call count <=5). |
| `test_boat_excluded_required.py` | test | **LIVE** | keep | none | 4 tests: when a required check depends on an excluded `environment:`/deploy job the executor reports it failed (fail closed) and the selector keeps that workflow on GitHub for 24 h (NNTune main ci-ok case, 2026-12-06). |
| `test_boat_exec_cleanup.py` | test | **LIVE** | keep | none | 2 tests: a slow `docker rm` in ServiceManager.stop_all no longer turns a passed job into a scheduler error. |
| `test_boat_exec_failfast.py` | test | **LIVE** | keep | none | 14 tests: workflow-level fail-fast (when a required job fails the others stop), retry-alone budget and doom-job sets. |
| `test_boat_exec_jobname.py` | test | **LIVE** | keep | none | 4 tests: a job `name:` that is an expression reports its evaluated name so required check names match (orvyn 'Rust checks'). |
| `test_boat_one_copy.py` | test | **LIVE** | keep | none | 8 tests: one copy of the work at a time; a head whose GitHub run already has a runner is dropped before/while Boat replays it. |
| `test_boat_parity_kofra.py` | test | **LIVE** | keep | none | 7 tests: Kofra parity (setup-go go-version-file, worker-build artifact root, serialized playwright installs). |
| `test_boat_parity_nntunev2.py` | test | **LIVE** | keep | none | 6 tests: NNTune parity, one exclusive re-run for jobs that fail only under parallel load; honours BOAT_EXEC_PATH. |
| `test_boat_parity_two_bot.py` | test | **LIVE** | keep | none | 53 tests: two-bot-next parity (fetch-depth checkout, build-push and trivy actions, expressions, services, etc.); honours BOAT_EXEC_PATH. Largest executor parity suite. |
| `test_boat_parity_two_web.py` | test | **LIVE** | keep | none | 16 tests: two-web/velmora parity fixes (2026-12-03); honours BOAT_EXEC_PATH. |
| `test_boat_pool.py` | test | **LIVE** | keep | none | 32 tests: warm-pool leasing, demand-sized keeping, borrow rules, scarce-start behaviour, sweep selection (never start a box while a warm one is idle). |
| `test_boat_secret_scan_riaklo.py` | test | **LIVE** | keep | none | 2 tests: Boat's gitleaks scan fails riaklo main e4a5b53 and passes the fixed commit c8e58f8; skipped unless ~/t3-work/riaklo clone, those commits and gitleaks exist. |
| `test_boat_stale_stop.py` | test | **LIVE** | keep | none | 9 tests: stale-head stop on one clock across attach re-attaches; a head that moved/closed before box start is dropped (STALE_BEFORE_START). |
| `test_boat_waste_cause.py` | test | **LIVE** | keep | none | 17 tests: waste causes (do not replay a head GitHub failed or a GitHub re-run attempt, post-pass cancel rules); last edited 2026-12-07 02:42Z. |
| `test_t3_boat_covered.py` | test | **LIVE** | keep | none | 7 tests: Boat-covered heads are recorded so t3-ci-release-priority does not re-run the GitHub copy and the post-pass cancel works. |
| `test_t3_boat_offload.py` | test | **LIVE** | keep | none | 11 tests: one-shot run, session reuse, sweep selection, real-data guard, budget guard; also loads pr-overflow and boat_workflow_exec. |
| `test_t3_boat_pr_overflow.py` | test | **LIVE** | keep | none | 150 tests (114 KB): candidate selection, trust gates, required-check mapping, check-run posting, cancel rules, executor DAG behaviour, t3-prwatch overflow dedupe. The main safety net for the check-posting path. |

### Guards, disk and housekeeping

| File | Kind | Status | Verdict | Trigger | Purpose |
|---|---|---|---|---|---|
| `agent-guard-wired` | script | **LIVE** | keep | cron line 170 '12,42 * * * *' active | Checks that every Claude account folder listed in ~/.config/harness-switch/config.toml still has the agent_guard.py PreToolUse hooks (Bash, T3 pull_request_merge, t3_thread_launch, Agent). Tells the Head of Engineering once per break. |
| `cliproxy-claude-usage` | script | **DEAD** | drop | none | Prints weekly Claude usage and reset time for each claude-*.json login in CLIProxy's auths folder by calling api.anthropic.com/api/oauth/usage with each stored access token (sudo needed to read the files). |
| `cliproxy-key0-revoke` | script | **UNSURE** | keep (owner call) | none | One-shot runbook to finish the 2026-12-05 CLIProxy client-key rotation: lists processes whose environment still holds the old key, and with --apply removes the old key from CLIProxy config.yaml (backup first) and checks old=401, new=200. |
| `cliproxy-reset-priority` | script | **LIVE** | keep | cron line 78 '*/5 * * * *' active (--apply --cron); n8n 'CLIProxy reset-priority watch...' INACTIVE (its alert-on-3-failures watcher is off) | Every 5 min (acts at most every ~15 min) reads weekly use and reset time per CLIProxy account (claude via Anthropic OAuth usage, codex via chatgpt wham usage) and PATCHes CLIProxy auth-file priorities so the account with the soonest reset is used first, nearly-full (80%+) and spent accounts last, paid-overage rick.dugger capped at 88%. |
| `omb-soul-guard` | script | **LIVE** | keep | cron line 169 '7,37 * * * *' active | Alerts MausBot when any visible OpenMausBot bot has a soul (standing instructions) shorter than 200 bytes. |
| `omb-usage-guard` | script | **DEAD** | drop | cron line 41 '5,35 * * * *' COMMENTED (#BASICS-20261206); n8n 'Lead tick: wake MausBot project leads' INACTIVE | Meters OpenMausBot daily token use per engine, lead wakes versus wake-budget.json, forbidden models, context bloat and long turns; writes progress/omb-usage.json and alerts the Head of Engineering at most once per UTC day. |
| `t3-disk-alert` | script | **DEAD** | keep | cron line 77 '*/10 * * * *' COMMENTED (#BASICS-20261206); no n8n | Wakes the Head of Engineering in a new thread when /home or / reaches 85/90/95% (85 only if it persists 8 min), at most every 6 h per mount and level. |
| `t3-disk-autoclean` | script | **LIVE** | keep | cron line 96 '*/5 * * * *' active (flock .disk-autoclean.lock, timeout 900) | When /home is at or above 82% it deletes only rebuildable things: stale /home/tmp entries, docker build cache, node_modules/target of idle T3 worktrees (via t3-worktree-prune-deps), whole settled worktrees (via t3-worktree-remove-settled), old cargo hill-climb caches, idle scratch build folders, idle cargo target pools; gzips old agent session logs; hardlink-dedupes node_modules/target across worktrees. |
| `t3-git-shallow-check` | script | **LIVE** | keep | n8n 'T3 repos: heal shallow git clones every 15 min (no AI)' (id ShallowHeal0001) ACTIVE, cron expr 7,22,37,52, which drops a request file that a root systemd path unit turns into a run | Finds shallow git clones under ~/t3-work and with --heal runs `git fetch --unshallow origin` on each (backs up the shallow file to /tmp first). Exit 0 = none left. |
| `t3-housekeep` | script | **LIVE** | keep | cron line 48 '25 2 * * *' active; cron line 148 '17 * * * *' (--bak-sweep-only) active; no n8n | Housekeeping for logs and backups: copy-truncates and gzips *.log/*.err over 1 MiB in progress/ and mausbot-ops/log (keeps 5 slices), deletes unpinned *.bak* in mausbot-ops older than 2 days beyond the newest 2 per stem, hourly moves stray *.bak* in t3-handoff into progress/backups/stray-<date>/ (secret-looking ones into the 0700 secrets/.backups/) and deletes backup-home entries older than 7 days. |
| `t3-invented-gate-guard` | script | **DEAD** | drop | cron line 42 '*/2 * * * *' COMMENTED (#BASICS-20261206); no n8n | Reads unresolved lines in progress/<product>.blockers.md, screens them with a deterministic pre-filter plus a Cloudflare Workers AI model (clef) against T3-WORKING-MODEL §4a.1/§2 step 8, and escalates 'invented gate' blockers (waiting on a self-made condition) to the Head of Engineering. |
| `t3-ledger-archive` | script | **LIVE** | keep | cron line 40 '15 2 * * *' active (flock .archive.lock, timeout 300, --json); cron line 93 is a different script (t3-owner-decisions) not this one | Nightly archives finished rows out of progress/<product>.queue.md, resolved lines out of .blockers.md and 24 h-old lines out of <product>.log into progress/archive/, keeping every open row and any 'hold on main' line, and fails closed if an open row would vanish. --check-size reports ledgers over 30 KB. |
| `t3-retired-gate-guard` | script | **LIVE** | keep | cron line 59 '8-59/10 * * * *' COMMENTED (#BASICS-20261206) for the scanner; library use has no trigger of its own | Keeps gates the owner removed (retired-gates.json, e.g. waiting for IGDB written approval, RUM narrow scope) from returning: scans origin/main of the repos, progress ledgers, post-decision log lines and bot memories for sentences that name the subject, a gate word and a wait word, and wakes the text's owner (now the Engineering lead). Also exports diff_hits(), which t3-prereview-check imports to refuse a review receipt for added lines that bring a gate back. |
| `t3-worktree-prune-deps` | script | **LIVE** | keep | cron line 23 '*/30 * * * *' active; cron line 24 '*/5 * * * *' active but gated on free space under 60 GB | Frees disk by rm -rf of node_modules and Rust target/ (next to a Cargo.toml) inside idle T3 task worktrees; never touches source, .git or uncommitted files. |
| `t3-worktree-remove-settled` | script | **LIVE** | keep | no cron line of its own; triggered by t3-disk-autoclean (cron line 96) at t3-disk-autoclean:105 via flock .autoclean-rs.lock | Removes whole T3 worktrees (git worktree remove --force, fallback rm -rf) of threads that are settled, archived or deleted, when the tree is clean, every commit is on a remote, no process runs inside and nothing changed for IDLE_MIN minutes. |
| `t3-disk-alert.test` | test | **DEAD** | keep | none | Bash test for t3-disk-alert with fake disk percentages and a fake alert sink (13 checks: no alert below 85, 8-min sustain rule, 6 h repeat, level step-up, per-mount). |
| `t3-disk-autoclean.test` | test | **LIVE** | keep | none | Bash test for t3-disk-autoclean on temp dirs with stub children: old tmp goes, fresh/open/protected stays, idle scratch/target-pool/cargo caches go, log gzip, high-tier idle windows (30/60), no-op below threshold, dedupe links node_modules/target but not .cache or incremental. 31 assertions. |
| `t3-worktree-remove-settled.test` | test | **LIVE** | keep | none | Test on a bare origin plus 8 temp worktrees: only the settled clean pushed idle unused one is removed; dirty, untracked, unpushed, open, fresh, live-process and shared (one open thread) ones stay; unreachable T3 CLI removes nothing. |
| `test_omb_usage_guard.py` | test | **DEAD** | drop | none | 31 unit tests for omb-usage-guard (daily token tiers, lead wake budget, forbidden models, long turns, Neon context bloat, state files) using fake usage/bots dirs. |
| `test_t3_housekeep.py` | test | **LIVE** | keep | none | 12 unit tests for t3-housekeep (log rotation, pinned .bak kept, stray sweep, secret routing, 7-day expiry, off switch) in isolated temp roots. |
| `test_t3_invented_gate_guard.py` | test | **DEAD** | drop | none | 21 regression tests for t3-invented-gate-guard with a fake Workers AI server and real blocker wording from 2026-12-04/05 incidents. |
| `test_t3_ledger_archive.py` | test | **LIVE** | keep | none | 6 unit tests for t3-ledger-archive, including that an over-budget queue never loses an open row and release-pending rows are not archived. |
| `test_t3_retired_gate_guard.py` | test | **LIVE** | keep | none | 6 tests for t3-retired-gate-guard using the real 2026-11-29/30 sentences (IGDB wait, RUM narrow scope, 20M events allowance) that must trip, and correct statements that must not. |
| `tests/test-t3-worktree-prune-deps.sh` | test | **LIVE** | keep | none | Bash test (17 assertions) with a fake `t3 thread list\|show` fixture: idle node_modules pruned, source/.git untouched, recent, process-held, running, queued, preparing, just-launched and reviewer-child worktrees kept, and a failing T3 CLI prunes nothing and exits non-zero. |
| `tests/test_cliproxy_reset_priority.py` | test | **LIVE** | keep | none | 14 unit tests for cliproxy-reset-priority ranking (soonest reset first, 80%+ after roomy accounts, spent at the bottom, paid account capped at 88%, never disables, band reuse, cron gating). |

### Optimisation loops and capability map

| File | Kind | Status | Verdict | Trigger | Purpose |
|---|---|---|---|---|---|
| `codepass-rules.yml` | config | **DEAD** | drop | none | ast-grep rule set (loop-d1, loop-db, loop-fetch, loop-r2 for TS/TSX/Rust) that t3-codepass runs to find DB/D1/R2/fetch calls inside loops. |
| `home-line-shape` | script | **UNSURE** | keep (owner call) | cron line 74 '*/5' commented BASICS2-20261206; n8n none | Caps the owner's home-line proxy container (mcp-resi-vpn) at 700 Mbit/s toward this server using a tc tbf qdisc inside the container's network namespace so T3, CLIProxy and n8n keep ~30% of the 1 Gb card. Idempotent; a no-op if the qdisc is already applied or the container is not running. |
| `page-read` | symlink | **LIVE** | keep | none for the symlink; the page-reader warm pool `browser_pool.py` runs from ACTIVE cron line 109 every minute (the canary lines 66 and 67 are BASICS2-commented) | Absolute symlink to $T3_HANDOFF/tools/page-reader/page-read, the shared live web-page reader: a wrapper that execs the page-reader venv Python (`page_reader.py`) to fetch a URL as markdown/text/html/json, trying the home line Camoufox pool first, with --require, --tier, --fresh and --stats. The target's tree is not inventoried here. |
| `t3-can-do` | symlink | **LIVE** | keep | none | Symlink to t3-capmap; the program name `t3-can-do` selects the credential-lookup mode (exit 0 and list files that can do it, exit 1 if none). |
| `t3-capmap` | script | **LIVE** | keep | cron line 63 'daily 04:15 build' commented BASICS2-20261206; n8n none | Builds a map of what each credential file in ~/secure-drop can do (names only, never values) by live-checking Cloudflare token policies, PlanetScale endpoints, GitHub scopes and Neon, writes capmap/capabilities.json; also implements `t3-can-do` (which files can do X) and `t3-owner-gate` (deterministic ALLOW/BLOCK of a proposed owner question, optional PreToolUse hook mode) by program name. |
| `t3-climb` | script | **UNSURE** | keep (owner call) | cron line 54 'weekly Mon 07:45 pick' commented BASICS-20261206; n8n none | Measured hill-climb driver: frames one climb (project, metric, target), runs the project's protected harness for an A/A baseline and per-round commits, decides keep/revert/void by noise band, guards and mechanism counters, and enforces stop rules and budgets. `pick` proposes at most one CLIMB-* queue row a week; `screen` asks Clef (Cloudflare Workers AI) to rank hypotheses. Never edits code; scores are only harness numbers. |
| `t3-codeindex` | script | **LIVE** | keep | cron line 56 '*/20' commented BASICS2-20261206; n8n none | Keeps the codebase-memory MCP index of every active repo on its latest origin/main: fetch, git-archive a clean snapshot into /var/tmp/cbm-main/<repo>, run `codebase-memory-mcp cli index_repository`, record sha in progress/codeindex/state.json. `--status` only reports whether each repo's indexed sha equals origin/main. |
| `t3-codepass` | script | **DEAD** | drop | cron line 52 'daily 05:20' commented BASICS-20261206 (pass 2: 'queues lead rows'); n8n none | Proactive code-improvement pass: for at most one project a day, snapshots origin/main, runs ast-grep cost rules (codepass-rules.yml), knip and heavy-asset/CI-concurrency checks, weights by Cloudflare CPU, then asks Clef (Workers AI) to judge a shortlist of <=8 and queues <=3 IMP-* rows. |
| `t3-optloop` | script | **UNSURE** | keep (owner call) | cron line 51 'weekly Mon 07:30' commented BASICS2-20261206; cron line 97 'daily 07:20 --job-cost-only' commented BASICS2-20261206; n8n none. NOTE active cron line 120 (Mon 07:50) is a DIFFERENT program (game-data-api `optloop-scorecard.mjs`) that only READS progress/optloop/REPORT.md. | Weekly Cost/Performance/CX collector for every active product (no AI): GitHub Actions minutes and USD, lead token usage, T3 thread counts and failure causes, public TTFB and error rate, Cloudflare Workers/R2/D1 usage. Writes a dated snapshot per product and one REPORT.md, and appends at most one deduplicated OPT-* queued row to the product queue when a metric regresses >20% week over week or a finding has real money behind it. Also used as a library (cf_creds, queue_add, log) by t3-codepass and t3-velmora-cx. |
| `t3-owner-gate` | symlink | **UNSURE** | keep (owner call) | none | Symlink to t3-capmap; the program name selects `gate`: deterministic ALLOW/BLOCK on whether text is one of the four owner questions, `--hook` for a PreToolUse event. |
| `t3-pqc-tls-guard` | script | **UNSURE** | keep (owner call) | cron line 91 'daily 05:40 --fix' commented BASICS2-20261206; n8n none | Guard for the owner's post-quantum TLS order: scans origin/main of each repo for classic-only rustls (no aws-lc-rs/ml-kem), ring/rustcrypto providers without X25519MLKEM768, TLS1.2-only pins, and own-TLS repos with no ClientHello test. Compares with pqc-tls-guard.json: findings are 'pending' while the project's PQC row is open, 'regression' once done or unregistered. |
| `t3-prodfacts` | script | **LIVE** | keep | cron line 57 'hourly :13' commented BASICS2-20261206; n8n none | Deterministic drift check of the '## Production facts' section in each repo's AGENTS.md: every cited `path:LINE` snippet must still be on that line at origin/main (moved = warning, missing = FAIL). `section` prints the section for briefs; `fix-lines` rewrites moved line numbers in a draft; `--record` writes progress/prodfacts/<repo>.json. |
| `t3-project-parity` | script | **LIVE** | keep | cron line 75 'hourly :07' commented BASICS2-20261206; n8n none | Checks that every active product (launch.json minus retired) is registered in every per-project tool: registry files, per-product folders, the code graph, optloop/codepass/prod-lag/admit-caps entries, repo clones, prodfacts records, queue/log/brief-footer files, and (when config names a lead) that the lead bot exists with person tools denied. Prints or writes a gap list. |
| `t3-stack-guard` | script | **DEAD** | drop | cron line 79 '*/5 nntunev2' commented BASICS2-20261206 ('stack guard' in pass 3); n8n none | Keeps only the bottom PR of a stacked chain ready for review: marks non-draft PRs whose base is not main as draft (`gh pr ready --undo`), and marks them ready again once retargeted to main, only for PRs it drafted itself (state in progress/stack-guard/<product>.json). |
| `t3-standards-refresh` | script | **DEAD** | drop | none (no crontab line, not even commented; script self-expired EXPIRES=2026-11-29) | One-off from 2026-11-26: after the org 'PR standards' ruleset repin, close+reopen every eligible open PR on the same head so a fresh standards run exists (up to 10 in flight), under the t3-prwatch lock. |
| `t3-trace` | script | **LIVE** | keep | none (on-demand tool) | Looks up one correlation ID (Cloudflare Ray ID, request ID, Discord interaction ID, TWO bot 13-char Ref) in Cloudflare Workers Logs, Traces and Container Logs through the read-only Workers Observability API, with masked, allowlisted output. Exit 0 match, 1 none, 2 invalid or incomplete. |
| `t3-velmora-cx` | script | **DEAD** | drop | cron line 92 'daily 07:10' commented BASICS2-20261206; n8n none | Daily Velmora (Kofra) CX readback: loads cx_readback.py from velmora origin/main, runs it for yesterday and the trailing 7 days with the optloop read-only analytics token, adds a tenant-downloads section, writes progress/optloop/velmora-cx/<day>.{json,md}, one log line, and queues one OPT-CXSLO row while a 7-day verdict is FAIL. |
| `t3-velmora-cx-tenants.py` | script | **DEAD** | drop | none | Helper run by t3-velmora-cx in the Velmora venv Python: reads the managed-tenant roster from the Kofra production Postgres with the read-only role (hashed tenant aliases, max 100) and the closed-day and 7-day download aggregates from the S3 admin API, printing JSON. |
| `test_t3_capmap.py` | test | **LIVE** | keep | none | 14 offline unittest cases for capmap build parsing, can-do matching and the owner gate categories. |
| `test_t3_climb.py` | test | **UNSURE** | keep (owner call) | none | 26 script-style tests (own runner) for t3-climb: noise not scored as a win, guard regressions, evaluator edits abort, protected paths void a round, budgets, plateau, concurrent baseline refused (exit 7), backend mismatch. |
| `test_t3_codepass.py` | test | **DEAD** | drop | none | 7 script-style tests for t3-codepass with a fake repo and canned Clef judge: due logic, IMP row creation, dedupe, fail-closed when the judge is down. |
| `test_t3_optloop.py` | test | **UNSURE** | keep (owner call) | none | 33 unittest cases for t3-optloop using a fake progress dir and a local HTTPServer (no real network): failure classification, regression thresholds, queue dedupe, route probes, Cloudflare rows, TWO bot readings, job-cost receipts. |
| `test_t3_pqc_tls_guard.py` | test | **UNSURE** | keep (owner call) | none | 10 pytest cases for the PQC guard on temp git repos: each rule, pending vs regression, registry gaps, --fix dedupe. |
| `test_t3_prodfacts.py` | test | **LIVE** | keep | none | 10 pytest cases for t3-prodfacts: cited line match, moved, absent-snippet rule, observed facts, missing section, record, fix-lines. |
| `test_t3_project_parity.py` | test | **LIVE** | keep | none | 20 case() checks (own runner) for t3-project-parity: registry gap detection, exceptions, per-product folders, code-graph gap, wiring gaps with a fake root. |
| `test_t3_standards_refresh.py` | test | **DEAD** | drop | none | 8 unittest cases for classify() on the real 2026-11-26 PR shapes. |
| `test_t3_trace.py` | test | **LIVE** | keep | none | 11 mocked-API unittest cases for t3-trace: id classification, filter batching, masking, errors-only, container counts, exit codes. |

### Lead tick, NNTune and money helpers

| File | Kind | Status | Verdict | Trigger | Purpose |
|---|---|---|---|---|---|
| `lead-tick-cost` | script | **DEAD** | drop | none (n8n 'Lead tick: wake MausBot project leads' (KHwCRDbLMIFPn7Z2) inactive (export updatedAt 2026-12-06T02:06Z; tick-policy.json = {"mode":"off"}); no cron line; no systemd; the workflow text only mentions the name) | Splits a lead wake's input tokens by step from OpenMausBot spans and models a path to <=60k tokens/turn (FLOOR-AGENT 2026-12-02). Read-only, no AI. |
| `lead-tick-ledger` | script | **UNSURE** | drop (owner call) | none | Joins usage rows, spans and the starting message to say what woke each lead turn (tick, slotfill, direct, relay...) and whether the turn did anything. Read-only, no AI. |
| `lead-tick-p2b-patch` | script | **DEAD** | drop | none (n8n 'Lead tick: wake MausBot project leads' (KHwCRDbLMIFPn7Z2) inactive (export updatedAt 2026-12-06T02:06Z; tick-policy.json = {"mode":"off"}); no cron line; no systemd) | Generates the tiered-wake (P2B v4.4) Decide code for the n8n Lead tick workflow from the workflow export; writes one JS file. No AI, no network. |
| `lead-tick-p2b-status` | script | **DEAD** | drop | none | Read-only status of the live Lead tick P2B gate: exports the n8n workflow via docker exec and prints counters, last wakes and the policy file. |
| `lead-tick-replay-build` | script | **DEAD** | drop | none | Builds the Lead tick replay corpus: one JSON line per delivered n8n Lead tick wake joined with the lead's cost and actions. Reads messages.db inside a private unshare mount namespace so the live db is untouched. |
| `lead-tick-shadow-accept.mjs` | script | **DEAD** | drop | none (n8n 'Lead tick: wake MausBot project leads' (KHwCRDbLMIFPn7Z2) inactive (export updatedAt 2026-12-06T02:06Z; tick-policy.json = {"mode":"off"}); no cron line; no systemd) | Gate that decides whether the Lead tick skip check may move from shadow to enforce, from a replay corpus (>=72 h of shadow evidence). |
| `lead-tick-skip.js` | lib | **DEAD** | drop | n8n 'Lead tick: wake MausBot project leads' inactive (workflow text names lead-tick-skip.js and lead-tick-skip-spec.md) | Pure functions: the 'no real change -> skip' check for the n8n Lead tick (only an already-delivered settledActive echo can be skipped). Spec lives in progress/agent-runs/lead-tick-skip-spec.md. |
| `lead-tokens-remeasure` | script | **DEAD** | drop | none (no cron line now; crontab.txt has no match) | One-shot: re-measure lead tokens per turn 24 h after the 2026-12-02 step-cut fix, append to progress/lead-tokens.log, message the Head of Engineering, then remove its own cron line. |
| `lead-turn-tokens` | script | **UNSURE** | keep (owner call) | none | Prints per-lead input tokens per turn from the OpenMausBot usage log (turns, tokens/turn, cached share, median steps, context). |
| `mercury-api` | script | **LIVE** | keep | cron line 72 '15 7 * * *' active (mercury_cash.py, business); cron line 69 '23 6,18 * * *' active (mercury-personal/pull.py, personal) | Read-only Mercury bank API helper: `mercury-api <business\|personal> <path>`; loads the token file and curls https://api.mercury.com with a bearer header without printing it. |
| `nntune-live-e2e` | script | **LIVE** | keep | none (on demand) | Runs NNTune's signed-in live suite (e2e/live) against nntune.com from a throwaway Boat sandbox: requests a magic sign-in link as the owner, signs in inside the sandbox, runs the suite N times, copies the JSON reports home and deletes the sandbox. |
| `nntune-live-e2e-signin.mjs` | script | **LIVE** | keep | none | Playwright script run inside the Boat sandbox: opens the one-time link, clicks 'Sign in with this link', saves the session to /tmp/nnt/state.json (600); failure output never prints the link. |
| `nntune-ready-check` | script | **LIVE** | keep | cron line 165 '15 * * * *' active (flock -n progress/nntune-ready-check/.lock, timeout 120) | Hourly report of whether every NNTune request marked ready is fully playable: reads the Worker's api.ready_check.* log records from Cloudflare Workers Observability and writes latest.json, state.json and BLOCKED/RESOLVED lines in progress/nntunev2.blockers.md. |
| `nntune-seed-feeder` | script | **DEAD** | drop | none (no cron line in crontab.txt; FEED.md still says 'cron every 10 min') | SEED-FEED v1: submitted feed.jsonl to NNTune's owner song-request queue one request at a time using the owner's session cookie, waited for each and resumed from a cursor. |
| `nntune-seed-feeder-key` | script | **LIVE** | keep | cron line 164 '*/5 * * * *' active (flock -n .tick2.lock, timeout 86000, SEED_GAP_SECS=600; crontab comment 'remove when feed.jsonl is fully queued') | SEED-FEED v2: files one whole-album request per feed.jsonl line (most popular first) on NNTune production via POST /v1/internal/track-requests, authenticated by a seed key; paced, resumable, idempotent; waits while 8 requests are unfinished. |
| `nntune-seed-repick` | script | **DEAD** | drop | none | One-shot: re-picks each not-yet-queued album's release MBID from cached MusicBrainz data (barcode, English, country order, modal track count) and keeps the old pick plus up to 3 alternates; rewrites feed.jsonl atomically. |
| `nntune-seed-tracks` | script | **DEAD** | drop | none | SEED-FEED step 1: resolves a canonical MusicBrainz release per ranked album and orders its tracks by popularity (ListenBrainz, Deezer, MB mirror); writes feed.jsonl and feed.skipped.jsonl. Resumable. |
| `nntune-seed-tracks-ensure` | script | **DEAD** | drop | none (no cron line in crontab.txt) | Cron watchdog: restarts the track-list builder after a restart until all 2824 albums are in feed.jsonl or feed.skipped.jsonl. |
| `nntune-seed-tracks-run` | script | **DEAD** | drop | none | Loops nntune-seed-tracks every 5 min after a failure (e.g. MusicBrainz outage) until it exits 0. |
| `nntune-signin-link` | script | **LIVE** | keep | none | Prints the newest NNTune sign-in link mailed to the owner address, read from the Mailflare D1 database through the Cloudflare API. |
| `stripe-api` | script | **UNSURE** | keep (owner call) | none (no cron; the cron stripe_ledger.py at line 71 reads its own key file directly, not through this script) | `stripe-api <acct> <live\|test> <METHOD> </v1/path> [curl args]`: calls the Stripe API with the stored secret key for that account and mode, key passed through a curl config pipe so it never shows in argv. |
| `stripe-key-import` | script | **UNSURE** | keep (owner call) | none | `stripe-key-import <account> <live\|test> <VAR> <file>`: moves one secret value from a temp file into ~/.config/stripe-accounts/<account>/<mode>.env (mode 600), then shreds the source file. |
| `test_lead_tick_cost.py` | test | **DEAD** | drop | none | Unit tests for lead-tick-cost (stdlib unittest, fake usage dirs). |
| `test_lead_tick_ledger.py` | test | **UNSURE** | drop (owner call) | none | Unit tests for lead-tick-ledger (stdlib unittest, fake usage dirs). |
| `test_lead_tick_p2b.js` | test | **DEAD** | drop | none | Gate suite (30 cases) for the P2B tiered-wake Decide code built by lead-tick-p2b-patch; takes a decide.js or workflow export path. |
| `test_lead_tick_replay_build.py` | test | **DEAD** | drop | none | Unit tests for lead-tick-replay-build (stdlib unittest, fake usage dirs). |
| `test_lead_tick_skip.mjs` | test | **DEAD** | drop | none | node:test suite (9 tests) for lead-tick-skip.js and lead-tick-shadow-accept.mjs, with a replay-corpus test; also drives lead-tick-replay-build. |
| `test_nntune_seed_feeder.py` | test | **LIVE** | keep | none | Mock-API tests (7 tests): nntune-seed-feeder (cookie v1) dedupe, outcomes, cursor resume, probe states, plus the key feeder's alternate-edition retry logic (KeyFeederEditions, loaded from nntune-seed-feeder-key). |


## Details

### Admission and dispatch

#### `active_products.py`

- **Status:** LIVE. Current rule: T3-WORKING-MODEL.md:10 'the products in bin/active_products.py'; two live-script tests import it. No runtime script imports it, so it is live as a test helper and a named source of truth, not as a daemon.
- **Verdict:** keep. 19 lines, one source of truth for 'active', and the one-lead model needs it; RETIRED set still hard-codes drive-and-other.
- **Purpose:** Returns the active product list: launch.json minus the retired set (only drive-and-other). Tests read it so a new project is covered everywhere without a hard-coded list.
- **When and why it runs:** Imported by test_t3_prod_lag.py and test_t3_retired_gate_guard.py to check that t3-prod-lag and the retired-gate guard config match launch.json. T3-WORKING-MODEL.md line 10 names it as the definition of 'active products'.
- **Trigger:** none
- **Callers:** test_t3_prod_lag.py:186, test_t3_retired_gate_guard.py:136 (tests only, outside this group). t3-project-parity:45 has its own copy of the function, not an import.
- **Reads / writes:** reads $T3_HANDOFF/launch.json; writes nothing
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none

#### `brief_standard.py`

- **Status:** LIVE. Imported on every start by live t3-admit (cron line 20 live, drain.log written 0 h ago); agent_guard loads it; progress/brief-standard/refusals.jsonl mtime 2026-12-08 22:55Z shows it refusing real starts today. Only the `measure` cron lines are off.
- **Verdict:** keep. It is the enforcement of the brief standard on every start; drop only the commented `measure` cron lines and the measure code path if the re-measure is not wanted.
- **Purpose:** The standard task-brief rules as code: scores a brief for Complaint / Baseline / Target / Proof / full-stop / not-feasible lines, appends the product footer, refuses a start that lacks the lines (only when progress/brief-standard/ENFORCE exists), carries the lines into handoff briefs, and has a `measure` re-measure CLI.
- **When and why it runs:** Loaded by t3-admit on every `t3-admit start` (check_start) and on continuation briefs; loaded by the agent guard (~/.agents/guard/agent_guard.py:153) to deny direct launches without the six items; loaded by t3-reconcile for handoff briefs and by t3-second-opinion. The `measure` subcommand was the 24h/48h/7d proof run.
- **Trigger:** library: none of its own. Cron lines 145-147 (`brief_standard.py measure`, 24h/48h/7d re-measure) are commented #BASICS-20261206.
- **Callers:** t3-admit:449-452 (importlib load, fail-open, 3 s deadline), ~/.agents/guard/agent_guard.py:153,1079, t3-reconcile, t3-second-opinion:41, test_brief_standard.py, test_t3_second_opinion.py
- **Reads / writes:** reads brief-footer/<product>.md, launch.json rows, T3 thread first message via t3_official; `measure` writes progress/brief-standard/<label>.{json,md}; `--notify` calls openmausbot send to MausBot
- **T3 / GitHub touchpoints:** t3 CLI (via t3_official, measure and thread_first_brief only); openmausbot send (measure --notify, commented cron only)
- **Order and dependencies:** Runs inside t3-admit start before pstack_default prepends /pstack:poteto-mode, so the 6,000-char limit (MAX_CHARS) is checked on the brief without the pstack line. ENFORCE file (written 2026-12-05 23:39Z) is present, refusals.jsonl last written 2026-12-08 22:55Z.
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none (policy check, not a T3 feature)

#### `dispatch-claim`

- **Status:** DEAD. No trigger. Last claim file write progress/game-data-api.dispatch.claim 2026-12-05 23:42Z (3 days ago). The per-project leads it guarded were deleted 2026-12-08. No drive-t3 skill or bot skill under ~/.openmausbot/workspaces mentions it. Transcript greps show the name only inside reads of T3-WORKING-MODEL, no `dispatch-claim acquire` command in 72 h. Rule text 4a.16 still tells a lead to run it (stale).
- **Verdict:** drop. Leads that raced are gone and t3-admit serialises starts itself; remove the section 4a.16 / RULES.md:41 text at the same time as the script and tests/test_dispatch_claim.py.
- **Purpose:** Per-product start claim: a lead wake takes a claim (TTL up to 900 s) before counting free slots and starting threads, so two wakes of one lead cannot both fill the same slots. acquire/release/status.
- **When and why it runs:** Written for 2026-11-25 when two wakes of one TWO web lead started 17 threads on a cap of 10. A lead wake was told to run `dispatch-claim acquire <product> <id>`.
- **Trigger:** none
- **Callers:** none found (no bin script, bot skill, hook or cron runs it). Only text: T3-WORKING-MODEL.md:133 (section 4a.16) and RULES.md:41.
- **Reads / writes:** writes progress/<product>.dispatch.claim and .claim.lock; PRODUCTS set is hard-coded (nine products incl. retired drive-and-other)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Was meant to run before t3-admit start/send in a lead wake; t3-admit already serialises per product under progress/admit/<product>.lock.
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none needed: t3-admit's per-product flock plus slot reservation already makes concurrent starts safe

#### `model-ladder`

- **Status:** DEAD. Only trigger is a BASICS2-commented cron; model-ladder/ has no aa-*.json after 2026-12-05 and probe.log is 68.5 h old. DEAD-candidate as a script: no live caller of the script itself. Caveat: mapping.json it wrote is read by three live consumers.
- **Verdict:** drop. Keep mapping.json as a static config the live readers use (Sonnet 5.5 high default); the refresher is off and the owner's ladder choice is already recorded in that file.
- **Purpose:** Builds the Claude model/effort ladder from Artificial Analysis leaderboard data (public page scrape, one fetch per UTC day) and writes model-ladder/mapping.json: job -> model+effort (default = Sonnet 5.5 high, plan/review = Opus 5.5 medium, t0/release = Opus 5.5 high). No model call.
- **When and why it runs:** Daily refresh so t3-admit, the agent guard, omb-usage-guard and t3-sol-outage-defaults pick the owner's 'most work on Sonnet, reviews on Opus' rungs.
- **Trigger:** cron line 130 '10 6 * * *' commented #BASICS2-20261206
- **Callers:** model-probe (mention), t3-sol-outage-defaults (mention), test_model_ladder.py. Its OUTPUT mapping.json is read by t3-admit:754, ~/.agents/guard/agent_guard.py:178, omb-usage-guard:104 (all live).
- **Reads / writes:** HTTP GET artificialanalysis.ai leaderboard page; reads model-ladder/ladder.conf.json, model-ladder/probe/verdict.json, harness-switch Claude transcripts (~/.local/share/harness-switch/shared/claude/projects); writes model-ladder/aa-YYYY-MM-DD.json, mapping.json, mapping-history.jsonl
- **T3 / GitHub touchpoints:** none for T3 (outbound HTTP to artificialanalysis.ai only)
- **Order and dependencies:** Should run before consumers read mapping.json; model-probe's probe/verdict.json is an input. mapping.json generatedAt is 2026-12-05T17:47Z and the file mtime is 2026-12-08 04:05Z, so consumers read a frozen 3-day-old map.
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none

#### `model-probe`

- **Status:** DEAD. Both cron lines commented BASICS2; probe.log newest 68.5 h; only caller is model-ladder (also off). It also reads ~/.openmausbot/providers/claude-cliproxy/projects, a per-account engine removed 2026-12-08.
- **Verdict:** drop. Community-rumour watcher that spends plan usage and had one consumer (model-ladder); the back-to-basics order turned it off.
- **Purpose:** Detects a Claude lane silently served by a newer hidden model: `scan` logs requested vs answered model from Claude Code logs, `probe` runs two community check prompts through `claude -p` on CLIProxy (127.0.0.1:8317) for Sonnet and Opus, `status` prints the verdict (probe/verdict.json).
- **When and why it runs:** Every 15 min (scan) and 3x per day (probe) so model-ladder could raise a lane's score when an upgrade is seen.
- **Trigger:** cron line 131 '*/15' and line 132 '20 2,10,18' both commented #BASICS2-20261206
- **Callers:** model-ladder (apply_upgrades reads its probe/verdict.json; mention only)
- **Reads / writes:** reads CLIProxy key from ~/.config/cliproxy/client.env (never printed), ~/.claude-hub/projects, ~/.openmausbot/providers/claude-cliproxy/projects, ~/.claude/projects; writes model-ladder/probe/ (requests-YYYY-MM-DD.jsonl, verdict.json, cc-home/, cc-cwd/)
- **T3 / GitHub touchpoints:** none for T3. Real model calls: spawns `~/.local/bin/claude -p` at model-probe:77 against CLIProxy (spends Claude plan usage).
- **Order and dependencies:** Feeds model-ladder's apply_upgrades; both off.
- **Safety:** model-probe:77 runs real `claude -p` calls (plan usage) if anyone re-enables the cron; model-probe:32-33 read transcripts of the removed claude-cliproxy engine.
- **Official t3 CLI / MCP / gh alternative:** none

#### `t3-admit`

- **Status:** LIVE. Cron line 20 active; progress/admit/drain.log mtime 23:16Z today (0 h); drive-t3 skill (current Engineering-lead skill) tells the lead to run `t3-admit start`; PSTACK-DEFAULT patch applied 22:57Z today.
- **Verdict:** keep. It is the only slot/queue/guard layer in front of T3's own send; Sol/Codex branches inside it are dead weight to cut in a rebuild.
- **Purpose:** Atomic slot admission for every lead/bot-made T3 start and resume. Under one flock per product it counts working threads (t3 CLI), adds reservations for sends T3 has not shown running, and either sends at once or appends to a durable FIFO (progress/admit/<product>.pending.jsonl). `drain` starts queued items into free slots; also freeze, promote, coalesce, cancel, status. Applies caps, burst/team pool, server guard (load15>48 or <24 GiB), pauseNew, brief-standard check, continuation hand-offs past N items, session-lost continuations, and (patched today) prepends /pstack:poteto-mode to a new start.
- **When and why it runs:** Every agent or script that starts or messages a task thread goes through `t3-admit start\|send` (drive-t3 skill, t3-reconcile, t3-prwatch, t3-second-opinion...). Cron drains the FIFO every 10 s.
- **Trigger:** cron line 20 '* * * * *' active (t3-admit drain --all --every 10 --for 52, flock -n progress/admit/.drain.lock)
- **Callers:** Engineering lead and MausBot via ~/.openmausbot/workspaces/*/skills/drive-t3/SKILL.md ('t3-admit start'); t3-reconcile, t3-prwatch, t3-slotfill, t3-second-opinion, t3-status-brief, t3-project-parity and others (see refs.json callers_bin); n8n 'Lead tick' and 'Productivity scorecard' mention it but both are inactive.
- **Reads / writes:** reads t3-admit.caps.json (mirrors to progress/admit/caps.json for n8n), t3 thread list/show via t3_official (cache progress/t3-official-cache), launch-critical.json, handoffs.json, sol-out.json, brief-footer/*.md, /proc load and meminfo. Writes progress/admit/<product>.{pending.jsonl,reserved.json,admitted.log,freeze.json,lock}, handoffs.json, continuations.json, sol-out.json, .pool.lock, brief-standard/refusals.jsonl.
- **T3 / GitHub touchpoints:** t3 CLI (`t3 thread list\|show\|send\|start --json`, t3-admit:1258-1260; no statev2.sqlite, test_t3_admit.py:1329 asserts it)
- **Order and dependencies:** Drain (line 20, every minute, 52 s of 10 s ticks) is the only live FIFO consumer. Producers: t3-prwatch cron line 21 is commented BASICS (so no new prwatch-N items), t3-reconcile lines 38/39/43 are live and feed continuations/handoffs, t3-slotfill (line 76) is off. Shares .pool.lock across products and per-product locks; t3-reconcile finishes continuations from continuations.json next tick.
- **Safety:** t3-admit:885 keeps any explicit non-Sol provider, so 3 queued, pauseNew-held items carrying `--provider claude-cliproxy` (orvyn x1, two-web-next x2 in progress/admit/*.pending.jsonl, queued 2026-12-06) will fail `t3 thread start` once pauseNew is lifted (that engine was removed 2026-12-08). t3-admit:511-518 pstack_default runs after the 6,000-char brief check (check at :1837, prefix at :1844), so a brief of 5,980-6,000 chars leaves over the guard limit. Sol cap/force/outage code (SOL_PROVIDER :70, force_sol_extra :926, _sol_out_detect :808) stays live code while the owner order says never use Sol; sol-out.json manualUntil holds Sol 'out' until 2026-12-12T00:05Z.
- **Official t3 CLI / MCP / gh alternative:** Partly. `t3 thread start\|send` and the MCP t3_thread_* tools do the send, but none give per-project caps, a team slot pool, server-load guard, brief-standard enforcement, or a durable FIFO. T3 MCP t3_queue exists but its caps/guard semantics were not verified here.

#### `t3-admit.caps.json`

- **Status:** LIVE. Consumed by live t3-admit every 10 s; mtime 2026-12-08 04:05Z (defaultsNote: one Claude provider everywhere). progress/admit/caps.json mirror updated 04:05:30Z.
- **Verdict:** keep. Single source of truth for slots and project ids; prune the Sol notes and retired drive-and-other entry in a rebuild.
- **Purpose:** Per-product admission config for t3-admit: T3 project ids, cap, burstCap, exclude list, defaultProvider (claude-auto), pauseNew + pauseAllowRe, noFreeze, ladderDefaultStarts, continuationItems (nntunev2), retired flag for drive-and-other, plus long audit notes.
- **When and why it runs:** Read by t3-admit on every call and by t3-slotfill, t3-second-opinion, t3-reconcile, t3-prwatch, t3_official (project id list), t3-status-brief, t3-lead-do; mirrored to progress/admit/caps.json for read-only n8n containers.
- **Trigger:** none (data file read by the live drain every 10 s)
- **Callers:** t3-admit, t3_official.py, t3-reconcile, t3-prwatch, t3-second-opinion, t3-slotfill, t3-status-brief, t3-optloop, t3-project-parity, t3-lead-do, agent guard
- **Reads / writes:** read-only for scripts; edited by hand with .bak files; mirror written by t3-admit to progress/admit/caps.json
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Edits take effect on the next drain tick; four products (two-web-next, orvyn, velmora, game-data-api, riaklo) carry pauseNew from 2026-12-06 00:53Z, which is also why old FIFO items still wait.
- **Safety:** Stale text only: solPrimaryNote on seven products still says 'Sol 6.2 high is primary', contradicting the 2026-12-07 owner order; defaultProvider is claude-auto and forceSolStarts is false so it does not act. pauseNew (five products) still blocks non-allowed new starts since 2026-12-06.
- **Official t3 CLI / MCP / gh alternative:** none

#### `t3-agent-settings`

- **Status:** LIVE. Cron line 151 active; most recent settings.local.json rewrite 2026-12-07 15:22Z; last non-ok log line 'ok=435 written=1' (silent when everything is ok, so a 31.9 h log age means no changes, not no runs).
- **Verdict:** keep. Cheap, idempotent, and cuts first-call context by about 16k tokens per task thread.
- **Purpose:** Writes a git-ignored .claude/settings.local.json into every product checkout and T3 worktree (ultracode off, three unused plugins off, unused tools/MCP servers denied, optional compaction window A/B) so Claude task threads start with less context. Refuses to overwrite a file it did not write (SHA allow-list); `remove` rolls back.
- **When and why it runs:** Every minute (sync) so new worktrees get the file; `hook` for post-checkout; `arm <path>` and `remove` by hand.
- **Trigger:** cron line 151 '* * * * *' active (timeout 50 python3 -I t3-agent-settings sync >> progress/p2a/agent-settings.log)
- **Callers:** cron only; test_t3_agent_settings.py
- **Reads / writes:** walks ~/.t3/worktrees (depth 4) and ~/t3-work; writes <checkout>/.claude/settings.local.json atomically (tmp + os.replace), removes stale settings.local.json.p2a-tmp-*; logs counts only when something changed
- **T3 / GitHub touchpoints:** none (filesystem only; no T3 call, no statev2.sqlite)
- **Order and dependencies:** Independent. Runs against checkouts that T3 creates; guards against symlink/gone worktrees so it never races `git worktree add`. COMPACT_SLICE = 0 so every checkout is on the owner's 400k window.
- **Safety:** t3-agent-settings:41 DENY includes mcp__paperclip, mcp__rea, mcp__boat-docs, mcp__cloudflare and Artifact tools in every product thread: a thread that later needs one of them is blocked until the file is removed (`t3-agent-settings remove`). Writes into live worktrees every minute but never follows symlinks (:156,:182) and skips vanished dirs.
- **Official t3 CLI / MCP / gh alternative:** none (Claude Code settings.local.json is the supported mechanism; T3 has no per-project Claude settings push)

#### `t3-second-opinion`

- **Status:** DEAD. Only caller t3-slotfill is off (cron 76 BASICS); progress/second-opinion/state.json last written 2026-12-06 02:10Z (69 h); no other live caller.
- **Verdict:** drop. Fires only from the stopped slotfill tick; BRIEF-STANDARD.md:50 and T3-WORKING-MODEL section 2p still promise it, so those lines need updating.
- **Purpose:** Finds top-level task threads whose final report claims a floor or 'not feasible' without a `Second opinion:` line and starts ONE fresh second-model thread through `t3-admit start` (Opus 5.5 high; Sol after 2026-12-12). Records state in progress/second-opinion; max 2 per run, 3 per product per day.
- **When and why it runs:** Called by every t3-slotfill tick (BRIEF-STANDARD.md:50 relies on it).
- **Trigger:** none of its own; only via t3-slotfill (cron line 76 commented #BASICS-20261206)
- **Callers:** t3-slotfill:1380 (subprocess), brief_standard.py (mention), test_t3_second_opinion.py
- **Reads / writes:** reads t3-admit.caps.json, T3 thread list/show via t3_official; writes progress/second-opinion/{state.json,log.jsonl,OFF,.lock} and per-start output files; spawns `t3-admit start`
- **T3 / GitHub touchpoints:** t3 CLI (via t3_official), t3-admit start (subprocess)
- **Order and dependencies:** Depends on t3-slotfill ticking and on brief_standard.floor_claim; output goes through t3-admit's queue so caps apply.
- **Safety:** t3-second-opinion:56-59,102-103: from 2026-12-12 it would start gpt-6.2-sol on codex-cliproxy for a Claude first thread, against the owner order 'never move work to Sol/Codex'. Dormant while slotfill is off. Docstring :23 still lists T3_ADMIT_DB (retired).
- **Official t3 CLI / MCP / gh alternative:** none; the rule can be a brief-footer sentence: the T3 MCP `delegate_task` already starts a fresh child thread

#### `t3-server-busy`

- **Status:** DEAD. No trigger and no caller anywhere (bin, ~/.claude, ~/.agents, product .githooks/.husky, bot skills). 30 transcripts in 72 h name it, but the only matches are reads of the working-model text, not commands.
- **Verdict:** drop. 21 lines nobody invokes; t3-admit already holds the same thresholds, so the doc lines at T3-WORKING-MODEL.md:95 and RULES.md:162 can be reworded when it goes.
- **Purpose:** Exit 0 when the server is busy (load1>48 and load15>48 and CPU idle<25%, or MemAvailable<24 GiB) so heavy builds go to Boat; `--json` prints the numbers; T3_SERVER_BUSY=0\|1 forces it.
- **When and why it runs:** Meant for hooks and scripts: `if t3-server-busy; then t3-boat-offload run ...; fi`.
- **Trigger:** none
- **Callers:** none found (t3-admit has its own server_guard; t3-boat-offload does not call it; no hook, skill or cron). Text only: T3-WORKING-MODEL.md:95, RULES.md:162.
- **Reads / writes:** reads /proc/stat, /proc/loadavg, /proc/meminfo; writes nothing
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none

#### `t3-slotfill`

- **Status:** DEAD. Only live-looking trigger is BASICS-commented; progress/slotfill/cron.log, state.json and last.json all last written 2026-12-06 02:10Z (69 h); LEAD_BOTS (:76-85) are the per-project leads deleted 2026-12-08. 38 transcripts in 72 h mention bin/t3-slotfill, all sed/grep reads, no run. No live caller.
- **Verdict:** drop. Wakes retired leads, its cron is off, and watch_pull_request plus t3-wake cover its two useful jobs; fix T3-WORKING-MODEL.md:13/:97 and BRIEF-STANDARD.md:50 which still name it.
- **Purpose:** Idle-slot filler. Per active product: resumes a thread parked on a PR that merged (A), nudges a thread whose last turn is a plain status (B) through `t3-admit send`, wakes that product's lead with a list of ready queue rows or parked threads needing the lead (C), alerts MausBot when free slots plus ready work sit idle >90 min (D), watches the Velmora merge owner (V), then runs t3-second-opinion.
- **When and why it runs:** Every 10 minutes while the per-project leads existed and 'free slots are never healthy while work exists' was the rule (2026-12-03).
- **Trigger:** cron line 76 '*/10 * * * *' commented #BASICS-20261206; n8n 'Lead tick: wake MausBot project leads' (inactive)
- **Callers:** t3-second-opinion (mention); lead-tick-ledger, lead-turn-tokens, lead-tick-p2b-patch (n8n JS) only parse its message text. Rules that still expect it: T3-WORKING-MODEL.md:13 (routine scripts list) and :97 (REFILL), BRIEF-STANDARD.md:50.
- **Reads / writes:** reads t3-admit.caps.json, progress/<product>.queue.md, T3 thread list via t3-reconcile.load_sqlite_unsettled_threads (misnamed, now t3 CLI) and t3_official, OpenMausBot GET 127.0.0.1:8799/api/bots, gh pr list for Velmora; writes progress/slotfill/{state.json,history.jsonl,last.json,needs-lead.json,cron.log}, progress/<product>.log; sends via `t3-admit send` and `openmausbot send`
- **T3 / GitHub touchpoints:** t3 CLI (via t3_official), openmausbot send, OpenMausBot HTTP (:8799), gh pr list, t3-admit send, t3-second-opinion
- **Order and dependencies:** Needed t3-reconcile's classifier and t3-admit's FIFO; wrote needs-lead.json that the (inactive) n8n lead tick read. Lock progress/.slotfill-cron.lock (cron) plus an in-process flock (:1313).
- **Safety:** t3-slotfill:1281 omb_send wakes per-project lead bots by id (deleted bots) and :1346 pings MausBot with an idle alert: if cron line 76 were re-enabled it would message bots that no longer exist. :475 calls recon().load_sqlite_unsettled_threads, a name that implies sqlite but reads the t3 CLI (t3-reconcile:2008-2021). Races t3-reconcile nudges (both resume parked threads).
- **Official t3 CLI / MCP / gh alternative:** Merge-landed resume: T3 MCP watch_pull_request / link_pull_request wakes the owning thread. Lead wakes: t3-wake (deterministic daemon) wakes the one Engineering lead. Idle alert: t3_thread_list plus t3-status-brief.

#### `t3-sol-outage-defaults`

- **Status:** DEAD. No cron line and no live caller (14 transcripts in 72 h mention it, all sed/grep reads, no run); .sol-outage-defaults.lock and sol-outage-defaults.log last touched 2026-12-05 17:58Z. Sol outage machinery is on the retired list; project defaults are claude-auto now.
- **Verdict:** drop. Sol-only fallback machinery whose state file would restore Sol.
- **Purpose:** During a Sol usage-limit outage, sets every T3 project whose default model is Sol to the ladder default (Sonnet 5.5 high, else Opus 5.5 medium) via the T3 MCP tools, remembers which it flipped, and flips them back to Sol 6.2 high when the outage ends (or with --restore).
- **When and why it runs:** Cron-style sweep reading t3-admit's sol-out.json; written 2026-12-05 for the Sol outage that now runs to 2026-12-12T00:05Z.
- **Trigger:** none (no cron line; docstring says it was cron-driven, the line is gone)
- **Callers:** model-ladder (mention); test_t3_sol_outage_defaults.py. Imports t3-lead-do's mcp_call.
- **Reads / writes:** reads progress/admit/sol-out.json, model-ladder/mapping.json; writes progress/admit/sol-outage-defaults.json; calls t3_project_list and t3_project_update on T3's MCP endpoint
- **T3 / GitHub touchpoints:** T3 MCP (hand-rolled JSON-RPC over HTTP from t3-lead-do:62-82: t3_project_list, t3_project_update)
- **Order and dependencies:** Needs t3-admit to keep sol-out.json fresh (it does) and model-ladder/mapping.json (frozen).
- **Safety:** t3-sol-outage-defaults:112 writes `defaultModelSelection: SOL` (codex-cliproxy gpt-6.2-sol) to T3 projects when the outage is over or with `--restore`; progress/admit/sol-outage-defaults.json still lists 13 projects as flipped, so one run after 2026-12-12 00:05Z (or any `--restore`) would put those project defaults back on Sol, against the owner's 'never Sol as a workaround' order. Writes T3 project config through T3's own MCP tool, not its database.
- **Official t3 CLI / MCP / gh alternative:** Project defaults: T3 MCP t3_project_update (what it calls). No script needed once Sol is not a fallback.

#### `t3_official.py`

- **Status:** LIVE. Imported by live t3-admit (cron line 20) and by t3-reconcile (cron lines 38, 39, 43); header states it replaced all direct statev2.sqlite reads on 2026-12-07 and a grep of the file shows no sqlite or HTTP use.
- **Verdict:** keep. The one place the CLI is called and cached; a Rust port keeps its single-flight cache.
- **Purpose:** Shared reader of T3 state through the official `t3` CLI (`t3 thread list\|show --json`): per-project list with a flock + 15 s cache (stale up to 120 s while another process refreshes), thread show, is_closed/is_subagent helpers, worktree ownership map, list_everything.
- **When and why it runs:** Imported by t3-admit, t3-reconcile, t3-prwatch, t3-slotfill, t3-second-opinion, brief_standard, boat and worktree tools so many callers share one CLI read instead of each hitting the T3 server.
- **Trigger:** library: none of its own
- **Callers:** t3-admit:55, brief_standard.py, t3-second-opinion, t3-slotfill, t3-reconcile, t3-prwatch, t3-status-brief, t3-owner-waits, t3-climb, t3-optloop, t3-lead-do, t3-boat-pr-overflow, t3-worktree-prune-deps, t3-worktree-remove-settled (and tests)
- **Reads / writes:** runs ~/.local/bin/t3; writes progress/t3-official-cache/<project>.json and .lock; worktree-map.json in the same cache
- **T3 / GitHub touchpoints:** t3 CLI
- **Order and dependencies:** Cache TTL 15 s sits above the 10 s admit drain tick; per-project flock means 8 callers wait on one CLI list instead of 8.
- **Safety:** none found: no statev2.sqlite, websocket or HTTP. Its CLI list takes 7-10 s on a 1,000-thread project; the flock exists because eight simultaneous callers once pushed load to 65-80.
- **Official t3 CLI / MCP / gh alternative:** It IS the official path (`t3 thread list\|show`); agents use T3 MCP t3_thread_list/t3_thread_read.

#### `test_brief_standard.py`

- **Status:** LIVE. Follows brief_standard.py (LIVE, imported by t3-admit).
- **Verdict:** keep. Guards the live start check and the footers.
- **Purpose:** 45 tests for brief_standard.py, the live brief footers (R5 footer lines) and the full-stop/council skills; uses T3_OFFICIAL_FAKE fixtures.
- **When and why it runs:** Run by hand with pytest after changing brief_standard.py, a brief-footer file or t3-admit's start check.
- **Trigger:** none
- **Callers:** brief_standard.py and t3-admit mention it in comments; no runner
- **Reads / writes:** temp dirs; reads brief-footer/*.md
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `brief_standard.py`

#### `test_model_ladder.py`

- **Status:** DEAD. Follows model-ladder (cron off, no live caller of the script).
- **Verdict:** drop. Drops with model-ladder.
- **Purpose:** 5 unittest cases for model-ladder's rung and dominance logic using canned AA rows.
- **When and why it runs:** Run by hand after changing model-ladder.
- **Trigger:** none
- **Callers:** none found; RULES.md:161 lists it
- **Reads / writes:** temp dirs
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `model-ladder`

#### `test_t3_admit.py`

- **Status:** LIVE. Follows t3-admit (LIVE). mtime 2026-12-08 22:58Z, one minute after today's PSTACK-DEFAULT patch.
- **Verdict:** keep. Only safety net for the admission queue; prune the Sol-outage cases with the Sol code.
- **Purpose:** 80 pytest tests (1,605 lines) for t3-admit against the file-backed fake (T3_ADMIT_FAKE): slots, reservation, FIFO, freeze, caps/burst pool, server guard, continuations, session-lost, Sol outage, ladder, and a source assertion that t3-admit has no sqlite3 (:1327-1329).
- **When and why it runs:** Run by hand with pytest before changing t3-admit.
- **Trigger:** none
- **Callers:** t3-admit mentions it; no scheduled runner
- **Reads / writes:** temp dirs and fake T3 dir only
- **T3 / GitHub touchpoints:** none (fake T3)
- **Order and dependencies:** none
- **Safety:** Today's PSTACK-DEFAULT patch is covered for a plain start (test_t3_admit.py:1397,1403); no test found for the continuation_brief pstack prefix (t3-admit:589-595).
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-admit`

#### `test_t3_agent_settings.py`

- **Status:** LIVE. Follows t3-agent-settings (cron line 151 live).
- **Verdict:** keep. Protects a script that writes into every live worktree each minute.
- **Purpose:** 12 unittest cases for t3-agent-settings: write/refresh/remove, foreign file never overwritten, symlink guards, pstack never disabled, tab indent for Kofra repos, compaction arms.
- **When and why it runs:** Run by hand after editing t3-agent-settings (always add the new content hash to SHIPPED_SHA256).
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** temp dirs via T3_AGENT_SETTINGS_ROOTS
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-agent-settings`

#### `test_t3_second_opinion.py`

- **Status:** DEAD. Follows t3-second-opinion (DEAD). Caveat: the t3-admit/t3-reconcile hook tests (e.g. test_t3_admit_refuses_pre_standard_start..., test_r5_t3_admit_check_has_a_deadline) cover LIVE code.
- **Verdict:** drop. Drops with t3-second-opinion, but first move the t3-admit and t3-reconcile hook tests into test_brief_standard.py or test_t3_admit.py.
- **Purpose:** 39 pytest tests: about 27 for t3-second-opinion (claim detection, once-only start, caps, Sol after 12-12, OFF switch) and about 12 for the live brief-standard hooks in t3-admit and t3-reconcile (refuse, footer, launch-critical bypass, fail-open, deadline).
- **When and why it runs:** Run by hand after changing second-opinion or the t3-admit brief check.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** temp dirs, T3_OFFICIAL_FAKE fixtures
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-second-opinion (plus live t3-admit/t3-reconcile brief hooks)`

#### `test_t3_slotfill.py`

- **Status:** DEAD. Follows t3-slotfill (cron off, leads retired).
- **Verdict:** drop. Drops with t3-slotfill.
- **Purpose:** 67 tests (986 lines) replaying the 2026-12-02 idle stretch against t3-slotfill with T3_SLOTFILL_FAKE.
- **When and why it runs:** Run by hand after changing t3-slotfill.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** temp dirs
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-slotfill`

#### `test_t3_sol_outage_defaults.py`

- **Status:** DEAD. Follows t3-sol-outage-defaults (no cron, Sol-only machinery).
- **Verdict:** drop. Drops with t3-sol-outage-defaults.
- **Purpose:** 5 unittest cases for t3-sol-outage-defaults: flip to the ladder default during an outage, restore on end, stale verdict ignored, cursor paging.
- **When and why it runs:** Run by hand after changing the script.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** temp dirs
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-sol-outage-defaults`

### Reconcile, PR watch, status

#### `t3-lead-do`

- **Status:** LIVE. Named by the current engineering-lead soul (mtime 2026-12-08 19:08Z) and printed in every status-brief Do: line; 203 agent transcripts in the last 72 h mention it; lead log lines `- 2026-12-08T..Z \| lead \|` (49 today in progress/*.log) have lead-do's log format.
- **Verdict:** keep. Live lead tool with a recent caller; align its lock with t3-reconcile and give release_hold a freshness rule or drop the prod-lag check.
- **Purpose:** One-call bookkeeping tool for the Engineering lead: settles T3 threads, updates or adds queue rows, marks blockers RESOLVED and appends a log line in a single Bash step, to save tokens per wake.
- **When and why it runs:** Every lead wake that follows the status brief's 'Do:' line (settle a finished thread, update a row, resolve a blocker, log).
- **Trigger:** none (invoked by the Engineering lead bot; not cron, not n8n)
- **Callers:** Bot soul ~/mausbot-ops/team/souls/engineering-lead.md (updated 2026-12-08 19:08Z) step 2; t3-status-brief prints it in every 'Do:' line (t3-status-brief:646); RULES.md lines 85, 86, 91 and T3-WORKING-MODEL.md line 130; t3-session-lost-heal and t3-sol-outage-defaults import its mcp_call via SourceFileLoader; t3-slotfill mentions its lock.
- **Reads / writes:** Reads/writes progress/<p>.queue.md, <p>.blockers.md (each with its own <file>.lock), appends progress/<p>.log, reads progress/prod-lag/<p>.json, t3-admit.caps.json. Settle goes to T3.
- **T3 / GitHub touchpoints:** T3 MCP over HTTP (t3_thread_read for the title, t3_thread_organize settle) using ~/.openmausbot/config.json; t3 CLI via t3_official.list_all (thread-id existence check on --add-row/--thread). No gh, no sqlite.
- **Order and dependencies:** Consumes the status brief's Do: line; consumes prod-lag/<p>.json (producer t3-prod-lag is switched off, file is frozen at 2026-12-06T02:20Z). Its queue/blocker lock (<file>.lock) differs from t3-reconcile's <p>.records.lock, so the two can interleave edits of the same file.
- **Safety:** (1) release_hold() reads prod-lag/<p>.json with no freshness check (t3-lead-do:131-135); the files are 2026-12-06 values (two-bot-next behind 202, two-web-next 93, orvyn 12, nntunev2 4, game-data-api 27, sonari 1), so --settle of any release-titled thread is refused ('release thread ... held: production is N change(s) behind main') until the lead adds --replace-release (:335). (2) Lock mismatch with t3-reconcile (t3-lead-do:186,247,295 `open(str(path) + ".lock")` vs t3-reconcile:474 `<p>.records.lock`): lost-update risk on queue/blockers files. (3) Settles through MCP (t3_thread_organize), not t3-admit; fine for settle.
- **Official t3 CLI / MCP / gh alternative:** Settle: T3 MCP t3_thread_organize action settle. Queue/blocker/log edits have no official equivalent (they are this repo's own markdown files).

#### `t3-prwatch`

- **Status:** DEAD. Only trigger (cron line 21) is #BASICS-20261206; t3-admit.caps.json has prwatch false for every product; progress/admit/prwatch.log is empty and last real tick log was 2026-12-06T02:16Z; every registry file is '{}'; `watch` raises ValueError when prwatch is false (t3-prwatch:1038). Residual callers (reconcile stop/move) are proven no-ops: `stop` skips products without prwatch, `move` re-keys an empty registry. Not a live trigger or live rule.
- **Verdict:** drop. Switched off and every product's prwatch flag is false; delete only after t3-reconcile stops calling stop/move, the handoff text is fixed, and the dedupe test no longer imports it.
- **Purpose:** Slot-gated PR watcher: it adopted every T3 native PR watch, switched T3's watch off (unwatch_pull_request), read GitHub GraphQL each minute, and delivered check/comment/merge events through t3-admit's FIFO so idle threads could not exceed the project cap. Built because T3 0.1.11's own PullRequestWatchReactor wakes a thread with no project limit.
- **When and why it runs:** Was cron every minute (tick --all); subcommands watch/list/stop/move/release were for agents and for t3-reconcile. Now only no-op calls from t3-reconcile remain.
- **Trigger:** cron line 21 '* * * * *' commented (#BASICS-20261206)
- **Callers:** t3-reconcile (shells `t3-prwatch stop` t3-reconcile:715 and `move` :3223; both no-ops now); test_t3_boat_pr_overflow.py loads it for prwatch.dedupe (test_t3_boat_pr_overflow.py:69); t3-standards-refresh reads its registry and .prwatch.lock; t3-admit and t3-slotfill only mention it in comments/label regexes. T3-WORKING-MODEL.md lines 41 and 138 and RULES.md line 153 still describe it as live (stale text).
- **Reads / writes:** Reads: t3-admit.caps.json, T3 thread list via t3_official, GitHub GraphQL via app tokens. Writes: progress/admit/prwatch/<p>.json (registry, all now '{}'), required-contexts.json, fp-cache/, <p>.log, per-product tick locks, t3-admit FIFO.
- **T3 / GitHub touchpoints:** t3 CLI (via t3_official thread list/show); T3 MCP (unwatch_pull_request at t3-prwatch:1118, watch_pull_request in `release` at :1260); GitHub GraphQL via gh tokens; t3-admit FIFO write. No statev2.sqlite.
- **Order and dependencies:** Tick needs prwatch=true in caps; all 9 products are false, so even a manual `tick --all` does nothing; `tick <product>` by name would still adopt and unwatch T3's native watches (main() ignores the flag when a product is named). Output consumed: t3-reconcile prwatch_active_threads (empty set now).
- **Safety:** Revival hazard: `t3-prwatch tick <product>` or `release` would adopt and unwatch (t3-prwatch:1118 `mcp_call("unwatch_pull_request", ...)`) T3's own watches, stealing PR events from T3's native watch, which is what delivers PR events now. Stale rule: T3-WORKING-MODEL.md line 41 tells agents `t3-prwatch watch nntunev2 <threadId> <PR>`, which now errors. Stale reconcile handoff text (see t3-reconcile). test_t3_boat_pr_overflow.py would break if the file were deleted (it imports prwatch.dedupe).
- **Official t3 CLI / MCP / gh alternative:** T3 MCP watch_pull_request / unwatch_pull_request (T3's own PullRequestWatchReactor) now deliver PR events; `t3 thread` CLI for reads; gh for PR state.

#### `t3-reconcile`

- **Status:** LIVE. Three uncommented cron lines (38,39,43). progress/t3-reconcile.log mtime 23:13Z on 2026-12-08; settle-audit.log shows settles at 21:40Z, 22:00Z, 22:41Z, 23:02Z today; soul engineering-lead.md and T3-WORKING-MODEL.md name it. Note it was off 2026-12-06 02:00Z to 2026-12-08 ~19:30Z (first log line since 12-06 is 12-08T19:30:01Z; ROLLBACK.md listed it as switched off, crontab no longer has the BASICS marker on these lines).
- **Verdict:** keep. It is the one running deterministic reconciler (3 live crons), but fix the stale prod-lag dependency, the false 't3-prwatch watches them' handoff text, and trim dead merge-window/stall-nudge code before any rebuild.
- **Purpose:** Zero-AI reconciler for T3 task threads. Each pass, per product, it settles threads whose linked PRs are all closed, updates queue/blocker markdown, reruns cancelled CI, resumes GitHub-quota pauses, auto-snoozes date/release-gated threads, hands idle 300+ item threads to a fresh successor, relays finished GitHub Actions runs and captures BLOCKED/credential lines, pins/reopens production-release threads, and sends green T1/T2 PRs to the Release Reviewer bot (it no longer merges).
- **When and why it runs:** Cron every 10 min (full pass, two processes split by product) and every 2 min (--nonpr-only watcher). Also run by hand for --dry-run, --merge-window-status.
- **Trigger:** cron line 38 '*/10' active (all products except two-web-next); cron line 39 '*/10' active (two-web-next only); cron line 43 '*/2' active (--nonpr-only --quiet-idle, all products). n8n 'Lead tick: wake MausBot project leads' inactive.
- **Callers:** cron 38/39/43 via ~/.local/bin/gh-as t3-reconcile; loaded as a module by bin/t3-slotfill (t3-slotfill:440; its cron is commented); t3-admit shares the handoffs.json/continuations.json contract and handoffs.records.lock; t3-prod-lag and nntune-ready-check take the same <p>.records.lock; other bin files (t3-lead-do, brief_standard.py, rerun_policy.py, t3-ci-preempt-running, lead-tick-replay-build) only name it in comments or lists. T3-WORKING-MODEL.md section 0 line 13 and RULES.md name it as a routine script.
- **Reads / writes:** Reads: t3-admit.caps.json, progress/<p>.queue.md, <p>.blockers.md, admit/<p>.pending.jsonl, prod-lag/<p>.json, admit/prwatch/<p>.json, ~/.openmausbot/config.json (MCP url+headers, read at run time). Writes: progress/<p>.queue.md, <p>.blockers.md, <p>.log (compact log), t3-reconcile-state.json (+.lock), t3-nonpr-watch-state.json, t3-reconcile-own-settles.json, settle-audit.log, merge-windows.json, stale-base-refresh.json, admit/handoffs.json + continuations.json (shared lock), progress/<p>.records.lock, .nonpr-watch.lock.
- **T3 / GitHub touchpoints:** t3 CLI (via bin/t3_official.py: thread list/show); T3 MCP over HTTP (t3_thread_list, t3_thread_read, t3_thread_organize settle/unsettle/pin/unpin/snooze, list_scheduled_tasks, list_thread_pull_requests, link_pull_request); gh api (many GETs, POST actions rerun, PATCH pulls state closed then open); t3-admit CLI (send, start, status); t3-prwatch CLI (stop, move: no-ops now); openmausbot send (MausBot credential notice, Release Reviewer handoff); t3-github-quota. No statev2.sqlite (0 sqlite3 imports).
- **Order and dependencies:** Needs t3-admit drain (cron line 20) to deliver what it enqueues; reads t3-prod-lag output (prod-lag cron line 58 is BASICS-commented, files frozen at 2026-12-06T02:20Z, so every release check sees stale data); reads t3-prwatch registry (empty, prwatch off). Three cron lines never share a product: 38 skips two-web-next, 39 is only two-web-next, 43 runs nonpr watcher on all. Shared state is serialised by records_lock(product), .nonpr-watch.lock (blocking), state-file lock with merge-on-save, merge_window_lock, handoffs.records.lock (same as t3-admit).
- **Safety:** (1) Stale t3-prod-lag input: release_thread_live() returns False when the file is older than 30 min (t3-reconcile:1262-1268), prod-lag/*.json are from 2026-12-06T02:20Z, so guard_release_threads pins every open release-titled thread and reopen_autosettled_release_threads UNSETTLES a lead-settled one: on 2026-12-08 19:30Z it reopened Sonari release thread <id> that the lead had settled at 07:36Z, pinned it 19:40Z (progress/sonari.log:661-662); the code comment at :1674-1680 admits a lead's settle can be undone. (2) Handoff brief tells the successor 't3-prwatch now watches them for this thread; link each with link_pull_request (do not call watch_pull_request)' (t3-reconcile:3300) but prwatch is off for all 9 products, so a handed-off thread's open PRs are watched by nothing (silent miss). (3) stale_base_refresh closes then reopens a PR on GitHub (t3-reconcile:4081-4082, `gh_api_json(... method="PATCH", fields={"state": "closed"})`), which T3's native watch may read as a closed PR. (4) Queue/blocker edits are guarded by <p>.records.lock (also used by t3-prod-lag and nntune-ready-check) but t3-lead-do and t3-slotfill use <file>.lock (t3-lead-do:186,247,295; t3-slotfill:780) vs t3-reconcile:474, so a lead edit and a reconcile edit of the same queue file can lose an update. (5) nonpr watcher sends via t3-admit then writes relayed state once at the end of the product loop (t3-reconcile:2751); a timeout kill (cron 43 has timeout 110) between send and write re-relays next pass, t3-admit has no label dedupe for non-prwatch labels. (6) Writes T3 through MCP (settle/pin/snooze/unsettle) and starts threads via t3-admit start; does not touch the T3 DB. (7) Dead branches remain: STALL_NUDGE_ENABLED=False (:2780), merge-window acquire/release (no live caller, merge-windows.json is '{}' since 12-05), AUTOMERGE naming though it never merges.
- **Official t3 CLI / MCP / gh alternative:** Partly: T3 MCP t3_thread_organize, t3_thread_list/read, link_pull_request, list_scheduled_tasks and `t3 thread list --json` already cover the T3 reads and actions it uses; `gh run rerun` covers CI reruns. T3 itself auto-settles merged-PR threads. None covers the queue.md/blockers.md bookkeeping, release-thread pinning, or the 300-item successor handoff.

#### `t3-session-lost-heal`

- **Status:** DEAD. Only trigger (cron line 138) is #BASICS-20261206; progress/t3-session-lost-heal.cron.log last written 2026-12-06T02:02Z and its state json 02:12Z (about 69 h ago); no live caller; the cause (per-account Claude engines, Sol 429 outage) is on the retired list. Replacement for failed turns is t3-wake waking the lead (T3-WORKING-MODEL.md line 13).
- **Verdict:** drop. Switched off, its two triggers (lost-conversation split, Sol quota) are retired, and a failed turn now wakes the lead through t3-wake.
- **Purpose:** Every-5-min healer for failed or interrupted Claude threads: resends once on the same model when a run failed with 'could not find this conversation' (plain or fresh context) or a provider quota/capacity stop; settles quota-stopped review children and tells their parent to re-delegate.
- **When and why it runs:** Was cron every 5 min after the 2026-12-05 lost-conversation incident (per-account Claude login split) and the Sol quota outage. No trigger now.
- **Trigger:** cron line 138 '2-59/5 * * * *' commented (#BASICS-20261206)
- **Callers:** none live. t3-reconcile mentions it only in a comment (t3-reconcile:3485); test_t3_session_lost_heal.py; RULES.md incident rows 170 and 172 are history.
- **Reads / writes:** Reads T3 provider event logs ~/.t3/userdata/logs/provider/events.<thread>.log (tail 400 KB), ~/.claude-hub/projects/*/<session>.jsonl, progress/admit/sol-out.json and quota-out.<provider>.json, progress/t3-session-lost-heal.json. Writes the state json, progress/<p>.log lines.
- **T3 / GitHub touchpoints:** T3 MCP over HTTP via t3-lead-do's mcp_call (t3_thread_list statuses failed+interrupted, t3_thread_read activity, t3_project_list, t3_thread_send mode auto with freshContext, t3_thread_organize settle). No sqlite, no gh.
- **Order and dependencies:** Imports t3-lead-do at run time (t3-session-lost-heal:70-82). Consumes Sol quota-out markers written by t3-admit's Sol-outage check. Nothing consumes its output but humans reading <p>.log.
- **Safety:** If revived it would send with t3_thread_send mode auto straight to threads (t3-session-lost-heal:300,326 `call("t3_thread_send", args)`), bypassing t3-admit's slot cap, up to 5 resends per tick; it also settles review children. Reads private T3 provider logs by path (files, not the DB).
- **Official t3 CLI / MCP / gh alternative:** T3 MCP t3_thread_send / t3_thread_list (what it calls); wake-on-failure belongs to t3-wake.

#### `t3-status-brief`

- **Status:** LIVE. Named by the current engineering-lead soul and T3-WORKING-MODEL.md line 13; 418 agent transcripts in the last 72 h mention it.
- **Verdict:** keep. Live lead entry point and read-only; drop the stale replay/parity lines when the replay suite stays off.
- **Purpose:** Zero-AI status brief: per active product it prints slots used, queued/active threads with PR state, SETTLE-READY marks, open blockers, recent log lines and a 'Do:' line that names the exact t3-admit or t3-lead-do command; --rows KEY prints full queue rows.
- **When and why it runs:** At the start of every lead wake (and by Chief/Morning summary) before writing any status; read-only.
- **Trigger:** none (invoked by the Engineering lead and other bots on demand; cron line 143 is only the replay suite it reads)
- **Callers:** Bot soul engineering-lead.md step 1; T3-WORKING-MODEL.md line 13 ('Run t3-status-brief before writing any status summary'); RULES.md lines 78, 84, 106; bot skill t3-new-project; bin/t3-slotfill (cron commented) embeds it; lead-tick-cost, lead-tick-replay-build, omb-usage-guard mention it. n8n 'Lead tick' and 'Music deadline checkpoints' inactive.
- **Reads / writes:** Reads t3-admit.caps.json, progress/<p>.queue.md, blockers.md, log, admit/<p>.pending.jsonl and freeze.json, omb-usage.json, project-parity.json, replay/results/latest.json, ~/mausbot-ops/app-updater/state.json. Writes nothing (stdout).
- **T3 / GitHub touchpoints:** t3 CLI (t3 thread list/show via t3_official); runs `crontab -l` read-only (t3-status-brief:752) to check the replay job is scheduled. No MCP, gh or sqlite.
- **Order and dependencies:** Output feeds t3-lead-do ('Do:' line, t3-status-brief:646). Reads several files whose producers are off: replay/results/latest.json (replay cron BASICS2-commented, last run 2026-12-06 03:31Z) so the unfiltered brief prints 'STALE ... NOT SCHEDULED'; project-parity.json (t3-project-parity cron not checked here).
- **Safety:** none: read-only. Minor: the unfiltered brief carries stale 'Replay:' and 'Project setup parity' lines from switched-off jobs.
- **Official t3 CLI / MCP / gh alternative:** `t3 thread list --json` / T3 MCP t3_thread_list cover the thread half; queue/blocker summaries and the Do: line have no official equivalent.

#### `test_t3_lead_do.py`

- **Status:** LIVE. Follows t3-lead-do (LIVE).
- **Verdict:** keep. Tests the live t3-lead-do.
- **Purpose:** 21 unittest cases for t3-lead-do (settle, row update, add-row validation, blocker resolve, release hold, locking) against fake dirs.
- **When and why it runs:** Run manually before editing t3-lead-do.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** Temp dirs only (T3_LEAD_DO_PROGRESS, T3_LEAD_DO_FAKE).
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Runs t3-lead-do as a subprocess.
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-lead-do`

#### `test_t3_prwatch.py`

- **Status:** DEAD. Follows t3-prwatch (DEAD).
- **Verdict:** drop. Goes with t3-prwatch.
- **Purpose:** 46 test functions for t3-prwatch (adopt, deliver, coalesce, evaluate checks and comments, stop/move/release) using T3_PRWATCH_FAKE.
- **When and why it runs:** Run manually before editing t3-prwatch.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** Temp dirs only.
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Loads t3-prwatch and t3-admit modules.
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-prwatch`

#### `test_t3_prwatch_fp.py`

- **Status:** DEAD. Follows t3-prwatch (DEAD).
- **Verdict:** drop. Goes with t3-prwatch.
- **Purpose:** Script-style test (no test_ functions) of t3-prwatch's GraphQL fingerprint gate: unchanged PRs reuse the last full read.
- **When and why it runs:** Run manually before editing t3-prwatch.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** Temp dir via T3_PRWATCH_FP_STATE.
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Loads t3-prwatch.
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-prwatch`

#### `test_t3_reconcile.py`

- **Status:** LIVE. Follows t3-reconcile (LIVE); modified 2026-12-08 19:17Z with the script.
- **Verdict:** keep. Tests the live t3-reconcile.
- **Purpose:** 84 test functions (about 220 KB) for t3-reconcile: settle rules, queue reconcile, blocker capture, nonpr relay, handoff, release pin/reopen, merge-window, stale-base, credential notice, no-model-switch guard.
- **When and why it runs:** Run manually before editing t3-reconcile.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** Temp dirs via T3_RECONCILE_FAKE and T3_RECONCILE_PROGRESS.
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Loads t3-reconcile as a module.
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-reconcile`

#### `test_t3_session_lost_heal.py`

- **Status:** DEAD. Follows t3-session-lost-heal (DEAD).
- **Verdict:** drop. Goes with t3-session-lost-heal.
- **Purpose:** 29 test functions for t3-session-lost-heal: plain vs fresh resend, quota resend limits, stop-on-purpose, review child settle.
- **When and why it runs:** Run manually before editing t3-session-lost-heal.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** Temp dirs via T3_HEAL_FAKE.
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Loads t3-session-lost-heal.
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-session-lost-heal`

#### `test_t3_status_brief.py`

- **Status:** LIVE. Follows t3-status-brief (LIVE).
- **Verdict:** keep. Tests the live t3-status-brief.
- **Purpose:** 11 test functions for t3-status-brief: slice output, SETTLE-READY and not-settle rules, Do: line, rows, replay line.
- **When and why it runs:** Run manually before editing t3-status-brief.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** Temp dirs via T3_STATUS_BRIEF_FAKE.
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Loads t3-status-brief.
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-status-brief`

### PR and release tools

#### `gh_etag_cache.py`

- **Status:** LIVE. t3-reconcile (cron 38/39/43 uncommented) imports it; progress/gh-etag-cache/_stats.20261208.log last written 23:12Z today; 7707 cache files
- **Verdict:** keep. Live quota saver imported by the active reconcile loop; needs an eviction sweep, not removal.
- **Purpose:** Shared conditional-GET (ETag) cache for GitHub REST reads: sends If-None-Match via `gh api -i` and serves the cached body on a 304, which GitHub does not count against the hourly quota. Falls back to None so callers make the normal call.
- **When and why it runs:** Imported by t3-reconcile's gh_api_json for every plain GET and by t3-standards-refresh for open-PR lists, to cut GitHub quota use (HoE 2026-12-05 GH-QUOTA fix).
- **Trigger:** none (library; its importer t3-reconcile runs from cron lines 38, 39, 43 active)
- **Callers:** t3-reconcile:762 (import gh_etag_cache; gh_etag_cache.get), t3-standards-refresh:66 (open_pulls)
- **Reads / writes:** writes progress/gh-etag-cache/<sha>.json (etag + full response body, 0700 dir) and _stats.<date>.log; reads the same
- **T3 / GitHub touchpoints:** gh api (GET, conditional)
- **Order and dependencies:** none; any t3-reconcile run populates it. Shared by concurrent crons: writes are tmp+os.replace so safe.
- **Safety:** Cache grows without eviction: 7707 files, 498 MB in progress/gh-etag-cache, oldest from 12-05 (no prune code in the file). Docstring says keyed by (identity, path) but _key (line 14-16) hashes the path only, so a private-repo body cached under one token is served on 304 to any caller; harmless today (one owner), noted. Cached bodies can hold private PR text.
- **Official t3 CLI / MCP / gh alternative:** none (gh has no built-in ETag cache)

#### `pr-text-check`

- **Status:** LIVE. Named as a current rule at T3-WORKING-MODEL.md:39; 174 agent transcripts in the last 72 h mention bin/pr-text-check; file unchanged since 11-26 and passing tests
- **Verdict:** keep. Current policy tells every task thread to run it and it only reads.
- **Purpose:** Runs a repo's own pr_standards.py and check-pr-conventions.py against a PR title and a body read from stdin, with a minimal environment, and prints the body's byte count and sha256.
- **When and why it runs:** Policy T3-WORKING-MODEL.md:39 (§2 step 3 PR): a task thread runs it from the checkout root before publishing a PR so CI does not reject the body.
- **Trigger:** none (on-demand tool)
- **Callers:** agents by policy: T3-WORKING-MODEL.md:39, team/RULES.md:49; tests/test_pr_text_check.py
- **Reads / writes:** reads stdin and the checkout's .github/scripts/pr_standards.py and ci/check-pr-conventions.py; writes nothing
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** runs before PR publish; no shared state. Needs the repo's checker files at the head (pr_standards.py absent -> exit 2).
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none (the repo's own CI check; this is its local copy)

#### `stale_base.py`

- **Status:** LIVE. import in t3-reconcile:34 and gate call at t3-reconcile:4204 on the active reconcile cron; RULES.md:164 lists it as the stale-base check
- **Verdict:** keep. Live merge-safety gate on the active reconcile path; the manual CLI is now unused since only the Release Reviewer merges.
- **Purpose:** Stale-base merge gate: decides fresh/stale/unverified by comparing the PR's tested ci.yml run time with main commits that touched the same path group (web, ci-contract, rust-shared, migrations, containers, workers/<x>). Unknown fails closed.
- **When and why it runs:** Called by t3-reconcile's automerge path just before it hands an eligible PR to the Release Reviewer; the CLI (`stale_base.py check OWNER/REPO PR`) was for a hand merge.
- **Trigger:** none itself; imported by t3-reconcile (cron 38, 39 active)
- **Callers:** t3-reconcile:34 import, :4098 fetch_freshness, :4204 stale_base_gate; test_stale_base.py
- **Reads / writes:** reads GitHub via gh api (workflow runs, commits, compare, PR files); writes nothing itself
- **T3 / GitHub touchpoints:** gh api (read only in this file)
- **Order and dependencies:** runs after evaluate_automerge_candidate and before handoff_to_release_reviewer inside t3-reconcile; consumes the ci.yml (check.yml for two-bot-next) run that CI produced for the exact head.
- **Safety:** The re-test it triggers is a PR write: t3-reconcile:4082-4083 PATCHes the PR to closed then open (stale_base_refresh) to fire a fresh merge ref. A close event can be seen by T3 PR watching / t3-autosettle (autosettle's rule is 'every PR merged or deliberately closed'), though autosettle is commented (BASICS2). Same-head only, once per (PR, head, main head). The CLI mode in this file is read only.
- **Official t3 CLI / MCP / gh alternative:** none (GitHub merge queue / 'require branches up to date' would be the platform equivalent, but the org uses neither here)

#### `t3-bypass-merge`

- **Status:** DEAD. No Release Reviewer use: the Release Reviewer soul in bots.json has no bypass/admin/ruleset text and every merge it made is a plain `gh pr merge` (merge-audit.log lines caller=bot:release-reviewer kind=pr-merge). Policy §2 step 6 (T3-WORKING-MODEL.md:43, 2026-12-08) says a task thread never merges and ~/.local/bin/gh:80-91 refuses a merge from a T3 thread. Last real merge 2026-12-05 21:55Z (bypass-merge.log line 143); last log write 2026-12-06 01:10Z (a failed attempt, line 144). Only line 41 of the working model still names it, which contradicts line 43.
- **Verdict:** drop. Superseded by the 2026-12-08 Release Reviewer merge rule and it alters org rulesets; fix T3-WORKING-MODEL.md:41 and agent_guard.py:1005 when it goes.
- **Purpose:** Merges a priority-fix PR past required checks that are only waiting for a runner or fail for an unrelated named cause: temporarily adds an OrganizationAdmin bypass actor to each gating ruleset, runs `gh pr merge --squash --admin --match-head-commit`, then restores and verifies the rulesets.
- **When and why it runs:** Written 2026-11-26 for the owner's priority-fix order; T3-WORKING-MODEL.md:41 still says a priority fix is merged by its own task only through this script, dry-run first.
- **Trigger:** none (on-demand)
- **Callers:** text only: T3-WORKING-MODEL.md:41, team/RULES.md:52; t3-housekeep:282 (LEGACY_KEEP keeps its rulesets/ backup dir); ~/.agents/guard/agent_guard.py:1005 PRIORITY_MERGE auto-approves a command that only runs it; tests
- **Reads / writes:** reads GitHub PR, rulesets, check runs, graphql review threads, the proof file; writes branch/org rulesets via PUT, progress/<product>.log, progress/bypass-merge.log, backups/rulesets/*.json
- **T3 / GitHub touchpoints:** gh api (PUT rulesets), gh pr merge --admin, gh pr ready, gitleaks
- **Order and dependencies:** needs a proof file naming the head SHA; PUT bypass happens before the merge (line 258 then 259) and is undone in a finally block (271).
- **Safety:** EDITS BRANCH PROTECTION. t3-bypass-merge:171 and :258 PUT bypass_actors on every gating ruleset that has a non-green gate, including ORG rulesets (:160-162 orgs/<org>/rulesets/<id>), so the bypass window is org-wide, not only for the PR; any other merge in that window skips checks. :259 uses `--admin`; :57 sets GH_ROUTER_OFF=1 so it runs on the owner's token. In a T3 thread the gh wrapper then refuses the merge after the bypass was already added (window opens for nothing; finally block restores). Exit 5 'RESTORE FAILED' leaves protection weakened. Contradicts T3-WORKING-MODEL.md:41 'never --admin or hand-made bypasses' vs its own exception.
- **Official t3 CLI / MCP / gh alternative:** none; the Release Reviewer merge (gh pr merge --match-head-commit) plus the merge queue replace it

#### `t3-owner-decisions`

- **Status:** UNSURE. check cron is off since 2026-12-06 (log last 2026-12-06 02:14Z; register touched 12-07 03:17Z). But the current rule T3-WORKING-MODEL.md:99 still tells leads to run `add`, and t3-ledger-archive (active cron 40) still reads the register, so `add` still has an effect. Nothing now acts on it (no check, no reopen).
- **Verdict:** keep (owner call). A current rule still points at `add`; owner must decide whether line 99 stays, and the check half needs LEAD_BOTS fixed before re-enabling.
- **Purpose:** Register (progress/owner-approvals.json) of owner approvals that must be proven live: re-adds or reopens a queue row if it is dropped or marked done before the outcome is live, probes a production URL, closes the entry when proven, and auto-registers owner approvals it sees in lead logs.
- **When and why it runs:** `add` when an owner approval is relayed (T3-WORKING-MODEL.md:99, NEW-PROJECT-CHECKLIST.md:24); `check` was every 10 min from cron.
- **Trigger:** cron line 93 '4-59/10 * * * *' commented (#BASICS-20261206)
- **Callers:** text rules T3-WORKING-MODEL.md:99, NEW-PROJECT-CHECKLIST.md:24, RULES.md:119; lead-tick-ledger:15,51 (CLI message); t3-prod-lag and t3-owner-decisions mention each other; t3-ledger-archive:166 reads owner-approvals.json directly (not the script)
- **Reads / writes:** reads/writes progress/owner-approvals.json, owner-approvals-state.json, progress/<product>.queue.md (re-add/reopen rows), appends progress/<product>.log; reads <product>.log for owner approvals; HTTP GET probe URLs
- **T3 / GitHub touchpoints:** openmausbot send, HTTP GET (urllib, probes), none of T3
- **Order and dependencies:** Runs 2 min before t3-prod-lag (4-59/10 vs 6-59/10) and respects its 'merged, NOT live' status (line 203). Both use progress/<product>.records.lock. t3-ledger-archive (cron line 40, active) keeps rows listed open in owner-approvals.json.
- **Safety:** Wakes go to bot ids hard-coded at lines 52-61 (LEAD_BOTS): all 8 ids (every per-project lead) no longer exist in bots.json (the leads were deleted 2026-12-08; only the Head of Engineering and the new Engineering lead exist), so auto-register/reopen messages would go to deleted bots. :192-226 rewrites <product>.queue.md under records.lock; the lead edits the same file with no known lock. Reads T3 not at all.
- **Official t3 CLI / MCP / gh alternative:** none for the register; the PROD check half could be a GitHub Deployment status plus t3 thread list

#### `t3-owner-waits`

- **Status:** DEAD. Cron line 62 commented by BASICS 2026-12-06; owner-waits.log last written 2026-12-06 01:00Z (69 h ago); no rule in T3-WORKING-MODEL.md or BRIEF-STANDARD tells agents to run it. Its main signal (T3 secret card / pending request) is now a t3-wake wake (git log d59a026 'wakes for secret cards').
- **Verdict:** drop. Turned off by owner's back-to-basics order and the card wake is covered by t3-wake.
- **Purpose:** Sweeps for anything parked on the owner (open T3 request cards, OpenMausBot threads resting on the person, blocker lines that NEED the owner, bots that can still use person tools), classes each (cleared/not-owner/stale/open) and wakes MausBot once per changed set.
- **When and why it runs:** Was cron */10 with --notify so nothing waited on the owner unseen (HoE 2026-12-01).
- **Trigger:** cron line 62 '*/10 * * * *' commented (#BASICS-20261206)
- **Callers:** none found live (RULES.md:90 describes it; ROLLBACK.md lists it as switched off); test_t3_owner_waits.py
- **Reads / writes:** reads OpenMausBot ~/.openmausbot/messages.db (sqlite mode=ro) and bots.json, progress/*.blockers.md, T3 via bin/t3_official.py (`t3 thread list/show --json`), team/checks/check_team.py, bin/t3-capmap; writes progress/owner-waits-state.json, owner-waits-ack.json
- **T3 / GitHub touchpoints:** t3 CLI (via t3_official), openmausbot send, OpenMausBot messages.db READ (not statev2.sqlite)
- **Order and dependencies:** reads blockers files written by task threads; shares nothing locked. Was the only producer of owner-waits-state.json.
- **Safety:** Reads OpenMausBot's own messages.db read-only (mode=ro, line 138): no T3 database. The sqlite schema mirror shared/person-wait.js would silently drift if OpenMausBot changes. Re-enabling it would double-wake MausBot alongside t3-wake.
- **Official t3 CLI / MCP / gh alternative:** t3-wake (this repo) wakes on stop/secret cards; T3 MCP t3_pending_request for pending requests

#### `t3-prereview-check`

- **Status:** LIVE. Required by the guard; newest receipt checkedAt 2026-12-08T23:13:38Z, receipts file mtime 23:13 today; T3-WORKING-MODEL.md:40
- **Verdict:** keep. An active guard gate and a current rule depend on its receipts.
- **Purpose:** Deterministic pre-review readiness check: clean tree, HEAD pushed, diff free of conflict markers/private keys/retired gates, fast static checks only, optional --pr state, then writes a receipt keyed (repoRoot, headSha, lane) that the agent guard requires before a review child may be spawned.
- **When and why it runs:** Policy T3-WORKING-MODEL.md:40 (§2 step 4): before a T0/T1 review child, push HEAD and run `t3-prereview-check --lane <T0\|T1> [--pr N]` in the worktree.
- **Trigger:** none (on-demand, enforced by a guard)
- **Callers:** agents by policy; ~/.agents/guard/agent_guard.py:1391-1498 check_prereview_gate (denies spawn without a fresh receipt); t3-retired-gate-guard (shares diff_hits); test_t3_admit.py; test_t3_prereview_check.py
- **Reads / writes:** reads the git worktree; writes progress/prereview-receipts.json (4,615 receipts, 4.6 MB, 7-day TTL prune) and progress/prereview-spawns.json under flock
- **T3 / GitHub touchpoints:** gh pr list/view/ready, git
- **Order and dependencies:** Must run after push and before delegate_task review spawn; the guard reads the receipt it writes; depends on t3-retired-gate-guard's diff_hits (imports it) and retired-gates.json.
- **Safety:** mark_ready_for_review (line 432-453) runs `gh pr ready` and so flips a draft PR to ready for togetherweown/orvyn only (READY_ON_REVIEW_REPOS line 401): a PR write that starts the full CI, outside T3 PR watching. Receipt and spawns JSON files are large and rewritten whole under flock by every review spawn.
- **Official t3 CLI / MCP / gh alternative:** none

#### `t3-prod-lag`

- **Status:** UNSURE. Cron off since 2026-12-06 (prod-lag.log and progress/prod-lag/*.json last written 2026-12-06 02:16-02:20Z, 69 h ago) but the current policy still says the lead releases when t3-prod-lag reports lag and rows are set done-live by it. Rules expect a producer that is not running.
- **Verdict:** keep (owner call). Policy still depends on it; owner must either restore its cron or delete rules :98/:159 and the two stale-file consumers.
- **Purpose:** Is production behind main? Reads the live commit (version/readyz endpoint or GitHub Deployment), lists first-parent main commits not live (ignoring docs/tests/CI paths), wakes the lead (then Head of Engineering) when lag passes 3 h, and flips queue rows between done and 'merged, NOT live'/'done (live <sha>)'.
- **When and why it runs:** Was cron every 10 min for all projects; the release-train rule (T3-WORKING-MODEL.md:98) and done-means-live rule (:159) depend on it.
- **Trigger:** cron line 58 '6-59/10 * * * *' commented (#BASICS-20261206)
- **Callers:** readers of its output: t3-reconcile:1264 release_thread_live, t3-lead-do:131 release_hold; t3-owner-decisions:203 mention; T3-WORKING-MODEL.md:13,98,159 (rules); test_t3_prod_lag.py
- **Reads / writes:** reads prod-lag.json config, ~/t3-work/<repo> clones (git fetch), GitHub API, production /version and /readyz; writes progress/prod-lag/<product>.json, state.json, pr-merge-cache.json, progress/<product>.queue.md, appends progress/<product>.log
- **T3 / GitHub touchpoints:** gh api, git fetch, HTTP GET production endpoints, openmausbot send
- **Order and dependencies:** Consumed by t3-reconcile (needs <product>.json under PROD_LAG_FRESH_S old and newer than the thread) and t3-lead-do. Runs 2 min after t3-owner-decisions. Its producer is off, so those consumers read frozen data.
- **Safety:** Stale-output consumers: t3-reconcile:1261-1275 release_thread_live returns False when the file is older than PROD_LAG_FRESH_S, so a production-release thread is never auto-settled; t3-lead-do:125-139 release_hold reads the frozen behind count (e.g. two-web-next behind=27 at 12-06) and refuses settling release threads. sync_queue (:264-330) rewrites <product>.queue.md under records.lock, a file the lead also edits. `git fetch -q origin main` into shared ~/t3-work clones (:375). Wakes target pc['lead'] = 'Engineering lead' (still exists).
- **Official t3 CLI / MCP / gh alternative:** GitHub Deployments API via gh; partly T3 MCP schedule_task for a periodic wake

#### `t3-selfmerge-check`

- **Status:** LIVE. Active cron line 167; progress/selfmerge-check.json written 2026-12-08T23:10Z (0.1 h ago); log has 45 lines
- **Verdict:** keep. Active cron enforcing the current merge rule; fix the silent drop on send failure.
- **Purpose:** Reports PRs merged by anyone other than the Release Reviewer: reads progress/merge-audit.log (written by the gh wrapper) for t3:<thread> or other callers, and GitHub merged PRs by an App with no Release Reviewer 'merged' record; --notify sends each new finding once to the Release Reviewer.
- **When and why it runs:** Owner's 2026-12-08 pstack merge rule: only the Release Reviewer merges; runs every 10 minutes to catch self-merges.
- **Trigger:** cron line 167 '*/10 * * * *' active
- **Callers:** cron only; RULES.md:189; ~/.local/bin/gh merge_audit writes its input; tests/test_selfmerge_check.py (outside this group)
- **Reads / writes:** reads progress/merge-audit.log, progress/release-reviews.log, ~/.config/gh-router/repo-identity.tsv; writes progress/selfmerge-check.json (seen keys, capped 2000) and appends stdout to progress/selfmerge-check.log
- **T3 / GitHub touchpoints:** gh pr list (one per repo per run), openmausbot send, none of T3
- **Order and dependencies:** Consumes merge-audit.log lines from the gh wrapper and 'merged' lines from the Release Reviewer's release-reviews.log; a merge the reviewer made is only recognised if its log line or audit line exists first. Since-cutoff fixed at 2026-12-08T18:00Z.
- **Safety:** t3-selfmerge-check:149-151 a failed `openmausbot send` only prints to stderr, but :185 still adds the key to `seen`, so a send failure silently drops that finding forever. Current log holds two UNREVIEWED-MERGE findings with caller=other (nntunev2#3056 21:27Z, two-bot-next#3332 19:33Z) re-printed every 10 min (no new notify). It issues N `gh pr list` calls per run against the shared GitHub quota (one per repo in repo-identity.tsv).
- **Official t3 CLI / MCP / gh alternative:** GitHub branch rulesets / merge queue could enforce who merges; no T3 CLI/MCP equivalent

#### `test_stale_base.py`

- **Status:** LIVE. Follows stale_base.py, imported by the active t3-reconcile
- **Verdict:** keep. Tests a live gate.
- **Purpose:** Unit tests for stale_base.classify/fetch_freshness/gate_reason with fake api functions (7 tests).
- **When and why it runs:** Run when stale_base.py changes.
- **Trigger:** none
- **Callers:** none found (run by hand)
- **Reads / writes:** none (fake api)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `stale_base.py`

#### `test_t3_bypass_merge.py`

- **Status:** DEAD. Follows t3-bypass-merge (DEAD)
- **Verdict:** drop. Goes with its script.
- **Purpose:** Tests t3-bypass-merge against a file-backed fake gh (21 tests): waiver rules, refusals, restore-after-merge-failure.
- **When and why it runs:** Run when t3-bypass-merge changes.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** temp dirs, fake gh via GH_BIN; never real GitHub
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-bypass-merge`

#### `test_t3_owner_decisions.py`

- **Status:** UNSURE. Follows t3-owner-decisions (UNSURE)
- **Verdict:** keep (owner call). Stays while its script stays.
- **Purpose:** Tests t3-owner-decisions in a temp progress dir with fake send and probe (10 tests).
- **When and why it runs:** Run when t3-owner-decisions changes.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** temp dir via T3_OWNER_PROGRESS
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-owner-decisions`

#### `test_t3_owner_waits.py`

- **Status:** DEAD. Follows t3-owner-waits (DEAD)
- **Verdict:** drop. Goes with its script.
- **Purpose:** Tests t3-owner-waits classification and notify with fixture items (cases 8c-NNT, Facebook, PlanetScale, T3 secret card; 11 tests).
- **When and why it runs:** Run when t3-owner-waits changes.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** temp files via OWNER_WAITS_* env
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-owner-waits`

#### `test_t3_prereview_check.py`

- **Status:** LIVE. Follows t3-prereview-check (LIVE)
- **Verdict:** keep. Tests a live guard gate.
- **Purpose:** Unit tests for t3-prereview-check (13 tests) via SourceFileLoader and fake gh JSON env.
- **When and why it runs:** Run when t3-prereview-check changes.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** temp receipts via T3_PREREVIEW_RECEIPTS
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-prereview-check`

#### `test_t3_prod_lag.py`

- **Status:** UNSURE. Follows t3-prod-lag (UNSURE)
- **Verdict:** keep (owner call). Stays while its script stays.
- **Purpose:** Tests t3-prod-lag with T3_PROD_LAG_FAKE fixtures (10 tests): lag trip, wake ladder, queue row flips.
- **When and why it runs:** Run when t3-prod-lag changes.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** temp root via T3_PROD_LAG_ROOT
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-prod-lag`

#### `tests/test_pr_text_check.py`

- **Status:** LIVE. Follows pr-text-check (LIVE)
- **Verdict:** keep. Tests a script policy still requires.
- **Purpose:** Tests pr-text-check stdin handling, env isolation and exit codes (7 tests).
- **When and why it runs:** Run when pr-text-check changes.
- **Trigger:** none
- **Callers:** none found (pr-text-check docstring names it)
- **Reads / writes:** temp fake checkout
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `pr-text-check`

### CI routing and GitHub

#### `ci-blacksmith-guard`

- **Status:** DEAD. Cron off since BASICS2 2026-12-06; last log row progress/ci-blacksmith.log '2026-12-06T02:44Z used=14184/6000 ... unchanged' (already over the 6000 cap, so the variables should hold ubuntu-latest); 0 gh calls on 2026-12-08; T3-WORKING-MODEL §0 'Blacksmith: free monthly allowance only, never paid'.
- **Verdict:** drop. Switched off by the back-to-basics order and Blacksmith is already past its free cap; confirm the two org variables read ubuntu-latest before deleting.
- **Purpose:** Sets org Actions variables CI_BLACKSMITH_2VCPU/4VCPU to the Blacksmith runner label while this cycle's free Blacksmith minutes remain, else to ubuntu-latest, so new jobs fall back to GitHub runners at the cap. Never touches running jobs.
- **When and why it runs:** Every 2 min while Blacksmith routing was on (owner 2026-11-26: use Blacksmith free credits only, never paid).
- **Trigger:** cron line 30 '*/2' commented (#BASICS2-20261206); n8n 'CI backlog alert: wake Head of Engineering' inactive (name match only)
- **Callers:** none found (repo workflows read vars.CI_BLACKSMITH_* but nothing runs the script)
- **Reads / writes:** reads: blacksmith CLI usage, GitHub audit log + job data; writes progress/ci-blacksmith.json (ledger, 780 KB), ci-blacksmith.log, ci-blacksmith.cli-down; PATCHes org variables (line 218)
- **T3 / GitHub touchpoints:** gh api (org variables PATCH, audit-log read), Blacksmith CLI
- **Order and dependencies:** Was the only writer of the two org variables; both are read by repo workflows (e.g. t3-work/nntunev2-mirror-log/.github/workflows/gitleaks.yml:35). With the guard off the variables keep their last written value.
- **Safety:** ci-blacksmith-guard:218 sets org vars via PATCH; if re-enabled it would flip runner labels for every workflow reading them. UNVERIFIED: I did not read the live org variable values (would cost a GitHub call); if either still holds a blacksmith label and the free cycle is spent, jobs would bill.
- **Official t3 CLI / MCP / gh alternative:** none

#### `ci-concurrency-sample`

- **Status:** DEAD. Cron off since 2026-12-06; csv newest row 2026-12-06T02:30Z; 0 gh calls today; cron comment '(was */5, no reader of the csv)'.
- **Verdict:** drop. Pure measurement with no reader, switched off 2026-12-06.
- **Purpose:** Appends one CSV row per repo (running jobs, queued jobs, queued/pending runs, Boat jobs) plus a TOTAL row to progress/ci-concurrency.csv, to answer 'is it GitHub's limit?'.
- **When and why it runs:** Every 30 min (was every 5) as a measurement for the owner's runner-limit question.
- **Trigger:** cron line 29 '*/30' commented (#BASICS2-20261206); comment says 'no reader of the csv'
- **Callers:** test_ci_concurrency_sample.sh; mention only in NEW-PROJECT-CHECKLIST.md:11
- **Reads / writes:** reads: gh api runs/jobs for 11 repos (list includes kofra-mail, absent from the other scripts' repo lists); writes progress/ci-concurrency.csv (880 KB, last row 2026-12-06T02:30Z)
- **T3 / GitHub touchpoints:** gh api (many reads per tick), gh-app-token
- **Order and dependencies:** Producer only; the cron comment itself says nothing reads the CSV.
- **Safety:** none (read-only; but each tick makes ~100+ GitHub calls when on)
- **Official t3 CLI / MCP / gh alternative:** none

#### `ci-heavy-runner-switch`

- **Status:** LIVE. Cron line 28 active; progress/gh-calls/20261208.tsv shows 6071 calls by this script today, last 23:18:07Z; log changes 2026-12-07 03:03Z (->boat) and 03:36Z (->ubuntu-latest).
- **Verdict:** keep. Active queue-driven Boat overflow still referenced by the Boat overflow watcher.
- **Purpose:** Sets org variable CI_HEAVY_RUNNER to 'boat' while GitHub's queued runs across 12 repos reach 40 (back to ubuntu-latest at 10 or fewer) and Boat says it can start, so opted-in jobs overflow to Boat's runners.
- **When and why it runs:** Every 3 min: queue-driven Boat switch (owner 2026-12-05).
- **Trigger:** cron line 28 '*/3' active
- **Callers:** cron line 28; named in t3-boat-pr-overflow:59,590 and BOAT-COMPUTE-OFFLOAD.md:75
- **Reads / writes:** reads: org variable, queued counts, `boat limits --json`; writes org variable CI_HEAVY_RUNNER (gh variable set --org ... --visibility selected) and progress/ci-heavy-runner.log (only on change)
- **T3 / GitHub touchpoints:** gh variable set/get, Boat CLI
- **Order and dependencies:** Independent of private-runner-pool, which uses a per-repo variable of the same name that overrides this org one. Consumed by workflows that opt in via runs-on expressions.
- **Safety:** Writes an org-wide variable on every flip; ~13 GitHub calls per tick (6k/day) against the shared quota.
- **Official t3 CLI / MCP / gh alternative:** none

#### `ci-workflow-allowlist`

- **Status:** DEAD. Cron off since 2026-12-06; log newest 2026-12-06T02:33Z; 0 gh calls today. T3-WORKING-MODEL §17a is a stale rule: it tells agents the enforcer runs every 15 min, but the trigger is off.
- **Verdict:** drop. Trigger off by owner order; the working-model rule that cites it needs rewriting (owner call: re-enable it or delete §17a).
- **Purpose:** Disables any GitHub workflow that starts automatically but has no entry in ci-allowlist/<repo>.json naming the failure class it catches and its consumer; reports stale entries; tells the lead in the product log. Never cancels runs or blocks releases.
- **When and why it runs:** Every 15 min to stop new always-on workflows adding CI demand (HoE 2026-11-26).
- **Trigger:** cron line 32 '3,18,33,48' commented (#BASICS2-20261206)
- **Callers:** none found (T3-WORKING-MODEL.md §17a still says 'ci-workflow-allowlist (every 15 min) switches off any other')
- **Reads / writes:** reads: ci-allowlist/*.json (nntunev2, qerith, two-bot-codeql-control, two-bot-next, two-web-next), workflow YAML and required checks via API; writes progress/ci-allowlist.log, ci-allowlist.state.json, progress/<product>.log lines; PUT .../workflows/<id>/disable (line 153)
- **T3 / GitHub touchpoints:** gh api (workflow disable)
- **Order and dependencies:** Produces workflow disablement that no other tool undoes; the allowlist directory still lists qerith (retired).
- **Safety:** ci-workflow-allowlist:153 `gh api -X PUT .../actions/workflows/<id>/disable` would disable workflows on any repo if re-enabled; PRODUCT map still names qerith -> drive-and-other (retired).
- **Official t3 CLI / MCP / gh alternative:** none

#### `ci-workflow-guard`

- **Status:** UNSURE. Current rules cite it (RULES.md:42, working model §17) but I found no run: 0 gh calls, no log, no CI caller, last file edit 2026-11-27. Settle by grepping each repo's .github for 'ci-workflow-guard' or asking whether agents run it by hand.
- **Verdict:** keep (owner call). Harmless read-only validator that the rules still describe; decide later whether to wire it into repo CI.
- **Purpose:** Static checker for repo workflow files: requires a '# guards:' header, no 'edited' PR types, retarget-only predicate, per-event concurrency group isolation (rules 1-6); prints one finding per line, exit 1 on any.
- **When and why it runs:** Run on a workflow directory when writing or reviewing CI workflow changes; no scheduler runs it.
- **Trigger:** none
- **Callers:** none found in bin/, repo workflows under t3-work, cron, n8n or systemd; cited by name in mausbot-ops/team/RULES.md:42/65 and T3-WORKING-MODEL.md §17 ('ci-workflow-guard Rule 6')
- **Reads / writes:** reads workflow YAML under the path argument; writes nothing
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Standalone; no producer or consumer.
- **Safety:** none (local read-only)
- **Official t3 CLI / MCP / gh alternative:** none

#### `ci_sweep_guard.py`

- **Status:** LIVE. Imported by cron-run t3-ci-supersede-cancel (cron 25, cancels today) and t3-ci-release-priority (cron 107).
- **Verdict:** keep. Fail-closed cancel guard shared by all live cancellers.
- **Purpose:** Shared guard: protect_reason() says when a queued run must not be cancelled by a sweep, same_attempt() re-verifies the exact attempt before a cancel POST, preserve_required_pr_run() lists required native runs never touched.
- **When and why it runs:** Imported by every canceller so a re-run or restored attempt is never mistaken for old backlog.
- **Trigger:** none (library)
- **Callers:** t3-ci-supersede-cancel (live cron), t3-ci-release-priority (live cron), t3-ci-preempt-running (dead), t3-boat-pr-overflow (live cron line 34), tests/test_ci_sweep_guard.py
- **Reads / writes:** pure; reads/writes no files (os.path.exists on a marker only)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Must be present in bin/ with the cancellers' sys.path insert.
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none

#### `ci_uncancellable.py`

- **Status:** LIVE. Imported at t3-ci-release-priority:33 and t3-boat-pr-overflow:52 (both active cron).
- **Verdict:** keep. Small lib that stopped 368 refused cancels in ~10 h on 2026-12-05.
- **Purpose:** Remembers (repo, run, attempt) that GitHub refused to cancel (HTTP 409 'has not yet queued') for 25 h so no canceller retries it every tick.
- **When and why it runs:** Called before and after every cancel by release-priority and the Boat overflow watcher.
- **Trigger:** none (library)
- **Callers:** t3-ci-release-priority (live), t3-boat-pr-overflow (live), test_ci_uncancellable.py
- **Reads / writes:** reads/writes progress/ci-uncancellable.json (atomic tmp+replace; newest write 2026-12-06 02:50Z)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Shared state file read by two cron scripts that run under different locks.
- **Safety:** Read-modify-write of ci-uncancellable.json has no lock: two scripts marking at once can drop one entry (benign, re-learned on the next 409).
- **Official t3 CLI / MCP / gh alternative:** none

#### `codeql-control-dispatch`

- **Status:** LIVE. progress/two-bot-codeql-dispatch.log last rows 2026-12-08T23:02:33Z (pr 3374) and 23:10:07Z (pr 3375); 52 gh calls today. The common brief says no systemd unit calls bin/: the unit calls a /usr/local/sbin wrapper that calls this script.
- **Verdict:** keep. Active webhook-driven CodeQL route for TWO bot.
- **Purpose:** Dispatches TogetherWeOwn/two-bot-codeql-control scan.yml on main for one TWO bot PR head, after verifying the head sha is still current and open, using a short-lived App token limited to actions:write on that repo only (revoked on exit).
- **When and why it runs:** Per two-bot-next PR push: GitHub webhook -> n8n queue -> systemd path unit -> drain wrapper -> this script.
- **Trigger:** n8n 'TWO bot CodeQL: dispatch control scan on PR push (no AI)' active; systemd codeql-dispatch.path (active, waiting) -> codeql-dispatch.service -> /usr/local/sbin/codeql-dispatch-drain (--cmd default is this script)
- **Callers:** /usr/local/sbin/codeql-dispatch-drain:10; n8n workflow note names it
- **Reads / writes:** reads: ~/secure-drop/github-app.env + github-app.pem (secrets, not printed); appends progress/two-bot-codeql-dispatch.log; calls GitHub dispatch API
- **T3 / GitHub touchpoints:** gh api (PR read), GitHub App token mint + workflow_dispatch; n8n webhook upstream
- **Order and dependencies:** Upstream: n8n queues '<pr> <sha>'. Downstream: two-bot-codeql-control 'Trusted CodeQL' runs, which t3-ci-preempt-running (dead) reads via two-bot-codeql-dispatch.log.
- **Safety:** Mints a GitHub App token from the secret key in ~/secure-drop on each dispatch (lines 12-18); scope is narrowed and revoked via trap. Writes /tmp/ccd.$$ (temp).
- **Official t3 CLI / MCP / gh alternative:** none (GitHub's own code scanning does not take a control-repo dispatch)

#### `gh-app-token-checks`

- **Status:** DEAD. No caller anywhere; gh-calls shows 2 uses on 2026-12-04, 1 on 12-05, 0 on 12-06 to 12-08. progress/owner-p3/inventory.md marked it 'keep' on 2026-12-05.
- **Verdict:** drop. No consumer since 2026-12-05; the live CodeQL route is codeql-control-dispatch.
- **Purpose:** Mints a 1-hour togetherweown[bot] token limited to checks:write + metadata:read on two-bot-next only, as an interim credential for the external CodeQL canary publisher.
- **When and why it runs:** Meant for the T0 external CodeQL canary until a dedicated narrow App exists (HoE 2026-12-04).
- **Trigger:** none
- **Callers:** none found (only historical mentions in progress/gh-calls/20261204-05.tsv, progress/archive/two-bot-next.log.2026-12-05 and progress/owner-p3/inventory.md)
- **Reads / writes:** reads ~/secure-drop/github-app.env and github-app.pem (secrets, not printed); prints a token to stdout
- **T3 / GitHub touchpoints:** GitHub App token mint
- **Order and dependencies:** Standalone; no consumer found.
- **Safety:** Outputs a live checks:write token to stdout for any caller; no logging.
- **Official t3 CLI / MCP / gh alternative:** none

#### `gh-app-token-readonly`

- **Status:** LIVE. Live caller t3-boat-pr-overflow (cron every 2 min, state.json updated 2026-12-08 23:20Z); the script itself last appears in gh-calls on 2026-12-05, so use is occasional.
- **Verdict:** keep. Needed whenever the Boat watcher starts a sandbox.
- **Purpose:** Mints a 1-hour App token limited to metadata:read (optionally plus pull_requests:read) on one repo, using the per-project App's key when ~/.config/gh-router/repo-identity.tsv names one.
- **When and why it runs:** Called by the Boat overflow watcher to give Boat sandboxes a read-only github.token (and a host-side PR-size gate read).
- **Trigger:** none (called by cron-run t3-boat-pr-overflow line 34)
- **Callers:** t3-boat-pr-overflow:154,1567
- **Reads / writes:** reads secure-drop App env/pem (secrets, not printed) and ~/.config/gh-router/repo-identity.tsv; prints token
- **T3 / GitHub touchpoints:** GitHub App token mint
- **Order and dependencies:** Runs only when the Boat watcher launches a sandbox run.
- **Safety:** none (read-only scope)
- **Official t3 CLI / MCP / gh alternative:** none

#### `private-runner-pool`

- **Status:** LIVE. Cron 117 active; docker ps shows twoops-priv-* containers alive now; 140 gh calls today, last 23:10:03Z.
- **Verdict:** keep. Active free-runner pool; check that a repo still uses it before sizing it down.
- **Purpose:** Keeps 8 ephemeral self-hosted GitHub runner containers (label twoops-private, runner group 13) running on this server for opted-in private repos, minting a just-in-time config per container and pruning offline registrations.
- **When and why it runs:** Every minute so private-repo CI uses free server capacity instead of paid GitHub minutes (owner set the paid Actions budget to $0).
- **Trigger:** cron line 117 '* * * * *' active
- **Callers:** cron line 117; test_private_runner_pool.py; BOAT-COMPUTE-OFFLOAD.md:71
- **Reads / writes:** reads docker ps and runner-group listing; writes progress/private-runners.log (only on start/prune/error), starts docker containers, registers and DELETEs runners via org API; off switch progress/private-runners.off (absent)
- **T3 / GitHub touchpoints:** gh api (JIT config, runner DELETE), docker
- **Order and dependencies:** Independent of ci-heavy-runner-switch; a repo opts in with its own CI_HEAVY_RUNNER=twoops-private variable.
- **Safety:** Runs GitHub job code in docker on the shared server (3 CPU / 10 GB caps each, 8 containers); no host mounts or docker socket per docstring. Not checked: whether any repo currently opts in.
- **Official t3 CLI / MCP / gh alternative:** none

#### `rerun_policy.py`

- **Status:** LIVE. Imported by t3-reconcile (cron every 10 min), t3-rerun-run (used 2026-12-08 08:30Z) and t3-ci-release-priority.
- **Verdict:** keep. Shared policy for every re-run; 482 lines, tested in test_t3_rerun_run.py.
- **Purpose:** Shared re-run rules: never re-run green jobs (rerun_path), skip PR runs Boat already passed (boat_covered) or is running (boat_inflight), repeat-failure and cross-head flake memory, waiver ledger.
- **When and why it runs:** Imported by every re-run path so one policy applies.
- **Trigger:** none (library)
- **Callers:** t3-rerun-run, t3-ci-release-priority, t3-ci-preempt-running (dead), t3-reconcile:1521 (live cron), tests
- **Reads / writes:** reads progress/boat-overflow/covered.jsonl and state; writes progress/rerun-flake-memory.jsonl, rerun-waivers.jsonl, <product>.log (waiver lines); reads progress/OWNER-DECISIONS.md
- **T3 / GitHub touchpoints:** gh api (flake history reads)
- **Order and dependencies:** Reads files written by t3-boat-pr-overflow (covered.jsonl, inflight state).
- **Safety:** Fails open on GitHub errors in the flake check (re-run allowed); depends on Boat watcher files being fresh.
- **Official t3 CLI / MCP / gh alternative:** T3 ci_rerun MCP tool exists but does not apply this waste/flake policy

#### `staging-lane`

- **Status:** DEAD. Docs still advise it (team/checks/check_records.py:109,124,160 print 'book a lane with bin/staging-lane'), but nothing calls it. No trigger or caller; the only leases are two expired 'proof' leases of 2026-12-05; T3-WORKING-MODEL §2 step 8 replaces staging with label-triggered PR previews in converted repos (the old 8b staging gate stays only for unconverted repos).
- **Verdict:** drop. Staging lanes belong to the retired staging gate; keep only if an unconverted repo still books lanes.
- **Purpose:** Leases one of a project's parallel staging lanes (claim/release/renew/list) from staging-lanes/<project>.json and a lease file, under a file lock.
- **When and why it runs:** Optional booking for projects with a fixed staging pool (STAGING-LANES.md, 2026-12-04).
- **Trigger:** none
- **Callers:** none found as a caller (team/checks/check_records.py:109,124,160 only prints advice naming it)
- **Reads / writes:** reads/writes staging-lanes/<project>.json and <project>.leases.json (+ .lock); newest lease file write 2026-12-05 05:30Z (two-web-next 'staging-lanes-proof-a/b')
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Standalone.
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none

#### `t3-cancel-run`

- **Status:** LIVE. Current agent-guard rule routes raw cancels here; progress/cancel-run.log last write 2026-12-06 01:25Z (used, but not recently).
- **Verdict:** keep. Guarded cancel path the agent guard depends on.
- **Purpose:** The sanctioned manual way to cancel GitHub Actions runs: refuses pinned commits, default-branch runs with started jobs, and PR runs on the current head with passed jobs; logs to progress/cancel-run.log.
- **When and why it runs:** An agent that must cancel a run (the agent guard blocks raw `gh run cancel` / .../cancel and points here).
- **Trigger:** none (manual, agent-invoked)
- **Callers:** agent guard ~/.agents/guard/agent_guard.py:232,767; mausbot-ops/team/RULES.md; test_t3_cancel_run.py
- **Reads / writes:** reads run/jobs/PR via API and progress/ci-release-pins.txt; appends progress/cancel-run.log
- **T3 / GitHub touchpoints:** gh api POST .../cancel
- **Order and dependencies:** Reads ci-release-pins.txt (all lines expired 2026-12-05/06).
- **Safety:** t3-cancel-run:103 can cancel a QUEUED default-branch deploy run (the started-jobs refusal only covers runs with a job already begun); no pin protects it now that ci-release-pins.txt is all expired.
- **Official t3 CLI / MCP / gh alternative:** `gh run cancel` (blocked by agent guard); no T3 tool

#### `t3-ci-preempt-running`

- **Status:** DEAD. Date gate on line 116 is false since 2026-12-07 06:00Z (now 2026-12-08 23:16Z); 0 gh calls by it today; pending.json '[]' last written 2026-12-07 05:58; cron.err last TIMEOUT 2026-12-06 03:07Z. Also tied to retired per-project leads (writes their ledgers). File mode is 0644 (not executable) but cron uses python3.
- **Verdict:** drop. Launch deadline mechanism whose cron gate expired 2026-12-07 06:00Z; do not re-enable under the merge-deploys-production model.
- **Purpose:** Cancels RUNNING non-critical PR CI (and Trusted CodeQL dispatches) to free hosted runners when release/critical-path jobs wait over 7 min, then re-runs the victims once nothing is starving; writes lines to product ledgers when a re-run is refused.
- **When and why it runs:** Music-launch deadline mechanism (HoE 2026-12-05), gated while launch rows were open.
- **Trigger:** cron line 116 '*/2' active in crontab but date-gated '[ $(date -u +%Y%m%d%H) -lt 2026120706 ]', so it cannot run after 2026-12-07 06:00Z
- **Callers:** cron line 116 only (also named in t3-critical-renew and rerun_policy docstrings); test_t3_ci_preempt_running.py
- **Reads / writes:** reads critical-path file, t3-admit.caps.json, two-bot-codeql-dispatch.log; writes progress/ci-preempt.pending.json ('[]', 2026-12-07 05:58), progress/ci-release-priority.log (shared with release-priority), progress/<product>.log
- **T3 / GitHub touchpoints:** gh api (cancel, rerun)
- **Order and dependencies:** Needs t3-critical-renew --active (first half of the cron line) AND the date gate. Shares ci-release-priority.log with t3-ci-release-priority.
- **Safety:** t3-ci-preempt-running:385 cancels RUNNING PR runs for any starving 'staging\|release\|deploy\|production' run: if its date gate were removed, a push-to-main deploy-production waiting 7 min would start cancelling in-flight PR CI. tell_lead_unretriable (:240-258) writes ledgers of deleted leads.
- **Official t3 CLI / MCP / gh alternative:** none

#### `t3-ci-release-priority`

- **Status:** LIVE. Cron 107 active; 17,919 gh calls today, last 23:15:33Z; last real work (START line) 2026-12-07 03:35:36Z (15 START lines ever).
- **Verdict:** keep. Active priority tool; consider cutting its ~18k calls/day since it has been idle 45 h.
- **Purpose:** When a release (default-branch release/deploy run, merge-queue run, or critical-path PR) has queued 5+ min, cancels older still-fully-queued PR runs and re-runs them so they rejoin the back of GitHub's shared queue and the release goes first. Defers re-runs for runs Boat covers.
- **When and why it runs:** Every 5 min to keep production deploys and merge-queue groups from waiting behind PR CI backlog.
- **Trigger:** cron line 107 '*/5' active (timeout 290)
- **Callers:** cron line 107; six test files; named in t3-boat-pr-overflow
- **Reads / writes:** reads orgs/<org>/repos then queued runs per repo, progress/ci-critical-path.txt, boat covered.jsonl; writes progress/ci-release-priority.pending.json, ci-release-priority.log, ci-release-priority.cron.err
- **T3 / GitHub touchpoints:** gh api (cancel, force-cancel, rerun)
- **Order and dependencies:** Reads ci-critical-path.txt maintained by t3-critical-renew. Shares ci-release-priority.log with preempt. Runs concurrently (separate locks) with supersede-cancel and boat-overflow, which can cancel the same queued PR runs.
- **Safety:** t3-ci-release-priority:237 cancels then :367 re-runs queued PR runs (attempt counter rises; MAX_ATTEMPT 3). Cancel and re-run are not atomic: a tick killed by timeout leaves a run cancelled until the next tick (PENDING file covers it). Never cancels a push/dispatch/merge_group run (is_candidate requires PR events and HARD_DENY blocks deploy\|release\|prod names), so it does not cancel production deploys.
- **Official t3 CLI / MCP / gh alternative:** none

#### `t3-ci-supersede-cancel`

- **Status:** LIVE. Cron 25 active; 29,903 gh calls today, last 23:18:32Z; 9 cancels today (last 23:03:01Z nntunev2 pr-superseded-running force-cancel), 17 on 12-07.
- **Verdict:** keep. Highest-value canceller, active with recent real cancels.
- **Purpose:** Cancels pull_request runs that can no longer matter: queued advisory runs on superseded heads or closed PRs, duplicates, and (v8) queued or running PR runs whose PR head moved, after two snapshots agree and a live PR re-read confirms. Uses force-cancel for running ones.
- **When and why it runs:** Every 3 min to stop paying for CI on dead heads (owner order 2026-12-05).
- **Trigger:** cron line 25 '*/3' active (timeout 170)
- **Callers:** cron line 25; tests/test-t3-ci-supersede-cancel.sh; tests/test_ci_sweep_guard.py
- **Reads / writes:** reads open PRs, runs, required checks via API; writes progress/ci-supersede-cancel.log (1.2 MB)
- **T3 / GitHub touchpoints:** gh api (cancel, force-cancel)
- **Order and dependencies:** No lock shared with release-priority or boat-overflow; each re-reads the run attempt before POST. Imports ci_sweep_guard.
- **Safety:** t3-ci-supersede-cancel:374 force-cancels RUNNING PR runs (skips always() summary jobs) when the PR head moved. Acts only on event pull_request, HARD_DENY (deploy\|release\|promot\|prod\|backup\|migrat\|merge.?queue) blocked, with a final live PR head re-read, so it cannot touch push/dispatch/deploy runs. Can race release-priority on the same queued PR run; both re-check status first.
- **Official t3 CLI / MCP / gh alternative:** none (GitHub concurrency cancel-in-progress covers only same-group runs)

#### `t3-critical-renew`

- **Status:** LIVE. Cron 137 active; log shows renewals at 2026-12-08T23:15:01Z for rows two-bot-next:MUSIC-GOLIVE-2 (status 'blocked') and nntunev2:171-PROD-KEY (status 'active'). Launch-row semantics are stale: the 18:00Z music deadline passed 2026-12-05, but the open rows keep nntunev2 main, two-bot-next main and 'sonari *' critical.
- **Verdict:** keep. Still effective and cheap, but the owner should decide whether the music rows should still hold priority; lines for game-data-api rows (no queue row exists) are dead cruft.
- **Purpose:** Pushes the expiry of tagged lines in progress/ci-critical-path.txt out to now+2h while any tagged queue row (e.g. nntunev2:171-PROD-KEY, two-bot-next:MUSIC-GOLIVE-2) is open in progress/<product>.queue.md; --active exits 0 if any listed row is open.
- **When and why it runs:** Every 5 min so launch-critical PR branches keep release-priority treatment until the launch row closes.
- **Trigger:** cron line 137 '*/5' active; also the gate of date-dead cron line 116; commented line 140 (#BASICS2, one-shot 2026-12-07 04:00Z)
- **Callers:** cron line 137; cron 116 gate; test_t3_critical_renew.py; t3-housekeep:283 only whitelists its .bak-renew-last file
- **Reads / writes:** reads progress/<product>.queue.md rows; rewrites progress/ci-critical-path.txt atomically under its .lock (backup .bak-renew-last), appends progress/ci-critical-renew.log (816 KB, 5,690 lines)
- **T3 / GitHub touchpoints:** none (local files)
- **Order and dependencies:** Consumes queue.md written by the Engineering lead; produces ci-critical-path.txt read by t3-ci-release-priority, t3-ci-preempt-running and t3-boat-pr-overflow.
- **Safety:** Keeps whole-repo 'sonari *' and two main-branch lines marked critical: release-priority then treats all their queued runs older than 5 min as releases and excludes those branches from re-queue. Renew log has no rotation (~2.8k lines/day).
- **Official t3 CLI / MCP / gh alternative:** none

#### `t3-deploy-supersede`

- **Status:** LIVE. Cron 108 active; 10,080 gh calls today, last 23:15:19Z; last cancel 2026-12-07T03:35:06Z (nntunev2 staging deploy.yml); 6/214/14/14 cancels on 12-04/05/06/07; staging deploy.yml has since been removed per nntunev2.queue.md DESIGN-GOLIVE note ('deploy.yml removed, merge to main deploys prod').
- **Verdict:** keep. Safe for production deploys and still active, but mostly idle; reassess when staging workflows are gone from every repo.
- **Purpose:** Cancels older, fully waiting deploy runs: for staging/test-site/preview workflows on the default branch keeps only the newest; for any deploy workflow (production included) cancels only duplicate waiting runs of the same commit. Never touches dispatch/schedule/PR runs, started runs, or pinned commits.
- **When and why it runs:** Every 5 min to stop stale `queue: max` staging deploys piling up ahead of a release.
- **Trigger:** cron line 108 '*/5' active (timeout 600)
- **Callers:** cron line 108; test_t3_deploy_supersede.py; tests/test_t3_deploy_supersede.py
- **Reads / writes:** reads repos, queued/pending runs, jobs, progress/ci-release-pins.txt; writes progress/deploy-supersede.log (only on cancel/error)
- **T3 / GitHub touchpoints:** gh api (cancel)
- **Order and dependencies:** Reads ci-release-pins.txt (every pin expired by 2026-12-06 00:00Z).
- **Safety:** t3-deploy-supersede:161 cancels production deploys ONLY when two waiting runs of the same workflow share one head sha (select(): different-commit production deploys are kept, see tests/test_t3_deploy_supersede.py 'production different commits kept'); push/workflow_dispatch redeploys are untouched (AUTO_EVENTS = push, workflow_run only). Under the new model GitHub itself replaces a pending run in a cancel-in-progress:false group, so this is a near no-op.
- **Official t3 CLI / MCP / gh alternative:** none

#### `t3-github-app-identity`

- **Status:** LIVE. Cron 19 active; log newest 0.7 h ago; gh-calls shows T3 launching `auth token --user togetherweown[bot]` at 2026-12-08T00:00:01Z.
- **Verdict:** keep. Live; T3's PR watching depends on it.
- **Purpose:** Every 5 min mints installation tokens from the org GitHub Apps (task-threads App if present, else the shared, ci-routing and standards-refresh Apps), picks the one with most GraphQL/core headroom, and stores it as the gh account togetherweown[bot] in ~/.config/gh/hosts.yml, which T3 reads for its PR tools and watches.
- **When and why it runs:** Cron every 5 min; keeps T3's single GitHub sign-in on an App with quota left (GH-QUOTA, 2026-12-05).
- **Trigger:** cron line 19 '*/5' active
- **Callers:** cron line 19; test_t3_github_app_identity.py
- **Reads / writes:** reads ~/.config/gh/hosts.yml, GitHub rate_limit; writes hosts.yml (mkstemp + os.replace, mode 0600) and progress/t3-github-app-identity.log
- **T3 / GitHub touchpoints:** gh hosts.yml (T3 reads it via `gh auth token --user togetherweown[bot]`), GitHub API rate_limit
- **Order and dependencies:** Upstream: ~/.local/bin/gh-app-token. Downstream: T3's PR tools and watch_pull_request token.
- **Safety:** t3-github-app-identity:84 on any mint failure removes the bot account (`users.pop(BOT)`), so T3 silently falls back to the maintainer's personal gh account for PR tools until the next successful tick. :89-102 rewrites hosts.yml, a file other gh users read.
- **Official t3 CLI / MCP / gh alternative:** none (T3 has no GitHub-App rotation of its own)

#### `t3-github-quota`

- **Status:** LIVE. Live caller t3-reconcile (cron lines 38, 39, 43, every 2-10 min) calls it at :1551.
- **Verdict:** keep. Small live dependency of reconcile.
- **Purpose:** Prints T3's own GitHub rate-limit buckets by reading the latest github.ratelimit headers in T3's server trace logs; exit 0 if all buckets are at or above --min percent, 1 if low, 2 if no recent reading.
- **When and why it runs:** Called by t3-reconcile before resuming GitHub-blocked threads (working model §4a.12a(4)).
- **Trigger:** none (called by cron-run t3-reconcile)
- **Callers:** t3-reconcile:1551; phrase-only mention in t3-invented-gate-guard:77
- **Reads / writes:** reads ~/.t3/userdata/logs/server.trace.ndjson*; caches ~/.cache/t3-github-quota.json
- **T3 / GitHub touchpoints:** reads T3 server trace logs (internal log files, not the database)
- **Order and dependencies:** Reads T3 trace logs; independent of other scripts.
- **Safety:** Depends on undocumented trace attribute names github.ratelimit.* and the log path; a T3 upgrade can silently return exit 2 (treated as plenty left).
- **Official t3 CLI / MCP / gh alternative:** none (T3 exposes no quota command)

#### `t3-mergegroup-orphan-cancel`

- **Status:** LIVE. Cron 119 active; 28,020 gh calls today (second-largest user), last 23:18:27Z; last CANCEL 2026-12-06T04:21:12Z (134 on 12-05, 51 on 12-06, 0 since).
- **Verdict:** keep. Active and safe, but idle for 2.8 days and call-heavy; check whether merge queues still exist before dropping.
- **Purpose:** Cancels non-finished merge_group runs whose gh-readonly-queue branch now returns HTTP 404 (dead merge-queue groups) across 12 repos; any other answer leaves the run alone.
- **When and why it runs:** Every 3 min to free runners held by orphaned merge-queue runs (two-web-next, 2026-12-05).
- **Trigger:** cron line 119 '*/3' active (timeout 170)
- **Callers:** cron line 119; test_t3_mergegroup_orphan_cancel.py
- **Reads / writes:** reads merge_group runs and refs via API; writes progress/mergegroup-orphan-cancel.log and .err
- **T3 / GitHub touchpoints:** gh api (cancel)
- **Order and dependencies:** Complements release-priority (which promotes live merge_group runs and never cancels them). No shared lock.
- **Safety:** t3-mergegroup-orphan-cancel:93 cancels only merge_group runs with a confirmed 404 queue ref, so it cannot hit push/deploy/PR runs; but it polls 5 statuses x 12 repos each tick for nothing. UNSURE whether any repo still uses a merge queue.
- **Official t3 CLI / MCP / gh alternative:** none

#### `t3-rerun-run`

- **Status:** LIVE. Agent guard rule; 4 RERUN lines in progress/rerun-run.log on 2026-12-07/08, latest 2026-12-08T08:30:37Z; 15 gh calls on 12-08.
- **Verdict:** keep. Guarded re-run path the agent guard depends on.
- **Purpose:** The sanctioned manual way to re-run a GitHub Actions run: re-runs only failed/cancelled jobs, and refuses live runs, all-green runs, superseded PR heads, Boat-covered heads, repeat flakes, and cross-head known flakes (one owner-approved waiver per flake per 24 h).
- **When and why it runs:** An agent that needs a failed CI job re-run (the agent guard blocks raw `gh run rerun` and points here).
- **Trigger:** none (manual, agent-invoked)
- **Callers:** agent guard ~/.agents/guard/agent_guard.py:71,240,769; mausbot-ops/team/RULES.md; t3-cancel-run docstring; tests
- **Reads / writes:** reads run, jobs, attempts, PR head via API, boat state, flake memory; writes progress/rerun-run.log, rerun-flake-memory.jsonl, rerun-waivers.jsonl, <product>.log (waiver lines)
- **T3 / GitHub touchpoints:** gh api POST .../rerun-failed-jobs, .../rerun, jobs/<id>/rerun
- **Order and dependencies:** Uses rerun_policy.py; reads boat covered.jsonl from t3-boat-pr-overflow.
- **Safety:** Waiver ledger and flake memory are plain files with only rerun_policy's own fcntl locking.
- **Official t3 CLI / MCP / gh alternative:** t3 ci_rerun MCP tool (no waste/flake policy)

#### `test_ci_concurrency_sample.sh`

- **Status:** DEAD. Follows ci-concurrency-sample (cron off 2026-12-06, no reader).
- **Verdict:** drop. Drops with its script.
- **Purpose:** One regression test: ci-concurrency-sample must not crash on a GitHub error reply (the '{: syntax error' mistake of 2026-12-05); stubs gh.
- **When and why it runs:** Run by hand before changing ci-concurrency-sample; no scheduler runs it.
- **Trigger:** none
- **Callers:** none found (run by hand)
- **Reads / writes:** none (synthetic fixtures)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `ci-concurrency-sample`

#### `test_ci_uncancellable.py`

- **Status:** LIVE. Follows live lib ci_uncancellable.py.
- **Verdict:** keep. Keep with the lib.
- **Purpose:** 3 tests for the 409 hold: held/refused/mark, key per attempt, expiry.
- **When and why it runs:** Run by hand before changing ci_uncancellable.py; no scheduler runs it.
- **Trigger:** none
- **Callers:** none found (run by hand)
- **Reads / writes:** none (synthetic fixtures)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `ci_uncancellable.py`

#### `test_git_lazyfetch_guard.sh`

- **Status:** LIVE. t3-git-shallow-check is run by n8n 'T3 repos: heal shallow git clones every 15 min' (active). Does not test any g3-ci script.
- **Verdict:** keep. Keep with t3-git-shallow-check; the group that owns that script should confirm.
- **Purpose:** Tests t3-git-shallow-check (flags and heals shallow clones, none in t3-work) and that a bounded blob:none clone of the real nntunev2 does not run away (uses sudo systemd-run scope and clones ~/t3-work/nntunev2).
- **When and why it runs:** Run by hand before changing t3-git-shallow-check (not in this group); no scheduler runs it.
- **Trigger:** none
- **Callers:** none found (run by hand)
- **Reads / writes:** none (synthetic fixtures)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-git-shallow-check (not in this group)`

#### `test_private_runner_pool.py`

- **Status:** LIVE. Follows live private-runner-pool (cron 117).
- **Verdict:** keep. Keep with the script.
- **Purpose:** 4 tests: top-up count, full pool, off switch, group 13 + label twoops-private.
- **When and why it runs:** Run by hand before changing private-runner-pool; no scheduler runs it.
- **Trigger:** none
- **Callers:** none found (run by hand)
- **Reads / writes:** none (synthetic fixtures)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `private-runner-pool`

#### `test_t3_cancel_run.py`

- **Status:** LIVE. Follows t3-cancel-run (agent guard rule).
- **Verdict:** keep. Keep with the script.
- **Purpose:** 7 tests for refuse_reason: pins, started default-branch runs, current-head PR runs with passed jobs.
- **When and why it runs:** Run by hand before changing t3-cancel-run; no scheduler runs it.
- **Trigger:** none
- **Callers:** none found (run by hand)
- **Reads / writes:** none (synthetic fixtures)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-cancel-run`

#### `test_t3_ci_preempt_running.py`

- **Status:** DEAD. Follows t3-ci-preempt-running (cron date gate expired 2026-12-07 06:00Z).
- **Verdict:** drop. Drops with its script.
- **Purpose:** 17 tests for starving jobs, targets, victim selection, drain/re-run caps and ledger lines of preempt.
- **When and why it runs:** Run by hand before changing t3-ci-preempt-running; no scheduler runs it.
- **Trigger:** none
- **Callers:** none found (run by hand)
- **Reads / writes:** none (synthetic fixtures)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-ci-preempt-running`

#### `test_t3_ci_release_priority_budget.py`

- **Status:** LIVE. Follows t3-ci-release-priority (cron 107).
- **Verdict:** keep. Keep with the script.
- **Purpose:** 3 tests for the v2i per-tick wall-clock budget.
- **When and why it runs:** Run by hand before changing t3-ci-release-priority; no scheduler runs it.
- **Trigger:** none
- **Callers:** none found (run by hand)
- **Reads / writes:** none (synthetic fixtures)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-ci-release-priority`

#### `test_t3_ci_release_priority_livehead.py`

- **Status:** LIVE. Follows t3-ci-release-priority (cron 107).
- **Verdict:** keep. Keep with the script.
- **Purpose:** 10 tests that deferred re-runs target a PR's live head and skip Boat-covered/inflight.
- **When and why it runs:** Run by hand before changing t3-ci-release-priority; no scheduler runs it.
- **Trigger:** none
- **Callers:** none found (run by hand)
- **Reads / writes:** none (synthetic fixtures)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-ci-release-priority`

#### `test_t3_ci_release_priority_mergegroup.py`

- **Status:** LIVE. Follows t3-ci-release-priority (cron 107).
- **Verdict:** keep. Keep with the script.
- **Purpose:** 3 tests that live merge-queue runs count as releases and are never cancelled.
- **When and why it runs:** Run by hand before changing t3-ci-release-priority; no scheduler runs it.
- **Trigger:** none
- **Callers:** none found (run by hand)
- **Reads / writes:** none (synthetic fixtures)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-ci-release-priority`

#### `test_t3_ci_release_priority_stagewait.py`

- **Status:** LIVE. Follows t3-ci-release-priority (cron 107).
- **Verdict:** keep. Keep with the script.
- **Purpose:** 3 tests that a release's current stage wait sets the cutoff.
- **When and why it runs:** Run by hand before changing t3-ci-release-priority; no scheduler runs it.
- **Trigger:** none
- **Callers:** none found (run by hand)
- **Reads / writes:** none (synthetic fixtures)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-ci-release-priority`

#### `test_t3_ci_release_priority_stranded.py`

- **Status:** LIVE. Follows t3-ci-release-priority (cron 107).
- **Verdict:** keep. Keep with the script.
- **Purpose:** 7 tests for finishing stranded preemptions.
- **When and why it runs:** Run by hand before changing t3-ci-release-priority; no scheduler runs it.
- **Trigger:** none
- **Callers:** none found (run by hand)
- **Reads / writes:** none (synthetic fixtures)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-ci-release-priority`

#### `test_t3_critical_renew.py`

- **Status:** LIVE. Follows t3-critical-renew (cron 137).
- **Verdict:** keep. Keep with the script.
- **Purpose:** 7 tests for renew and --active against temp queue files.
- **When and why it runs:** Run by hand before changing t3-critical-renew; no scheduler runs it.
- **Trigger:** none
- **Callers:** none found (run by hand)
- **Reads / writes:** none (synthetic fixtures)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-critical-renew`

#### `test_t3_deploy_supersede.py`

- **Status:** LIVE. Follows t3-deploy-supersede (cron 108).
- **Verdict:** keep. Keep with the script.
- **Purpose:** 4 tests of jobs_started (finished non-gate deploy jobs count as started).
- **When and why it runs:** Run by hand before changing t3-deploy-supersede; no scheduler runs it.
- **Trigger:** none
- **Callers:** none found (run by hand)
- **Reads / writes:** none (synthetic fixtures)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-deploy-supersede`

#### `test_t3_github_app_identity.py`

- **Status:** LIVE. Follows t3-github-app-identity (cron 19).
- **Verdict:** keep. Keep with the script.
- **Purpose:** 5 tests of the headroom-based token choice.
- **When and why it runs:** Run by hand before changing t3-github-app-identity; no scheduler runs it.
- **Trigger:** none
- **Callers:** none found (run by hand)
- **Reads / writes:** none (synthetic fixtures)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-github-app-identity`

#### `test_t3_mergegroup_orphan_cancel.py`

- **Status:** LIVE. Follows t3-mergegroup-orphan-cancel (cron 119).
- **Verdict:** keep. Keep with the script.
- **Purpose:** 3 tests that only 404 queue refs are picked for cancel.
- **When and why it runs:** Run by hand before changing t3-mergegroup-orphan-cancel; no scheduler runs it.
- **Trigger:** none
- **Callers:** none found (run by hand)
- **Reads / writes:** none (synthetic fixtures)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-mergegroup-orphan-cancel`

#### `test_t3_rerun_run.py`

- **Status:** LIVE. Follows t3-rerun-run (agent guard rule) and rerun_policy (imported by t3-reconcile).
- **Verdict:** keep. Largest test here; keep with the scripts.
- **Purpose:** 34 tests for decide(), repeat/known-flake memory, waiver ledger and rerun_policy.
- **When and why it runs:** Run by hand before changing t3-rerun-run and rerun_policy.py; no scheduler runs it.
- **Trigger:** none
- **Callers:** none found (run by hand)
- **Reads / writes:** none (synthetic fixtures)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-rerun-run and rerun_policy.py`

#### `tests/test-t3-ci-supersede-cancel.sh`

- **Status:** LIVE. Follows t3-ci-supersede-cancel (cron 25).
- **Verdict:** keep. Keep with the script.
- **Purpose:** 50 synthetic fixture cases (--fixture) for supersede-cancel v2-v8 selection, e.g. the #2086 stale-snapshot mistake.
- **When and why it runs:** Run by hand before changing t3-ci-supersede-cancel; no scheduler runs it.
- **Trigger:** none
- **Callers:** none found (run by hand)
- **Reads / writes:** none (synthetic fixtures)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-ci-supersede-cancel`

#### `tests/test_ci_release_priority.py`

- **Status:** LIVE. Follows t3-ci-release-priority (cron 107).
- **Verdict:** keep. Keep with the script.
- **Purpose:** 10 selection tests for release-priority (releases first, HARD_DENY, merge_group never touched, critical lines).
- **When and why it runs:** Run by hand before changing t3-ci-release-priority; no scheduler runs it.
- **Trigger:** none
- **Callers:** none found (run by hand)
- **Reads / writes:** none (synthetic fixtures)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-ci-release-priority`

#### `tests/test_ci_sweep_guard.py`

- **Status:** LIVE. Follows live lib ci_sweep_guard.py.
- **Verdict:** keep. Keep with the lib.
- **Purpose:** About 54 assertions replaying the 2026-11-26 queue-clear-owner-0243 sequence through protect_reason/same_attempt.
- **When and why it runs:** Run by hand before changing ci_sweep_guard.py; no scheduler runs it.
- **Trigger:** none
- **Callers:** none found (run by hand)
- **Reads / writes:** none (synthetic fixtures)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `ci_sweep_guard.py`

#### `tests/test_t3_deploy_supersede.py`

- **Status:** LIVE. Follows t3-deploy-supersede (cron 108); complements the top-level test_t3_deploy_supersede.py (different functions, not a duplicate).
- **Verdict:** keep. Keep with the script.
- **Purpose:** 6 select() tests: staging newest wins, pins kept, started/dispatch/waiting untouched, same-sha production duplicates collapse, different-commit production kept.
- **When and why it runs:** Run by hand before changing t3-deploy-supersede; no scheduler runs it.
- **Trigger:** none
- **Callers:** none found (run by hand)
- **Reads / writes:** none (synthetic fixtures)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-deploy-supersede`

### Boat, Blacksmith and build

#### `boat_pool.py`

- **Status:** LIVE. cron line 110 active; sweep.log newest 0.1 h ago ('{"deleted": [], "ci_stopped": []}'); pool.jsonl last write 2026-12-08T22:19Z (offload run box bx_c9q6g6zy); imported by two LIVE scripts; RULES.md rows 143/177 describe it.
- **Verdict:** keep. Core of the Boat cost control; sweep is the only thing that stops idle billing; has a 32-test suite.
- **Purpose:** Warm Boat box pool: leases an idle box of the right size per repo/kind (flock per box name), starts a new box only when all are busy, trims surplus on release, and `sweep` deletes stopped and surplus free pool boxes and stops finished Boat-native CI boxes.
- **When and why it runs:** Imported by t3-boat-pr-overflow and t3-boat-offload on every Boat job; its `sweep` CLI runs from cron every 5 min so idle boxes stop billing.
- **Trigger:** cron line 110 '*/5' active (flock /tmp/boat-pool-sweep.lock, timeout 280, python3 -I boat_pool.py sweep)
- **Callers:** t3-boat-pr-overflow:51 import boat_pool; t3-boat-offload:37 import boat_pool; tests test_boat_pool.py, test_boat_stale_stop.py
- **Reads / writes:** reads/writes progress/boat-pool/{pool.jsonl,locks/*.lock,queued-demand.json,sweep.log}; reads progress/boat-overflow/limits-cache.json and ci-critical-path via t3-boat-pr-overflow; runs `~/.local/bin/boat list/new/exec/push/extend/delete/stop`; `gh api repos/*/actions/jobs/<id>` read
- **T3 / GitHub touchpoints:** Boat; gh api (read)
- **Order and dependencies:** Producer: t3-boat-pr-overflow tick writes queued-demand.json (write_queued_demand, pr-overflow:2773) which the sweep reads. Per-box fcntl lock in progress/boat-pool/locks is shared by lessees and sweep.
- **Safety:** Sweep deletes only names matching ^pool-<pool>-<size>-<8hex>$ and only after taking that box's flock (boat_pool.py:389-420), so it cannot delete a leased box. lease_new takes the name lock BEFORE `boat new` (boat_pool.py:553-557), closing the create-then-lease race. stop_ci_leftovers (boat_pool.py:601) STOPS (not deletes) Boat-native CI boxes (labels ci=github) whose GitHub job is completed; separate namespace from pool- boxes. No T3 DB/RPC.
- **Official t3 CLI / MCP / gh alternative:** none (Boat is not covered by t3 CLI / T3 MCP / gh)

#### `boat_workflow_exec.py`

- **Status:** LIVE. Only code path that produces Boat verdicts; pr-overflow cron line 34 active and cron.log/overflow.log updated 2026-12-08T23:17Z; RULES.md rows 145/147/151 name it.
- **Verdict:** keep. Heart of the Boat overflow; needs its large parity suite and a faithful port of the semantics.
- **Purpose:** In-sandbox deterministic GitHub Actions workflow DAG executor: runs a repo's workflow YAML (jobs, matrices, services, reusable workflows, many actions) inside one Boat box after a mandatory base-pinned gitleaks scan and prints a JSON verdict between markers. It reimplements Actions semantics; it does not run on this server.
- **When and why it runs:** t3-boat-pr-overflow copies it into a bundle with task.json, pushes it to a leased Boat box and runs `python3 boat_workflow_exec.py task.json` (pr-overflow:2339, 2402). Never run by hand; tests import it.
- **Trigger:** none (no cron/n8n; runs inside Boat boxes started by t3-boat-pr-overflow, whose cron line 34 is active)
- **Callers:** t3-boat-pr-overflow:158 EXEC_SCRIPT and :2339/:2402; tests test_boat_*.py, test_t3_boat_*.py; boat_pool.py RESET_SCRIPT mentions it by pkill pattern only
- **Reads / writes:** reads task.json in box cwd; clones repo mirror and workflow YAML inside the box; writes only inside the box; stdout markers ===BOAT_OVERFLOW_RESULT_BEGIN/END===. Header says --no-env, zero write tokens.
- **T3 / GitHub touchpoints:** Boat (runs in box); gh shim inside box (install_gh_shim); github.com clone/download of gitleaks
- **Order and dependencies:** Consumed by t3-boat-pr-overflow _post_results which turns wres.ok/passed into GitHub check-runs (see safety). RESET_SCRIPT in boat_pool.py pkills it between jobs.
- **Safety:** SAFETY (green without GitHub): its `passed` list for required checks is what t3-boat-pr-overflow posts as success check-runs under the exact required names (boat_workflow_exec.py:3418-3447 -> pr-overflow:2560 post_check_run). A required check counts as passed if its job succeeded, or the job skipped by its own `if:` with no failed/excluded dependency (:3428-3432). Fail-closed pieces: needs on excluded deploy-type jobs => failed (:3423-3426, deny list at :1346-1358, push/merge_group only, PR runs unchanged); `only_jobs` diagnostic runs never pass (:3436-3437); gitleaks scan must pass (:3460). Residual risk: it is a reimplementation of Actions, so any semantic gap (an unsupported-but-ignored construct) could pass a head GitHub would fail; mitigated by 150+ parity tests and 'unsupported external action => fail'. Same PR workflow file runs on GitHub, so a trusted author editing ci.yml is equally able to weaken it either way.
- **Official t3 CLI / MCP / gh alternative:** none (GitHub's own runner is the official path; this is the Boat-side replacement)

#### `check-no-velmora-build-deps`

- **Status:** DEAD. No trigger, no caller; only a doc mention in the Velmora ops README (ops/velmora/README.md:12); file mtime 2026-11-29 22:53; the move it verifies finished that day (crontab line 1 comment). velmora-build dir still exists but nothing checks it.
- **Verdict:** drop. Completed one-shot migration check with no caller; keep file as a record only if the owner wants the history.
- **Purpose:** One-shot 2026-11-29 migration check: fails if cron, user systemd units, or the Velmora ops scripts still reference the old ~/velmora-build directory.
- **When and why it runs:** Run once after the Velmora ops move on 2026-11-29 to prove nothing scheduled depended on the old path; no reason to run it now.
- **Trigger:** none
- **Callers:** none found (refs.json: no bin callers, no refs; not in RULES.md, T3-WORKING-MODEL.md or brief-footer)
- **Reads / writes:** reads crontab -l, ~/.config/systemd/user/*.service\|*.timer, mausbot-ops/ops/velmora/** scripts; writes nothing
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none (self-contained)
- **Safety:** none (read-only; has no side effects)
- **Official t3 CLI / MCP / gh alternative:** none

#### `check-shared-cargo-bin`

- **Status:** DEAD. Only trigger (line 49) switched off by BASICS2 on 2026-12-06 (ROLLBACK.md line 19: '...cargo-bin guard'); no live caller; last log entry 2026-12-05T18:05Z; today ~/.cargo/bin/worker-build and worker-codegen are byte-identical to the shim (cmp ok), so nothing has broken since. DEAD-candidate: the rule it enforces (RULES.md row 72, T3-WORKING-MODEL 12b.c) is still current.
- **Verdict:** keep. DEAD-candidate only because cron is off; it guards a live shim that was overwritten 3 times in 7 days, so the owner should decide re-enable vs accept the risk (nothing today catches an overwrite).
- **Purpose:** Guard that no lane has overwritten the shared cargo bin: both cargo homes must default `cargo install` to ~/.cargo-tools/stray, and ~/.cargo/bin/worker-build and worker-codegen must be byte-identical to worker-build-shim. With --fix it restores the config line and the shim, logs it, exits 1 if anything was wrong.
- **When and why it runs:** Ran every 5 min since 2026-11-29 because lanes kept running `cargo install --root ~/.cargo` and flipping worker-build between 0.8.7 and 0.9.0 (log shows repairs 2026-12-02, 12-04, 12-05).
- **Trigger:** cron line 49 '*/5' commented (#BASICS2-20261206)
- **Callers:** test-check-shared-cargo-bin (test only); RULES.md row 72 still says 'cron */5' (stale); not in T3-WORKING-MODEL.md text
- **Reads / writes:** reads ~/.cargo/config.toml, /opt/cargo/config.toml, ~/.cargo/bin/worker-{build,codegen}, bin/worker-build-shim; writes those back with --fix; appends progress/shared-cargo-bin.log (.err empty)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Producer/consumer: guards the file that worker-build-shim is installed as. Must run after any lane cargo install, i.e. periodically; with cron off nothing restores the shim.
- **Safety:** --fix writes ~/.cargo/config.toml and ~/.cargo/bin/* under a */5 cron; no T3 contact. Low risk.
- **Official t3 CLI / MCP / gh alternative:** none

#### `ps-two-bot-lanes-control`

- **Status:** DEAD. Active cron, but it cannot succeed: .out has 1192 identical lines 'ERROR:  must be able to SET ROLE "two_bot_row_control"' (+1 'owner login written'), about one per 5-min run since 2026-12-04; planetscale-two-bot-ts-lanes-control.url does not exist; `gh api .../environments/row-staging-control/secrets` lists only ROW_CLOUDFLARE_ACCOUNT_ID, ROW_CLOUDFLARE_API_TOKEN, WORKERS_DEV_SUBDOMAIN (no ROW_DB_CONTROL_URL). Written by the Operator (retired 2026-12-08). Pending owner decision on the two-bot staging-lanes work it serves.
- **Verdict:** drop. Stuck failing one-shot tied to the retired Operator; remove the cron line when the owner confirms, and finish the setup by hand if the two-bot staging-lanes row-control DB is still wanted.
- **Purpose:** STUCK one-shot (Operator, 2026-12-04, TWO bot staging-lanes): on the PlanetScale branch two-production/ts-two-bot-lanes it creates login role + database two_bot_row_control, writes its URL to secure-drop and sets GitHub env row-staging-control secret ROW_DB_CONTROL_URL plus vars ROW_DB_HOST/ROW_DB_BRANCH on TogetherWeOwn/two-bot-next. It is meant to delete its own cron line when done.
- **When and why it runs:** Cron retries it every 5 min until the branch is ready and the setup completes; it never completed.
- **Trigger:** cron line 105 '*/5' active
- **Callers:** cron only (line 105); no bin caller; no mention in RULES.md, T3-WORKING-MODEL.md, bot skills or docs
- **Reads / writes:** reads secure-drop/planetscale-api.env and planetscale-two-bot-ts-lanes-{owner,control}.url; writes owner.url (written once 2026-12-04T20:00Z), control.url (never written); PlanetScale API + psql; gh secret/variable set; edits crontab on success; appends progress/ps-two-bot-lanes-control.out (65 KB)
- **T3 / GitHub touchpoints:** PlanetScale API; psql to PlanetScale; gh api / gh secret set / gh variable set (TogetherWeOwn/two-bot-next)
- **Order and dependencies:** No ordering dependency. Gate: owner.url + ts-two-bot-lanes branch ready. Its self-removal never fires.
- **Safety:** ps-two-bot-lanes-control:40 `ALTER ROLE two_bot_row_control LOGIN CREATEDB PASSWORD %L` runs on EVERY attempt before the failing CREATE DATABASE, so the role password is rotated to a never-stored value every 5 min (line 41 CREATE DATABASE ... OWNER is the failing statement). Hits the PlanetScale API and psql every 5 min for 4 days. Holds an owner-level DB URL in secure-drop (0600). No T3 contact.
- **Official t3 CLI / MCP / gh alternative:** none (PlanetScale/GitHub env setup)

#### `rustc-hostcap`

- **Status:** LIVE. ~/.cargo/config.toml:4 points every cargo build at it; /tmp/rustc-hostcap/slot.0 mtime 2026-12-08T22:01Z; RULES.md row 167/173 are current; 58 transcripts mention it in 72 h.
- **Verdict:** keep. Live host load protection; small and simple, trivially portable (N flock slots, blocking wait, bypass probes).
- **Purpose:** Host-wide cap on concurrent Rust compiles: used as cargo's rustc-wrapper, each real compile takes one of N (default 14, RUSTC_HOSTCAP) flock slots in /tmp/rustc-hostcap, waits on one slot with a blocking `flock -w` instead of polling, then runs sccache. Probes (-vV, --version, --crate-name ___) skip the cap.
- **When and why it runs:** Every cargo build on this host (lane pre-push hooks, clippy, tests, T3 agent builds) goes through it; keeps 120+ rustc from overloading the 32-core box and starving t3-admit.
- **Trigger:** none (not cron/n8n); wired as build.rustc-wrapper in ~/.cargo/config.toml:4 (always on)
- **Callers:** ~/.cargo/config.toml:4 `rustc-wrapper = "$T3_HANDOFF/bin/rustc-hostcap"`; test-rustc-hostcap; RULES.md rows 167, 173; /opt/cargo/config.toml:2 still points at /usr/bin/sccache directly (bypasses the cap)
- **Reads / writes:** creates /tmp/rustc-hostcap/slot.N lock files (newest write today 22:01Z); runs /usr/bin/sccache; no other state
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Wraps every rustc; sccache must exist at /usr/bin/sccache. No cross-script ordering.
- **Safety:** Single point of failure: if this file is moved/removed or loses +x, every cargo build on the host fails. A stuck holder can queue every compile up to the whole box. Builds under /opt/cargo use sccache directly and bypass the cap (/opt/cargo/config.toml:2). No T3 contact.
- **Official t3 CLI / MCP / gh alternative:** none

#### `t3-boat-offload`

- **Status:** LIVE. cron line 35 active, boat-offload-sweep.log 0.2 h old ('swept': []); boat-offload.log shows RUN_START/RUN_END 2026-12-08T22:15-22:19Z (two-bot-rebase-check5); named in T3-WORKING-MODEL.md §12.
- **Verdict:** keep. Live agent-facing entry to Boat compute with its own sweep; small enough to port.
- **Purpose:** Guarded Boat compute-offload helper for T3 task threads and bots: `run` (one-shot heavy job on a warm pool 'ofl' box or a fresh deleted box, local low-priority fallback if Boat refuses), `session start\|push\|exec\|stop\|delete\|list` (reusable box with TTL/idle limits), `sweep` (delete expired sessions and orphaned t3-offload-* boxes), `status` telemetry.
- **When and why it runs:** Agents run it for heavy cargo/test/E2E work when the server is busy (T3-WORKING-MODEL.md §12 'Server and services'); cron sweeps it every 15 min.
- **Trigger:** cron line 35 '*/15' active (flock /tmp/t3-boat-offload-sweep.lock, timeout 300, `sweep --json`)
- **Callers:** T3-WORKING-MODEL.md §12 (agents told to use it); t3-server-busy (doc comment/hook example); bots.json mentions; boat_pool.py mentions; test_t3_boat_offload.py; 334 transcripts in 72 h
- **Reads / writes:** reads/writes progress/boat-offload-sessions.json (+.lock), boat-offload.jsonl, boat-offload.log; reads boat-overflow/metrics.jsonl; imports boat_pool; runs ~/.local/bin/boat
- **T3 / GitHub touchpoints:** Boat
- **Order and dependencies:** Sweep and `run` share nothing with pr-overflow except boat_pool locks. `run` uses pool 'ofl' via boat_pool.lease_warm (t3-boat-offload:240); `session` boxes are named t3-offload-<label> and tracked in sessions.json.
- **Safety:** RACE CHECK vs other sweeps: sweep deletes only (a) session sandbox ids recorded in sessions.json past TTL/idle (t3-boat-offload:537-565) and (b) boats named t3-offload-* older than 180 min (:566-591). boat_pool.sweep only touches names ^pool-...-<8hex>$ AND holds the box flock; pr-overflow never deletes by name (leases via boat_pool). Name sets are disjoint (t3-offload- vs pool-), so the two sweeps and pr-overflow cannot delete each other's boxes. Residual: sessions.json is locked (SessionStore flock) but the delete itself is outside the lock (a session pushed/exec'd between selection and delete is deleted anyway; harmless TTL semantics). No T3 DB/RPC. Not blocking: `run` falls back to running the command locally when Boat refuses (host CPU).
- **Official t3 CLI / MCP / gh alternative:** none for Boat (T3 CLI/MCP/gh do not cover it)

#### `t3-boat-pr-overflow`

- **Status:** LIVE. cron line 34 active; cron.log 2026-12-08T23:14:42Z last tick; overflow.log 23:17:27Z; PICK 720 / WORKER_DONE 720; named by T3-WORKING-MODEL.md §3a ('A required check posted by the Boat overflow for that SHA counts').
- **Verdict:** keep. The one live Boat-to-GitHub bridge; large (3097 lines, 150 tests), must be ported with its fail-closed gates intact.
- **Purpose:** Deterministic Boat PR-test overflow watcher (no AI): every 2 min `tick` finds open trusted-author same-repo PR heads (and main pushes / merge-queue SHAs) whose required checks are missing or queued too long, claims each head once, spawns a detached worker that runs the repo's workflows in a Boat box through boat_workflow_exec.py, and if every required check passes it posts success check-runs under the exact required names and cancels the still-queued GitHub run. Also `run-pr`, `worker`, `status`.
- **When and why it runs:** Cron every 2 min. Purpose (owner 2026-12-02): use Boat whenever GitHub is the bottleneck, saving GitHub Actions queue time.
- **Trigger:** cron line 34 '*/2' active (flock /tmp/t3-boat-pr-overflow-tick.lock, timeout 900, GH_APP_IDENTITY=ci-routing, `tick --json`); line 27 is a PAUSED comment superseded by it
- **Callers:** callers_bin: ci-heavy-runner-switch, ci_uncancellable.py, rerun_policy.py, t3-ci-release-priority, t3-mergegroup-orphan-cancel, t3-project-parity, many tests; T3-WORKING-MODEL.md §3a/§12 and RULES.md rows 57,58,142,143,147,150,154
- **Reads / writes:** state: progress/boat-overflow/state.json (claims, in_progress TTL 7200 s), covered.jsonl, metrics.jsonl (last write 2026-12-07T03:49Z), overflow.log, cron.log, workers/*.json\|.out, runs/*.log, checks-complete-cache.json, etag-cache/, limits-cache.json, scan-block.json; writes boat-pool/queued-demand.json; reads GitHub PRs/runs/rulesets/check-runs; reads T3 thread activity via `t3 thread list --json` (bin/t3_official.py, 884-924)
- **T3 / GitHub touchpoints:** gh api (read + POST check-runs + cancel runs, App ci-routing / togetherweown[bot]); t3 CLI (thread list, read-only); Boat; gh-app-token
- **Order and dependencies:** Runs after GitHub has had its chance (MIN_AGE/missing-checks triggers). Shares boat_pool boxes+locks, t3-ci-release-priority reruns (post-pass cancel skipped as attempt-changed, RULES 174), ci-heavy-runner-switch (CI_HEAVY_RUNNER, cron line 28), t3-mergegroup-orphan-cancel. Tick flock is separate from per-head claim (state.json flock, pr-overflow:239-247) so two ticks/`run-pr` cannot double-claim; workers are start_new_session so the 900 s cron timeout does not kill them.
- **Safety:** SAFETY (Boat check marks PR green without GitHub running it): YES. post_check_run (t3-boat-pr-overflow:1778-1797) POSTs `conclusion: success` check-runs named exactly like the required checks (ci-ok, e2e-ok, pr-lint, gitleaks, pr-size-gate / gate; mapping at :81-117) as togetherweown[bot]/ci-routing, then cancels GitHub's queued run (cancel_covered_run :1080, post-pass at :2564-2575). Gates before posting (all fail closed): same-repo, non-fork, author in TRUSTED_ACTORS (:64, is_trusted_pr :691-708); PR re-read open on the exact head SHA, 4 retries else raise (:2511-2531); merge_group ref re-verified (:2497-2509); gitleaks scan passed; every required check of the workflow passed (all-or-nothing wf_ok :3435 in the executor; failed workflows never posted :2539-2546, PARTIAL => head not covered); `only_jobs` never posts; required checks pinned to an app integration_id are refused because a bot-posted check cannot satisfy them (checks_blocked_by_ruleset :1286-1297); protected workflows (deploy, release, promote, prod, merge-queue, CodeQL...) never cancelled (RULES 154); only PR runs are cancelled. Exposure: an app-posted check is accepted by rulesets that have no integration pin; correctness depends on boat_workflow_exec.py faithfully matching GitHub, and pr-size is computed on the host with a read-only token (HOST_GATE_WORKFLOWS :1349). T3-WORKING-MODEL §3a explicitly allows Boat-posted checks to count for release. OTHER: tick+detached workers keep running after cron timeout; cannot delete boxes itself (leases via boat_pool; releases delete only its own leased/broken or surplus box under the box lock, boat_pool.py:283-300). Wasteful loop (report only): missing-checks scan PICKs the same long-aged heads (velmora#470/#471, orvyn#295, 150000 s old) every ~6 min and each worker ends 'github-running' with no Boat start (overflow.log 2026-12-08T23:06Z and 23:12Z for velmora#470). T3 contact is read-only `t3 thread list`.
- **Official t3 CLI / MCP / gh alternative:** gh pr/gh api cover reads and check-run posting; Boat is not covered by official surfaces; T3 MCP watch_pull_request does not replace overflow

#### `worker-build-shim`

- **Status:** LIVE. ~/.cargo/bin/worker-build and worker-codegen are byte-identical copies of it (cmp ok) and both ~/.cargo-tools/worker-build-* roots exist; RULES.md row 72 current; 34 transcripts mention it in 72 h. Note: editing this file does NOT change the installed copies; they must be re-copied.
- **Verdict:** keep. Live build shim; trivial to port.
- **Purpose:** Version shim installed as ~/.cargo/bin/worker-build and worker-codegen: finds the `worker` crate version in the nearest Cargo.lock (or WORKER_BUILD_VERSION), installs that worker-build once under ~/.cargo-tools/worker-build-<ver> (locked) and execs it; sets BINARYEN_CORES=8 to stop wasm-opt using 32 threads per build.
- **When and why it runs:** Every Cloudflare Worker (wasm) build: orvyn/sonari/riaklo need worker 0.9.0, velmora/nntunev2/kofra-api need 0.8.7, so one shared binary cannot serve all lanes.
- **Trigger:** none (not cron); installed by copy at ~/.cargo/bin/worker-build and ~/.cargo/bin/worker-codegen (cmp identical, mtime 2026-12-05 18:05Z)
- **Callers:** invoked by cargo/wrangler builds through the ~/.cargo/bin copies; check-shared-cargo-bin and test-check-shared-cargo-bin compare/copy it; RULES.md row 72, T3-WORKING-MODEL §12b.c
- **Reads / writes:** reads Cargo.lock up the tree; writes ~/.cargo-tools/worker-build-<ver>/ (lock ~/.cargo-tools/.install-<ver>.lock), never ~/.cargo/bin; ~/.cargo-tools has worker-build-0.8.7 and 0.9.0
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Must be the byte-identical file at ~/.cargo/bin/worker-{build,codegen}; check-shared-cargo-bin (now off) was the repair path.
- **Safety:** none (first use runs `cargo install` under a flock; no T3 contact)
- **Official t3 CLI / MCP / gh alternative:** none

#### `test-check-shared-cargo-bin`

- **Status:** DEAD. Follows check-shared-cargo-bin (cron off; DEAD-candidate); no caller; test never touches real state.
- **Verdict:** keep. Keep with check-shared-cargo-bin if that is kept (7 checks).
- **Purpose:** Bash test for check-shared-cargo-bin: builds a temp cargo home, replays the 2026-11-29 mistake (real binary replaces the shim, redirect missing) and checks detect, --fix repair, and log text (7 checks).
- **When and why it runs:** Run by hand after editing check-shared-cargo-bin or worker-build-shim.
- **Trigger:** none
- **Callers:** none found (only RULES.md row 72 names it)
- **Reads / writes:** temp dir only (CSCB_* env override), reads check-shared-cargo-bin and worker-build-shim
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none (uses temp dirs)
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `check-shared-cargo-bin`

#### `test-rustc-hostcap`

- **Status:** LIVE. Follows rustc-hostcap (LIVE via ~/.cargo/config.toml:4); 9 transcripts mention it.
- **Verdict:** keep. Keep with rustc-hostcap; small and covers the load regression.
- **Purpose:** Bash test for rustc-hostcap: 12 jobs under cap 3 all finish and max concurrency <=3, exit code 7 passes through, probes bypass a full cap, queued compile waits without polling (flock call count <=5).
- **When and why it runs:** Run by hand after editing rustc-hostcap (RULES.md row 167/173 cite it).
- **Trigger:** none
- **Callers:** rustc-hostcap (callers_bin: names it only inside its own header comment); RULES.md rows 167/173
- **Reads / writes:** temp dir only; RUSTC_HOSTCAP_* env overrides; runs real rustc-hostcap against a fake compiler
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `rustc-hostcap`

#### `test_boat_excluded_required.py`

- **Status:** LIVE. Follows its script, which is LIVE (cron line 34 / boat_pool sweep line 110 / t3-boat-offload sweep line 35).
- **Verdict:** keep. Keep with boat_workflow_exec.py and t3-boat-pr-overflow.
- **Purpose:** 4 tests: when a required check depends on an excluded `environment:`/deploy job the executor reports it failed (fail closed) and the selector keeps that workflow on GitHub for 24 h (NNTune main ci-ok case, 2026-12-06).
- **When and why it runs:** Run by hand (python3 -I <file> / unittest) after changing boat_workflow_exec.py and t3-boat-pr-overflow; no scheduler or CI runs it.
- **Trigger:** none
- **Callers:** none found in cron/n8n/docs; only test_t3_boat_pr_overflow header and RULES.md rows cite tests by name
- **Reads / writes:** temp dirs; imports the live script by SourceFileLoader (no network, no Boat)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none (unit tests; fixtures only)
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `boat_workflow_exec.py and t3-boat-pr-overflow`

#### `test_boat_exec_cleanup.py`

- **Status:** LIVE. Follows its script, which is LIVE (cron line 34 / boat_pool sweep line 110 / t3-boat-offload sweep line 35).
- **Verdict:** keep. Keep with boat_workflow_exec.py.
- **Purpose:** 2 tests: a slow `docker rm` in ServiceManager.stop_all no longer turns a passed job into a scheduler error.
- **When and why it runs:** Run by hand (python3 -I <file> / unittest) after changing boat_workflow_exec.py; no scheduler or CI runs it.
- **Trigger:** none
- **Callers:** none found in cron/n8n/docs; only test_t3_boat_pr_overflow header and RULES.md rows cite tests by name
- **Reads / writes:** temp dirs; imports the live script by SourceFileLoader (no network, no Boat)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none (unit tests; fixtures only)
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `boat_workflow_exec.py`

#### `test_boat_exec_failfast.py`

- **Status:** LIVE. Follows its script, which is LIVE (cron line 34 / boat_pool sweep line 110 / t3-boat-offload sweep line 35).
- **Verdict:** keep. Keep with boat_workflow_exec.py.
- **Purpose:** 14 tests: workflow-level fail-fast (when a required job fails the others stop), retry-alone budget and doom-job sets.
- **When and why it runs:** Run by hand (python3 -I <file> / unittest) after changing boat_workflow_exec.py; no scheduler or CI runs it.
- **Trigger:** none
- **Callers:** none found in cron/n8n/docs; only test_t3_boat_pr_overflow header and RULES.md rows cite tests by name
- **Reads / writes:** temp dirs; imports the live script by SourceFileLoader (no network, no Boat)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none (unit tests; fixtures only)
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `boat_workflow_exec.py`

#### `test_boat_exec_jobname.py`

- **Status:** LIVE. Follows its script, which is LIVE (cron line 34 / boat_pool sweep line 110 / t3-boat-offload sweep line 35).
- **Verdict:** keep. Keep with boat_workflow_exec.py.
- **Purpose:** 4 tests: a job `name:` that is an expression reports its evaluated name so required check names match (orvyn 'Rust checks').
- **When and why it runs:** Run by hand (python3 -I <file> / unittest) after changing boat_workflow_exec.py; no scheduler or CI runs it.
- **Trigger:** none
- **Callers:** none found in cron/n8n/docs; only test_t3_boat_pr_overflow header and RULES.md rows cite tests by name
- **Reads / writes:** temp dirs; imports the live script by SourceFileLoader (no network, no Boat)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none (unit tests; fixtures only)
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `boat_workflow_exec.py`

#### `test_boat_one_copy.py`

- **Status:** LIVE. Follows its script, which is LIVE (cron line 34 / boat_pool sweep line 110 / t3-boat-offload sweep line 35).
- **Verdict:** keep. Keep with t3-boat-pr-overflow.
- **Purpose:** 8 tests: one copy of the work at a time; a head whose GitHub run already has a runner is dropped before/while Boat replays it.
- **When and why it runs:** Run by hand (python3 -I <file> / unittest) after changing t3-boat-pr-overflow; no scheduler or CI runs it.
- **Trigger:** none
- **Callers:** none found in cron/n8n/docs; only test_t3_boat_pr_overflow header and RULES.md rows cite tests by name
- **Reads / writes:** temp dirs; imports the live script by SourceFileLoader (no network, no Boat)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none (unit tests; fixtures only)
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-boat-pr-overflow`

#### `test_boat_parity_kofra.py`

- **Status:** LIVE. Follows its script, which is LIVE (cron line 34 / boat_pool sweep line 110 / t3-boat-offload sweep line 35).
- **Verdict:** keep. Keep with boat_workflow_exec.py.
- **Purpose:** 7 tests: Kofra parity (setup-go go-version-file, worker-build artifact root, serialized playwright installs).
- **When and why it runs:** Run by hand (python3 -I <file> / unittest) after changing boat_workflow_exec.py; no scheduler or CI runs it.
- **Trigger:** none
- **Callers:** none found in cron/n8n/docs; only test_t3_boat_pr_overflow header and RULES.md rows cite tests by name
- **Reads / writes:** temp dirs; imports the live script by SourceFileLoader (no network, no Boat)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none (unit tests; fixtures only)
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `boat_workflow_exec.py`

#### `test_boat_parity_nntunev2.py`

- **Status:** LIVE. Follows its script, which is LIVE (cron line 34 / boat_pool sweep line 110 / t3-boat-offload sweep line 35).
- **Verdict:** keep. Keep with boat_workflow_exec.py.
- **Purpose:** 6 tests: NNTune parity, one exclusive re-run for jobs that fail only under parallel load; honours BOAT_EXEC_PATH.
- **When and why it runs:** Run by hand (python3 -I <file> / unittest) after changing boat_workflow_exec.py; no scheduler or CI runs it.
- **Trigger:** none
- **Callers:** none found in cron/n8n/docs; only test_t3_boat_pr_overflow header and RULES.md rows cite tests by name
- **Reads / writes:** temp dirs; imports the live script by SourceFileLoader (no network, no Boat)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none (unit tests; fixtures only)
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `boat_workflow_exec.py`

#### `test_boat_parity_two_bot.py`

- **Status:** LIVE. Follows its script, which is LIVE (cron line 34 / boat_pool sweep line 110 / t3-boat-offload sweep line 35).
- **Verdict:** keep. Keep with boat_workflow_exec.py.
- **Purpose:** 53 tests: two-bot-next parity (fetch-depth checkout, build-push and trivy actions, expressions, services, etc.); honours BOAT_EXEC_PATH. Largest executor parity suite.
- **When and why it runs:** Run by hand (python3 -I <file> / unittest) after changing boat_workflow_exec.py; no scheduler or CI runs it.
- **Trigger:** none
- **Callers:** none found in cron/n8n/docs; only test_t3_boat_pr_overflow header and RULES.md rows cite tests by name
- **Reads / writes:** temp dirs; imports the live script by SourceFileLoader (no network, no Boat)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none (unit tests; fixtures only)
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `boat_workflow_exec.py`

#### `test_boat_parity_two_web.py`

- **Status:** LIVE. Follows its script, which is LIVE (cron line 34 / boat_pool sweep line 110 / t3-boat-offload sweep line 35).
- **Verdict:** keep. Keep with boat_workflow_exec.py.
- **Purpose:** 16 tests: two-web/velmora parity fixes (2026-12-03); honours BOAT_EXEC_PATH.
- **When and why it runs:** Run by hand (python3 -I <file> / unittest) after changing boat_workflow_exec.py; no scheduler or CI runs it.
- **Trigger:** none
- **Callers:** none found in cron/n8n/docs; only test_t3_boat_pr_overflow header and RULES.md rows cite tests by name
- **Reads / writes:** temp dirs; imports the live script by SourceFileLoader (no network, no Boat)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none (unit tests; fixtures only)
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `boat_workflow_exec.py`

#### `test_boat_pool.py`

- **Status:** LIVE. Follows its script, which is LIVE (cron line 34 / boat_pool sweep line 110 / t3-boat-offload sweep line 35).
- **Verdict:** keep. Keep with boat_pool.py (and t3-boat-pr-overflow / boat_workflow_exec.py, which it also loads).
- **Purpose:** 32 tests: warm-pool leasing, demand-sized keeping, borrow rules, scarce-start behaviour, sweep selection (never start a box while a warm one is idle).
- **When and why it runs:** Run by hand (python3 -I <file> / unittest) after changing boat_pool.py (and t3-boat-pr-overflow / boat_workflow_exec.py, which it also loads); no scheduler or CI runs it.
- **Trigger:** none
- **Callers:** none found in cron/n8n/docs; only test_t3_boat_pr_overflow header and RULES.md rows cite tests by name
- **Reads / writes:** temp dirs; imports the live script by SourceFileLoader (no network, no Boat)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none (unit tests; fixtures only)
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `boat_pool.py (and t3-boat-pr-overflow / boat_workflow_exec.py, which it also loads)`

#### `test_boat_secret_scan_riaklo.py`

- **Status:** LIVE. Follows its script, which is LIVE (cron line 34 / boat_pool sweep line 110 / t3-boat-offload sweep line 35). Environment-dependent: skips when the riaklo clone or commits are missing (so it can pass vacuously).
- **Verdict:** keep. Keep with boat_workflow_exec.py (mandatory gitleaks scan).
- **Purpose:** 2 tests: Boat's gitleaks scan fails riaklo main e4a5b53 and passes the fixed commit c8e58f8; skipped unless ~/t3-work/riaklo clone, those commits and gitleaks exist.
- **When and why it runs:** Run by hand (python3 -I <file> / unittest) after changing boat_workflow_exec.py (mandatory gitleaks scan); no scheduler or CI runs it.
- **Trigger:** none
- **Callers:** none found in cron/n8n/docs; only test_t3_boat_pr_overflow header and RULES.md rows cite tests by name
- **Reads / writes:** temp dirs; imports the live script by SourceFileLoader (no network, no Boat)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none (unit tests; fixtures only)
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `boat_workflow_exec.py (mandatory gitleaks scan)`

#### `test_boat_stale_stop.py`

- **Status:** LIVE. Follows its script, which is LIVE (cron line 34 / boat_pool sweep line 110 / t3-boat-offload sweep line 35).
- **Verdict:** keep. Keep with t3-boat-pr-overflow and boat_pool.py.
- **Purpose:** 9 tests: stale-head stop on one clock across attach re-attaches; a head that moved/closed before box start is dropped (STALE_BEFORE_START).
- **When and why it runs:** Run by hand (python3 -I <file> / unittest) after changing t3-boat-pr-overflow and boat_pool.py; no scheduler or CI runs it.
- **Trigger:** none
- **Callers:** none found in cron/n8n/docs; only test_t3_boat_pr_overflow header and RULES.md rows cite tests by name
- **Reads / writes:** temp dirs; imports the live script by SourceFileLoader (no network, no Boat)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none (unit tests; fixtures only)
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-boat-pr-overflow and boat_pool.py`

#### `test_boat_waste_cause.py`

- **Status:** LIVE. Follows its script, which is LIVE (cron line 34 / boat_pool sweep line 110 / t3-boat-offload sweep line 35).
- **Verdict:** keep. Keep with t3-boat-pr-overflow.
- **Purpose:** 17 tests: waste causes (do not replay a head GitHub failed or a GitHub re-run attempt, post-pass cancel rules); last edited 2026-12-07 02:42Z.
- **When and why it runs:** Run by hand (python3 -I <file> / unittest) after changing t3-boat-pr-overflow; no scheduler or CI runs it.
- **Trigger:** none
- **Callers:** none found in cron/n8n/docs; only test_t3_boat_pr_overflow header and RULES.md rows cite tests by name
- **Reads / writes:** temp dirs; imports the live script by SourceFileLoader (no network, no Boat)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none (unit tests; fixtures only)
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-boat-pr-overflow`

#### `test_t3_boat_covered.py`

- **Status:** LIVE. Follows its script, which is LIVE (cron line 34 / boat_pool sweep line 110 / t3-boat-offload sweep line 35).
- **Verdict:** keep. Keep with t3-boat-pr-overflow (and t3-ci-release-priority / t3-rerun-run interplay).
- **Purpose:** 7 tests: Boat-covered heads are recorded so t3-ci-release-priority does not re-run the GitHub copy and the post-pass cancel works.
- **When and why it runs:** Run by hand (python3 -I <file> / unittest) after changing t3-boat-pr-overflow (and t3-ci-release-priority / t3-rerun-run interplay); no scheduler or CI runs it.
- **Trigger:** none
- **Callers:** none found in cron/n8n/docs; only test_t3_boat_pr_overflow header and RULES.md rows cite tests by name
- **Reads / writes:** temp dirs; imports the live script by SourceFileLoader (no network, no Boat)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none (unit tests; fixtures only)
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-boat-pr-overflow (and t3-ci-release-priority / t3-rerun-run interplay)`

#### `test_t3_boat_offload.py`

- **Status:** LIVE. Follows its script, which is LIVE (cron line 34 / boat_pool sweep line 110 / t3-boat-offload sweep line 35).
- **Verdict:** keep. Keep with t3-boat-offload.
- **Purpose:** 11 tests: one-shot run, session reuse, sweep selection, real-data guard, budget guard; also loads pr-overflow and boat_workflow_exec.
- **When and why it runs:** Run by hand (python3 -I <file> / unittest) after changing t3-boat-offload; no scheduler or CI runs it.
- **Trigger:** none
- **Callers:** none found in cron/n8n/docs; only test_t3_boat_pr_overflow header and RULES.md rows cite tests by name
- **Reads / writes:** temp dirs; imports the live script by SourceFileLoader (no network, no Boat)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none (unit tests; fixtures only)
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-boat-offload`

#### `test_t3_boat_pr_overflow.py`

- **Status:** LIVE. Follows its script, which is LIVE (cron line 34 / boat_pool sweep line 110 / t3-boat-offload sweep line 35).
- **Verdict:** keep. Keep with t3-boat-pr-overflow, boat_workflow_exec.py and t3-prwatch dedupe.
- **Purpose:** 150 tests (114 KB): candidate selection, trust gates, required-check mapping, check-run posting, cancel rules, executor DAG behaviour, t3-prwatch overflow dedupe. The main safety net for the check-posting path.
- **When and why it runs:** Run by hand (python3 -I <file> / unittest) after changing t3-boat-pr-overflow, boat_workflow_exec.py and t3-prwatch dedupe; no scheduler or CI runs it.
- **Trigger:** none
- **Callers:** none found in cron/n8n/docs; only test_t3_boat_pr_overflow header and RULES.md rows cite tests by name
- **Reads / writes:** temp dirs; imports the live script by SourceFileLoader (no network, no Boat)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none (unit tests; fixtures only)
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-boat-pr-overflow, boat_workflow_exec.py and t3-prwatch dedupe`

### Guards, disk and housekeeping

#### `agent-guard-wired`

- **Status:** LIVE. cron line 170 active; progress/agent-guard-wired.log newest 0.0 h ago, last lines 'agent-guard-wired: ok'; RULES.md line 191 names it as the check for the 2026-12-08 unwired-guard failure.
- **Verdict:** keep. Cheap, deterministic, caught a real failure 2026-12-08 and is the only alarm that the guard is wired.
- **Purpose:** Checks that every Claude account folder listed in ~/.config/harness-switch/config.toml still has the agent_guard.py PreToolUse hooks (Bash, T3 pull_request_merge, t3_thread_launch, Agent). Tells the Head of Engineering once per break.
- **When and why it runs:** Every 30 minutes, to catch a Claude settings.json that lost its guard hooks (happened 2026-12-06 and 2026-12-08, and a thread then self-merged a PR through T3's merge tool).
- **Trigger:** cron line 170 '12,42 * * * *' active
- **Callers:** none found beyond cron (named in mausbot-ops/team/RULES.md row 2026-12-08, line 191)
- **Reads / writes:** reads ~/.config/harness-switch/config.toml and each account's settings.json; writes progress/agent-guard-wired.json (seen set) and progress/agent-guard-wired.log
- **T3 / GitHub touchpoints:** openmausbot send (new task thread to Head of Engineering)
- **Order and dependencies:** Needs the account list in harness-switch config.toml; independent of other bin scripts. Its test lives outside bin/ at t3-handoff/tests/test_agent_guard_wired.py.
- **Safety:** none. Read-only on settings files. Hard-codes MUST_GUARD tool names at agent-guard-wired:28 (['Bash','mcp__t3-code__pull_request_merge','mcp__t3__pull_request_merge','mcp__t3-code__t3_thread_launch','Agent']); a renamed T3 tool would go unchecked. Does not check the codex side (RULES.md line 191: Codex has no hooks).
- **Official t3 CLI / MCP / gh alternative:** none (T3/Claude Code have no 'verify hooks are wired' command)

#### `cliproxy-claude-usage`

- **Status:** DEAD. refs.json: no cron, no n8n, no caller, no refs; superseded by cliproxy-reset-priority --json (same endpoint, same files) and by harness-switch's read-only usage API on 127.0.0.1:8318.
- **Verdict:** drop. Manual one-off; the same numbers come from the scheduled reset-priority run and harness-switch's own API.
- **Purpose:** Prints weekly Claude usage and reset time for each claude-*.json login in CLIProxy's auths folder by calling api.anthropic.com/api/oauth/usage with each stored access token (sudo needed to read the files).
- **When and why it runs:** Manual look at per-login weekly usage (written 2026-12-02 before cliproxy-reset-priority existed).
- **Trigger:** none
- **Callers:** none found (no cron, n8n, bin caller or doc names it; one transcript mention in 72 h)
- **Reads / writes:** reads ~/stacks/cliproxy/auths/claude-*.json (OAuth tokens, never printed); writes nothing
- **T3 / GitHub touchpoints:** none (calls Anthropic OAuth usage endpoint directly)
- **Order and dependencies:** none
- **Safety:** Reads live OAuth access tokens of 5 Claude logins from CLIProxy auth files (cliproxy-claude-usage:5). No secret value is stored in the file itself (LITERAL SECRET: none).
- **Official t3 CLI / MCP / gh alternative:** harness-switch local usage API (127.0.0.1:8318, [api] in ~/.config/harness-switch/config.toml) or `cliproxy-reset-priority --json` dry run

#### `cliproxy-key0-revoke`

- **Status:** UNSURE. Never applied: CLIProxy config.yaml still holds 7 api-keys and the old-key fingerprint <id> IS present (checked by hashing, nothing printed); no *pre-key0-revoke backup exists (only config.yaml.bak-20261205T1832Z-pre-key0-rotation). So the rotation is half done and this is a pending one-shot, not dead code.
- **Verdict:** keep (owner call). Finishes a security step the owner started (old key was shown in agent output and is still accepted); run it, then drop it.
- **Purpose:** One-shot runbook to finish the 2026-12-05 CLIProxy client-key rotation: lists processes whose environment still holds the old key, and with --apply removes the old key from CLIProxy config.yaml (backup first) and checks old=401, new=200.
- **When and why it runs:** Once, after long-running processes (OpenMausBot server, T3 servers, herdr, op daemon) have restarted onto the new key.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** reads ~/stacks/cliproxy/config.yaml, /proc/*/environ via sudo grep, ~/.config/cliproxy/client.env; with --apply writes config.yaml (+ .bak-<stamp>-pre-key0-revoke, chmod 600) and sleeps 6 s for CLIProxy to reload
- **T3 / GitHub touchpoints:** none (calls CLIProxy on 127.0.0.1:8317/v1/models with the old and new key)
- **Order and dependencies:** Must run after every key holder has restarted, otherwise it breaks those clients. Not part of any schedule.
- **Safety:** Scans every process environ with sudo (cliproxy-key0-revoke:28,31) and edits the live CLIProxy config (cliproxy-key0-revoke:41-51); a wrong run would 401 every client still on the old key. Prints fingerprints only. Fingerprints in the file are sha256 prefixes (not secrets). LITERAL SECRET: none.
- **Official t3 CLI / MCP / gh alternative:** none

#### `cliproxy-reset-priority`

- **Status:** LIVE. cron line 78 active; status.json 2026-12-08T23:05Z ok=true, errors=[]; changes.log last entry 2026-12-08T07:50Z. Caveat on purpose: it only orders CLIProxy's 5 claude-* logins (same 5 accounts as harness-switch homes). T3 Claude work now goes through harness-switch 'claude-auto', which picks accounts itself (drain-soonest in config.toml), and the per-account CLIProxy engine 'claude-cliproxy' this script served was removed 2026-12-08 (T3-WORKING-MODEL.md line 20). Codex side is skipped ('fewer than 2 enabled accounts'). Claude traffic that may still hit CLIProxy: ~/.claude/settings.json (ANTHROPIC_BASE_URL=127.0.0.1:8317 with Opus mapped through a gateway id) and T3 provider 'cliproxy-models'. Could not prove or disprove current use: CLIProxy main.log is root-only and /v0/management/usage did not return JSON.
- **Verdict:** keep. Active and healthy, but its Claude half likely lost its consumer on 2026-12-08; confirm CLIProxy still gets Claude requests before deciding to drop it.
- **Purpose:** Every 5 min (acts at most every ~15 min) reads weekly use and reset time per CLIProxy account (claude via Anthropic OAuth usage, codex via chatgpt wham usage) and PATCHes CLIProxy auth-file priorities so the account with the soonest reset is used first, nearly-full (80%+) and spent accounts last, paid-overage rick.dugger capped at 88%.
- **When and why it runs:** Continuously, so CLIProxy's own account picker drains allowances that are about to reset (HoE 2026-12-06 after one login went 4% to 85% in 5 h).
- **Trigger:** cron line 78 '*/5 * * * *' active (--apply --cron); n8n 'CLIProxy reset-priority watch...' INACTIVE (its alert-on-3-failures watcher is off)
- **Callers:** cron line 78 only; tests/test_cliproxy_reset_priority.py imports it; named in team/RULES.md line 183 (lesson row)
- **Reads / writes:** reads ~/secure-drop/cliproxy.env (management key, never printed), ~/stacks/cliproxy/auths/*.json (via sudo cat on permission error); writes progress/cliproxy-reset-priority/status.json and changes.log; PATCHes priority via CLIProxy management API (/v0/management/auth-files/fields)
- **T3 / GitHub touchpoints:** CLIProxy management API on 127.0.0.1:8317; api.anthropic.com and chatgpt.com usage endpoints (no T3, no statev2)
- **Order and dependencies:** Independent of other bin scripts. flock /tmp/cliproxy-reset-priority.lock. The n8n watch that reads status.json is inactive, so consecutive_failures is recorded but nobody is alerted.
- **Safety:** Writes CLIProxy account priorities (cliproxy-reset-priority:265) and reads 5 Claude + codex OAuth tokens every run; two independent account pickers (this and harness-switch) exist. ACCOUNT_CAP hard-codes one account id at cliproxy-reset-priority:27. Does not touch T3.
- **Official t3 CLI / MCP / gh alternative:** none for ordering CLIProxy accounts; harness-switch already orders its own 5 Claude homes (strategy 'drain-soonest')

#### `omb-soul-guard`

- **Status:** LIVE. cron line 169 active; omb-soul-guard.json newest 0.1 h ago; log shows 'omb-soul-guard: ok'; all 14 visible bots currently have souls of 477+ bytes.
- **Verdict:** keep. Cheap guard against a failure that already happened; no overlap with another check.
- **Purpose:** Alerts MausBot when any visible OpenMausBot bot has a soul (standing instructions) shorter than 200 bytes.
- **When and why it runs:** Every 30 min, after a 2026-12-06 team-setup request wiped 18 bots' souls and nobody noticed for 2.5 days.
- **Trigger:** cron line 169 '7,37 * * * *' active
- **Callers:** none found beyond cron (RULES.md line 187 names it)
- **Reads / writes:** reads ~/.openmausbot/bots.json; writes progress/omb-soul-guard.json (seen set) and omb-soul-guard.log
- **T3 / GitHub touchpoints:** openmausbot send (new task to MausBot); reads bots.json directly (OpenMausBot data, not T3)
- **Order and dependencies:** none. Test is outside bin/: t3-handoff/tests/test_omb_soul_guard.py.
- **Safety:** none. Reads bots.json (a file of the OpenMausBot app, not T3's DB). Recovery text names mausbot-ops/team/apply.sh and `openmausbot team apply ... --port 8799`.
- **Official t3 CLI / MCP / gh alternative:** none

#### `omb-usage-guard`

- **Status:** DEAD. Only trigger switched off by BASICS 2026-12-06 (crontab.txt line 41). omb-usage-guard.log is 0 bytes since 2026-12-06T02:25Z. progress/omb-usage.json and the state file are dated 2026-12-08T19:12Z because an agent edited the script (mtime 19:12:38Z, adds the 'Engineering lead' in LEAD_BOTS) and ran it by hand (a Chief session transcript touches it at 19:11:5xZ), not because anything schedules it. Rule text still lists it: T3-WORKING-MODEL.md line 13 ('free scripts in bin/ do the routine work (... omb-usage-guard ...)') is stale while the cron stays off. Most of what it meters (Antigravity/Neon models, per-project lead wake budgets, claude-cliproxy engine) is retired.
- **Verdict:** drop. Switched off by BASICS, consumers are off, and the metrics describe the retired lead/engine layout; someone patched it for the Engineering lead on 2026-12-08, so confirm the owner does not want the daily burn alert back first.
- **Purpose:** Meters OpenMausBot daily token use per engine, lead wakes versus wake-budget.json, forbidden models, context bloat and long turns; writes progress/omb-usage.json and alerts the Head of Engineering at most once per UTC day.
- **When and why it runs:** Was every 30 min (:05/:35) as the daily burn alarm (poteto-pyramid usage guard, 2026-11-27).
- **Trigger:** cron line 41 '5,35 * * * *' COMMENTED (#BASICS-20261206); n8n 'Lead tick: wake MausBot project leads' INACTIVE
- **Callers:** lead-tick-ledger (mentions it in a docstring, itself a lead-tick tool), test_omb_usage_guard.py; progress/omb-usage.json is read by t3-status-brief (its cron line 143 is also BASICS2-commented)
- **Reads / writes:** reads ~/.openmausbot/usage, ~/.openmausbot/routines.json, GET http://127.0.0.1:8799/api/bots, progress/wake-budget.json, model-ladder/mapping.json; writes progress/omb-usage.json and omb-usage-guard-state.json
- **T3 / GitHub touchpoints:** openmausbot send; OpenMausBot HTTP API on 8799 (no T3, no statev2)
- **Order and dependencies:** Needs wake-budget.json (shared with the inactive n8n lead tick). Its output is consumed by t3-status-brief, whose own trigger is off. Nothing runs before it.
- **Safety:** none for T3. Hard-codes retired bots/models (omb-usage-guard:118-132 PRODUCTS, LEAD_BOTS with 8 deleted leads, NEON models). If the cron comes back it alerts on a 300M/50M/60M token model that predates the single-engine setup.
- **Official t3 CLI / MCP / gh alternative:** none (T3 usage-limit sources in ~/.t3/userdata/settings.json show account limits; OpenMausBot's own usage dir is the source here)

#### `t3-disk-alert`

- **Status:** DEAD. Only trigger commented by BASICS 2026-12-06; disk-alert.state.json last written 2026-12-05T23:47Z (71.5 h). No live caller. /home is at 84% right now (df), one point under the alert line.
- **Verdict:** keep. Dormant, not clutter: it is the only disk alarm and /home sits at 84%; the owner decides whether the BASICS order covers it.
- **Purpose:** Wakes the Head of Engineering in a new thread when /home or / reaches 85/90/95% (85 only if it persists 8 min), at most every 6 h per mount and level.
- **When and why it runs:** Was every 10 min after /home hit 98% on 2026-12-03; the warning that autoclean could not keep up.
- **Trigger:** cron line 77 '*/10 * * * *' COMMENTED (#BASICS-20261206); no n8n
- **Callers:** t3-disk-alert.test; t3-invented-gate-guard and its test only mention the name in a regex/comment (t3-invented-gate-guard:189); RULES.md line 101 is a lessons-table row, not a rule to run it
- **Reads / writes:** reads df for /home and /; writes progress/disk-alert.state.json
- **T3 / GitHub touchpoints:** openmausbot send --port 8799 (new task to Head of Engineering)
- **Order and dependencies:** Companion of t3-disk-autoclean (autoclean frees space at 82/83%; alert fires at 85%). With the alert off, autoclean is the only disk control.
- **Safety:** none (writes nothing but its state file, deletes nothing).
- **Official t3 CLI / MCP / gh alternative:** none

#### `t3-disk-autoclean`

- **Status:** LIVE. cron line 96 active; disk-autoclean.log newest 0.1 h ago (23:15Z, use=84%, wt_idle=30 rs_idle=60, so the high tier is running every 5 min now); RULES.md lines 26, 102-105 name it as the /home keeper.
- **Verdict:** keep. The only thing holding /home under the alert line; trim the stale Velmora/log-gzip targets when rebuilding.
- **Purpose:** When /home is at or above 82% it deletes only rebuildable things: stale /home/tmp entries, docker build cache, node_modules/target of idle T3 worktrees (via t3-worktree-prune-deps), whole settled worktrees (via t3-worktree-remove-settled), old cargo hill-climb caches, idle scratch build folders, idle cargo target pools; gzips old agent session logs; hardlink-dedupes node_modules/target across worktrees.
- **When and why it runs:** Every 5 min from cron; does nothing below 82%; at 83%+ it shortens idle windows (deps idle 30 min, settled worktrees idle 60 min) and dedupes every 10 min at 84%+.
- **Trigger:** cron line 96 '*/5 * * * *' active (flock .disk-autoclean.lock, timeout 900)
- **Callers:** cron line 96; calls t3-worktree-prune-deps (line 88) and t3-worktree-remove-settled (line 105); t3-disk-autoclean.test
- **Reads / writes:** reads df, lsof on /home/tmp, T3 worktree folders; deletes (rm -rf) under /home/tmp, climb-scratch, velmora-build/scratch, velmora-targets entries; docker builder/image prune; gzips *.jsonl in ~/.claude/projects and ~/.codex-hub/sessions; hardlink under ~/.t3/worktrees; appends progress/disk-autoclean.log
- **T3 / GitHub touchpoints:** t3 CLI (indirectly, through its two worktree children and bin/t3_official.py); docker; no statev2
- **Order and dependencies:** Runs the children in order: tmp, docker, prune-deps, climb caches, remove-settled, log gzip, scratch, target pools, dedupe. Each child has its own flock (.autoclean-wtprune.lock, .autoclean-rs.lock, dedupe stamp lock). The separate emergency cron line 24 also calls prune-deps (sharing /tmp/t3-worktree-prune.lock, so one wins).
- **Safety:** Worktree contact: step 8 hardlinks identical files across ALL worktrees including running threads' node_modules and target (t3-disk-autoclean:132-142); safe only if tools replace files instead of writing in place (comment at line 24-26 says so). The only worktree deletions are delegated to the two children (see their rows). rm -rf of /home/tmp entries (line 79) can remove scratch of an open thread that left no file or handle for 180 min. Step 6 gzips *.jsonl older than 3 days (LOGGZ_DAYS default is 3 at line 49; header says 10) in ~/.claude/projects, but live Claude transcripts now sit in ~/.local/share/harness-switch/shared/claude/projects (7,941 project folders, 0 gzipped), so this step targets a legacy folder (9,049 .gz there) and the live store is never compressed. Scratch dirs velmora-build/scratch (378 entries) and velmora-targets (empty) belong to Velmora ops moved 2026-11-29.
- **Official t3 CLI / MCP / gh alternative:** T3 has its own cleanup settings (~/.t3/userdata/settings.json storageCleanup: worktreeAfterDays 3, worktreeSettledAfterDays 0, worktreeOnMerge true, worktreeOnDelete true) covering worktrees only; nothing official for /home/tmp, docker, caches or dedupe

#### `t3-git-shallow-check`

- **Status:** LIVE. n8n workflow ShallowHeal0001 active=True; progress/git-shallow-heal-runner.log last lines 2026-12-08T23:07Z 'exit=0 ... OK no shallow repos under ~/t3-work'; RULES.md line 148.
- **Verdict:** keep. Active n8n heal job with fresh clean runs; the repos are currently all non-shallow, so it is insurance for a repeat of the 2026-12-05 outage.
- **Purpose:** Finds shallow git clones under ~/t3-work and with --heal runs `git fetch --unshallow origin` on each (backs up the shallow file to /tmp first). Exit 0 = none left.
- **When and why it runs:** Every 15 min; a shallow repo makes a blob:none clone recurse into thousands of git processes on git 2.43 (2026-12-05 04:13Z outage).
- **Trigger:** n8n 'T3 repos: heal shallow git clones every 15 min (no AI)' (id ShallowHeal0001) ACTIVE, cron expr 7,22,37,52, which drops a request file that a root systemd path unit turns into a run
- **Callers:** systemd /etc/systemd/system/git-shallow-heal.path -> git-shallow-heal.service -> /usr/local/sbin/git-shallow-heal-drain (runs `bin/t3-git-shallow-check --heal` as ubuntu); test_git_lazyfetch_guard.sh. NOTE: the common brief says no systemd unit calls bin/; this one does, via the drain script.
- **Reads / writes:** reads ~/t3-work/*/ git config; writes the repos' objects (fetch) and /tmp/<name>.shallow.bak-<stamp>; runner writes progress/git-shallow-heal-runner.log and n8n results folder
- **T3 / GitHub touchpoints:** gh auth git-credential, GitHub fetch; n8n webhook (HoE wake on failure only); no T3
- **Order and dependencies:** n8n queues request, path unit fires, drain script flocks /run/git-shallow-heal.lock and runs the script once, n8n reads results 45 s later. Needs `gh` auth.
- **Safety:** Fetch --unshallow into ~/t3-work repos while T3 worktrees of them are in use (additive, per its header); can race a thread's own git lock harmlessly. Nothing to delete. n8n container cannot run it directly (path unit bridge).
- **Official t3 CLI / MCP / gh alternative:** none (the cause is git 2.43 + blob:none; `git fetch --unshallow` is the fix; the agent guard also blocks the hazard, RULES.md line 148)

#### `t3-housekeep`

- **Status:** LIVE. cron lines 48 and 148 active; t3-housekeep.log newest 1.0 h ago (2026-12-08T23:17Z, 81 ok runs, 0 failures); T3-WORKING-MODEL.md line 177 states the hourly sweep as current practice.
- **Verdict:** keep. Active, the only log and backup hygiene, 12 tests; safe for T3 state.
- **Purpose:** Housekeeping for logs and backups: copy-truncates and gzips *.log/*.err over 1 MiB in progress/ and mausbot-ops/log (keeps 5 slices), deletes unpinned *.bak* in mausbot-ops older than 2 days beyond the newest 2 per stem, hourly moves stray *.bak* in t3-handoff into progress/backups/stray-<date>/ (secret-looking ones into the 0700 secrets/.backups/) and deletes backup-home entries older than 7 days.
- **When and why it runs:** Nightly full run 02:25 and an hourly --bak-sweep-only at :17.
- **Trigger:** cron line 48 '25 2 * * *' active; cron line 148 '17 * * * *' (--bak-sweep-only) active; no n8n
- **Callers:** cron only; test_t3_housekeep.py; named in T3-WORKING-MODEL.md lines 13 and 177 and RULES.md line 71
- **Reads / writes:** reads RULES.md, T3-WORKING-MODEL.md, archive full copy and test_*.py files to pin .bak names; writes/deletes under progress/, mausbot-ops, progress/backups, secrets/.backups; appends progress/archive/backup-moves.tsv; log progress/t3-housekeep.log
- **T3 / GitHub touchpoints:** none (no T3, no statev2, no network)
- **Order and dependencies:** Nightly 02:25 starts 10 min after t3-ledger-archive (02:15, timeout 300), so they never overlap; both use separate flocks (.housekeep.lock vs .archive.lock). The hourly sweep and nightly run share .housekeep.lock (-n, skips if busy). It rotates progress/*.log, including product ledger logs (<product>.log) if one passes 1 MiB, which would truncate a ledger t3-ledger-archive manages.
- **Safety:** Deletes: .bak* files in mausbot-ops (t3-housekeep:255), old .gz rotations (:186), backup-home folders older than 7 days (:486-489, ledgered as EXPIRED), truncates live logs (:176). Never touches T3 worktrees, T3 state or statev2. Rollback copies named in crontab comments (backups/crontab.bak-*) are swept and then expire after 7 days, so those comments rot.
- **Official t3 CLI / MCP / gh alternative:** none (logrotate could do log rotation; nothing official for the backup sweep)

#### `t3-invented-gate-guard`

- **Status:** DEAD. Only trigger switched off by BASICS (crontab.txt line 42); invented-gate-guard.json last written 2026-12-06T02:16Z (69 h), log last 2026-12-06T02:10Z. T3-WORKING-MODEL.md line 106 still says 'escalates invented gates ... to the Head of Engineering', so the rule is stale while the cron is off.
- **Verdict:** drop. Switched off by BASICS, depends on a model call and on blocker ledgers written by leads that no longer exist.
- **Purpose:** Reads unresolved lines in progress/<product>.blockers.md, screens them with a deterministic pre-filter plus a Cloudflare Workers AI model (clef) against T3-WORKING-MODEL §4a.1/§2 step 8, and escalates 'invented gate' blockers (waiting on a self-made condition) to the Head of Engineering.
- **When and why it runs:** Was every 2 min (--quiet-idle) so a lead's made-up blocker was caught within minutes.
- **Trigger:** cron line 42 '*/2 * * * *' COMMENTED (#BASICS-20261206); no n8n
- **Callers:** test_t3_invented_gate_guard.py; named in T3-WORKING-MODEL.md line 106 (rule text) and RULES.md rows
- **Reads / writes:** reads progress/<product>.blockers.md/.queue.md for 9 products incl. retired drive-and-other, ~/.openmausbot/config.json (workersAiToken, never printed); writes progress/invented-gate-guard.json (cache), appends progress/<product>.log and an alert log
- **T3 / GitHub touchpoints:** openmausbot send; Cloudflare Workers AI HTTP; no T3, no statev2
- **Order and dependencies:** Reads the blockers ledgers that leads wrote (and t3-ledger-archive trims at 02:15). With the leads deleted 2026-12-08 its main producers are gone.
- **Safety:** Makes a model call (Workers AI clef) on a path that was sold as deterministic; sends a token from ~/.openmausbot/config.json (t3-invented-gate-guard:763-837). Hard-codes the retired Drive/qerith repo and per-product leads. Writes to product ledger logs (:1024) while other scripts hold progress/<product>.records.lock (it takes the same lock, so no race).
- **Official t3 CLI / MCP / gh alternative:** none

#### `t3-ledger-archive`

- **Status:** LIVE. cron line 40 active; t3-ledger-archive.log last 2026-12-08T02:15Z (21 h, matches a nightly run); T3-WORKING-MODEL.md line 112: 'archives finished rows nightly and never removes an open row'.
- **Verdict:** keep. Active nightly; fix its product list (add sonari, riaklo; drop drive-and-other) when rebuilding.
- **Purpose:** Nightly archives finished rows out of progress/<product>.queue.md, resolved lines out of .blockers.md and 24 h-old lines out of <product>.log into progress/archive/, keeping every open row and any 'hold on main' line, and fails closed if an open row would vanish. --check-size reports ledgers over 30 KB.
- **When and why it runs:** 02:15 nightly; also callable with --check-size by other tools.
- **Trigger:** cron line 40 '15 2 * * *' active (flock .archive.lock, timeout 300, --json); cron line 93 is a different script (t3-owner-decisions) not this one
- **Callers:** cron line 40; test_t3_ledger_archive.py; nntune-ready-check and t3-prod-lag only share its progress/<product>.records.lock (comments at nntune-ready-check:193, t3-prod-lag:96); named in T3-WORKING-MODEL.md lines 13 and 112
- **Reads / writes:** reads and rewrites progress/<product>.queue.md, .blockers.md, .log for 7 products; appends progress/archive/<product>.*.<date>.md; takes progress/<product>.records.lock
- **T3 / GitHub touchpoints:** none (files only)
- **Order and dependencies:** Shares progress/<product>.records.lock with t3-reconcile, t3-prod-lag, nntune-ready-check and the invented-gate guard, so writers serialize. Runs 10 min before t3-housekeep. Open rows must survive for t3-owner-decisions (its cron is BASICS-commented).
- **Safety:** Rewrites ledger files other scripts and humans read (lock-protected, atomic replace). Gaps found: PRODUCTS (t3-ledger-archive:28) is the old 7-product list with retired drive-and-other and without sonari and riaklo, whose ledgers are 54 KB and 77 KB queues and a 52 KB blockers file, so they are never archived. The run exits 1 every night: breach 'two-web-next.queue.md: 39470 bytes > 30720' (log tail), and nothing reads that exit code.
- **Official t3 CLI / MCP / gh alternative:** none

#### `t3-retired-gate-guard`

- **Status:** LIVE. Scanner cron is BASICS-commented (retired-gate-guard.log last 2026-12-05T21:38Z, 73.6 h) but diff_hits() is imported by t3-prereview-check, which is in daily use (receipts file 23:13Z), and T3-WORKING-MODEL.md line 160 is a current rule ('Removed gates stay removed'). File was edited 2026-12-08T19:26Z (LEADS emptied, wakes go to the Engineering lead).
- **Verdict:** keep. Live as the import behind t3-prereview-check; the cron scanner half is dormant and can stay off.
- **Purpose:** Keeps gates the owner removed (retired-gates.json, e.g. waiting for IGDB written approval, RUM narrow scope) from returning: scans origin/main of the repos, progress ledgers, post-decision log lines and bot memories for sentences that name the subject, a gate word and a wait word, and wakes the text's owner (now the Engineering lead). Also exports diff_hits(), which t3-prereview-check imports to refuse a review receipt for added lines that bring a gate back.
- **When and why it runs:** The scanner part was every 10 min; diff_hits() runs whenever t3-prereview-check runs before a T0/T1 review.
- **Trigger:** cron line 59 '8-59/10 * * * *' COMMENTED (#BASICS-20261206) for the scanner; library use has no trigger of its own
- **Callers:** t3-prereview-check:303-322 loads this file by path and calls mod.diff_hits() (live: prereview-receipts.json written 2026-12-08T23:13Z, T3-WORKING-MODEL.md line 40 tells agents to run it); test_t3_prereview_check.py and test_t3_admit.py name it; test_t3_retired_gate_guard.py
- **Reads / writes:** scanner mode: reads retired-gates.json, git origin/main of repos in ~/t3-work (git fetch/grep/show), progress/*.md and *.log, ~/.openmausbot bot memory files; writes progress/retired-gates/state.json and resolved.jsonl and appends progress/<product>.log. diff_hits(): pure function on a diff string.
- **T3 / GitHub touchpoints:** openmausbot send (scanner only); git fetch of the work repos; no T3, no statev2
- **Order and dependencies:** t3-prereview-check must find this file next to it (or $T3_RETIRED_GATE_GUARD); retired-gates.json must exist. Scanner mode reads ledgers that t3-ledger-archive trims at 02:15.
- **Safety:** Scanner mode fetches origin/main of every product repo (retired-gate-guard:138) and sends wakes; both are off now. Library use is pure.
- **Official t3 CLI / MCP / gh alternative:** none

#### `t3-worktree-prune-deps`

- **Status:** LIVE. cron lines 23-24 active; worktree-prune.log newest 2026-12-08T23:15Z ('pruned=0 protected_active=2'); non-zero prunes today at 19:15, 19:35, 20:05, 21:40Z.
- **Verdict:** keep. Active, official-CLI based, fail-closed, tested; keep it.
- **Purpose:** Frees disk by rm -rf of node_modules and Rust target/ (next to a Cargo.toml) inside idle T3 task worktrees; never touches source, .git or uncommitted files.
- **When and why it runs:** Every 30 min (idle 180 min), every 5 min with idle 45 min when /home has under 60 GB free, and from t3-disk-autoclean at 82%+ (idle 60 or 30 min).
- **Trigger:** cron line 23 '*/30 * * * *' active; cron line 24 '*/5 * * * *' active but gated on free space under 60 GB
- **Callers:** cron lines 23, 24; t3-disk-autoclean:88; tests/test-t3-worktree-prune-deps.sh; named in RULES.md line 43
- **Reads / writes:** reads T3 thread state through bin/t3_official.py (the official `t3 thread list\|show` CLI, cached under progress/t3-official-cache); deletes node_modules and target dirs under ~/.t3/worktrees/*/*/; log progress/worktree-prune.log; lock /tmp/t3-worktree-prune.lock
- **T3 / GitHub touchpoints:** t3 CLI (official, via t3_official.py); no statev2, no websocket
- **Order and dependencies:** Shares /tmp/t3-worktree-prune.lock so cron line 23, line 24 and autoclean never overlap (second one exits 0). Needs the t3 server up: if the CLI read fails it aborts with exit 3 and prunes nothing.
- **Safety:** Can it remove a running thread's files? It removes only rebuildable dependency folders, never the worktree. Protected: any thread with status queued/preparing/starting/running plus its parent chain (t3_official.py:374-379), any thread created in the last 30 min, any worktree with a process cwd inside (prune-deps:37,55), and it re-reads T3 before each removal (:53); fail closed on read error (:35). Not protected: an OPEN thread that is idle (status completed/idle, waiting on the owner or CI) for the idle window; at the current 84% disk that window is 30 min, so its node_modules/target are deleted and the next run pays a full reinstall or cargo rebuild. Worktree-path cache (t3_official WORKTREE_MAP) is the mapping source, not T3's DB.
- **Official t3 CLI / MCP / gh alternative:** none for dependency folders; T3's storageCleanup setting only removes whole worktrees

#### `t3-worktree-remove-settled`

- **Status:** LIVE. Log fresh: 'done n=0' every 5 min through 2026-12-08T23:15Z (it runs because /home is 84%), and real removals today at 19:35Z (5), 22:05Z (2), 22:45Z (1); 795 'removed' lines in the log. Trigger is autoclean, not n8n or a T3 hook.
- **Verdict:** keep. Still removes worktrees nobody else cleans fast enough, uses only the official CLI and fails closed; revisit when T3's own cleanup covers the same ground.
- **Purpose:** Removes whole T3 worktrees (git worktree remove --force, fallback rm -rf) of threads that are settled, archived or deleted, when the tree is clean, every commit is on a remote, no process runs inside and nothing changed for IDLE_MIN minutes.
- **When and why it runs:** Only as step 5 of t3-disk-autoclean, i.e. every 5 min while /home is at 82%+ (idle 360 min, or 60 min at 83%+).
- **Trigger:** no cron line of its own; triggered by t3-disk-autoclean (cron line 96) at t3-disk-autoclean:105 via flock .autoclean-rs.lock
- **Callers:** t3-disk-autoclean:105 only (plus t3-worktree-remove-settled.test)
- **Reads / writes:** reads T3 state through t3_official.print_worktrees (official `t3 thread list\|show` CLI) and each worktree's git status/log; deletes whole worktrees under ~/.t3/worktrees; appends progress/worktree-remove-settled.log
- **T3 / GitHub touchpoints:** t3 CLI (official, via t3_official.py); git; no statev2
- **Order and dependencies:** Runs after prune-deps within autoclean. Needs the t3 server up (exit 3 and no-op otherwise). T3's own cleanup setting also removes settled worktrees (settings.json storageCleanup worktreeSettledAfterDays 0).
- **Safety:** Whole-worktree deletion, so it is the one to watch. A running thread's worktree is not removed in normal state: the thread is busy so it is 'open' (t3_official.py:389), and a worktree needs every thread on it settled/archived/deleted (remove-settled:20), clean tree, no unpushed commit, no process cwd inside (the agent's own cwd counts, :26) and no change for 60 to 360 min. Gaps: (1) it does not subtract the 'active' set, so a thread flagged settled while still running relies on the cwd and idle checks alone; (2) gitignored files (e.g. .env.local, local config) are not checked and go with the worktree (:23 uses status --porcelain, which hides ignored files); (3) a settled thread that is reopened later finds its worktree gone; (4) a thread whose project could not be read counts as open (kept), good. Overlaps T3's own storageCleanup (worktreeSettledAfterDays 0, worktreeAfterDays 3).
- **Official t3 CLI / MCP / gh alternative:** T3's built-in storageCleanup setting (~/.t3/userdata/settings.json: worktreeSettledAfterDays 0, worktreeOnMerge true, worktreeOnDelete true, worktreeAfterDays 3) already targets settled worktrees; this script is a disk-pressure fast path with stricter safety checks

#### `t3-disk-alert.test`

- **Status:** DEAD. Follows its script (t3-disk-alert, cron commented).
- **Verdict:** keep. Goes with t3-disk-alert; keep or drop together.
- **Purpose:** Bash test for t3-disk-alert with fake disk percentages and a fake alert sink (13 checks: no alert below 85, 8-min sustain rule, 6 h repeat, level step-up, per-mount).
- **When and why it runs:** Run by hand after editing t3-disk-alert.
- **Trigger:** none
- **Callers:** none found (named in RULES.md line 101 as '8/8')
- **Reads / writes:** temp dir only
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** needs t3-disk-alert next to it
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-disk-alert`

#### `t3-disk-autoclean.test`

- **Status:** LIVE. Follows t3-disk-autoclean (cron line 96 active).
- **Verdict:** keep. Goes with t3-disk-autoclean.
- **Purpose:** Bash test for t3-disk-autoclean on temp dirs with stub children: old tmp goes, fresh/open/protected stays, idle scratch/target-pool/cargo caches go, log gzip, high-tier idle windows (30/60), no-op below threshold, dedupe links node_modules/target but not .cache or incremental. 31 assertions.
- **When and why it runs:** Run by hand after editing autoclean.
- **Trigger:** none
- **Callers:** none found (RULES.md lines 102-105 cite it)
- **Reads / writes:** temp dirs only; its last block runs `crontab -l` read-only to check the autoclean line is */5
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** needs t3-disk-autoclean next to it; reads the live crontab
- **Safety:** reads the real crontab (t3-disk-autoclean.test, last block); otherwise isolated
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-disk-autoclean`

#### `t3-worktree-remove-settled.test`

- **Status:** LIVE. Follows t3-worktree-remove-settled (live via autoclean).
- **Verdict:** keep. Goes with t3-worktree-remove-settled.
- **Purpose:** Test on a bare origin plus 8 temp worktrees: only the settled clean pushed idle unused one is removed; dirty, untracked, unpushed, open, fresh, live-process and shared (one open thread) ones stay; unreachable T3 CLI removes nothing.
- **When and why it runs:** Run by hand after editing remove-settled.
- **Trigger:** none
- **Callers:** none found (RULES.md line 103 cites it)
- **Reads / writes:** temp dir only
- **T3 / GitHub touchpoints:** t3 CLI replaced by T3_OFFICIAL_FAKE fixture
- **Order and dependencies:** needs t3-worktree-remove-settled and bin/t3_official.py
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-worktree-remove-settled`

#### `test_omb_usage_guard.py`

- **Status:** DEAD. Follows omb-usage-guard (cron commented by BASICS).
- **Verdict:** drop. Drop with omb-usage-guard.
- **Purpose:** 31 unit tests for omb-usage-guard (daily token tiers, lead wake budget, forbidden models, long turns, Neon context bloat, state files) using fake usage/bots dirs.
- **When and why it runs:** Run by hand after editing omb-usage-guard.
- **Trigger:** none
- **Callers:** none found; t3-housekeep pins .bak names it cites
- **Reads / writes:** temp dirs; runs the script with OMB_USAGE_GUARD_FAKE
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** needs omb-usage-guard
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `omb-usage-guard`

#### `test_t3_housekeep.py`

- **Status:** LIVE. Follows t3-housekeep (cron lines 48, 148 active).
- **Verdict:** keep. Goes with t3-housekeep.
- **Purpose:** 12 unit tests for t3-housekeep (log rotation, pinned .bak kept, stray sweep, secret routing, 7-day expiry, off switch) in isolated temp roots.
- **When and why it runs:** Run by hand after editing t3-housekeep.
- **Trigger:** none
- **Callers:** none found; it is itself a pin source scanned by t3-housekeep
- **Reads / writes:** temp dirs; T3_HOUSEKEEP_* env keep it off the live tree
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** needs t3-housekeep
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-housekeep`

#### `test_t3_invented_gate_guard.py`

- **Status:** DEAD. Follows t3-invented-gate-guard (cron commented by BASICS).
- **Verdict:** drop. Drop with t3-invented-gate-guard.
- **Purpose:** 21 regression tests for t3-invented-gate-guard with a fake Workers AI server and real blocker wording from 2026-12-04/05 incidents.
- **When and why it runs:** Run by hand after editing the guard.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** temp dirs; local http server on an ephemeral port
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** needs t3-invented-gate-guard
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-invented-gate-guard`

#### `test_t3_ledger_archive.py`

- **Status:** LIVE. Follows t3-ledger-archive (cron line 40 active).
- **Verdict:** keep. Goes with t3-ledger-archive; only 6 tests, add one for the missing sonari/riaklo products.
- **Purpose:** 6 unit tests for t3-ledger-archive, including that an over-budget queue never loses an open row and release-pending rows are not archived.
- **When and why it runs:** Run by hand after editing t3-ledger-archive.
- **Trigger:** none
- **Callers:** none found; RULES.md lines 119-120 and 175 cite its tests
- **Reads / writes:** temp dir via T3_LEDGER_PROGRESS
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** needs t3-ledger-archive
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-ledger-archive`

#### `test_t3_retired_gate_guard.py`

- **Status:** LIVE. Follows t3-retired-gate-guard (live as the import behind t3-prereview-check).
- **Verdict:** keep. Goes with t3-retired-gate-guard.
- **Purpose:** 6 tests for t3-retired-gate-guard using the real 2026-11-29/30 sentences (IGDB wait, RUM narrow scope, 20M events allowance) that must trip, and correct statements that must not.
- **When and why it runs:** Run by hand after editing the guard or retired-gates.json; edited 2026-12-08T19:26Z.
- **Trigger:** none
- **Callers:** none found; RULES.md line 82 cites '6/6'
- **Reads / writes:** temp dirs and T3_RGG_FAKE sink
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** needs t3-retired-gate-guard and retired-gates.json
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-retired-gate-guard`

#### `tests/test-t3-worktree-prune-deps.sh`

- **Status:** LIVE. Follows t3-worktree-prune-deps (cron lines 23-24 active).
- **Verdict:** keep. Goes with t3-worktree-prune-deps.
- **Purpose:** Bash test (17 assertions) with a fake `t3 thread list\|show` fixture: idle node_modules pruned, source/.git untouched, recent, process-held, running, queued, preparing, just-launched and reviewer-child worktrees kept, and a failing T3 CLI prunes nothing and exits non-zero.
- **When and why it runs:** Run by hand after editing t3-worktree-prune-deps.
- **Trigger:** none
- **Callers:** none found (RULES.md line 43 cites it)
- **Reads / writes:** temp dirs only
- **T3 / GitHub touchpoints:** T3_OFFICIAL_FAKE fixture, no real t3
- **Order and dependencies:** needs t3-worktree-prune-deps and bin/t3_official.py
- **Safety:** none. Does not test the settled/archived 'done' branch (prune-deps:44) or the Cargo target/ path.
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-worktree-prune-deps`

#### `tests/test_cliproxy_reset_priority.py`

- **Status:** LIVE. Follows cliproxy-reset-priority (cron line 78 active).
- **Verdict:** keep. Goes with cliproxy-reset-priority; drop together if the Claude half is dropped.
- **Purpose:** 14 unit tests for cliproxy-reset-priority ranking (soonest reset first, 80%+ after roomy accounts, spent at the bottom, paid account capped at 88%, never disables, band reuse, cron gating).
- **When and why it runs:** Run by hand after editing the script.
- **Trigger:** none
- **Callers:** none found; RULES.md line 183 cites test_nearly_full_accounts_go_after_roomy
- **Reads / writes:** pure functions and temp dir; no network
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** needs cliproxy-reset-priority
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `cliproxy-reset-priority`

### Optimisation loops and capability map

#### `codepass-rules.yml`

- **Status:** DEAD. Follows t3-codepass; no other reader (grep over bin).
- **Verdict:** drop. Dies with t3-codepass.
- **Purpose:** ast-grep rule set (loop-d1, loop-db, loop-fetch, loop-r2 for TS/TSX/Rust) that t3-codepass runs to find DB/D1/R2/fetch calls inside loops.
- **When and why it runs:** Read by t3-codepass at every pass.
- **Trigger:** none
- **Callers:** t3-codepass (RULES variable, t3-codepass:52); RULES.md:75 also names a `bin/codepass-rules/` directory that does not exist.
- **Reads / writes:** Read-only input.
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Consumed only by t3-codepass.
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none

#### `home-line-shape`

- **Status:** UNSURE. Cron commented. The container `mcp-resi-vpn` has been up since 2026-10-31T05:36Z (docker inspect), so the Dec 2 qdisc most likely still applies. If the container restarts, the cap is gone until someone runs this. Cannot confirm the qdisc without sudo (not allowed).
- **Verdict:** keep (owner call). Tiny one-shot that matters only after a container restart; keep as a manual re-apply or fold into the container's start-up.
- **Purpose:** Caps the owner's home-line proxy container (mcp-resi-vpn) at 700 Mbit/s toward this server using a tc tbf qdisc inside the container's network namespace so T3, CLIProxy and n8n keep ~30% of the 1 Gb card. Idempotent; a no-op if the qdisc is already applied or the container is not running.
- **When and why it runs:** Every 5 minutes, to re-apply the cap after a container restart.
- **Trigger:** cron line 74 '*/5' commented BASICS2-20261206; n8n none
- **Callers:** none found; RULES.md:95 describes the 700 Mbit/s ceiling as `bin/home-line-shape`
- **Reads / writes:** Reads docker inspect; writes a kernel tc qdisc on mcp-resi-vpn eth0 (via sudo nsenter). ~/.cache/page-reader/shape.log is empty (2026-12-02).
- **T3 / GitHub touchpoints:** docker, sudo nsenter, tc
- **Order and dependencies:** Must run after any restart of mcp-resi-vpn (page-reader's home route depends on that container).
- **Safety:** Needs passwordless sudo for nsenter+tc (home-line-shape:9-10); changes live network shaping of the container used by page-read. Not T3.
- **Official t3 CLI / MCP / gh alternative:** none (could be a docker/compose tc setting or a systemd unit on container start)

#### `page-read`

- **Status:** LIVE. Active per-minute cron for its browser pool (line 109; pid 2724099 running, 3.8 days) and current rules name it. Last agent command in transcripts 2026-12-06 05:33Z mtime bound.
- **Verdict:** keep. Actively scheduled and owner-mandated.
- **Purpose:** Absolute symlink to $T3_HANDOFF/tools/page-reader/page-read, the shared live web-page reader: a wrapper that execs the page-reader venv Python (`page_reader.py`) to fetch a URL as markdown/text/html/json, trying the home line Camoufox pool first, with --require, --tier, --fresh and --stats. The target's tree is not inventoried here.
- **When and why it runs:** Any agent or bot that needs to read a public web page (RULES.md:95,138, WORKING-MODEL:17).
- **Trigger:** none for the symlink; the page-reader warm pool `browser_pool.py` runs from ACTIVE cron line 109 every minute (the canary lines 66 and 67 are BASICS2-commented)
- **Callers:** agents/bots by hand and by MCP `page-reader-mcp` (registered in ~/.codex/config.toml per README); ~/.local/bin/page-read and /usr/local/bin/page-read are links to the same target; brief-footer game-data-api.md; RULES.md:95,138; T3-WORKING-MODEL.md:17
- **Reads / writes:** Target reads its config/secrets under ~/.config/page-reader and writes usage logs and ~/.cache/page-reader (not inspected).
- **T3 / GitHub touchpoints:** outbound HTTP via the home-line proxy (mcp-resi-vpn)
- **Order and dependencies:** Depends on the warm browser pool (cron line 109) and the mcp-resi-vpn container; home-line-shape caps the line.
- **Safety:** none for the symlink; reads of public pages go through the owner's residential line (policy in WORKING-MODEL:17).
- **Official t3 CLI / MCP / gh alternative:** none (WebFetch/ctx tools exist per harness but this is the owner-mandated reader)

#### `t3-can-do`

- **Status:** LIVE. Run by an agent in a nntunev2 thread on 2026-12-08 (transcript mtime 22:31Z); symlink -> t3-capmap.
- **Verdict:** keep. Live agent-facing lookup.
- **Purpose:** Symlink to t3-capmap; the program name `t3-can-do` selects the credential-lookup mode (exit 0 and list files that can do it, exit 1 if none).
- **When and why it runs:** Any thread that needs a token or sign-in before asking for one; the agent guard's secret-card block tells threads to run it.
- **Trigger:** none
- **Callers:** ~/.agents/guard/agent_guard.py:48-51 (text), RULES.md:87, T3-WORKING-MODEL.md:128; run by agents (2026-12-08 22:31Z)
- **Reads / writes:** Reads capmap/capabilities.json only.
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Needs capmap build first (map from 2026-12-05 04:15Z).
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none

#### `t3-capmap`

- **Status:** LIVE. Its can-do face is used by agents (transcripts: t3-can-do commands as late as 2026-12-08 22:31Z in a nntunev2 thread) and named in the guard message. `build` trigger is BASICS2-commented; capmap.log last write 2026-12-05 04:15Z.
- **Verdict:** keep. Small, no-AI, and the guard message depends on it; refresh trigger is the open question.
- **Purpose:** Builds a map of what each credential file in ~/secure-drop can do (names only, never values) by live-checking Cloudflare token policies, PlanetScale endpoints, GitHub scopes and Neon, writes capmap/capabilities.json; also implements `t3-can-do` (which files can do X) and `t3-owner-gate` (deterministic ALLOW/BLOCK of a proposed owner question, optional PreToolUse hook mode) by program name.
- **When and why it runs:** `build` daily 04:15Z; `t3-can-do <provider> <what>` whenever a thread or MausBot needs a credential; `gate` when a bot wants to ask the owner.
- **Trigger:** cron line 63 'daily 04:15 build' commented BASICS2-20261206; n8n none
- **Callers:** t3-can-do/t3-owner-gate symlinks; t3-owner-waits loads it (t3-owner-waits:54-56, gate); ~/.agents/guard/agent_guard.py:48-51,1634-1636 (message text tells threads/MausBot to run it); RULES.md:87,89; test_t3_capmap.py
- **Reads / writes:** Reads every file in secure-drop (parse_env, values used only to call provider APIs), capmap/capabilities.json. Writes capmap/capabilities.json (0640, via tmp+replace) and optionally progress/owner-gate.log (does not exist: hook mode never ran).
- **T3 / GitHub touchpoints:** Cloudflare, PlanetScale, GitHub, Neon HTTPS read endpoints (credential verification)
- **Order and dependencies:** `build` must precede can-do queries; map last built 2026-12-05 04:15Z so new secure-drop files are invisible to can-do.
- **Safety:** `build` reads every secure-drop credential, including the Cloudflare global API key, and calls provider APIs with them (t3-capmap:171-205). Output keeps names only; capabilities.json is mode 0640. Not a T3 touchpoint.
- **Official t3 CLI / MCP / gh alternative:** none

#### `t3-climb`

- **Status:** UNSURE. Only trigger (line 54) is BASICS-commented; progress/climb-pick.log last write 2026-12-04 04:20Z. Current rule text still tells climb threads to use it (WORKING-MODEL §22, RULES.md:76) and two climbs are still status 'climbing': two-bot-next-ceil-db-rtt-3 (last write 2026-12-04 22:35Z) and two-web-next-event-rtts-10x (2026-11-30). No agent run in transcripts after 2026-12-06 ~01:00Z (a replay-case copy).
- **Verdict:** keep (owner call). Owner policy 2026-11-30 and two open climbs; but settle first whether hill-climbs are still wanted under 'back to basics', then close the two stale climbs (`status` -> aborted) or drop the tool.
- **Purpose:** Measured hill-climb driver: frames one climb (project, metric, target), runs the project's protected harness for an A/A baseline and per-round commits, decides keep/revert/void by noise band, guards and mechanism counters, and enforces stop rules and budgets. `pick` proposes at most one CLIMB-* queue row a week; `screen` asks Clef (Cloudflare Workers AI) to rank hypotheses. Never edits code; scores are only harness numbers.
- **When and why it runs:** `pick` weekly Mon 07:45Z (after optloop). `new/baseline/ready/screen/measure/confirm/attach/status/list/check` are run by the HoE and by the one T3 climb thread per WORKING-MODEL §22.
- **Trigger:** cron line 54 'weekly Mon 07:45 pick' commented BASICS-20261206; n8n none
- **Callers:** test_t3_climb.py; rule text only: T3-WORKING-MODEL.md:146 (§22), RULES.md:76; ~/.openmausbot/bots.json contains the name (thread history). climb thread prompt prompts/climb-thread.md.
- **Reads / writes:** Reads climb/config.json, climb/climbs/*/climb.json, progress/optloop/<product>/ snapshots, repo origin/main files for the backend check, Claude/Codex session transcripts (thread token budget), ~/.openmausbot/config.json decider token. Writes climb/climbs/<id>/{climb.json,CLIMB.md,results.tsv,runs/}, progress/<product>.queue.md (queue_add:938-951, no lock), progress/<product>.log, git worktrees under /var/tmp/climb.
- **T3 / GitHub touchpoints:** t3 CLI (t3_official.thread via `t3 thread show --json`), Cloudflare Workers AI HTTP (Clef model), git worktree/fetch, runs per-project harness scripts (Postgres/Docker)
- **Order and dependencies:** `pick` reads optloop snapshots and t3-prodfacts (subprocess `t3-prodfacts check --repo`, t3-climb:80-95); needs climb/config.json (edited 2026-12-08 19:26:41Z). Harness runs hold climb/locks/harness-<name>.lock so only one runs per project.
- **Safety:** Runs `git worktree add --detach` in the project repo and executes the harness at t3-climb:223-228 (arbitrary project code, Postgres on this host); lock-less queue write at t3-climb:938-951; Clef model call at t3-climb:635-642 reading the Workers AI token from ~/.openmausbot/config.json (no AI in the 'no AI polling' sense only if climbs are off). No T3 DB, no RPC.
- **Official t3 CLI / MCP / gh alternative:** none (T3 CLI/MCP have no measurement-harness concept; `t3 thread show` is already used for token counts)

#### `t3-codeindex`

- **Status:** LIVE. Half live: `--status` has a live caller (t3-project-parity, edited 2026-12-08 19:26Z, called from apply.sh via check_team.py:830). The indexing trigger is BASICS2-commented; state.json last write 2026-12-06 02:40Z (~68 h), so the index is stale.
- **Verdict:** keep. Keep `--status` for parity or delete parity's code-graph rule at the same time; re-enable the */20 refresh only if the graph is still wanted.
- **Purpose:** Keeps the codebase-memory MCP index of every active repo on its latest origin/main: fetch, git-archive a clean snapshot into /var/tmp/cbm-main/<repo>, run `codebase-memory-mcp cli index_repository`, record sha in progress/codeindex/state.json. `--status` only reports whether each repo's indexed sha equals origin/main.
- **When and why it runs:** Every 20 minutes (indexing); `--status --json` is read by t3-project-parity on every parity run.
- **Trigger:** cron line 56 '*/20' commented BASICS2-20261206; n8n none
- **Callers:** t3-project-parity:117 (`--status --json`, live path via apply.sh -> check_team.py -> parity.check()); bot skill t3-new-project and NEW-PROJECT-CHECKLIST.md:11 tell new projects to be indexed
- **Reads / writes:** Reads progress/optloop/config.json via t3-prodfacts.repos_map (SourceFileLoader, t3-codeindex:45), repos in ~/t3-work. Writes progress/codeindex/state.json, /var/tmp/cbm-main/<repo>, and the codebase-memory-mcp index store. Runs `git fetch origin main` in the shared t3-work clones.
- **T3 / GitHub touchpoints:** git fetch, codebase-memory-mcp CLI
- **Order and dependencies:** Depends on t3-prodfacts (library import). Parity's 'code graph' gap requires every active repo to appear in state.json, so with the refresh off a NEWLY added project can never satisfy parity.
- **Safety:** `git fetch` into shared t3-work clones concurrently with agents (ref update only, harmless). Writes only under progress/codeindex and /var/tmp.
- **Official t3 CLI / MCP / gh alternative:** MCP tool codebase-memory-mcp `index_repository` / `detect_changes` (the MCP says the session project auto-refreshes); `t3` CLI has nothing equivalent.

#### `t3-codepass`

- **Status:** DEAD. DEAD-candidate: only trigger is BASICS-commented; progress/codepass/REPORT.md last write 2026-12-05 05:20Z (~90 h); no live caller and no current rule telling agents to run it (RULES.md:75 is a description of the retired cron). Last agent run in transcripts 2026-12-06 03:22Z mtime bound.
- **Verdict:** drop. Switched off by the owner 'remove it all' order with no caller; the AI-judged proactive pass is the opposite of back-to-basics.
- **Purpose:** Proactive code-improvement pass: for at most one project a day, snapshots origin/main, runs ast-grep cost rules (codepass-rules.yml), knip and heavy-asset/CI-concurrency checks, weights by Cloudflare CPU, then asks Clef (Workers AI) to judge a shortlist of <=8 and queues <=3 IMP-* rows.
- **When and why it runs:** Daily 05:20Z, exits in seconds unless a project is due (7-14 days and enough new commits).
- **Trigger:** cron line 52 'daily 05:20' commented BASICS-20261206 (pass 2: 'queues lead rows'); n8n none
- **Callers:** test_t3_codepass.py only (RULES.md:75 describes it but nothing invokes it)
- **Reads / writes:** Reads progress/codepass/config.json + state.json, progress/optloop/config.json, codepass-rules.yml, repos in ~/t3-work (git archive), ~/.openmausbot/config.json decider token. Writes progress/codepass/{state.json,REPORT.md,<product>/<date>.json}, progress/<product>.log, progress/<product>.queue.md (queue_add:316-330, no lock).
- **T3 / GitHub touchpoints:** Cloudflare Workers AI HTTP (Clef), Cloudflare analytics HTTP (via t3-optloop module), git
- **Order and dependencies:** Loads t3-optloop as a module (t3-codepass:203) for Cloudflare reads; its IMP rows later gave t3-optloop 'before/after' metrics.
- **Safety:** Model call (Clef) on a shortlist (t3-codepass:243-282) and lock-less queue write (t3-codepass:316-330). Does not touch T3.
- **Official t3 CLI / MCP / gh alternative:** none

#### `t3-optloop`

- **Status:** UNSURE. Both cron lines are #BASICS2-20261206. Last report write progress/optloop/REPORT.md 2026-12-05 14:22Z; newest snapshot tree file 2026-12-05 23:44Z. The 'fresh 3.8 h' state file is progress/optloop/config.json (mtime 2026-12-08 19:26:41Z), a HAND/AGENT EDIT not a run: same second as prod-lag.json (19:26:41) and climb/config.json (19:26:41), and t3-project-parity (19:26:58); RULES.md:197 (2026-12-08) says the optloop/prod-lag/climb configs were retargeted to 'Engineering lead' after the lead bots were deleted. Nothing runs t3-optloop now (no systemd, no n8n, no active cron; no process). Transcript run evidence last 2026-12-06 00:39Z. Retired README (retired/20261207-statev2-readers/README.md) still calls it 'still live and ported'.
- **Verdict:** keep (owner call). Its config.json is the live product registry and the owner's Cost/Perf/CX loop is still cited in RULES.md:74, but decide with the owner whether the weekly loop comes back; 1,615 lines is not worth porting until then.
- **Purpose:** Weekly Cost/Performance/CX collector for every active product (no AI): GitHub Actions minutes and USD, lead token usage, T3 thread counts and failure causes, public TTFB and error rate, Cloudflare Workers/R2/D1 usage. Writes a dated snapshot per product and one REPORT.md, and appends at most one deduplicated OPT-* queued row to the product queue when a metric regresses >20% week over week or a finding has real money behind it. Also used as a library (cf_creds, queue_add, log) by t3-codepass and t3-velmora-cx.
- **When and why it runs:** Weekly Mon 07:30Z (full run), daily 07:20Z `--job-cost-only` (per-release Cloudflare job-cost receipt), and on demand with `--bot-cx` / `--bot-deploy-reliability` to print TWO bot metrics. Meant to give the lead an evidence-backed OPT row instead of synthetic optimisation work.
- **Trigger:** cron line 51 'weekly Mon 07:30' commented BASICS2-20261206; cron line 97 'daily 07:20 --job-cost-only' commented BASICS2-20261206; n8n none. NOTE active cron line 120 (Mon 07:50) is a DIFFERENT program (game-data-api `optloop-scorecard.mjs`) that only READS progress/optloop/REPORT.md.
- **Callers:** t3-codepass:203 (SourceFileLoader, reuses Cloudflare reads), t3-velmora-cx:80 (SourceFileLoader, queue_add/log/cf_creds), test_t3_optloop.py; shared registry progress/optloop/config.json is read by t3-project-parity:144, t3-codeindex (via t3-prodfacts), t3-prodfacts:58, t3-pqc-tls-guard:58, t3-retired-gate-guard:115, t3-codepass:92. Cron line 120 reads REPORT.md.
- **Reads / writes:** Reads progress/optloop/config.json, bin/t3-admit.caps.json, progress/admit/*.admitted.log + *.pending.jsonl, ~/.openmausbot/usage/*.jsonl, secure-drop/cf-optloop-analytics-ro.env, bot metrics token file named in config. Writes progress/optloop/<product>/<date>.json, progress/optloop/REPORT.md, progress/optloop/<product>/JOB-COST.md + job-cost/<date>.json, appends progress/<product>.log, read-modify-writes progress/<product>.queue.md (queue_add:787-801).
- **T3 / GitHub touchpoints:** t3 CLI (via t3_official.py: `t3 thread list\|show --json`), gh api (org billing usage, graphql), Cloudflare GraphQL/Analytics Engine HTTP (read-only token), public HTTP probes, TWO bot metrics HTTP
- **Order and dependencies:** Needs progress/admit logs from t3-admit and optloop/config.json. Downstream: t3-climb pick reads optloop snapshots (optloop_latest, t3-climb:883); active cron line 120 reads REPORT.md. Old schedule order Mon 07:30 optloop -> 07:45 climb pick -> 07:50 scorecard. Job-cost daily 07:20 used lock /tmp/t3-optloop.lock (shared with the weekly run).
- **Safety:** Read-modify-write of progress/<product>.queue.md with no lock (t3-optloop:787-801) while the Engineering lead edits the same file (nntunev2.queue.md mtime 2026-12-08 19:32) and other tools append to it: a lost update is possible. Reads a Cloudflare token and bot metrics token from secure-drop (never printed). Only t3-velmora-cx takes a lock (velmora.queue.md.lock) and optloop does not honour it.
- **Official t3 CLI / MCP / gh alternative:** Partly: `t3 thread list\|show --json` for thread counts (already used); `gh api` for billing (already used). No official tool for the Cloudflare/TTFB/OPT-row loop.

#### `t3-owner-gate`

- **Status:** UNSURE. progress/owner-gate.log does not exist, so `--hook` mode never ran; t3-owner-waits (--notify) is itself BASICS-off (ROLLBACK.md list). Only a text mention in a guard message keeps it referenced.
- **Verdict:** keep (owner call). Zero-cost symlink to code that stays anyway; drop the symlink only if the guard message and t3-owner-waits stop naming it.
- **Purpose:** Symlink to t3-capmap; the program name selects `gate`: deterministic ALLOW/BLOCK on whether text is one of the four owner questions, `--hook` for a PreToolUse event.
- **When and why it runs:** Meant to run as a hook on ask_user / message_person / request_credential / request_sign_in; also loaded as a function by t3-owner-waits.
- **Trigger:** none
- **Callers:** t3-owner-waits (module call, classify()), agent_guard.py:1636 message text; no hook wiring found in ~/.claude settings (grep empty)
- **Reads / writes:** Reads capmap/capabilities.json; would write progress/owner-gate.log (file does not exist).
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Needs capmap build.
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none

#### `t3-pqc-tls-guard`

- **Status:** UNSURE. Cron BASICS2-commented; progress/pqc-tls-guard.json last written 2026-12-05 05:40Z (~90 h). Checklist and RULES.md:110 are current rules that tell agents to run `--product P` by hand, but the last agent run in transcripts is 2026-12-05 23:30Z.
- **Verdict:** keep (owner call). Owner's PQC order stands and the guard is read-only on code; only the schedule is off.
- **Purpose:** Guard for the owner's post-quantum TLS order: scans origin/main of each repo for classic-only rustls (no aws-lc-rs/ml-kem), ring/rustcrypto providers without X25519MLKEM768, TLS1.2-only pins, and own-TLS repos with no ClientHello test. Compares with pqc-tls-guard.json: findings are 'pending' while the project's PQC row is open, 'regression' once done or unregistered.
- **When and why it runs:** Daily 05:40Z with `--fix --json`; by hand `--product P` in the new-project checklist (exit 0 required).
- **Trigger:** cron line 91 'daily 05:40 --fix' commented BASICS2-20261206; n8n none
- **Callers:** NEW-PROJECT-CHECKLIST.md:12,16 (tells agents to run it), PQC-INVENTORY.md:8, RULES.md:110; test_t3_pqc_tls_guard.py
- **Reads / writes:** Reads progress/optloop/config.json, pqc-tls-guard.json, progress/<product>.queue.md, git origin/main of repos in t3-work. With the cron line writes progress/pqc-tls-guard.json (.tmp then mv). `--fix` writes (see safety).
- **T3 / GitHub touchpoints:** git fetch/ls-tree/show/grep
- **Order and dependencies:** Needs optloop/config.json repos list; a regression needs the project's PQC row marked done in its queue.md first.
- **Safety:** `--fix` (only when a project is 'regression' or 'unregistered' AND has findings): appends ONE `\| PQC-REGRESS \|` row to progress/<product>.queue.md and one line to progress/<product>.log (t3-pqc-tls-guard:129-148). Unlocked read-modify-write of the queue the lead edits. Skips if an open PQC-REGRESS row exists. It never edits repos. Always `git fetch origin main` in t3-work clones unless `--no-fetch`.
- **Official t3 CLI / MCP / gh alternative:** none

#### `t3-prodfacts`

- **Status:** LIVE. Live by import and rule: called by t3-codeindex --status (parity) and t3-climb, and WORKING-MODEL §23 still requires Production facts. Hourly trigger is BASICS2-commented (progress/prodfacts.log empty since 2026-12-06 02:25Z); records last written 2026-12-06 ~02:13Z; last agent run in transcripts 2026-12-06 02:10Z mtime bound.
- **Verdict:** keep. Small, deterministic, 10 tests, and parity/codeindex import it.
- **Purpose:** Deterministic drift check of the '## Production facts' section in each repo's AGENTS.md: every cited `path:LINE` snippet must still be on that line at origin/main (moved = warning, missing = FAIL). `section` prints the section for briefs; `fix-lines` rewrites moved line numbers in a draft; `--record` writes progress/prodfacts/<repo>.json.
- **When and why it runs:** Hourly :13 (check --all --fetch --record). By hand: agents run `t3-prodfacts check --repo R` before and after editing AGENTS.md Production facts (WORKING-MODEL §23).
- **Trigger:** cron line 57 'hourly :13' commented BASICS2-20261206; n8n none
- **Callers:** t3-codeindex:45 (imports repos_map), t3-climb:80-95 (subprocess gate before frame/baseline/pick), t3-project-parity wiring check (needs progress/prodfacts/<repo>.json), agents by hand; rule text T3-WORKING-MODEL.md:147 (§23), RULES.md:77.
- **Reads / writes:** Reads progress/optloop/config.json, prodfacts.json, git origin/main of repos in t3-work. Writes progress/prodfacts/<repo>.json (record:177-190), appends failures to progress/<product>.log, optional AGENTS.md draft (fix-lines:213).
- **T3 / GitHub touchpoints:** git (fetch only with --fetch)
- **Order and dependencies:** Produces the per-repo records that t3-project-parity requires (gap 'no drift record yet') and that t3-climb gates on. With the hourly record off, a new repo never gets a record unless someone runs `check --record` by hand.
- **Safety:** none (read-only on repos; no network except optional fetch)
- **Official t3 CLI / MCP / gh alternative:** none

#### `t3-project-parity`

- **Status:** LIVE. Live caller: check_team.py (apply.sh path); source edited 2026-12-08 19:26:58Z for the lead consolidation (RULES.md:197). Cron is BASICS2-commented, so progress/project-parity.json is 69 h old and still reports ok=false with 5 gaps from before 2026-12-08.
- **Verdict:** keep. Live in the apply gate; but the checks that depend on switched-off producers should be relaxed with them.
- **Purpose:** Checks that every active product (launch.json minus retired) is registered in every per-project tool: registry files, per-product folders, the code graph, optloop/codepass/prod-lag/admit-caps entries, repo clones, prodfacts records, queue/log/brief-footer files, and (when config names a lead) that the lead bot exists with person tools denied. Prints or writes a gap list.
- **When and why it runs:** Hourly at :07 to write progress/project-parity.json; at team apply time via `mausbot-ops/team/apply.sh` (check_team.py imports it and blocks apply on gaps); by hand with `--product P` for the new-project checklist.
- **Trigger:** cron line 75 'hourly :07' commented BASICS2-20261206; n8n none
- **Callers:** mausbot-ops/team/checks/check_team.py:821-870 (SourceFileLoader, run by apply.sh:5); t3-status-brief:719-731 reads its JSON output; NEW-PROJECT-CHECKLIST.md:5,18; bot skill t3-new-project
- **Reads / writes:** Reads launch.json, bin/active_products, crontab -l (subprocess), progress/*, t3-codeindex --status output, optloop/codepass/prod-lag/caps config, ~/.openmausbot/bots.json, bin/t3-boat-pr-overflow source. Writes only stdout (cron redirected to progress/project-parity.json.tmp then mv).
- **T3 / GitHub touchpoints:** crontab -l (read), t3-codeindex subprocess; no T3, no gh
- **Order and dependencies:** Consumes outputs of t3-codeindex (state.json) and t3-prodfacts (records), so those two must have run for each new repo or parity reports a permanent gap. t3-status-brief shows its JSON with no age check.
- **Safety:** Can block `apply.sh` (team apply) on gaps whose producers are switched off (codeindex, prodfacts records). t3-status-brief prints the stale 69 h file as current (t3-status-brief:719-731).
- **Official t3 CLI / MCP / gh alternative:** none

#### `t3-stack-guard`

- **Status:** DEAD. Cron commented; no caller; stack-guard/nntunev2.json last write 2026-12-06 02:45Z and it is `[]` (nothing left drafted by it). Last use in transcripts 2026-12-06 00:37Z.
- **Verdict:** drop. Off since 2026-12-06, no caller, and nothing left drafted; the 2026-12-03 CI-capacity rule it enforced is gone with back-to-basics.
- **Purpose:** Keeps only the bottom PR of a stacked chain ready for review: marks non-draft PRs whose base is not main as draft (`gh pr ready --undo`), and marks them ready again once retargeted to main, only for PRs it drafted itself (state in progress/stack-guard/<product>.json).
- **When and why it runs:** Every 5 minutes for NNTune only (HoE decision 2026-12-03 to save shared CI capacity).
- **Trigger:** cron line 79 '*/5 nntunev2' commented BASICS2-20261206 ('stack guard' in pass 3); n8n none
- **Callers:** none found (no script, doc or skill names it)
- **Reads / writes:** Reads/writes progress/stack-guard/<product>.json (tmp + os.replace), appends progress/<product>.log.
- **T3 / GitHub touchpoints:** gh pr list / gh pr ready (-R TogetherWeOwn/nntunev2)
- **Order and dependencies:** Standalone; relied on ci.yml's draft-pass behaviour.
- **Safety:** Changes other people's PR draft state with `gh pr ready --undo` (t3-stack-guard:34-35), outside T3's PR watching; a thread's own watch can see its PR flip to draft. Not run now, nothing is left drafted.
- **Official t3 CLI / MCP / gh alternative:** `gh pr ready [--undo]` is the primitive; a GitHub ruleset or branch protection is the proper enforcement. No T3 equivalent.

#### `t3-standards-refresh`

- **Status:** DEAD. EXPIRES="2026-11-29T00:00:00Z" in the script; no cron line; progress/standards-refresh.log last write 2026-12-04 04:20Z; only RULES.md history rows mention it.
- **Verdict:** drop. Self-expired 9 days ago; keep only its lesson (RULES.md:56).
- **Purpose:** One-off from 2026-11-26: after the org 'PR standards' ruleset repin, close+reopen every eligible open PR on the same head so a fresh standards run exists (up to 10 in flight), under the t3-prwatch lock.
- **When and why it runs:** Was every 5 minutes; it self-expires at 2026-11-29T00:00:00Z and then exits 0 doing nothing.
- **Trigger:** none (no crontab line, not even commented; script self-expired EXPIRES=2026-11-29)
- **Callers:** test_t3_standards_refresh.py only
- **Reads / writes:** Reads progress/admit/prwatch/*.json and required-contexts.json; writes progress/admit/standards-refresh.json, appends progress/standards-refresh.log.
- **T3 / GitHub touchpoints:** gh api / gh pr close / reopen (REST PATCH state=open)
- **Order and dependencies:** Took progress/admit/.prwatch.lock so t3-prwatch never saw the closed state.
- **Safety:** Closes and reopens other threads' PRs (restarts their CI) under t3-prwatch's lock (t3-standards-refresh:138-152): bypasses T3 PR watching by design and races the watcher if the lock is not honoured. Inert now.
- **Official t3 CLI / MCP / gh alternative:** none (GitHub has no same-head re-trigger of an org required workflow after a repin; this was the workaround)

#### `t3-trace`

- **Status:** LIVE. Run by agents on 2026-12-08 (transcript mtime 23:19Z); named in the current working model.
- **Verdict:** keep. Actively used and a read-only wrapper over a single API.
- **Purpose:** Looks up one correlation ID (Cloudflare Ray ID, request ID, Discord interaction ID, TWO bot 13-char Ref) in Cloudflare Workers Logs, Traces and Container Logs through the read-only Workers Observability API, with masked, allowlisted output. Exit 0 match, 1 none, 2 invalid or incomplete.
- **When and why it runs:** By hand: any agent or lead debugging a production error from an id a user reports; T3-WORKING-MODEL.md:122 (item 13c) and :148 (item 24) name `t3-trace <ref>` for read-only production log reads.
- **Trigger:** none (on-demand tool)
- **Callers:** agents by hand (transcripts: run today, last 2026-12-08 23:19Z in a nntunev2 thread); T3-WORKING-MODEL.md:122,148; test_t3_trace.py; t3-optloop mentions only the env file name via cron line 118's different reader.
- **Reads / writes:** Reads ~/secure-drop/t3-trace-workers-observability-read.env (checks mode 0600, refuses symlinks, t3-trace:102-105). Writes nothing.
- **T3 / GitHub touchpoints:** Cloudflare API HTTPS (telemetry query endpoints), read-only
- **Order and dependencies:** None; env credential file is shared with the ACTIVE cron line 118 (read-billing-reconciliation.mjs), so rotating it affects both.
- **Safety:** none (reads a secret file but never prints it; output allowlisted/masked)
- **Official t3 CLI / MCP / gh alternative:** Cloudflare MCP server exists but is unauthenticated in this session; no `t3`/`gh` alternative.

#### `t3-velmora-cx`

- **Status:** DEAD. DEAD-candidate: only trigger commented BASICS2-20261206; newest daily output progress/optloop/velmora-cx/2026-12-04.json (run 2026-12-05 07:10Z); no live caller; last agent run in transcripts 2026-12-05 23:46Z (manual).
- **Verdict:** drop. Single-product readback that was switched off with the rest; restore only if the owner wants Kofra CX SLO numbers again.
- **Purpose:** Daily Velmora (Kofra) CX readback: loads cx_readback.py from velmora origin/main, runs it for yesterday and the trailing 7 days with the optloop read-only analytics token, adds a tenant-downloads section, writes progress/optloop/velmora-cx/<day>.{json,md}, one log line, and queues one OPT-CXSLO row while a 7-day verdict is FAIL.
- **When and why it runs:** Daily 07:10Z (10X-CXSLO step 1).
- **Trigger:** cron line 92 'daily 07:10' commented BASICS2-20261206; n8n none
- **Callers:** none found (RULES/working model do not name it)
- **Reads / writes:** Reads secure-drop/cf-optloop-analytics-ro.env (via t3-optloop.cf_creds), ~/t3-work/velmora origin/main, runs t3-velmora-cx-tenants.py. Writes progress/optloop/velmora-cx/*, progress/velmora.log, progress/velmora.queue.md (with its own lock velmora.queue.md.lock).
- **T3 / GitHub touchpoints:** git fetch (shared t3-work/velmora clone), Cloudflare analytics HTTP, Kofra production Postgres read-only via the tenants helper, Kofra S3 admin HTTP
- **Order and dependencies:** Imports t3-optloop as a module (queue_add, log, cf_creds, PROGRESS). Ran 10 minutes before the daily optloop job-cost run.
- **Safety:** Takes flock on velmora.queue.md.lock but the other queue writers (optloop, codepass, climb, pqc guard) do not, so the lock protects nothing against them. Reads a Kofra bearer-token header file at ~/velmora-build/scratch/accb/hdr (via the helper) and a read-only Postgres env file: secrets stay outside the repo, none printed.
- **Official t3 CLI / MCP / gh alternative:** none

#### `t3-velmora-cx-tenants.py`

- **Status:** DEAD. Follows t3-velmora-cx; no other caller.
- **Verdict:** drop. Dies with t3-velmora-cx.
- **Purpose:** Helper run by t3-velmora-cx in the Velmora venv Python: reads the managed-tenant roster from the Kofra production Postgres with the read-only role (hashed tenant aliases, max 100) and the closed-day and 7-day download aggregates from the S3 admin API, printing JSON.
- **When and why it runs:** Only as a subprocess of t3-velmora-cx.
- **Trigger:** none
- **Callers:** t3-velmora-cx (add_tenant_reports, t3-velmora-cx:~55)
- **Reads / writes:** Reads secure-drop/planetscale-kofra-ro.pgenv, ~/velmora-build/scratch/accb/hdr (bearer header), repo modules cx_readback/pg_catalog written into a temp dir. Writes stdout only.
- **T3 / GitHub touchpoints:** Kofra production Postgres (read-only transaction, 2 s statement timeout), https://s3.kofra.app admin API
- **Order and dependencies:** Needs ~/velmora-build/ops-private/pg/venv/bin/python (still present; velmora-build was moved to mausbot-ops/ops/velmora on 2026-11-29 but the old path remains).
- **Safety:** Reads real tenant ids from production (aliases are sha256-prefixed before output). Read-only transaction with statement_timeout.
- **Official t3 CLI / MCP / gh alternative:** none

#### `test_t3_capmap.py`

- **Status:** LIVE. Follows t3-capmap.
- **Verdict:** keep. Follows t3-capmap.
- **Purpose:** 14 offline unittest cases for capmap build parsing, can-do matching and the owner gate categories.
- **When and why it runs:** Before editing t3-capmap.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** Temp dirs (CAPMAP_SECURE_DROP, CAPMAP_FILE seams).
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Loads t3-capmap.
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-capmap`

#### `test_t3_climb.py`

- **Status:** UNSURE. Follows t3-climb. Last edit 2026-12-07 02:50Z.
- **Verdict:** keep (owner call). Follows t3-climb.
- **Purpose:** 26 script-style tests (own runner) for t3-climb: noise not scored as a win, guard regressions, evaluator edits abort, protected paths void a round, budgets, plateau, concurrent baseline refused (exit 7), backend mismatch.
- **When and why it runs:** Before editing t3-climb; never scheduled.
- **Trigger:** none
- **Callers:** none found (python3 -I test_t3_climb.py by hand)
- **Reads / writes:** Temp dirs; T3_CLIMB_* env seams; git in temp repos.
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Calls t3-climb as a subprocess.
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-climb`

#### `test_t3_codepass.py`

- **Status:** DEAD. Follows t3-codepass. Last edit 2026-11-30 01:45Z.
- **Verdict:** drop. Drops with t3-codepass.
- **Purpose:** 7 script-style tests for t3-codepass with a fake repo and canned Clef judge: due logic, IMP row creation, dedupe, fail-closed when the judge is down.
- **When and why it runs:** Before editing t3-codepass; never scheduled.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** Temp dirs (T3_CODEPASS_FAKE).
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Subprocess of t3-codepass.
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-codepass`

#### `test_t3_optloop.py`

- **Status:** UNSURE. Follows t3-optloop. Last edit 2026-12-07 02:51Z.
- **Verdict:** keep (owner call). Follows t3-optloop; 33 cases is the spec for a port.
- **Purpose:** 33 unittest cases for t3-optloop using a fake progress dir and a local HTTPServer (no real network): failure classification, regression thresholds, queue dedupe, route probes, Cloudflare rows, TWO bot readings, job-cost receipts.
- **When and why it runs:** Before editing t3-optloop; never scheduled.
- **Trigger:** none
- **Callers:** none found (run by hand: python3 -I -m unittest)
- **Reads / writes:** Temp dirs only; local fake HTTP server on an ephemeral port.
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Imports t3-optloop via runpy.
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-optloop`

#### `test_t3_pqc_tls_guard.py`

- **Status:** UNSURE. Follows t3-pqc-tls-guard. Last edit 2026-12-04 00:53Z.
- **Verdict:** keep (owner call). Follows t3-pqc-tls-guard.
- **Purpose:** 10 pytest cases for the PQC guard on temp git repos: each rule, pending vs regression, registry gaps, --fix dedupe.
- **When and why it runs:** Before editing t3-pqc-tls-guard.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** Temp repos via T3_PQC_HANDOFF/T3_PQC_WORK.
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Subprocess of the guard.
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-pqc-tls-guard`

#### `test_t3_prodfacts.py`

- **Status:** LIVE. Follows t3-prodfacts. Last edit 2026-11-30 01:45Z.
- **Verdict:** keep. Follows t3-prodfacts.
- **Purpose:** 10 pytest cases for t3-prodfacts: cited line match, moved, absent-snippet rule, observed facts, missing section, record, fix-lines.
- **When and why it runs:** Before editing t3-prodfacts.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** Temp git repos (T3_PRODFACTS_ROOT/WORK seams).
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Subprocess of t3-prodfacts.
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-prodfacts`

#### `test_t3_project_parity.py`

- **Status:** LIVE. Follows t3-project-parity. Last edit 2026-12-05 23:17Z (before the 2026-12-08 lead consolidation; the script's wiring_gaps changed that day, the test fixture did not).
- **Verdict:** keep. Follows t3-project-parity.
- **Purpose:** 20 case() checks (own runner) for t3-project-parity: registry gap detection, exceptions, per-product folders, code-graph gap, wiring gaps with a fake root.
- **When and why it runs:** Before editing t3-project-parity.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** Temp dirs via T3_PARITY_ROOT/CRONTAB/INDEX seams.
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Subprocess of t3-project-parity.
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-project-parity`

#### `test_t3_standards_refresh.py`

- **Status:** DEAD. Follows t3-standards-refresh.
- **Verdict:** drop. Drops with its script.
- **Purpose:** 8 unittest cases for classify() on the real 2026-11-26 PR shapes.
- **When and why it runs:** Before editing t3-standards-refresh.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** None (pure function).
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Loads t3-standards-refresh by path.
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-standards-refresh`

#### `test_t3_trace.py`

- **Status:** LIVE. Follows t3-trace. Last edit 2026-12-02.
- **Verdict:** keep. Follows t3-trace.
- **Purpose:** 11 mocked-API unittest cases for t3-trace: id classification, filter batching, masking, errors-only, container counts, exit codes.
- **When and why it runs:** Before editing t3-trace.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** None (mocked urlopen).
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** Loads t3-trace by path.
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `t3-trace`

### Lead tick, NNTune and money helpers

#### `lead-tick-cost`

- **Status:** DEAD. No cron/n8n/systemd trigger; refs.json callers_bin = test only; its subject (per-project lead wakes from the n8n Lead tick) is retired: workflow inactive, leads deleted 2026-12-08 (mausbot-ops/team/RULES.md:197); last edit 2026-12-04
- **Verdict:** drop. Models cost of wakes that no longer happen.
- **Purpose:** Splits a lead wake's input tokens by step from OpenMausBot spans and models a path to <=60k tokens/turn (FLOOR-AGENT 2026-12-02). Read-only, no AI.
- **When and why it runs:** Ad hoc by a cost analyst measuring per-project lead wakes; one-off analysis tool.
- **Trigger:** none (n8n 'Lead tick: wake MausBot project leads' (KHwCRDbLMIFPn7Z2) inactive (export updatedAt 2026-12-06T02:06Z; tick-policy.json = {"mode":"off"}); no cron line; no systemd; the workflow text only mentions the name)
- **Callers:** lead-tick-cost has no caller; it shells to lead-turn-tokens and lead-tick-replay-build (--shadow-corpus); only test_lead_tick_cost.py calls it
- **Reads / writes:** reads ~/.openmausbot/usage/*.jsonl and usage/spans/*.jsonl (and an optional replay corpus); writes nothing
- **T3 / GitHub touchpoints:** none (local files only)
- **Order and dependencies:** needs the Lead tick replay corpus from lead-tick-replay-build for --shadow-corpus; otherwise independent
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none (usage numbers: lead-turn-tokens, if kept)

#### `lead-tick-ledger`

- **Status:** UNSURE. No trigger and no live caller. But lead-tick-ledger:46 was edited 2026-12-08 19:12 to add 'Engineering lead' (comment: 'owner 2026-12-08: one lead replaces the 8'), so someone kept it working for the one remaining lead; usage logs are still written (usage/2026-12.jsonl mtime 23:15Z). Its main source label 'tick' is the retired n8n webhook. Settle by asking the owner whether per-wake attribution for the Engineering lead is still wanted.
- **Verdict:** drop (owner call). Attribution is mostly about n8n tick wakes; lead-turn-tokens covers cost for one lead (verdict follows owner answer).
- **Purpose:** Joins usage rows, spans and the starting message to say what woke each lead turn (tick, slotfill, direct, relay...) and whether the turn did anything. Read-only, no AI.
- **When and why it runs:** Ad hoc when someone asks why a lead was woken; one-off priority #2b analysis.
- **Trigger:** none
- **Callers:** only test_lead_tick_ledger.py; no bot skill, rule or cron names it as a command to run
- **Reads / writes:** reads ~/.openmausbot/usage/*.jsonl, usage/spans/*.jsonl, messages.db (sqlite mode=ro, lead-tick-ledger:88); writes nothing (optional --rows FILE.jsonl output)
- **T3 / GitHub touchpoints:** none (local files only)
- **Order and dependencies:** none
- **Safety:** messages.db is opened mode=ro; a WAL database can still touch -wal/-shm on open (same pattern as lead-turn-tokens:18). Low risk.
- **Official t3 CLI / MCP / gh alternative:** none

#### `lead-tick-p2b-patch`

- **Status:** DEAD. Per-project leads and the n8n Lead tick are retired: workflow inactive, no active cron, no live caller; tick-policy.json mode=off since 2026-12-06 02:25; workflow updatedAt 2026-12-06T02:06Z, active=false; last use in a transcript 2026-12-07 16:31 was a planning agent reading it
- **Verdict:** drop. Builds code for a workflow that is switched off and whose leads are gone.
- **Purpose:** Generates the tiered-wake (P2B v4.4) Decide code for the n8n Lead tick workflow from the workflow export; writes one JS file. No AI, no network.
- **When and why it runs:** Run by a builder when publishing a new Decide node into the n8n Lead tick workflow.
- **Trigger:** none (n8n 'Lead tick: wake MausBot project leads' (KHwCRDbLMIFPn7Z2) inactive (export updatedAt 2026-12-06T02:06Z; tick-policy.json = {"mode":"off"}); no cron line; no systemd)
- **Callers:** only test_lead_tick_p2b.js (and the n8n workflow comment points at it)
- **Reads / writes:** reads a decide.js or workflow export json (argv 1); writes the output decide.js (argv 2)
- **T3 / GitHub touchpoints:** none (does not itself write n8n)
- **Order and dependencies:** its output is pasted into the n8n workflow by another step; policy file progress/lead-wakes/tick-policy.json is read by the generated code, not by this script
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none (the Rust t3-wake replaces timed lead wakes; T3 MCP schedule_task for timers)

#### `lead-tick-p2b-status`

- **Status:** DEAD. Workflow KHwCRDbLMIFPn7Z2 active=false (n8n container is up, workflow still inactive); policy off; no caller, no cron
- **Verdict:** drop. Status view for an inactive workflow.
- **Purpose:** Read-only status of the live Lead tick P2B gate: exports the n8n workflow via docker exec and prints counters, last wakes and the policy file.
- **When and why it runs:** Ad hoc by a builder checking the P2B shadow/enforce state.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** reads policy progress/lead-wakes/tick-policy.json; runs `docker exec n8n n8n export:workflow --id=KHwCRDbLMIFPn7Z2` which writes /tmp/p2b-status.json inside the n8n container and copies it out (lead-tick-p2b-status:11-12)
- **T3 / GitHub touchpoints:** docker exec into the n8n container (reads n8n workflow + staticData)
- **Order and dependencies:** none
- **Safety:** docker exec n8n export touches the n8n container's /tmp and reads staticData (state of the inactive workflow); read-only for the workflow itself.
- **Official t3 CLI / MCP / gh alternative:** none

#### `lead-tick-replay-build`

- **Status:** DEAD. LEADS = TWO web/TWO bot/NNTune/Orvyn/Velmora/Game Data/Sonari/Riaklo lead (all deleted 2026-12-08); n8n workflow inactive; no trigger; only tests/siblings reference it
- **Verdict:** drop. Corpus of retired n8n wakes for retired leads.
- **Purpose:** Builds the Lead tick replay corpus: one JSON line per delivered n8n Lead tick wake joined with the lead's cost and actions. Reads messages.db inside a private unshare mount namespace so the live db is untouched.
- **When and why it runs:** Ad hoc to feed lead-tick-cost --shadow-corpus and the skip-check replay test.
- **Trigger:** none
- **Callers:** lead-tick-cost (--shadow-corpus doc only), lead-tick-shadow-accept.mjs (doc), test_lead_tick_replay_build.py, test_lead_tick_skip.mjs
- **Reads / writes:** reads ~/.openmausbot messages.db, usage, native/<thread>.ndjson (read-only bind via `unshare -r -m`, lead-tick-replay-build:89); writes the corpus to stdout/--out
- **T3 / GitHub touchpoints:** none (local files)
- **Order and dependencies:** consumes OpenMausBot logs only; its LEADS tuple (line 41) lists the 8 deleted leads and not 'Engineering lead', so on today's logs it would build an empty corpus
- **Safety:** `unshare -r -m` private mount namespace for a read-only view, opens db with immutable=1 (line 113): safe, only a read-race guard.
- **Official t3 CLI / MCP / gh alternative:** none

#### `lead-tick-shadow-accept.mjs`

- **Status:** DEAD. Per-project leads and the n8n Lead tick are retired: workflow inactive, no active cron, no live caller; the gate it serves ('enforce' of lead-tick-skip) was never applied
- **Verdict:** drop. Gate for a skip check of a switched-off workflow.
- **Purpose:** Gate that decides whether the Lead tick skip check may move from shadow to enforce, from a replay corpus (>=72 h of shadow evidence).
- **When and why it runs:** Run once by a builder before enforcing lead-tick-skip.js; never reached.
- **Trigger:** none (n8n 'Lead tick: wake MausBot project leads' (KHwCRDbLMIFPn7Z2) inactive (export updatedAt 2026-12-06T02:06Z; tick-policy.json = {"mode":"off"}); no cron line; no systemd)
- **Callers:** lead-tick-skip.js is required by it; test_lead_tick_skip.mjs imports it
- **Reads / writes:** reads a corpus jsonl (argv 1); writes nothing
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** needs a corpus from lead-tick-replay-build after shadow mode ran; the shadow run never finished (workflow off)
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none

#### `lead-tick-skip.js`

- **Status:** DEAD. Per-project leads and the n8n Lead tick are retired: workflow inactive, no active cron, no live caller
- **Verdict:** drop. Library of an inactive workflow.
- **Purpose:** Pure functions: the 'no real change -> skip' check for the n8n Lead tick (only an already-delivered settledActive echo can be skipped). Spec lives in progress/agent-runs/lead-tick-skip-spec.md.
- **When and why it runs:** Loaded (copied into) the n8n Lead tick Decide node in shadow mode.
- **Trigger:** n8n 'Lead tick: wake MausBot project leads' inactive (workflow text names lead-tick-skip.js and lead-tick-skip-spec.md)
- **Callers:** lead-tick-shadow-accept.mjs, test_lead_tick_skip.mjs
- **Reads / writes:** no I/O (pure functions)
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none

#### `lead-tokens-remeasure`

- **Status:** DEAD. One-shot dated 2026-12-03..04, removed its own cron line; its targets (leads, Head of Engineering bot) are retired; backups .bak-20261202/03 show it was iterated and finished
- **Verdict:** drop. Finished one-shot for retired roles.
- **Purpose:** One-shot: re-measure lead tokens per turn 24 h after the 2026-12-02 step-cut fix, append to progress/lead-tokens.log, message the Head of Engineering, then remove its own cron line.
- **When and why it runs:** Was run once from cron at ~2026-12-04 04:15Z; never again.
- **Trigger:** none (no cron line now; crontab.txt has no match)
- **Callers:** none found
- **Reads / writes:** reads bots.json (lines 14-18), runs lead-turn-tokens; writes /tmp/lead-tokens-remeasure.txt and appends progress/lead-tokens.log; rewrites the whole crontab (line 24)
- **T3 / GitHub touchpoints:** openmausbot send --port 8799 'Head of Engineering' (line 22)
- **Order and dependencies:** needs lead-turn-tokens
- **Safety:** `crontab -l \| grep -v ... \| crontab -` (line 24) rewrites the whole crontab and races any other editor of it; also writes a fixed /tmp name (symlink-able). Moot while unscheduled; never re-add.
- **Official t3 CLI / MCP / gh alternative:** none

#### `lead-turn-tokens`

- **Status:** UNSURE. No trigger, no live caller. But edited 2026-12-08 19:12 (list now begins 'Engineering lead', line 28), usage logs still written (2026-12.jsonl mtime 23:15Z), and RULES.md still names it as the cost measure. Settle by asking the owner whether the Engineering lead's token cost is still tracked.
- **Verdict:** keep (owner call). Only remaining per-lead token meter; drop the 8 old names from the list when keeping.
- **Purpose:** Prints per-lead input tokens per turn from the OpenMausBot usage log (turns, tokens/turn, cached share, median steps, context).
- **When and why it runs:** Ad hoc when someone wants lead cost; named as 'measure with' in team RULES rows.
- **Trigger:** none
- **Callers:** lead-tick-cost, lead-tick-ledger, lead-tick-replay-build, lead-tokens-remeasure (all dead); mausbot-ops/team/RULES.md:78,85,106 name it as the measure (history rows, not a command agents are told to run)
- **Reads / writes:** reads ~/.openmausbot/usage/*.jsonl and messages.db (mode=ro, line 18); writes nothing
- **T3 / GitHub touchpoints:** none (local files)
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none (usage log is OpenMausBot's own, not exposed by t3)

#### `mercury-api`

- **Status:** LIVE. Two active cron lines call it through their scripts; mercury_cash.log written 2026-12-08 07:15; ~/.config/mercury-accounts/README.md lists it as the helper
- **Verdict:** keep. Live money reads; add an allowlist of GET paths when ported.
- **Purpose:** Read-only Mercury bank API helper: `mercury-api <business\|personal> <path>`; loads the token file and curls https://api.mercury.com with a bearer header without printing it.
- **When and why it runs:** Whenever Finance Lead or the Personal Budget Assistant (or their cron pulls) read bank accounts/transactions.
- **Trigger:** cron line 72 '15 7 * * *' active (mercury_cash.py, business); cron line 69 '23 6,18 * * *' active (mercury-personal/pull.py, personal)
- **Callers:** ~/mausbot-ops/work/finance/scripts/mercury_cash.py:23; ~/.openmausbot/workspaces/<id>/mercury-personal/pull.py:8 (Personal Budget Assistant); bot memories of Finance Lead <id>... and Personal Budget Assistant (MEMORY.md)
- **Reads / writes:** reads ~/.config/mercury-accounts/<business\|personal>/token.env (var MERCURY_TOKEN; dir 700, files 600); writes nothing
- **T3 / GitHub touchpoints:** Mercury HTTPS API (api.mercury.com), read-only token
- **Order and dependencies:** consumed by mercury_cash.py (07:15Z) and pull.py (06:23Z/18:23Z); mercury_cash.log mtime 2026-12-08 07:15, pull.err empty since 2026-12-02
- **Safety:** Credential: ~/.config/mercury-accounts/<acct>/token.env, never printed. mercury-api:12 passes the caller's extra curl args ('$@') before the URL, so any caller can add -X POST/-d; safety rests on the token being Read Only and IP-locked (README). Business vs personal separation is by convention only: the same script and the same unix user reach both tokens (mercury-api:8).
- **Official t3 CLI / MCP / gh alternative:** none (Mercury has no t3/MCP surface)

#### `nntune-live-e2e`

- **Status:** LIVE. Newest report progress/evidence/nntune-live-e2e/runs/live-20261208T131406Z.json (13:14Z today); file edited 2026-12-08 12:07; two agent transcripts mention it after 22:00Z; no trigger, so LIVE here means 'in use by NNTune agents', not scheduled
- **Verdict:** keep. Active production smoke harness with its own cleanup.
- **Purpose:** Runs NNTune's signed-in live suite (e2e/live) against nntune.com from a throwaway Boat sandbox: requests a magic sign-in link as the owner, signs in inside the sandbox, runs the suite N times, copies the JSON reports home and deletes the sandbox.
- **When and why it runs:** When an NNTune agent needs a production smoke of the signed-in site (playback, album page); used 2026-12-08 11:56-13:14Z.
- **Trigger:** none (on demand)
- **Callers:** NNTune agents by hand (memory note 'Host runner nntune-live-e2e ...' in their project memory live-e2e-signin-limit-and-editions.md; transcripts 2026-12-08 22:26 and 23:14); calls nntune-signin-link and nntune-live-e2e-signin.mjs
- **Reads / writes:** reads ~/t3-work/nntunev2 (git fetch + archive of e2e/); writes progress/evidence/nntune-live-e2e/runs/live-<stamp>.json; temp dir under mktemp; remote /tmp/nnt/link and state.json in the sandbox, removed on exit
- **T3 / GitHub touchpoints:** Boat (boat new/exec/scp/delete); nntune.com HTTP (POST /v1/auth/magic/start, then browser traffic from the sandbox); no T3 surface
- **Order and dependencies:** needs nntune-signin-link (mail read) and the .mjs; site allows 3 links per 15 min so back-to-back runs can fail with 'no sign-in mail arrived'
- **Safety:** Signs the production owner in (the owner's personal mailbox address is hard-coded at line 12) and drives a real browser against nntune.com; line 8 unsets NNTUNE_LIVE_REQUEST_QUERY so it never files a song request. Ships a session cookie file to the sandbox (deleted on exit, sandbox TTL covers a killed runner). Not a secret, but a personal address in a script.
- **Official t3 CLI / MCP / gh alternative:** none (Boat + nntune.com are outside t3)

#### `nntune-live-e2e-signin.mjs`

- **Status:** LIVE. Called by nntune-live-e2e, which was used 2026-12-08 13:14Z; file edited 2026-12-08 12:07
- **Verdict:** keep. Part of the live harness.
- **Purpose:** Playwright script run inside the Boat sandbox: opens the one-time link, clicks 'Sign in with this link', saves the session to /tmp/nnt/state.json (600); failure output never prints the link.
- **When and why it runs:** Only called by nntune-live-e2e.
- **Trigger:** none
- **Callers:** nntune-live-e2e (boat scp of this file as signin.mjs)
- **Reads / writes:** reads and deletes /tmp/nnt/link in the sandbox; writes /tmp/nnt/state.json
- **T3 / GitHub touchpoints:** nntune.com via headless Chrome in a Boat sandbox
- **Order and dependencies:** runs after the link is copied in by nntune-live-e2e
- **Safety:** The link is a one-time sign-in credential: the script reads then deletes it (line 4) and scrubs addresses from error text (line 19).
- **Official t3 CLI / MCP / gh alternative:** none

#### `nntune-ready-check`

- **Status:** LIVE. Active cron line 165; cron.log mtime 2026-12-08 23:15Z; latest.json checked_at 23:00Z shows ok:false with failing requests (exit 1 each hour is expected and ignored by cron)
- **Verdict:** keep. Cheap read-only watchdog with dedupe and a records lock.
- **Purpose:** Hourly report of whether every NNTune request marked ready is fully playable: reads the Worker's api.ready_check.* log records from Cloudflare Workers Observability and writes latest.json, state.json and BLOCKED/RESOLVED lines in progress/nntunev2.blockers.md.
- **When and why it runs:** Every hour at :15 via cron; the check itself runs inside nntune-api at :00.
- **Trigger:** cron line 165 '15 * * * *' active (flock -n progress/nntune-ready-check/.lock, timeout 120)
- **Callers:** cron only; mentioned in mausbot-ops/team/RULES.md (2026-12-08 row: targets moved to Engineering lead)
- **Reads / writes:** reads ~/secure-drop/cf-nntune-perf-observability-ro.env (CLOUDFLARE_ACCOUNT_ID, CLOUDFLARE_API_TOKEN, read-only Observability token); writes progress/nntune-ready-check/{latest.json,state.json} and progress/nntunev2.blockers.md under progress/nntunev2.records.lock; log progress/nntune-ready-check/cron.log
- **T3 / GitHub touchpoints:** Cloudflare API POST workers/observability/telemetry/query (read-only); no NNTune production write, no database access
- **Order and dependencies:** consumes the Worker's hourly :00 records (producer is NNTune prod, not a bin script); blockers.md lines are read by t3-reconcile / the lead; shares records.lock with t3-reconcile and t3-ledger-archive
- **Safety:** Appends to progress/nntunev2.blockers.md (which wakes the lead) under the shared records lock (nntune-ready-check:191-241): correct; state.json dedupes so one unexplained gap writes one line. Overlap: flock -n on .lock plus records.lock for writes, so two copies cannot interleave.
- **Official t3 CLI / MCP / gh alternative:** none (Workers Observability has no t3 surface)

#### `nntune-seed-feeder`

- **Status:** DEAD. feeder.state.json (2026-12-06 01:24): waiting 'no owner session'; no cron line; FEED.md 'Final' says feeding waits on the cookie, later replaced by the key route (feed.cursor2.json progresses, no v1 cursor file)
- **Verdict:** drop. Replaced by the key feeder; keep its test only for the shared parts.
- **Purpose:** SEED-FEED v1: submitted feed.jsonl to NNTune's owner song-request queue one request at a time using the owner's session cookie, waited for each and resumed from a cursor.
- **When and why it runs:** Was a cron every 10 min; blocked from the start on NNTUNE_OWNER_COOKIE (a passkey session the owner never supplied).
- **Trigger:** none (no cron line in crontab.txt; FEED.md still says 'cron every 10 min')
- **Callers:** test_nntune_seed_feeder.py loads it; nntune-seed-feeder-key matches only by its User-Agent string, not a call
- **Reads / writes:** reads secure-drop/nntune-seed-feeder.env (NNTUNE_OWNER_COOKIE); would write feed.cursor.json, feed.results.jsonl, feeder.state.json, progress/nntunev2.log
- **T3 / GitHub touchpoints:** NNTune production HTTP (/v1/me/..., owner cookie) - never reached
- **Order and dependencies:** superseded by nntune-seed-feeder-key; its .tick.lock is a different lock than the key feeder's (.tick2.lock)
- **Safety:** If someone re-adds a cron for it, it posts the same albums via the owner cookie while the key feeder runs, both writing nntunev2.log; they use different cursors/locks (.tick.lock vs .tick2.lock) so nothing prevents double requests (the API joins open requests, so low harm).
- **Official t3 CLI / MCP / gh alternative:** none

#### `nntune-seed-feeder-key`

- **Status:** LIVE. Active cron line 164; one live process (pid 1443990, elapsed 62531 s at 23:17Z, `ps`), feed.cursor2.json written 23:12Z, album 100 of 2644, 0 errors; log line 22:48Z '1500 tracks / 96 albums queued'
- **Verdict:** keep. Live production seeder with a good overlap guard; remove the cron when feed.jsonl is queued.
- **Purpose:** SEED-FEED v2: files one whole-album request per feed.jsonl line (most popular first) on NNTune production via POST /v1/internal/track-requests, authenticated by a seed key; paced, resumable, idempotent; waits while 8 requests are unfinished.
- **When and why it runs:** Every 5 minutes from cron; each tick exits at once if a run is already going, otherwise it runs for up to 86000 s.
- **Trigger:** cron line 164 '*/5 * * * *' active (flock -n .tick2.lock, timeout 86000, SEED_GAP_SECS=600; crontab comment 'remove when feed.jsonl is fully queued')
- **Callers:** cron only
- **Reads / writes:** reads secure-drop/nntune-seed-feed-key.env (NNTUNE_SEED_KEY) and secure-drop/nntune-prod-two-music-service-key.env (CF_ACCESS_CLIENT_ID/SECRET, plus base url); reads progress/evidence/nntune-seed-albums/feed.jsonl; writes feed.cursor2.json, feed.queued.jsonl, feeder2.state.json, .feeder2.lock, appends progress/nntunev2.log and feeder2.err
- **T3 / GitHub touchpoints:** NNTune production HTTPS (nntune.com POST/GET /v1/internal/track-requests, bearer key + Cloudflare Access service token); no t3, no database
- **Order and dependencies:** consumes feed.jsonl built by nntune-seed-tracks and rewritten by nntune-seed-repick (release_mbid_v1, alt_release_mbids); its output (requests) is checked later by nntune-ready-check; a live process has run 62531 s (about 17 h) and holds .tick2.lock
- **Safety:** WRITES NNTUNE PRODUCTION: each POST creates or joins a real release request in the owner's queue (nntune-seed-feeder-key:129), up to 2,644 albums, throttled to 8 unfinished (MAX_OPEN, line 108) and at most one POST per min(600,60)=60 s (line 239). Overlap: cannot overlap. Cron holds .tick2.lock for the whole run, so later ticks exit at once; the script also takes its own .feeder2.lock with LOCK_NB (line 256). After a 'timeout 86000' kill, a POST sent just before the kill may be repeated, but the API joins an open request. Stale comment: 'remove when fully queued': the line never removes itself, it only idles once caught_up. At the observed pace (about 6 albums/h) the rest takes many days.
- **Official t3 CLI / MCP / gh alternative:** none (NNTune production API; no t3 surface)

#### `nntune-seed-repick`

- **Status:** DEAD. One-shot; feed.jsonl mtime 2026-12-07 17:57 and feed.pre-repick.jsonl exist; no trigger, no caller; effects already in feed.jsonl
- **Verdict:** drop. Finished one-shot; keep the idea only in feed rebuild docs.
- **Purpose:** One-shot: re-picks each not-yet-queued album's release MBID from cached MusicBrainz data (barcode, English, country order, modal track count) and keeps the old pick plus up to 3 alternates; rewrites feed.jsonl atomically.
- **When and why it runs:** Run once 2026-12-07 17:56Z (feed.pre-repick.jsonl is its backup).
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** reads progress/evidence/nntune-seed-albums/mbcache/*.json and feed.jsonl; rewrites feed.jsonl (tmp + os.replace, lines 63-67)
- **T3 / GitHub touchpoints:** none (no network)
- **Order and dependencies:** must run before the feeder reaches the rows it changes; the key feeder reads release_mbid_v1 / alt_release_mbids it writes
- **Safety:** Rewrites feed.jsonl by line index while nntune-seed-feeder-key runs: the feeder indexes feed.jsonl by position (cursor album=100); repick keeps order but also re-picks lines the feeder already queued unless a start line is passed (argv 1). Do not re-run without a start line past the cursor.
- **Official t3 CLI / MCP / gh alternative:** none

#### `nntune-seed-tracks`

- **Status:** DEAD. Done: feed.jsonl 2644 + feed.skipped.jsonl 180 = 2824 albums (the exit threshold in nntune-seed-tracks-ensure:5); feed.build.log last written 2026-12-06 04:38; no trigger or process (ps shows none)
- **Verdict:** drop. Feed built; keep only if the album list is rebuilt.
- **Purpose:** SEED-FEED step 1: resolves a canonical MusicBrainz release per ranked album and orders its tracks by popularity (ListenBrainz, Deezer, MB mirror); writes feed.jsonl and feed.skipped.jsonl. Resumable.
- **When and why it runs:** Built the album feed 2026-12-06; needed again only to rebuild the feed.
- **Trigger:** none
- **Callers:** nntune-seed-tracks-run and nntune-seed-tracks-ensure
- **Reads / writes:** reads progress/evidence/nntune-seed-albums/albums.ranked.jsonl, secure-drop/listenbrainz.env (token), a read-only MB mirror database url file in secure-drop; writes feed.jsonl, feed.skipped.jsonl, mbcache/*.json, progress/mb-ratelimit.state(.lock)
- **T3 / GitHub touchpoints:** MusicBrainz, ListenBrainz and Deezer public HTTP; read-only MB mirror database
- **Order and dependencies:** feeds feed.jsonl to nntune-seed-feeder-key; shares the host MB rate limiter file progress/mb-ratelimit.state with other MB callers
- **Safety:** Uses the flock'd MB_STATE limiter (shared with other MB callers) so it cannot race them; reads a read-only mirror url secret (never printed).
- **Official t3 CLI / MCP / gh alternative:** none

#### `nntune-seed-tracks-ensure`

- **Status:** DEAD. No cron line; 2644+180=2824 so its first check exits 0
- **Verdict:** drop. Build finished; watchdog has nothing to guard.
- **Purpose:** Cron watchdog: restarts the track-list builder after a restart until all 2824 albums are in feed.jsonl or feed.skipped.jsonl.
- **When and why it runs:** Was a cron during the 2026-12-06 build; done.
- **Trigger:** none (no cron line in crontab.txt)
- **Callers:** none found
- **Reads / writes:** reads feed.jsonl, feed.skipped.jsonl; starts nntune-seed-tracks-run detached
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** finished by definition: exits 0 once 2824 rows exist (line 5)
- **Safety:** Liveness check is `pgrep -f "bin/nntune-seed-tracks --dir"` (line 6), a name-pattern match that any process with that string in argv can fool; it then `setsid nohup`s a detached loop (line 7). Moot now.
- **Official t3 CLI / MCP / gh alternative:** none

#### `nntune-seed-tracks-run`

- **Status:** DEAD. Only caller (ensure) is unscheduled; build complete; no process
- **Verdict:** drop. Wrapper for a finished build.
- **Purpose:** Loops nntune-seed-tracks every 5 min after a failure (e.g. MusicBrainz outage) until it exits 0.
- **When and why it runs:** Started by nntune-seed-tracks-ensure.
- **Trigger:** none
- **Callers:** nntune-seed-tracks-ensure
- **Reads / writes:** appends progress/evidence/nntune-seed-albums/feed.build.log
- **T3 / GitHub touchpoints:** none directly
- **Order and dependencies:** wraps nntune-seed-tracks
- **Safety:** Infinite loop with no stop file if the build never succeeds.
- **Official t3 CLI / MCP / gh alternative:** none

#### `nntune-signin-link`

- **Status:** LIVE. Called by nntune-live-e2e (used today 13:14Z); file edited 2026-12-08 05:19
- **Verdict:** keep. Needed by the live e2e; narrow the Cloudflare token to D1 read when rebuilt.
- **Purpose:** Prints the newest NNTune sign-in link mailed to the owner address, read from the Mailflare D1 database through the Cloudflare API.
- **When and why it runs:** Called by nntune-live-e2e after it asks nntune.com for a link.
- **Trigger:** none
- **Callers:** nntune-live-e2e (`$(dirname $0)/nntune-signin-link $since`)
- **Reads / writes:** reads ~/secure-drop/cloudflare.env (global Cloudflare credentials); queries D1 database 'mailflare' (select only); writes nothing; prints the link on stdout
- **T3 / GitHub touchpoints:** Cloudflare API (D1 query, read)
- **Order and dependencies:** runs after the sign-in link request in nntune-live-e2e and is polled up to 40 times at 6 s
- **Safety:** Uses the account-wide Cloudflare credential in secure-drop/cloudflare.env (global key or full token, lines 7-17) to read the owner mailbox: much broader than needed. A hard-coded Cloudflare account id (line 11) and the owner address (lines 2, 23) are in the file. The printed link is a one-time sign-in credential; the caller keeps it off the sandbox.
- **Official t3 CLI / MCP / gh alternative:** none

#### `stripe-api`

- **Status:** UNSURE. No trigger, no cron/bot-skill caller; kept in two live docs (stripe-accounts README, MausBot memory); last known use 2026-12-05. kofra/live.env holds only STRIPE_FINANCE_READONLY_KEY, so `stripe-api kofra live` would exit 1 'no STRIPE_SECRET_KEY'; togetherweown/live.env holds a full live secret key. Settle by asking the owner whether anyone still calls the Stripe API by hand.
- **Verdict:** keep (owner call). Rarely-needed money tool; keep, but gate live non-GET calls when rebuilt.
- **Purpose:** `stripe-api <acct> <live\|test> <METHOD> </v1/path> [curl args]`: calls the Stripe API with the stored secret key for that account and mode, key passed through a curl config pipe so it never shows in argv.
- **When and why it runs:** Whenever an agent needs a one-off Stripe read or setup call (products, prices, webhooks, retrieving objects).
- **Trigger:** none (no cron; the cron stripe_ledger.py at line 71 reads its own key file directly, not through this script)
- **Callers:** none found in scripts or cron; documented as the Stripe helper in ~/.config/stripe-accounts/README.md and MausBot's memory ~/.openmausbot/workspaces/<id>/memory/stripe.md; 2 transcripts mention it in 72 h (last agent use seen 2026-12-05)
- **Reads / writes:** reads ~/.config/stripe-accounts/<account>/<live\|test>.env, variable STRIPE_SECRET_KEY (dir 700, files 600); writes nothing locally
- **T3 / GitHub touchpoints:** Stripe HTTPS API (api.stripe.com, pinned Stripe-Version 2024-12-18.acacia)
- **Order and dependencies:** none
- **Safety:** stripe-api:11 takes ANY METHOD and extra args with the full live secret key of togetherweown (STRIPE_SECRET_KEY in live.env): can create charges, refunds, change payouts or delete webhooks; no read-only guard, no live-mode confirmation. Credential never printed (stripe-api:11 uses -K <(printf ...)).
- **Official t3 CLI / MCP / gh alternative:** none (no Stripe surface in t3; use the Stripe dashboard, or the read-only finance key via stripe_ledger.py)

#### `stripe-key-import`

- **Status:** UNSURE. No trigger or caller; last evidence of use 2026-12-02 (togetherweown dir mtime 19:14, kofra 17:20). Needed again only on key rotation. Settle by asking whether keys will be rotated by hand.
- **Verdict:** keep (owner call). Tiny setup helper; keeps key handling out of chat.
- **Purpose:** `stripe-key-import <account> <live\|test> <VAR> <file>`: moves one secret value from a temp file into ~/.config/stripe-accounts/<account>/<mode>.env (mode 600), then shreds the source file.
- **When and why it runs:** Only when a Stripe key is created or rotated and an agent must store it without printing it.
- **Trigger:** none
- **Callers:** none found; one transcript mention (2026-12-05)
- **Reads / writes:** reads <file>; writes ~/.config/stripe-accounts/<acct>/<mode>.env (+ .tmp, mv) and deletes the source
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none (setup helper; keys it stores are read by stripe-api and stripe_ledger.py)
- **Safety:** stripe-key-import:11-12 writes $f.tmp with the default umask (likely 644) while it holds the other keys, then chmod 600 only after mv; the parent dir is 700 so the window is not reachable by other users. $var is used unescaped in a grep regex (line 11).
- **Official t3 CLI / MCP / gh alternative:** none

#### `test_lead_tick_cost.py`

- **Status:** DEAD. follows lead-tick-cost (dead); 4 tests, subprocess-runs the script with the LEAD_TICK_COST_USAGE seam
- **Verdict:** drop. Follows the script it tests.
- **Purpose:** Unit tests for lead-tick-cost (stdlib unittest, fake usage dirs).
- **When and why it runs:** Run by hand when editing lead-tick-cost.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** tmp dirs
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `lead-tick-cost`

#### `test_lead_tick_ledger.py`

- **Status:** UNSURE. follows lead-tick-ledger (UNSURE, no trigger, edited 2026-12-08 19:12); 3 tests
- **Verdict:** drop (owner call). Follows the script it tests.
- **Purpose:** Unit tests for lead-tick-ledger (stdlib unittest, fake usage dirs).
- **When and why it runs:** Run by hand when editing lead-tick-ledger.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** tmp dirs
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `lead-tick-ledger`

#### `test_lead_tick_p2b.js`

- **Status:** DEAD. follows lead-tick-p2b-patch (dead, workflow inactive)
- **Verdict:** drop. Follows the script it tests.
- **Purpose:** Gate suite (30 cases) for the P2B tiered-wake Decide code built by lead-tick-p2b-patch; takes a decide.js or workflow export path.
- **When and why it runs:** Run by hand while changing the P2B patch; needs a path argument.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** reads the given decide.js/export
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `lead-tick-p2b-patch`

#### `test_lead_tick_replay_build.py`

- **Status:** DEAD. follows lead-tick-replay-build (dead); 6 tests
- **Verdict:** drop. Follows the script it tests.
- **Purpose:** Unit tests for lead-tick-replay-build (stdlib unittest, fake usage dirs).
- **When and why it runs:** Run by hand when editing lead-tick-replay-build.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** tmp dirs
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `lead-tick-replay-build`

#### `test_lead_tick_skip.mjs`

- **Status:** DEAD. follows lead-tick-skip.js / shadow-accept / replay-build (all dead)
- **Verdict:** drop. Follows the scripts it tests.
- **Purpose:** node:test suite (9 tests) for lead-tick-skip.js and lead-tick-shadow-accept.mjs, with a replay-corpus test; also drives lead-tick-replay-build.
- **When and why it runs:** Run by hand: node --test test_lead_tick_skip.mjs.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** reads corpora progress/agent-runs/lead-tick-replay-*.jsonl if present
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `lead-tick-skip.js, lead-tick-shadow-accept.mjs, lead-tick-replay-build`

#### `test_nntune_seed_feeder.py`

- **Status:** LIVE. half of it tests nntune-seed-feeder-key (live, cron 164); the other half tests the dead v1 feeder
- **Verdict:** keep. Keep the key-feeder cases; delete the v1 cases when nntune-seed-feeder goes.
- **Purpose:** Mock-API tests (7 tests): nntune-seed-feeder (cookie v1) dedupe, outcomes, cursor resume, probe states, plus the key feeder's alternate-edition retry logic (KeyFeederEditions, loaded from nntune-seed-feeder-key).
- **When and why it runs:** Run by hand when changing the feeder.
- **Trigger:** none
- **Callers:** none found
- **Reads / writes:** local mock http server, tmp dirs
- **T3 / GitHub touchpoints:** none
- **Order and dependencies:** none
- **Safety:** none
- **Official t3 CLI / MCP / gh alternative:** none
- **Tests:** `nntune-seed-feeder-key (live), nntune-seed-feeder (dead)`
