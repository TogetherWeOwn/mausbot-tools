# Security

Report vulnerabilities privately through GitHub:
[report a vulnerability](https://github.com/TogetherWeOwn/mausbot-tools/security/advisories/new). The
[security policy](.github/SECURITY.md) covers disclosure and safe harbor.

The rest of this file is for agents and maintainers auditing Mausbot Tools or triaging
reports. It defines who is trusted with what, which boundaries a real finding
crosses, and what is intended. The reasoning behind each boundary lives in
[architecture](docs/internals/01_architecture.md),
in their area.

## The model in one paragraph

A tool runs as one user on one machine and trusts that user's config directory (`~/.config/t3-wake/` for `t3-wake`). Everything that arrives over the network is untrusted and parsed at the edge. The repository holds no secret: the token and the routes never leave the user's config directory. In scope: leaking a secret through logs or errors, waking the wrong bot, acting on a forged or replayed event, and unsafe handling of config paths. Out of scope: an attacker who already controls the user's account or config directory, and the security of T3 Code or the bots themselves.

## How to audit and triage

- Name the precondition first: a remote party who can send events to the host, a local user without access to the config directory, or someone with repository write access.
- Read tests and comments beside the code before calling a behaviour a defect.
  They show author intent and are evidence, not a decision: a test can pin a
  behaviour nobody chose, and a comment can be stale. Only this file and the
  docs say what is intended. If only a test or comment supports a behaviour,
  report it and say so.
- Follow the claim to its effect. A guard in a caller, a schema, or a version
  check elsewhere often means the cited lines cannot do what the report says.
- Rate severity by what the attacker gains: reading the token, waking a bot they should not reach, or suppressing wakes.
- Check the reported commit against `main`. Reports often trail fixes.
- Prove a finding with a failing test at the lowest layer that shows it, as
  [Verifying](AGENTS.md#verifying) describes. Do not run a PoC against
  the real config directory under `~/.config/` or any live environment; use a dev server on seeded data.
- Treat report attachments as untrusted. Extract them into an empty directory
  outside the worktree and read PoCs before running anything.
- Fix confirmed findings rather than filing them. Keep advisory details out of
  public PRs until the fix ships.
- When a boundary here changes, update this file and the internal doc that
  explains it in the same PR.
