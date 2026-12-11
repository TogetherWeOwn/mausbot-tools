const assert = require("node:assert/strict");
const { execFileSync } = require("node:child_process");
const { readFileSync } = require("node:fs");
const { join } = require("node:path");
const { test } = require("node:test");

const root = join(__dirname, "..", "..");
const files = execFileSync("git", ["ls-files", "-z"], { cwd: root, encoding: "utf8" })
  .split("\0")
  .filter(Boolean)
  .flatMap((file) => {
    try {
      return [{ file, lines: readFileSync(join(root, file), "utf8").split("\n") }];
    } catch {
      return [];
    }
  });

function hits(pattern, allowed = () => false) {
  const found = [];
  for (const { file, lines } of files) {
    lines.forEach((line, i) => {
      for (const [match] of line.matchAll(pattern)) {
        if (!allowed(match)) found.push(`${file}:${i + 1} ${match}`);
      }
    });
  }
  return found;
}

test("no tracked file holds a real id", () => {
  const uuid = /\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b/gi;
  assert.deepEqual(
    hits(uuid, (id) => id.startsWith("00000000-0000-")),
    [],
    "Treat a UUID as a real bot, conversation or thread id. Use a placeholder that starts with " +
      "00000000-0000-, such as 00000000-0000-4000-8000-000000000001.",
  );
});

test("no tracked file holds a path in someone's home directory", () => {
  assert.deepEqual(
    hits(/\/home\/[a-z_][a-z0-9_-]*\//g),
    [],
    "A home path names a real user and machine. Write ~/ instead.",
  );
});

test("no tracked file is real config or a token", () => {
  assert.deepEqual(
    files.map(({ file }) => file).filter((file) => /(?:^|\/)(?:routes\.json|token)$/.test(file)),
    [],
    "Real config and the token live only in ~/.config/t3-wake/. Commit placeholders in routes.example.json.",
  );
});
