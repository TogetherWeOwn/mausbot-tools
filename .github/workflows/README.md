# Actions event policies

In a public repository, GitHub [blocks `pull_request_target` by default](https://docs.github.com/en/actions/reference/security/securely-using-pull_request_target#default-policy-for-pull_request_target). PR Vouch and PR Limits need that event, so this repository has one Actions policy for each of them. The policies are repository settings. Nothing in the source tree creates or checks them.

| Workflow file | Policy | Allowed events |
| --- | --- | --- |
| [`pr-vouch.yml`](./pr-vouch.yml) | `Events for pr-vouch` | `pull_request_target`, `issue_comment`, `push` |
| [`pr-limits.yml`](./pr-limits.yml) | `Events for pr-limits` | `pull_request_target`, `schedule`, `workflow_dispatch` |

Each policy is active and targets only its own file. A policy blocks every event that it does not list, so its events must match the `on:` block in the file. When you change that block, change the policy too, under **Settings > Actions > Policies**.

Print the live policies:

```sh
gh api repos/TogetherWeOwn/mausbot-tools/actions/policies --jq '.policies[]._links.self.href' |
	xargs -n1 gh api --jq '[.name, .enforcement, .conditions.workflow_path.include[], .rules[].parameters.allowed_events[]] | join(" ")'
```

## Diagnose a run with zero jobs

A blocked run ends as `startup_failure` with zero jobs and no logs. List the blocked runs:

```sh
gh run list -R TogetherWeOwn/mausbot-tools --event pull_request_target --status startup_failure
```

1. Open the run page in a browser and read the annotation. A blocked run says "GitHub restricts `pull_request_target` on public repositories by default". `gh run view` does not show this text and suggests a workflow file issue instead.
2. Compare the live policies with the table and with the `on:` block of the file.
3. Correct the policy. Do not re-run the blocked run, because GitHub rejects the re-run.

## Verify on a new pull request

Open a new pull request after you change a policy. A push to an open pull request does not test PR Limits, which runs only when a pull request is opened or reopened.

```sh
gh run list -R TogetherWeOwn/mausbot-tools --event pull_request_target --branch <branch>
```

PR Vouch and PR Limits must both end as `success`, and PR Vouch must add a `vouch:` label. A green `Check` does not prove that they ran. CI uses `pull_request`, which GitHub does not block.
