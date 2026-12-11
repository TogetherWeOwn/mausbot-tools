const assert = require("node:assert/strict");
const { spawnSync } = require("node:child_process");
const fs = require("node:fs");
const { tmpdir } = require("node:os");
const { join } = require("node:path");
const test = require("node:test");

test("setup keeps a real .env, and leaves a marker however it ends", (t) => {
  const dir = fs.mkdtempSync(join(tmpdir(), "setup-worktree-"));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const worktree = join(dir, "worktree");
  const script = join(worktree, "scripts", "setup-worktree.sh");
  fs.mkdirSync(join(worktree, "scripts"), { recursive: true });
  fs.mkdirSync(join(dir, "main"));
  fs.mkdirSync(join(dir, "bin"));
  fs.copyFileSync(join(__dirname, "..", "..", "scripts", "setup-worktree.sh"), script);
  fs.writeFileSync(join(dir, "bin", "cargo"), "#!/bin/sh\n", { mode: 0o755 });
  fs.writeFileSync(join(dir, "main", ".env"), "main\n");
  fs.writeFileSync(join(worktree, ".env"), "mine\n");
  // Under a git hook, GIT_* variables describe this checkout, not the scratch one.
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith("GIT_")));
  env.PATH = `${join(dir, "bin")}:${env.PATH}`;
  spawnSync("git", ["init", "--quiet", worktree], { env });
  const run = (root) => spawnSync("bash", [script], { env: { ...env, T3CODE_PROJECT_ROOT: root } });

  assert.equal(run(join(dir, "main")).status, 0);
  assert.equal(fs.readFileSync(join(worktree, ".env"), "utf8"), "mine\n");
  assert.ok(fs.existsSync(join(worktree, ".t3", "setup-done")));

  assert.notEqual(run("").status, 0);
  assert.ok(fs.existsSync(join(worktree, ".t3", "setup-failed")), "Agents wait until a marker says setup ended.");
  assert.ok(!fs.existsSync(join(worktree, ".t3", "setup-running")));
});
