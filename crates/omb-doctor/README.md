# omb-doctor

Run one read-only check of local OpenMausBot, t3-wake and updater files. The
doctor writes JSON to stdout. It never starts a service, opens the T3 database,
reads the wake token, runs a script or contacts a bot.

## Set expectations

Keep a private `doctor.json` beside `routes.json` in the wake config directory.
Use independently approved values for the default lead, approver, any project
exceptions and skill replacements. Copying the current routes would hide drift.
This example uses placeholders.

```json
{
  "default": "bot-a",
  "approval": "bot-b",
  "projects": { "project-c": "bot-c" },
  "superseded": { "old-skill": "new-skill" }
}
```

The two destinations must differ. Use `{}` for projects if there are no
exceptions. The doctor checks every explicit project and the fallback that
covers all other projects, including new ones. It checks configured destinations
only. A thread can still have a driver. Supply at least one replacement pair.
Both skill directories must exist for that pair to trigger a finding.

## Read-only deployment check

Build with `cargo build --locked --release -p omb-doctor`. On the target, use
the built binary with the existing input directories mounted read-only. Point
the four variables below at the private inputs. No service restart is needed.

```sh
T3_WAKE_CONFIG_DIR="${WAKE_CONFIG:?}" T3_WAKE_STATE_DIR="${WAKE_STATE:?}" \
  ./target/release/omb-doctor "${OMB_DIR:?}" "${UPDATER_SETTINGS:?}"
```

`UPDATER_SETTINGS` is the updater settings file. `OMB_DIR` contains the routine,
webhook, bot and team memory JSON stores and the skill roots. Event sidecars
are included when present. The wake state directory must have both `heartbeat`
and `state.json`. To roll back, stop invoking this binary or return to the
previous binary. There is no state migration or repair step.

| Exit | Meaning |
| --- | --- |
| 0 | All inputs checked and no current issues found |
| 1 | Incorrect invocation |
| 2 | Current issues found |
| 3 | Incomplete evidence or report failure. Check `unavailable` and any accompanying `issues` before retrying |

## Interpret the evidence

- `checked_at_ms` and `since_ms` bound the last 24 hours, starting no earlier
  than December 11, 2026 at 00:00 UTC. Older incidents go to `history`.
  Only accepted memory updated strictly before that reset is stale.
- A heartbeat and clean wake sync must each be within five minutes. An open
  gap makes evidence incomplete. Only explicit `acted: false` on failed or cap
  wakes counts. Pending follow-ups become incomplete after 30 minutes.
- Routine and webhook activity files must have been modified within 24 hours.
  A quiet store can therefore need independent verification. Each enabled
  inline script needs a recent result. Check the latest saved script result
  separately from run history because a script can fail before creating a run.
  Only the latest script result is retained. The budget is 8,192 UTF-8 bytes.
  Run and script failures are reported separately from timeouts. A failure
  with only an error code still counts. Without a code or a nonblank message,
  failure evidence is incomplete. Missed and failed runs on disabled or
  removed routines are historical.
- A paused rejection needs HTTP 409, a rejected outcome and the runner's paused
  reason. Re-enabled webhooks count as history. Other conflicts do not prove a pause.
- Static settings, memory and skills can legitimately remain unchanged for
  longer. Read these from the active directories. Their modification times
  cannot establish whether a copied tree is current.

Issue and error lists use one-based positions to avoid exposing identifiers,
paths or content. Zero means the whole input. Use array order for wakes, bots,
routines, runs and webhook attempts. Sort project keys and memory section keys
lexically, then count entries across sections. Missing overrides refer to the
policy map. For skills, count sorted subdirectories within each root in order,
starting with `skills-library/skills`, then `skills-for-all-bots/mine/skills`,
then `workspace-skills/skills` if present. Identical copies are observations.
Divergent copies need review. Inspect positions in the same snapshot since
records can move between checks.
