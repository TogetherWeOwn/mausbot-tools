// Report locations only. A matching line can contain a private job or prompt.
const { execFileSync } = require("node:child_process");
const { lstatSync, readFileSync } = require("node:fs");
const { join } = require("node:path");

const boundary = new Set([
  "src/policy.rs", "src/mcp.rs", "caller.mjs", "tests/caller.mjs",
].map(file => join(__dirname, file)));

function check(files) {
  const hits = [];
  for (const file of files) {
    const lines = readFileSync(file, "utf8").split("\n");
    lines.forEach((line, i) => {
      if (/t3[._ -]thread[._ -](launch|configure|send)\b|create[_]threads\b/.test(line)) {
        hits.push(`${file}:${i + 1}`);
      }
    });
  }
  return hits;
}

function repository() {
  const cwd = join(__dirname, "../..");
  const files = execFileSync("git", ["ls-files", "-z"], { cwd, encoding: "utf8" })
    .split("\0").filter(file => file && !file.endsWith(".md"))
    .map(file => join(cwd, file)).filter(file => !boundary.has(file) && lstatSync(file, { throwIfNoEntry: false })?.isFile());
  return check(files);
}

if (require.main === module) {
  const files = process.argv.slice(2);
  const hits = files.length ? check(files) : repository();
  for (const hit of hits) console.error(`${hit} review direct thread operation`);
  if (hits.length) process.exitCode = 1;
}

module.exports = { repository };
