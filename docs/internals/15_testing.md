# Testing

## What to test

"Assert what the code's users can observe, so that the test fails when that behavior breaks and keeps passing when only the internals change." ([pstack](https://github.com/backnotprop/pstack/blob/main/skills/principle-test-behavior-not-implementation/SKILL.md))

- Never reach a real T3 Code host or a real bot. Use a local fake server on an ephemeral port when an end-to-end check needs one.
- Fixtures use placeholders only. No real token, thread id, bot id, or hostname.
