---
title: Project Conventions
model: gpt-6-1-sol
reasoning: low
input: incremental
tools:
  - browse_code
  - modify_pr
include:
  - "**/*.rs"
exclude:
  - "**/tests/**/*.rs"
requires:
  - Check
maxBudgetPerRun: 5
maxBudgetPerPR: 25
conclusion: neutral
showToolCalls: true
---

# Project conventions review

Flag a change that:

- Adds a model call, a prompt, or a guessing heuristic to a tool. Tools are deterministic.
- Reads config or a secret from the repository, the working directory, or an environment variable other than the documented config directory.
- Puts a token, route, thread id, bot id, hostname, or personal data in code, tests, fixtures, docs, or comments.
- Logs a secret, or logs a decision without naming the route.
- Uses `unwrap()`, `expect()` on external input, or `unsafe`.
- Adds a dependency without a reason the change states.
