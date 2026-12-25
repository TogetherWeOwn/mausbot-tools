# Release runbook

How Mausbot Tools ships. The whole flow lives in `.github/workflows/release.yml`; this page explains the parts a person has to know or set up once.

## Channels

| Channel | Trigger | What it produces |
| --- | --- | --- |
| nightly | Scheduled (`17 9 * * *`) or manual `nightly` | A prerelease tagged `vX.Y.Z-nightly.YYYYMMDD.N`, only when `main` is at least 6 hours and one commit past the last nightly |
| stable | Push a `vX.Y.Z` tag, or manual `stable` | The latest nightly's exact commit, promoted. Stable never ships a commit nightly has not run |
| preview | Manual only | An untagged draft release for any branch, never published |

Set the repository variable `PAUSE_NIGHTLY=true` to stop scheduled nightlies. Manual runs still work.

Agents may start a release themselves (a manual `nightly`, `stable` or `preview` run of `release.yml`) whenever they are working toward a specific release; it needs no separate approval. The scheduled nightly keeps its `17 9 * * *` (UTC) schedule.

## How a version is decided

The version comes from the tag and is stamped into the build in memory. Nothing is committed before the release. After a stable release, the `finalize` job pushes the version to the branch `release/record-<tag>` and opens the pull request `chore(release): prepare <tag>`. `main` records the version once that pull request merges.

## One-time setup

1. Keep **Allow GitHub Actions to create and approve pull requests** on under **Settings > Actions > General**. `finalize` opens the version pull request with the workflow's own token, so it needs no app or key.
2. Optional: add `DISCORD_RELEASE_WEBHOOK_URL` for announcements.

## Cutting a stable release

1. Confirm the latest nightly is healthy.
2. Run the workflow with channel `stable` (or push the tag).
3. Watch `release` and `finalize`.
4. Merge the version pull request.

## Merging the version pull request

Open the pull request that `finalize` prints.

1. Select **Approve workflows to run**. GitHub holds CI because a workflow opened the pull request. You need write access.
2. Wait for `Check` to pass.
3. Review and merge the pull request like any other change. If `main` already records a later stable release, close it instead.

GitHub fails the held runs after 30 days. To start new ones, close and reopen the pull request.

## Recovering

- A failed publisher is never cancelled by a newer run. Fix the cause and re-run the failed jobs.
- A release stuck as a draft holds no tag. Delete it and start again.
- If `finalize` fails, re-run the failed jobs. The release is already public, and the new run picks up any branch or pull request that the failed run made.
- If `finalize` already succeeded once and succeeds again on a re-run, GitHub also re-runs `announce_discord`. With a webhook set, the release is then announced twice.
- If `finalize` says that the branch holds other changes, delete or rename that branch, then re-run the failed jobs.
- If `finalize` says that the branch is already merged into `main`, a merge commit recorded the version and was then reverted. Delete that branch, then re-run the failed jobs. If `finalize` succeeded before that merge, the release is announced twice when a webhook is set. If the revert was meant to stay, do neither.
- If the version pull request conflicts because an older release's one merged first, use one of the two fixes below. Re-running `finalize` alone succeeds but keeps the conflict.
- If GitHub no longer lets you re-run the job, run `node .github/scripts/set-release-version.cjs X.Y.Z` on a new branch and open a pull request. The Discord announcement waits for `finalize`, so if `finalize` never succeeded, post it by hand.

### Clearing a version pull request conflict

Either fix leaves one pull request that merges. Handle it as in [Merging the version pull request](#merging-the-version-pull-request).

**Merge `main` into the branch.** This keeps the pull request.

Start from a clean checkout: `git status --short --untracked-files=no` must print nothing. Otherwise your own edits to tracked files are committed and pushed too.

Replace `X.Y.Z` with the version the pull request records. The second command resets your local copy of the branch to the one on GitHub, so it discards any commits there that you have not pushed:

```sh
git fetch origin
git switch -C release/record-vX.Y.Z origin/release/record-vX.Y.Z
git merge --no-commit -X theirs origin/main
node .github/scripts/set-release-version.cjs X.Y.Z
git commit --all --no-edit
git push origin release/record-vX.Y.Z
```

**Or start over.** Delete the branch `release/record-vX.Y.Z`, which closes the pull request. Then open that release's workflow run and re-run the `finalize` job, which opens a new one. With a webhook set, the release is announced twice.
