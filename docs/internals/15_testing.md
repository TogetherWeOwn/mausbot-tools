# Testing

## What to test

A new test earns its cost when it catches a regression that the compiler and clippy cannot, in logic a person would notice failing: which thread maps to which bot, one wake per stop, config parsing, and anything that handles a secret or a path. Keep the bar high. Zero new tests is a valid answer for a small fix.

Not worth a test: logging text, struct field wiring, and code that only calls a library.

## How

- Put decisions in pure functions and test them directly with plain inputs.
- Never reach a real T3 Code host or a real bot. Use a local fake server on an ephemeral port when an end-to-end check needs one.
- Fixtures use placeholders only. No real token, thread id, bot id, or hostname.
- A flaky test is fixed or deleted, never retried.
