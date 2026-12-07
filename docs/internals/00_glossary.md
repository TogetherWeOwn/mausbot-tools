# Glossary

- **Thread**: a T3 Code conversation. It is the unit `t3-wake` watches.
- **Stop**: the moment a thread ends its current turn and waits. A stop is what triggers a wake.
- **Route**: an entry in `routes.json` that maps a T3 project to the bot that hears about its threads' stops. A `default` bot covers projects with no entry.
- **Bot**: the automated agent that a route wakes.
- **Wake**: the single call `t3-wake` makes to a bot after a stop.
