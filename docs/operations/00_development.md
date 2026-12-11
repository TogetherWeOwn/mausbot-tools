# Development

## First checkout

```sh
git clone https://github.com/TogetherWeOwn/mausbot-tools.git
cd mausbot-tools
make setup
```

`rust-toolchain.toml` pins the compiler, so `rustup` installs the right one on first use. `make setup` fetches dependencies and points git at `.githooks/`, whose pre-commit hook runs the fast checks.

## Commands

`make check-changed` runs what CI runs for your change: formatting, clippy, typecheck, tests, and the repository policy tests in `.github/scripts/`. `make check` runs all of it plus `cargo deny`. The [Makefile](../../Makefile) has the rest.

## Running a tool

```sh
cargo run -p t3-wake -- --dry-run --once
```

`--dry-run` logs what would happen without waking anyone and `--once` runs a single pass. Use a scratch config directory (`T3_WAKE_CONFIG_DIR=<dir>`), not your real `~/.config/t3-wake/`. Config and secrets never go in the repository.
