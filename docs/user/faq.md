# FAQ

## Where does t3-wake keep its config?

In `~/.config/t3-wake/`: `routes.json` and `token`. Nothing is read from the repository or the working directory.

## Does t3-wake call a model?

No. It maps a stopped thread to a bot with the rules in your routes and wakes that bot. Any thinking happens in the bot.

## Is it safe to share my routes file?

No. Treat `routes.json` and `token` like credentials. Share `routes.example.json` instead.

## A thread stopped and nothing woke. What now?

Check that the thread's project has a route or that `default` is set, then read the log. Every decision (woke, skipped, failed) is logged with the route name.
