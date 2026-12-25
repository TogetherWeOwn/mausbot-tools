# t3-wake verification map

Follow [Launch and Doctor](../SKILL.md) before driving a feature. Each invocation seeds the same events in a fresh directory. Reuse one pair of doctor and restart transcripts for the whole map.

- [Thread stops](stops.md) checks which run wakes the project lead.
- [Questions and approvals](requests.md) checks the driver conversation, approval bot and resolution.
- [Restart](restart.md) checks saved cursors and duplicate delivery.
- [Outage](outage.md) checks that messages survive an unreachable OpenMausBot and arrive once.
- [Archiving](archive.md) checks that finished threads' conversations are filed away.

Check every entry point listed for the affected feature. Report any missing event, route or command with its unmet precondition. A preview proves only the preview path.
