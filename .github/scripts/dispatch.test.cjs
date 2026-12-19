const assert = require("node:assert/strict");
const test = require("node:test");
const { repository } = require("../../crates/t3-dispatch/check-callers.cjs");

test("thread operations use the shared dispatch boundary", () => {
  assert.deepEqual(repository(), []);
});
