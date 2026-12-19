# omb-board

Use GitHub Issues and TogetherWeOwn Engineering Project #1 as the live queue.
Each invocation reads GitHub directly. There is no queue file, background job or sync step.

Build with `cargo build --locked -p omb-board`. Run the binary from the workspace root.
Put `gh-app-token` and `gh` on PATH. The app needs read access to the project,
issues and their dependencies. Changing Status needs project write access.
Posting a comment also needs issue write access. Keep output and comment text private.

```sh
target/debug/omb-board ready
```

This read-only command prints one `owner/repo#number` per line in project order.
It includes open Ready issues and open Blocked issues with at least one dependency
and all dependencies closed. Archived items, pull requests, drafts and issues
labeled `needs-owner-approval` are excluded. Check the exit status before using
the list. An access error, partial GraphQL result or inconsistent page fails the run.

## Change the board

The following commands write to GitHub. Replace the example issue with the intended one.

```sh
target/debug/omb-board transition example/tools#42 'In progress' --comment 'Thread: [work](https://example.invalid/thread)'
target/debug/omb-board transition example/tools#42 Verified --comment 'Verified by replaying the failing input.'
target/debug/omb-board unblock
```

A bare `repo#number` selects a TogetherWeOwn repository. Quote `In progress`.
The other targets are `Ready`, `Review`, `Blocked` and `Verified`.
Only Status changes. The optional text goes on the issue after Status is confirmed.
An owner hold prevents changes. A Blocked issue with no recorded dependencies
is a manual block. Resolve it on GitHub. Neither command releases manual blocks
or issues with open dependencies.

`unblock` rechecks each eligible Blocked item immediately before promoting it
to Ready. It prints each verified change and reports skipped stale candidates
on stderr. A failure stops the run and preserves earlier changes.

## Recover or roll back

GitHub reads and writes are separate requests. Run one writer at a time.
If a write is unconfirmed, check the project and issue history for intervening
edits before retrying. A retry skips an already matching Status. Identical
comment text anywhere on that issue counts as posted, ignoring surrounding
whitespace and line ending differences. Use distinct text for distinct evidence.

To undo a change, confirm the prior Status in project history and restore it
on GitHub only if no newer decision supersedes it. Correct any comment separately.
To stop using the tool, stop invoking it and manage the queue directly on GitHub.
Never restore a local snapshot over the board.

Run `cargo test --locked -p omb-board` for the decision checks and, on Unix,
isolated binary replays with synthetic responses and fake commands.
