const assert = require("node:assert/strict");
const { join } = require("node:path");
const test = require("node:test");
const { decide, enforceOpenLimit, parseExemptions, sweep } = require("./pr-limits.cjs");

process.chdir(join(__dirname, "..", ".."));

const ago = (hours) => new Date(Date.now() - hours * 60 * 60 * 1000).toISOString();
const core = { info() {}, notice() {}, warning() {} };
const repo = { owner: "example", repo: "app" };
const pr = (number, labels, fields) => ({
  number,
  baseRefName: "main",
  author: { login: "newcomer" },
  labels: { nodes: labels.map((name) => ({ name })) },
  timelineItems: { nodes: labels.map((name) => ({ createdAt: ago(80), label: { name } })) },
  ...fields,
});

function fakeGitHub({ listed = [], fresh, authorPRs = [] } = {}) {
  const writes = [];
  const record = (kind) => async (params) => {
    writes.push([kind, params.issue_number ?? params.pull_number, params.name].filter(Boolean).join(" "));
  };
  const github = {
    graphql: async (query) => {
      if (query.includes("search(")) return { search: { nodes: authorPRs.map((number) => ({ number })) } };
      if (query.includes("pullRequest(")) return { repository: { pullRequest: fresh } };
      return { repository: { pullRequests: { pageInfo: { hasNextPage: false }, nodes: listed } } };
    },
    rest: {
      repos: { getCollaboratorPermissionLevel: async () => ({ data: { permission: "read" } }) },
      issues: {
        createComment: record("comment"),
        addLabels: record("label"),
        removeLabel: record("unlabel"),
      },
      pulls: { update: record("close") },
    },
  };
  return { github, writes };
}

test("the exemption list fails closed", () => {
  for (const text of ["", "# no entries\n", "github:someone\nnot a login\n"]) {
    assert.throws(() => parseExemptions(text));
  }
});

test("a close window never closes on unknown mergeability, and a reply clears the notice", () => {
  const now = Date.now();
  const nobody = new Set(["someone"]);
  const stale = (mergeable) => pr(1, ["vouch:unvouched", "needs-rebase"], { mergeable, updatedAt: ago(30 * 24) });
  assert.equal(decide(stale("CONFLICTING"), nobody, now), "close-conflict");
  assert.equal(decide(stale("UNKNOWN"), nobody, now), "skip");
  assert.equal(decide(pr(1, ["triage:closing"], { updatedAt: ago(1) }), nobody, now), "clear-notice");
});

test("the open PR limit counts only older PRs and yields to a maintainer's reopen", async () => {
  const opened = (action, number, sender) => ({
    repo,
    payload: {
      action,
      sender: { login: sender },
      pull_request: { number, user: { login: "newcomer", type: "User" }, labels: [] },
    },
  });
  for (const [action, number, sender, closes] of [
    ["opened", 10, "newcomer", false],
    ["opened", 13, "newcomer", true],
    ["reopened", 13, "maintainer", false],
  ]) {
    const { github, writes } = fakeGitHub({ authorPRs: [10, 11, 12, 13] });
    await enforceOpenLimit({ github, context: opened(action, number, sender), core, dryRun: false });
    assert.equal(writes.includes(`close ${number}`), closes, `${action} #${number} by ${sender}`);
  }

  const { github, writes } = fakeGitHub({ authorPRs: [10, 11, 12, 13] });
  github.rest.repos.getCollaboratorPermissionLevel = async () => {
    throw Object.assign(new Error("Bad Gateway"), { status: 502 });
  };
  await assert.rejects(enforceOpenLimit({ github, context: opened("opened", 13, "newcomer"), core, dryRun: false }));
  assert.deepEqual(writes, [], "A lookup that fails must close nothing.");
});

test("a rebase request is posted once, before its label starts the clock", async () => {
  const { github, writes } = fakeGitHub({
    listed: [pr(7, ["vouch:unvouched"], { mergeable: "CONFLICTING", updatedAt: ago(1) })],
  });
  github.rest.issues.createComment = async ({ issue_number }) => {
    writes.push(`comment ${issue_number}`);
    throw Object.assign(new Error("Bad Gateway"), { status: 502 });
  };
  await assert.rejects(sweep({ github, context: { repo }, core, dryRun: false }));
  assert.deepEqual(writes, ["comment 7"]);
});

test("a close re-reads the PR first, and drops the label so a maintainer's reopen stands", async () => {
  const closing = pr(8, ["triage:closing"], { mergeable: "MERGEABLE", updatedAt: ago(80) });
  const replied = fakeGitHub({ listed: [closing], fresh: { ...closing, state: "OPEN", updatedAt: ago(0) } });
  await sweep({ github: replied.github, context: { repo }, core, dryRun: false });
  assert.deepEqual(replied.writes, [], "A reply since the list was read keeps the PR open.");

  const silent = fakeGitHub({ listed: [closing], fresh: { ...closing, state: "OPEN" } });
  await sweep({ github: silent.github, context: { repo }, core, dryRun: false });
  assert.deepEqual(silent.writes, ["comment 8", "close 8", "unlabel 8 triage:closing"]);
});
