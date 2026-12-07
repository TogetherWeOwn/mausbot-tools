# Mausbot Tools User Guide

Mausbot Tools is a set of small command line tools for running bots next to T3 Code. Each tool is deterministic and makes no model calls.

## t3-wake

`t3-wake` is a daemon. It follows the event stream of a T3 Code server. When a thread stops, it wakes the bot you mapped to that thread's project. It decides with plain rules, never a model.

### Quickstart

1. [Install](./install.md) the binary.
2. Create `~/.config/t3-wake/` and copy `crates/t3-wake/routes.example.json` there as `routes.json`.
3. Put your token in the `token` file in the same directory and make it readable only by you.
4. Edit `routes.json` to map your T3 projects to your bots.
5. Try it with `t3-wake --dry-run --once`, which logs what it would do without waking anyone, then start `t3-wake`.

Your `routes.json` and `token` stay on your machine. They are never part of this repository.
