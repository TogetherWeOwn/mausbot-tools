# Architecture

## Shape

The repository is a Cargo workspace. Each tool is its own crate under `crates/` and builds one binary. Crates do not depend on each other until a second tool needs shared code.

## Deterministic by design

Tools react to events with plain code. They make no model calls and run no heuristics that guess. A decision that needs judgment belongs in the bot a tool wakes.

## Config and secrets

Config and secrets live outside the repository, in `~/.config/t3-wake/` for `t3-wake`: `routes.json` for the routes and `token` for the credential. The repository ships only `crates/t3-wake/routes.example.json` with placeholder values. A tool never reads config from the repository or the working directory, and never logs a secret.

## Wakes never use `current`

A wake goes to the driver's own conversation, else to one dedicated conversation per bot and thread that t3-wake creates and remembers. `--task current` would drop a stop into whatever the bot has open at that moment. Creating a conversation also makes it the bot's selected one in OpenMausBot. That side effect is accepted: it is rare, and the bot is woken anyway.

## A gap in the feed is reconciled, not counted

T3's feed keeps events for a limited time, and T3 is down while it updates. A cursor that fell behind comes back `truncated`, with the dropped events gone for good. A stop is then only visible as the thread's current state. So after any failed poll or `truncated`, a reconcile pass lists the threads whose latest run settled since the gap began, plus the questions still waiting, builds the same event for each from what T3 shows now, and runs the normal decision. It uses no second code path for deciding, and a stop already sent or queued is skipped by its send id, so a pass can run twice and wake once. The gap is stored in the state file, so a restart in the middle keeps it open.

## A bot that refuses a wake is replaced by the default bot

A bot that is out of usage refuses the send, and a lead in that state would never hear its stops. After two sends to a bot other than `default` that `openmausbot` refused (it ran and exited non-zero), the wake goes to `default` instead, under the same send id. A timeout never moves a wake, because the message may have arrived. The rule reads the exit status only. A bot that accepts the message and then cannot act on it looks like success to t3-wake, and the existing follow-up count (`acted`) is the only trace.

## Trust boundaries

- The config directory is trusted input, owned by the user who runs the tool.
- Events from the T3 Code host are untrusted input. Parse them at the edge into typed values and reject what does not parse.
- The `driver:` line in a thread's first message is thread text, so it is untrusted. It only picks a bot from the `bots` allow-list in the config, by name or by the bot id the config holds. It never names a bot directly. Its optional conversation id is untrusted too: t3-wake accepts only 1 to 64 letters, digits, `-` or `_` starting with a letter or digit and not `new` or `current` (which `openmausbot send --task` reads as keywords), passes it as one argument to `openmausbot`, and sends it only to that allow-listed bot, whose server rejects a conversation that is not its own.
- Thread text that a wake carries is clipped and can only read as data, never as another wake: the last message, error and question are quoted line by line with `> `, and the title and card label are cut to one line inside double quotes. Repository names from T3 reach `gh` only as plain `owner/name`.
- A bot is a downstream consumer. A tool wakes it and does not trust its reply to steer the tool.
