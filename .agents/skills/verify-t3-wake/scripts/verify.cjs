#!/usr/bin/env node
const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const { once } = require("node:events");
const fs = require("node:fs");
const { createServer } = require("node:http");
const { resolve } = require("node:path");

const routes = {
  projects: { "p-1": { bot: "bot-lead" } },
  bots: { sample: "bot-driver" },
  approval: "bot-approval",
};
const token = "verification-placeholder";
const streams = {
  "thread.needs_input": [
    { threadId: "ask", kind: "user_input", requestId: "q1" },
    { threadId: "confirm", kind: "approval", requestId: "a1" },
  ],
  "thread.run_settled": [1, 2].map((n) => ({
    threadId: "job",
    runId: `run:thread:job:ordinal:${n}`,
    outcome: "completed",
  })),
  "thread.input_resolved": [{ threadId: "ask", requestId: "q1" }],
};
const archiving = ["bot-approval", "bot-lead"].flatMap((bot) => [
  `threads archive ${bot} task-${bot}`,
]).concat("whoami --json");
const occurredAt = new Date(Date.now() - 90_000).toISOString();
let settled = false;
let outage = false;

function readTool(name, { threadId, afterPosition, beforePosition, view }) {
  if (name === "t3_thread_list") return { threads: [] };
  if (name === "list_thread_pull_requests") return { pullRequests: [] };
  assert.equal(name, "t3_thread_read");
  // By the time the outage ends, the question is answered and the approval still waits.
  const pendingRequestCount = outage && threadId === "confirm" ? 1 : 0;
  const thread = { threadId, title: "Sample", runCount: 2, settled, pendingRequestCount };
  if (view === "activity") {
    if (beforePosition === undefined) {
      const recent = { position: 1, type: "tool_call", status: "completed", itemId: "turn-item:tool" };
      return { thread, items: [recent], earlierPosition: 1, nextPosition: 1, hasMore: false };
    }
    assert.equal(beforePosition, 1);
    const item = threadId === "ask"
      ? { type: "user_input_request", itemId: "turn-item:q1", text: "Which job?" }
      : { type: "approval_request", itemId: "turn-item:a1", text: "Allow the job?" };
    return { thread, items: [{ ...item, position: 0, status: "waiting" }], nextPosition: 0, hasMore: true };
  }
  const items = afterPosition === -1 && threadId === "ask"
    ? [{ type: "user_message", text: "driver: sample/conv-1" }]
    : [];
  return { thread, items };
}

async function respond(req, res, polls) {
  const bot = /^\/api\/bots\/([\w-]+)\?messages=0$/.exec(req.url)?.[1];
  if (bot) {
    assert.equal(req.method, "GET");
    assert.equal(req.headers.authorization, undefined, "T3 token sent to OpenMausBot");
    console.log("GET", req.url);
    const idle = { activity: "idle", busy: false, waitingForTeammates: false, updatedAt: 0 };
    res.end(JSON.stringify({ bot: { id: bot, tasks: [{ threadId: `task-${bot}`, ...idle }] } }));
    return;
  }
  let body = "";
  for await (const chunk of req) body += chunk;
  assert.equal(req.url, "/mcp");
  assert.ok(req.headers.authorization === `Bearer ${token}`, "wrong scratch token");
  const { id, method, params } = JSON.parse(body);
  const { name, cursor, arguments: args } = params;
  console.log(method, name, JSON.stringify(args), "cursor", cursor ?? null);
  let result;
  if (method === "events/poll") {
    polls[name] = cursor ?? null;
    const events = streams[name].map((data, i) => ({
      name,
      eventId: `${name}-${i}`,
      data: { projectId: "p-1", occurredAt, ...data },
    }));
    result = { cursor: `next-${name}`, events };
  } else {
    assert.equal(method, "tools/call");
    const text = JSON.stringify(readTool(name, args));
    result = { content: [{ type: "text", text }] };
  }
  res.end(JSON.stringify({ jsonrpc: "2.0", id, result }));
}

const sender = `#!/bin/sh
if [ "$1" = whoami ]; then
  echo "$*" >> "$HOME/calls"
  printf '{"url":"%s","session":{"kind":"loopback"}}\\n' "\${T3_WAKE_URL%/mcp}"
  exit
fi
if [ "$1" = status ]; then exit 5; fi
printf '%s %s %s %s\\n' "$1" "$2" "$3" "$4" >> "$HOME/calls"
task=$4
for arg; do
  if [ "$last" = --send-id ]; then echo "$2 $arg" >> "$HOME/ids"; fi
  last=$arg
done
if [ -e "$HOME/down" ]; then
  echo '{"ok":false,"error":"cannot reach OpenMausBot with ${token}","exitCode":5}'
  exit 5
fi
if [ "$task" = new ]; then task=task-$2; fi
printf '{"taskId":"%s"}\\n' "$task"
`;

async function runOnce(env, flags) {
  console.log(env.BINARY, flags);
  const args = ["-qec", `exec "$BINARY" ${flags}`, "/dev/null"];
  const child = spawn("/usr/bin/script", args, {
    cwd: env.HOME,
    env,
    timeout: 10_000,
    stdio: ["ignore", "pipe", "pipe"],
  });
  let log = "";
  for (const stream of [child.stdout, child.stderr]) {
    stream.setEncoding("utf8").on("data", (chunk) => {
      log += chunk;
    });
  }
  const [code, signal] = await once(child, "close");
  assert.ok(!log.includes(token), "token in output");
  console.log(log.replaceAll("\r", "").trimEnd());
  console.log("exit", signal ?? code);
  assert.equal(code, 0);
  return log;
}

// Every tick is a new process on the same state. The third and fourth start once the waits are over.
async function verifyOutage(env, state, polls) {
  const read = (file) => fs.readFileSync(`${env.HOME}/${file}`, "utf8").split("\n").filter(Boolean);
  const file = `${state}/state.json`;
  fs.writeFileSync(`${env.HOME}/down`, "");
  for (const [tick, sends] of [[1, 3], [2, 3], [3, 4], [4, 6]]) {
    console.log("tick", tick);
    if (tick > 2) {
      const saved = JSON.parse(fs.readFileSync(file, "utf8"));
      saved.send_after_ms = 0;
      for (const { attempt } of saved.outbox) if (attempt) attempt.retry_ms = 0;
      fs.writeFileSync(file, JSON.stringify(saved));
    }
    if (tick === 4) fs.rmSync(`${env.HOME}/down`);
    const log = await runOnce(env, "--once");
    const ids = read("ids");
    console.log("send ids", ids, "state", fs.readFileSync(file, "utf8").replace(/\s+/g, " "));
    assert.equal(ids.length, sends, "three tries start a wait, then one try per wait while the server is down");
    const failed = /failed: openmausbot exited exit status: 5: cannot reach OpenMausBot \(to=new\), retry in (\d+)s/g;
    const waits = [...log.matchAll(failed)].map((match) => match[1]);
    assert.deepEqual(waits, { 1: ["60", "60", "60"], 3: ["120"] }[tick] ?? []);
    assert.equal(log.match(/failed:/g)?.length ?? 0, waits.length);
  }
  const [question, approval, stop, ...repeats] = read("ids");
  assert.match(question, /^bot-lead t3w-question-/);
  assert.match(approval, /^bot-approval t3w-approval-/);
  assert.match(stop, /^bot-lead t3w-parked-/);
  assert.deepEqual(repeats, [approval, stop, approval], "a repeat keeps its bot and send ID");
  const saved = JSON.parse(fs.readFileSync(file, "utf8"));
  assert.deepEqual(saved.outbox, []);
  assert.deepEqual(saved.wakes.map((w) => [w.kind, w.undelivered, w.acted]).sort(), [
    ["approval", false, null],
    ["parked", false, null],
    ["question", true, true],
  ]);
  assert.equal(saved.conversations.length, 2);
  assert.ok(Object.values(polls).every(Boolean), "polling went on during the outage");
}

async function verify(mode) {
  assert.ok(["doctor", "restart", "outage"].includes(mode), "usage: verify.cjs doctor|restart|outage");
  const dry = mode === "doctor";
  const polls = {};
  let requestError;
  const server = createServer((req, res) => {
    respond(req, res, polls).catch((error) => {
      requestError = error;
      res.writeHead(400).end();
    });
  });
  const root = fs.mkdtempSync(resolve("target/wake-scratch-"));
  try {
    const state = `${root}/state`;
    fs.mkdirSync(state);
    outage = mode === "outage";
    if (outage) routes.escalation = "bot-alert";
    fs.writeFileSync(`${root}/routes.json`, JSON.stringify(routes));
    fs.writeFileSync(`${root}/token`, token, { mode: 0o600 });
    fs.writeFileSync(`${root}/openmausbot`, sender, { mode: 0o700 });
    fs.writeFileSync(`${root}/calls`, "");
    server.listen(0, "127.0.0.1");
    await once(server, "listening");
    const env = {
      HOME: root,
      PATH: root,
      SHELL: "/bin/sh",
      BINARY: resolve("target/debug/t3-wake"),
      T3_WAKE_CONFIG_DIR: root,
      T3_WAKE_STATE_DIR: state,
      T3_WAKE_URL: `http://127.0.0.1:${server.address().port}/mcp`,
    };
    console.log(JSON.stringify({ env, routes, streams, occurredAt }));
    if (outage) await verifyOutage(env, state, polls);
    let cursors = {};
    for (let tick = 1; !outage && tick <= (dry ? 1 : 3); tick++) {
      console.log("tick", tick);
      settled = tick === 3;
      const log = await runOnce(env, dry ? "--dry-run --once" : "--once");
      assert.ifError(requestError);
      for (const name of Object.keys(streams)) assert.equal(polls[name], cursors[name] ?? null);
      assert.doesNotMatch(log, /unavailable|rejected|failed:|cannot save/);
      assert.match(log, /request=q1 .*wake\(question\)/);
      assert.match(log, /request=a1 .*wake\(approval\)/);
      assert.match(log, /run=1 .*skip\(Superseded\)/);
      assert.match(log, /run=2 .*wake\(parked\)/);
      assert.match(log, /input_resolved request=q1 .*skip\(InputResolved\)/);
      const calls = fs.readFileSync(`${root}/calls`, "utf8").split("\n").filter(Boolean);
      console.log("sender calls", calls, "state files", fs.readdirSync(state));
      if (dry) {
        assert.deepEqual(calls, []);
        assert.deepEqual(fs.readdirSync(state), []);
        assert.equal(log.match(/would send/g)?.length, 3);
        assert.match(log, /would send bot=bot-lead .*wakes=1 to=new/);
        assert.match(log, /would send bot=bot-driver .*wakes=1 to=driver conv=conv-1/);
        assert.match(log, /would send bot=bot-approval .*wakes=1 to=new/);
      } else {
        const saved = JSON.parse(fs.readFileSync(`${state}/state.json`, "utf8"));
        const heartbeat = fs.readFileSync(`${state}/heartbeat`, "utf8");
        console.log("heartbeat", heartbeat, "state", JSON.stringify(saved));
        assert.match(heartbeat, /^\d+$/);
        assert.deepEqual(calls.sort(), [
          "send bot-approval --task new",
          "send bot-driver --task conv-1",
          "send bot-lead --task new",
          ...(tick === 3 ? archiving : []),
        ].sort());
        assert.deepEqual(saved.conversations.map((c) => c.conversation_id).sort(),
          tick === 3 ? [] : ["task-bot-approval", "task-bot-lead"]);
        assert.deepEqual(saved.wakes.map((w) => [w.kind, w.bot, w.run_ordinal ?? w.request_id]).sort(), [
          ["approval", "bot-approval", "a1"],
          ["parked", "bot-lead", 2],
          ["question", "bot-driver", "q1"],
        ]);
        assert.equal(saved.wakes.find((w) => w.request_id === "q1").acted, true);
        assert.deepEqual(saved.outbox, []);
        cursors = saved.cursors;
        for (const name of Object.keys(streams)) assert.equal(cursors[name], `next-${name}`);
      }
    }
  } finally {
    server.close();
    fs.rmSync(root, { recursive: true });
  }
  console.log(mode, "passed");
}

verify(process.argv[2]).catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
