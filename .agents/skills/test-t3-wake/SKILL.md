---
name: test-t3-wake
description: Run the required local smoke check after changing t3-wake behavior, config parsing, or wake logic.
---

# Test t3-wake

Follow [verify-t3-wake](../verify-t3-wake/SKILL.md). The primary agent runs the doctor for the required `--dry-run --once` check, then drives the affected workflows.

If the change needs a different event or route, adapt the fixture and expectations in a scratch copy of the helper. Use the [example routes](../../../crates/t3-wake/routes.example.json) for config changes. Report which case you exercised.
