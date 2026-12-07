# Architecture

## Shape

The repository is a Cargo workspace. Each tool is its own crate under `crates/` and builds one binary. Crates do not depend on each other until a second tool needs shared code.

## Deterministic by design

Tools react to events with plain code. They make no model calls and run no heuristics that guess. A decision that needs judgment belongs in the bot a tool wakes.

## Config and secrets

Config and secrets live outside the repository, in `~/.config/t3-wake/` for `t3-wake`: `routes.json` for the routes and `token` for the credential. The repository ships only `crates/t3-wake/routes.example.json` with placeholder values. A tool never reads config from the repository or the working directory, and never logs a secret.

## Wakes never use `current`

A wake goes to the driver's own conversation, else to one dedicated conversation per bot and thread that t3-wake creates and remembers. `--task current` would drop a stop into whatever the bot has open at that moment. Creating a conversation also makes it the bot's selected one in OpenMausBot. That side effect is accepted: it is rare, and the bot is woken anyway.

## Trust boundaries

- The config directory is trusted input, owned by the user who runs the tool.
- Events from the T3 Code host are untrusted input. Parse them at the edge into typed values and reject what does not parse.
- The `driver:` line in a thread's first message is thread text, so it is untrusted. It only picks a bot from the `bots` allow-list in the config, by name or by the bot id the config holds. It never names a bot directly. Its optional conversation id is untrusted too: t3-wake accepts only 1 to 64 letters, digits, `-` or `_` starting with a letter or digit, passes it as one argument to `openmausbot`, and sends it only to that allow-listed bot, whose server rejects a conversation that is not its own.
- Thread text that a wake carries is clipped and can only read as data, never as another wake: the last message, error and question are quoted line by line with `> `, and the title and card label are cut to one line inside double quotes. Repository names from T3 reach `gh` only as plain `owner/name`.
- A bot is a downstream consumer. A tool wakes it and does not trust its reply to steer the tool.
