# Architecture

## Shape

The repository is a Cargo workspace. Each tool is its own crate under `crates/` and builds one binary. Crates do not depend on each other until a second tool needs shared code.

## Deterministic by design

Tools react to events with plain code. They make no model calls and run no heuristics that guess. A decision that needs judgment belongs in the bot a tool wakes.

## Config and secrets

Config and secrets live outside the repository, in `~/.config/t3-wake/` for `t3-wake`: `routes.json` for the routes and `token` for the credential. The repository ships only `crates/t3-wake/routes.example.json` with placeholder values. A tool never reads config from the repository or the working directory, and never logs a secret.

## Trust boundaries

- The config directory is trusted input, owned by the user who runs the tool.
- Events from the T3 Code host are untrusted input. Parse them at the edge into typed values and reject what does not parse.
- The `driver:` line in a thread's first message is thread text, so it is untrusted. It only picks a bot from the `bots` allow-list in the config. It never names a bot directly.
- A bot is a downstream consumer. A tool wakes it and does not trust its reply to steer the tool.
