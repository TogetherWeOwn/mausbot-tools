# Glossary

- **Thread**: a T3 Code conversation. It is the unit `t3-wake` watches.
- **Worktree**: a separate checkout where a T3 Code thread can work. A thread without one uses its project root.
- **Model lock**: the provider instance, model and effort a thread must keep until an owner approves a change.
- **Stop**: the moment a thread ends its current turn and waits. A stop is what triggers a wake.
- **Route**: an entry in `routes.json` that maps a T3 project to the bot that hears about its threads' stops. A `default` bot covers projects with no entry.
- **Bot**: the automated agent that a route wakes.
- **Driver**: the bot that started a thread and is working through it. A brief names it on a `driver:` line, and may name its conversation for a wake.
- **Conversation**: an OpenMausBot conversation (a task) inside a bot. It is the unit a wake is delivered to.
- **Card**: an item in a thread's activity that waits for a person: a secret, link, handoff or feedback request. T3 sends no event for it, so t3-wake looks for it.
- **Wake**: what `t3-wake` tells a bot about one stop. Wakes for the same conversation that are due together share one message.
- **Escalation**: a single alert to the configured bot when delivery fails or a stop still needs action after reminders.
- **Gap**: a stretch when T3's event feed may have dropped events: polls failed, or a poll came back `truncated`. A gap is closed by a reconcile pass, which decides again each stop and question T3 still shows since the gap began.
- **Owner hold**: the `needs-owner-approval` label on an issue. The bot must leave that issue alone.
- **Manual block**: a Blocked project issue with no recorded dependencies. Only a person can release it on the board.
