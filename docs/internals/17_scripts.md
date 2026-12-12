# Scripts

Rules for repository scripts in `scripts/`:

- A script does one job and names it. Prefer a `make` target that calls it.
- A script never touches the user's config directory, never prints a secret, and never needs network access to run its check.

Keep Node tests beside the release and policy scripts in `.github/scripts/`.
