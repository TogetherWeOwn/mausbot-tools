import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { dispatcher } from "../caller.mjs";

const dir = mkdtempSync(join(tmpdir(), "dispatch-"));
const client = dispatcher(process.argv[2], dir);
const write = (name, data) => writeFileSync(join(dir, name), data);
const registryBytes = () => readFileSync(join(dir, "registry.json"));
const registry = () => JSON.parse(registryBytes());
const neon = { instanceId: "provider-a", model: "neon", options: { reasoningEffort: "xhigh" } };
const astra = { instanceId: "provider-b", model: "astra", options: { reasoningEffort: "high" } };
const policy = (extra = {}) => write("policy.json", JSON.stringify({
  validUntil: Math.floor(Date.now() / 1000) + 600, available: [neon, astra], ...extra,
}));
const threadId = "thread-a";
const launch = { projectId: "project-a", title: "Test", message: "/poteto-mode test",
  clientRequestId: "request-a", runtimeMode: "full-access", modelSelection: neon };
const send = { threadId, message: "test", revision: 1 };
const change = { threadId, revision: 1, modelSelection: astra };
const calls = [];
let current;
let loseReply = false;
const server = createServer(async (req, res) => {
  let body = "";
  for await (const chunk of req) body += chunk;
  const { method, params: { name, arguments: args } } = JSON.parse(body);
  assert.equal(method, "tools/call");
  assert.equal(req.headers["mcp-name"], name);
  calls.push({ name, args });
  if (args.modelSelection) current = args.modelSelection;
  if (loseReply && args.modelSelection) {
    res.end(JSON.stringify({ id: 1, error: { message: "private diagnostic" } }));
    return;
  }
  const data = name === "t3_thread_send" ? { threadId, delivery: "started" } : { threadId, modelSelection: current };
  const result = args.modelSelection ? { structuredContent: data } : { content: [{ text: JSON.stringify(data) }] };
  res.end(JSON.stringify({ jsonrpc: "2.0", id: 1, result }));
});

async function refuse(operation, args, reason) {
  const count = calls.length;
  const before = registryBytes();
  await assert.rejects(operation(args), reason);
  assert.equal(calls.length, count);
  assert.deepEqual(registryBytes(), before);
}

try {
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  write("url", `http://127.0.0.1:${server.address().port}/mcp`);
  write("token", "placeholder");
  write("dispatch.lock", "");
  write("registry.json", "{}");
  policy();

  for (const patch of [
    { runtimeMode: "supervised" }, { runtimeMode: undefined }, { message: "test" },
    { message: " /poteto-mode" }, { message: "/poteto-mode-extra" },
    { message: "/poteto-mode Private worktree only." }, { modelSelection: undefined },
    { modelSelection: { ...neon, options: {} } }, { modelSelection: { ...neon, model: "sonnet" } },
  ]) await refuse(client.launch, { ...launch, ...patch }, /t3-dispatch/);
  await refuse(client.send, send, /missing thread lock/);
  assert.equal((await client.launch(launch)).revision, 1);
  assert.deepEqual(calls, [{ name: "t3_thread_launch", args: launch }]);
  assert.deepEqual(registry()[threadId].modelSelection, neon);

  // Build raw members because JSON.stringify on an object would collapse duplicate keys.
  const locked = JSON.stringify(registry()[threadId]);
  const unlocked = JSON.stringify({ ...registry()[threadId], locked: false });
  for (const [first, second] of [[locked, unlocked], [unlocked, locked], [locked, locked], [unlocked, unlocked]]) {
    write("registry.json", `{"thread-a":${first},"thread-a":${second}}`);
    await refuse(client.launch, launch, /invalid .*registry/);
    await refuse(client.configure, change, /invalid .*registry/);
    for (const operation of [client.send, client.followUp, client.recover]) {
      await refuse(operation, { ...send, modelSelection: neon }, /invalid .*registry/);
    }
  }
  write("registry.json", `{"thread-a":${locked},"thread-b":${unlocked}}`);
  await client.send({ ...send, modelSelection: neon });
  assert.deepEqual(calls.at(-1), { name: "t3_thread_send", args: { threadId, message: "test" } });
  console.log("Duplicate thread keys refused on all five paths with zero calls and identical bytes; unique keys passed");

  for (const operation of [client.send, client.followUp, client.recover, client.configure]) {
    const args = operation === client.configure ? change : send;
    for (const modelSelection of [astra, { ...neon, instanceId: "provider-b" },
      { ...neon, model: "astra" }, { ...neon, options: astra.options }]) {
      await refuse(operation, { ...args, modelSelection }, /wrong provider|owner approval/);
    }
    await refuse(operation, { ...args, revision: 2 }, /stale/);
    await refuse(operation, { ...args, ownerUnlockToken: "untrusted" }, /invalid dispatch request/);
    policy({ available: [astra] });
    await refuse(operation, args, /locked model unavailable/);
    policy();
  }
  policy({ validUntil: 1 });
  await refuse(client.recover, send, /expired/);
  policy();
  console.log("Launch and continuation refusals made zero MCP calls and left state unchanged");

  for (const [operation, mode] of [[client.send, "auto"], [client.followUp, "queue"], [client.recover, "restart"]]) {
    const start = calls.length;
    await operation({ ...send, modelSelection: neon, mode });
    assert.deepEqual(calls.slice(start), [
      { name: "t3_thread_configure", args: { threadId } },
      { name: "t3_thread_send", args: { threadId, message: "test", mode } },
    ]);
  }
  current = astra;
  const start = calls.length;
  await assert.rejects(client.recover(send), /differs from lock/);
  assert.deepEqual(calls.slice(start), [{ name: "t3_thread_configure", args: { threadId } }]);
  current = neon;

  policy({ changes: [{ threadId, revision: 1, from: neon, to: astra }] });
  const race = await Promise.allSettled([client.configure(change), client.configure(change)]);
  assert.equal(race.filter(r => r.value?.revision === 2).length, 1);
  assert.equal(race.filter(r => /stale/.test(r.reason)).length, 1);
  assert.deepEqual(calls.slice(start + 1), [
    { name: "t3_thread_configure", args: { threadId } },
    { name: "t3_thread_configure", args: { threadId, modelSelection: astra } },
  ]);
  assert.deepEqual(registry()[threadId].modelSelection, astra);
  await refuse(client.recover, send, /stale/);
  await client.send({ ...send, revision: 2 });
  await refuse(client.configure, { threadId, revision: 2, modelSelection: neon }, /owner approval/);
  console.log("Same-lock sends passed, drift did one read only, concurrent owner changes committed once");

  const records = registry();
  records[threadId].locked = false;
  write("registry.json", JSON.stringify(records));
  policy();
  await client.followUp({ ...send, revision: 2 });
  assert.deepEqual(calls.at(-1), { name: "t3_thread_send", args: { threadId, message: "test" } });
  assert.equal((await client.configure({ threadId, revision: 2, modelSelection: neon })).revision, 3);

  loseReply = true;
  await assert.rejects(client.configure({ ...change, revision: 3 }), /MCP refused request/);
  assert.equal(current.model, "astra");
  assert.equal(registry()[threadId].pending, true);
  loseReply = false;
  await refuse(client.send, { ...send, revision: 3 }, /pending/);
  console.log("Unpinned default and configure passed, uncertain configure blocked restart");
} finally {
  server.close();
  rmSync(dir, { recursive: true, force: true });
}
