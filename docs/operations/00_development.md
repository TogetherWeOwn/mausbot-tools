# Development

## First checkout

```sh
git clone https://github.com/TogetherWeOwn/mausbot-tools.git
cd mausbot-tools
make setup
```

`rust-toolchain.toml` pins the compiler, so `rustup` installs the right one on first use. `make setup` fetches dependencies and points git at `.githooks/`, whose pre-commit hook runs the fast checks.

## Commands

| Command | What it runs |
| --- | --- |
| `make check` | Everything CI runs, plus `cargo deny` |
| `make check-changed` | Checks scoped to the crates you changed |
| `make fmt` | `cargo fmt --all` |
| `make lint` | `cargo clippy --workspace --all-targets -- -D warnings` |
| `make test` | `cargo test --workspace` (narrow with `TEST_ARGS=<filter>`) |
| `make build` | Release build of the workspace |

## Running a tool

```sh
cargo run -p t3-wake -- --dry-run --once
```

`--dry-run` logs what would happen without waking anyone and `--once` runs a single pass. Use a scratch config directory (`T3_WAKE_CONFIG_DIR=<dir>`), not your real `~/.config/t3-wake/`. Config and secrets never go in the repository.
