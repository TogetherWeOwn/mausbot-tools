const assert = require("node:assert/strict");
const { execFileSync } = require("node:child_process");
const { existsSync, lstatSync, readdirSync, readFileSync } = require("node:fs");
const { createRequire } = require("node:module");
const { join } = require("node:path");
const { test } = require("node:test");

const dir = join(__dirname, "..", "workflows");
const workflows = readdirSync(dir)
  .filter((f) => /\.ya?ml$/.test(f))
  .map((f) => ({
    file: f,
    text: readFileSync(join(dir, f), "utf8").replace(/^\s*#.*\n/gm, ""),
  }));

function jobs(text) {
  const body = text.split(/^jobs:\n/m)[1] ?? "";
  const found = {};
  for (const block of body.split(/^(?=  [\w-]+:\n)/m)) {
    const name = /^  ([\w-]+):\n/.exec(block)?.[1];
    if (name) found[name] = block;
  }
  return found;
}

const header = (block) => block.split(/^ {4}steps:\n/m)[0];
const steps = (block) => block.split(/^ {6}- /m).slice(1);
const canWrite = (block) =>
  /contents: write|write-all|create-github-app-token|packages: write/.test(block);
const runsProjectCode = (block) =>
  /setup-ci-deps|setup-vp@|\b(?:vp|pnpm|npm|npx|yarn|bun|cargo|uv|pip|poetry|go|make) (?:install|i|ci|run|build|test|exec|sync|get|generate)\b/.test(
    block,
  );

const actionsDir = join(__dirname, "..", "actions");
const actions = readdirSync(actionsDir).map((name) => ({
  file: `actions/${name}/action.yml`,
  text: readFileSync(join(actionsDir, name, "action.yml"), "utf8").replace(/^\s*#.*\n/gm, ""),
}));

for (const { file, text } of [...workflows, ...actions]) {
  test(`${file}: third-party actions are pinned to a full commit SHA`, () => {
    for (const m of text.matchAll(/^\s*-?\s*uses:\s*["']?([^\s#"']+)/gm)) {
      const ref = m[1];
      // ./ and $/ are actions in this repository; $/ reads them at the workflow's own commit.
      if (ref.startsWith("./") || ref.startsWith("$/") || ref.startsWith("docker://")) continue;
      assert.match(ref, /@[0-9a-f]{40}$/, `Pin ${ref} to a full commit SHA`);
    }
  });
}

for (const { file, text } of workflows) {
  test(`${file}: permissions are declared, at the top or on every job`, () => {
    if (/^permissions:/m.test(text)) return;
    for (const [name, block] of Object.entries(jobs(text))) {
      assert.match(header(block), /^ {4}permissions:/m, `${name} has no permissions block`);
    }
  });

  test(`${file}: secrets reach steps, never the whole workflow or job`, () => {
    const top = text.split(/^jobs:\n/m)[0];
    assert.doesNotMatch(top, /secrets\./, "workflow-level env holds a secret");
    for (const [name, block] of Object.entries(jobs(text))) {
      if (/^ {4}uses: /m.test(block)) continue; // reusable workflow call passes secrets: explicitly
      const env = /^ {4}env:\n((?: {6}.*\n)*)/m.exec(header(block))?.[1] ?? "";
      assert.doesNotMatch(env, /secrets\./, `${name} puts a secret in job-level env`);
    }
  });

  test(`${file}: no job both holds a write token and installs or runs project code`, () => {
    for (const [name, block] of Object.entries(jobs(text))) {
      if (/^ {4}uses: /m.test(block)) continue;
      assert.ok(!(canWrite(block) && runsProjectCode(block)), `${name} can write and runs code`);
    }
  });

  if (/^\s*pull_request_target:/m.test(text)) {
    test(`${file}: pull_request_target never checks out the pull request's code`, () => {
      assert.doesNotMatch(
        text,
        /ref:\s*\$\{\{\s*github\.event\.pull_request\.head\.(?:sha|ref)/,
        "pull_request_target runs with secrets; checking out the PR head runs untrusted code with them",
      );
    });
  }
}

test("every job that checks out code does not keep the token unless it pushes", () => {
  for (const { file, text } of workflows) {
    for (const [name, block] of Object.entries(jobs(text))) {
      for (const step of steps(block)) {
        if (!/uses: actions\/checkout@/.test(step)) continue;
        if (/persist-credentials: true/.test(step)) {
          assert.ok(canWrite(block), `${file} ${name} keeps checkout credentials but never writes`);
        }
      }
    }
  }
});

test("no workflow pushes to main, where changes land through reviewed pull requests", () => {
  for (const { file, text } of workflows) {
    assert.doesNotMatch(text, /git push[^\n]*\bmain\b/, `${file} pushes to main`);
  }
});

test("rust-toolchain.toml alone picks the Rust toolchain", () => {
  const own = [...workflows, ...actions]
    .filter(({ text }) => /dtolnay\/rust-toolchain|^\s*toolchain:/m.test(text))
    .map(({ file }) => file);
  assert.deepEqual(
    own,
    [],
    "These install their own Rust toolchain, but cargo builds with the one rust-toolchain.toml " +
      "pins. Run `rustup toolchain install`, which installs that one.",
  );
  assert.match(
    readFileSync(join(__dirname, "..", "..", "rust-toolchain.toml"), "utf8"),
    /^channel = "\d+\.\d+\.\d+"$/m,
    "Pin an exact Rust version, so every machine and CI build with the same rustc.",
  );
});

test("rust-toolchain.toml lists every target a release builds", () => {
  const pinned = readFileSync(join(__dirname, "..", "..", "rust-toolchain.toml"), "utf8");
  const release = workflows.find(({ file }) => file === "release.yml").text;
  for (const [, target] of release.matchAll(/"target": "([^"]+)"/g)) {
    assert.ok(
      pinned.includes(`"${target}"`),
      `release.yml builds ${target}; add it to targets in rust-toolchain.toml`,
    );
  }
});

const root = join(__dirname, "..", "..");
const workflow = (name) => workflows.find(({ file }) => file === name).text;

test("ci.yml: Check needs every other job", () => {
  const { check, ...others } = jobs(workflow("ci.yml"));
  const needs = /^ {4}needs:\s*\[([^\]]*)\]/m.exec(check)[1].split(",").map((name) => name.trim());
  assert.deepEqual(
    needs.filter(Boolean).sort(),
    Object.keys(others).sort(),
    "Branch protection requires only Check, so a job Check does not need can fail and still merge.",
  );
});

test("CI runs every job for an unknown path, an unreadable diff, and a push to main", () => {
  const { decide } = require("./ci-changes.cjs");
  const every = { typecheck: true, build: true, test: true };
  assert.deepEqual(decide(["somewhere/new.file"], false).outputs, every);
  assert.deepEqual(decide(null, false).outputs, every);
  assert.deepEqual(decide(["docs/README.md"], true).outputs, every);
  const action = actions.find(({ file }) => file === "actions/ci-changes/action.yml").text;
  assert.match(action, /mode=\(--full\)/, "A push to main is the backstop: it runs every job.");
});

function repositoryScripts(cwd, env) {
  const args = ["ls-files", "-z", "--stage", "--cached", "--others", "--exclude-standard", "--", "scripts/"];
  const entries = existsSync(join(cwd, ".git"))
    ? execFileSync("git", args, { cwd, env, encoding: "utf8" }).split("\0")
    : readdirSync(join(cwd, "scripts")).map((name) => `scripts/${name}`);

  return entries.filter(Boolean).flatMap((entry) => {
    const file = entry.startsWith("scripts/") ? entry : entry.slice(entry.indexOf("\t") + 1);
    const path = join(cwd, file);
    const stat = lstatSync(path, { throwIfNoEntry: false });
    if (!stat) return [];
    const text = readFileSync(path, "utf8");
    const executable = entry.startsWith("100755 ") || (stat.mode & 0o111) !== 0;
    if (/\.(md|mdx|txt)$/.test(file) && !executable && !text.startsWith("#!")) return [];
    return [{ file, text }];
  });
}

test("script checks include files staged executable even when the working tree ignores modes", (t) => {
  const fs = require("node:fs");
  const cwd = fs.mkdtempSync(join(require("node:os").tmpdir(), "script-modes-"));
  t.after(() => fs.rmSync(cwd, { recursive: true, force: true }));
  const env = { HOME: cwd, PATH: process.env.PATH, GIT_CONFIG_NOSYSTEM: "1" };
  const git = (...args) => execFileSync("git", args, { cwd, env });
  git("init", "-q");
  git("config", "core.filemode", "false");
  fs.mkdirSync(join(cwd, "scripts"));
  for (const name of ["guide.txt", "run.txt", "launch.mdx"]) {
    fs.writeFileSync(join(cwd, "scripts", name), "echo sample\n", { mode: 0o644 });
  }
  git("add", "scripts/guide.txt");
  git("add", "--chmod=+x", "scripts/run.txt", "scripts/launch.mdx");
  assert.deepEqual(repositoryScripts(cwd, env).map((s) => s.file).sort(), ["scripts/launch.mdx", "scripts/run.txt"]);
});

const scripts = repositoryScripts(root);

test("repository scripts start in strict Bash mode", () => {
  for (const { file, text } of scripts) {
    const [shebang, ...lines] = text.split("\n");
    const first = lines.find((line) => !/^\s*(#|$)/.test(line));
    const hint = `${file}: start with #!/usr/bin/env bash and set -euo pipefail before any commands`;
    assert.match(shebang, /^#!\/(?:usr\/bin\/env bash|(?:usr\/)?bin\/bash)$/, hint);
    assert.match(first?.trim() ?? "", /^set\s+-euo\s+pipefail(?:\s+#.*)?$/, hint);
  }
});

test("cargo never rewrites Cargo.lock", () => {
  const unlocked = [
    ...workflows,
    ...actions,
    ...scripts,
    { file: "Makefile", text: readFileSync(join(root, "Makefile"), "utf8") },
  ].flatMap(({ file, text }) =>
    [...text.matchAll(/\bcargo (?:build|check|clippy|test|fetch|run|doc)\b.*/g)]
      .filter(([command]) => !command.includes("--locked"))
      .map(([command]) => `${file}: ${command}`),
  );
  assert.deepEqual(unlocked, [], "Pass --locked, so a stale Cargo.lock fails instead of being rewritten.");
});

test("pr-limits.yml labels, comments and closes nothing until PR_LIMITS_ENFORCE is true", () => {
  for (const [name, block] of Object.entries(jobs(workflow("pr-limits.yml")))) {
    assert.match(block, /DRY_RUN: \$\{\{ vars\.PR_LIMITS_ENFORCE != 'true'[ }]/, `${name} acts while unset`);
    assert.match(block, /dryRun: process\.env\.DRY_RUN === "true"/, `${name} ignores DRY_RUN`);
  }
});

test("release.yml: a newer run never cancels or drops a release", () => {
  const text = workflow("release.yml");
  assert.doesNotMatch(text, /cancel-in-progress: (?!false$)/m, "A canceled publisher leaves a half-published release.");
  assert.match(text.split(/^jobs:\n/m)[0], /^ {2}queue: max$/m);
});

test("release.yml: every job waits on resolve_commit, so PAUSE_NIGHTLY skips the whole run", () => {
  for (const [name, block] of Object.entries(jobs(workflow("release.yml")))) {
    if (name === "resolve_commit") continue;
    assert.match(
      header(block),
      /needs\.(?:resolve_commit|preflight)\.result == 'success'/,
      `${name} runs even when resolve_commit is skipped`,
    );
  }
});

test("release.yml tests with the command ci.yml tests with", () => {
  const command = (file) => /cargo test.*/.exec(jobs(workflow(file)).test)[0];
  assert.equal(command("release.yml"), command("ci.yml"), "A release must pass the tests CI ran.");
});

test("release.yml: SHA256SUMS hashes the files the same job uploads", () => {
  const all = Object.entries(jobs(workflow("release.yml")));
  const named = (pattern) => all.filter(([, block]) => pattern.test(block)).map(([name]) => name);
  assert.deepEqual(named(/sha256sum/), named(/action-gh-release@/));
});

test("release.yml: a preview release stays a draft", () => {
  const all = Object.values(jobs(workflow("release.yml"))).flatMap(steps);
  for (const step of all.filter((step) => /--draft=false/.test(step))) {
    assert.match(step, /release_channel != 'preview'/, "A preview is an unmerged branch; never publish it.");
  }
});

const AsyncFunction = (async () => {}).constructor;
function runScript(file, args) {
  const [, indent, body] = /^( *)script: \|\n((?:\1 {2}.*\n|[ \t]*\n)*)/m.exec(workflow(file));
  const source = body.replace(new RegExp(`^${indent} {2}`, "gm"), "");
  return new AsyncFunction(...Object.keys(args), source)(...Object.values(args));
}

test("release.yml: a manual stable release builds the latest nightly's commit", async () => {
  const outputs = {};
  const nightly = { tagName: "v1.2.3-nightly.20261201.7", isDraft: false, publishedAt: "2026-12-01T09:17:00Z" };
  const github = {
    graphql: async () => ({
      repository: { releases: { pageInfo: { hasNextPage: false }, nodes: [nightly] } },
    }),
    rest: {
      repos: {
        getCommit: async () => ({ data: { sha: "nightly-commit" } }),
        compareCommitsWithBasehead: async () => ({ data: { status: "ahead" } }),
      },
    },
  };
  process.env.DISPATCH_CHANNEL = "stable";
  try {
    await runScript("release.yml", {
      require: createRequire(`${root}/`),
      github,
      core: { info() {}, notice() {}, setOutput: (name, value) => (outputs[name] = value) },
      context: {
        eventName: "workflow_dispatch",
        ref: "refs/heads/main",
        sha: "main-head",
        repo: { owner: "example", repo: "app" },
        payload: { repository: { default_branch: "main" } },
      },
    });
  } finally {
    delete process.env.DISPATCH_CHANNEL;
  }
  assert.equal(outputs.ref, "nightly-commit", "Stable ships only a commit nightly users already ran.");
});

test("issue-vouch.yml closes only a denounced author's newly opened issue", async () => {
  const closed = [];
  const labeled = [];
  const list = "-github:banned spam\ngithub:both\n-github:both spam\n";
  const issue = (number, login) => ({ number, user: { login }, author_association: "NONE", labels: [] });
  const github = {
    paginate: async () => [issue(4, "banned"), issue(5, "stranger")],
    rest: {
      repos: { getContent: async () => ({ data: { content: Buffer.from(list).toString("base64") } }) },
      issues: {
        addLabels: async ({ issue_number }) => labeled.push(issue_number),
        removeLabel: async () => {},
        createComment: async () => {},
        update: async ({ issue_number }) => closed.push(issue_number),
      },
    },
  };
  const run = (eventName, action, sender, item) =>
    runScript("issue-vouch.yml", {
      github,
      core: { info() {} },
      context: {
        eventName,
        repo: { owner: "example", repo: "app" },
        payload: { action, issue: item, sender: { login: sender }, repository: { default_branch: "main" } },
      },
    });
  await run("issues", "opened", "banned", issue(1, "banned"));
  await run("issues", "reopened", "maintainer", issue(2, "banned"));
  await run("issues", "opened", "both", issue(3, "both"));
  await run("push");
  assert.deepEqual(closed, [1], "A sweep, a maintainer's reopen, or a login listed both ways closes nothing.");
  assert.ok(!labeled.includes(5), "Unvouched is the default and stays unlabeled.");
});
