const assert = require("node:assert/strict");
const { execFileSync, spawnSync } = require("node:child_process");
const fs = require("node:fs");
const { tmpdir } = require("node:os");
const { join } = require("node:path");
const test = require("node:test");

test("moving a workspace manifest into docs still runs the Rust checks", (t) => {
  const cwd = fs.mkdtempSync(join(tmpdir(), "check-changed-"));
  t.after(() => fs.rmSync(cwd, { recursive: true, force: true }));
  const env = { HOME: cwd, PATH: process.env.PATH, GIT_CONFIG_NOSYSTEM: "1" };
  const run = (cmd, ...args) => execFileSync(cmd, args, { cwd, env, encoding: "utf8" }).trim();
  run("git", "init", "-q");
  run("git", "config", "diff.renames", "true");
  const script = "scripts/check-changed.sh";
  for (const dir of ["scripts", "crates/tool", "docs"]) fs.mkdirSync(join(cwd, dir), { recursive: true });
  fs.copyFileSync(join(__dirname, "../..", script), join(cwd, script));
  fs.writeFileSync(join(cwd, "Makefile"), "policy fmt-check lint typecheck test:\n\t@echo $@\n");
  fs.writeFileSync(join(cwd, "crates/tool/Cargo.toml"), "[package]\n");
  run("git", "add", ".");
  const base = run("git", "write-tree");
  run("git", "mv", "crates/tool/Cargo.toml", "docs/retired.toml");
  assert.match(run("bash", script, base), /^test$/m);
});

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
