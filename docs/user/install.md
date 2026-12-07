# Install

## From a release

1. Download the tarball for your platform from the [releases page](https://github.com/TogetherWeOwn/mausbot-tools/releases). Stable releases are the latest non-prerelease. Nightlies are prereleases.
2. Check it against `SHA256SUMS` from the same release: `sha256sum --check --ignore-missing SHA256SUMS`.
3. Unpack it and put the `t3-wake` binary on your `PATH`. To run it as a systemd user service, copy `crates/t3-wake/t3-wake.service` to `~/.config/systemd/user/` and enable it.

Release tarballs are built for `x86_64-unknown-linux-musl` (one static binary, no libc to match).

## From source

```sh
git clone https://github.com/TogetherWeOwn/mausbot-tools.git
cd mausbot-tools
cargo install --path crates/t3-wake --locked
```

The pinned Rust toolchain installs itself through `rust-toolchain.toml` when you have `rustup`.

## Config

Config lives outside the repository, in `~/.config/t3-wake/`: `routes.json` for the routes and `token` for the credential. See the [user guide](./README.md) and `crates/t3-wake/routes.example.json`.
