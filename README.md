# Mausbot Tools

Small internal operations tools, one Rust crate per tool. Each tool is deterministic: it reacts to events with plain code and makes no model calls.

- [**safe-archive-guard**](./crates/safe-archive-guard/README.md) checks whether a local path is idle before archival or deletion.
- **t3-wake**: a daemon that wakes a bot when a T3 Code thread stops.
- [**t3-dispatch**](./crates/t3-dispatch/README.md) checks launch requirements and model locks before sending thread operations to T3 Code.
- [**omb-board**](./crates/omb-board/README.md) reads the live engineering queue and verifies GitHub Project status changes.
- [**omb-doctor**](./crates/omb-doctor/README.md) checks local orchestration state without changing it.

## Documentation

- [User guide](./docs/user/README.md)
- [Install](./docs/user/install.md)
- [FAQ](./docs/user/faq.md)

[All docs](./docs/README.md) has the full list.

## Contributing

We have limited review capacity. Small, focused fixes are the most likely to be merged. Features need an approved discussion first.

- Read [CONTRIBUTING.md](./CONTRIBUTING.md) before you report a bug or open a pull request.
- Put feature requests in [Ideas](https://github.com/TogetherWeOwn/mausbot-tools/discussions/categories/ideas).
- Build from source with the [development runbook](./docs/operations/00_development.md#first-checkout). The [architecture overview](./docs/internals/01_architecture.md) explains how it works.

## License

The source code in this repository is licensed under the [MIT License](./LICENSE).

## Trademarks and forks

The MIT license applies **only to the source code**. It does not grant any rights to TogetherWeOwn's trademarks, branding, or trade dress, including the **Mausbot Tools** name, wordmark, logos, and application icons.

If you fork, redistribute, or build on Mausbot Tools's source code:

- **Use your own branding.** Replace the Mausbot Tools name, wordmark, logos, and application icons in any public fork, redistributed build, website, package, or app store listing.
- **Be explicitly clear that your project is unofficial.** Do not use the Mausbot Tools name, wordmark, logo, or branding in your own projects without making it unmistakably clear that your project is unofficial and not affiliated with or endorsed by TogetherWeOwn

Using our name, wordmark, logo, or branding in a way that suggests official status or affiliation is trademark infringement and unlawful. **Any project indicating or implying that it is an official version of Mausbot Tools when it is not will be pursued to the full extent of the law.**

See [TRADEMARK.md](./TRADEMARK.md) for the full trademark and branding policy.
