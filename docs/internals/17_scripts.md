# Scripts

Rules for repository scripts in `scripts/`:

- Plain `bash` with `set -euo pipefail`. No other interpreter.
- A script does one job and names it. Prefer a `make` target that calls it.
- A script never touches the user's config directory, never prints a secret, and never needs network access to run its check.
- `.github/scripts/` holds the release logic and the repository policy tests, in Node, with tests next to the code. `make policy` runs them.
