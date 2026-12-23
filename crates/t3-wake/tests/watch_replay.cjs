#!/usr/bin/env node
// Replays a finished thread that still watches its pull request against a built t3-wake:
//   node crates/t3-wake/tests/watch_replay.cjs target/debug/t3-wake
// T3 is a loopback fake. `gh` and `openmausbot` are stubs, the only programs on the child's PATH.
// Each tick is a new process on the same state, so every step is also a restart.
const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const { once } = require("node:events");
const fs = require("node:fs");
const { createServer } = require("node:http");
const os = require("node:os");
const { join, resolve } = require("node:path");

const binary = resolve(process.argv[2] ?? "target/debug/t3-wake");
const TICK_MS = 70_000;
const run = (n) => `run:thread:job:ordinal:${n}`;
const watchTask = {
  taskId: "pull-request-watch:github.com/org/repo#559",
  kind: "monitor",
  description: "Watching pull request #559",
  awaited: true,
};
const commandTask = { taskId: "build", runId: run(47), kind: "command", description: "Build", awaited: true };

const counts = (states) => Object.entries(states).map(([state, count]) => ({ state, count }));
const checks = (inProgress) => JSON.stringify({
  data: {
    p0: {
      pullRequest: {
        state: "OPEN",
        commits: { nodes: [{ commit: { statusCheckRollup: { contexts: {
          checkRunCountsByState: counts({ SUCCESS: 33, SKIPPED: 3, NEUTRAL: 2, IN_PROGRESS: inProgress, QUEUED: 0 }),
          statusContextCountsByState: counts({ SUCCESS: 1, PENDING: 0 }),
        } } } }] },
      },
    },
  },
});
const CLEAR = checks(0);
const PENDING = checks(1);

function threadOf(world) {
  return {
    threadId: "job",
    projectId: "p-1",
    title: "Sample",
    status: "waiting",
    latestRunId: run(world.run),
    activeRunId: null,
    pullRequests: [{ host: "github.com", repository: "org/repo", number: 559, state: "open", watching: true }],
    runCount: world.run,
    itemCount: 2013,
    pendingRequestCount: 0,
    blockedOnThreadWait: false,
    waitingForInput: false,
    pendingBackgroundTasks: world.tasks,
    relationshipToParent: null,
    updatedAt: world.at,
  };
}

function readTool(world, name, args) {
  if (name === "t3_thread_list") {
    return { threads: args.statuses.includes("waiting") ? [threadOf(world)] : [], nextCursor: null };
  }
  if (name === "list_thread_pull_requests") {
    return { pullRequests: args.threadId === "job" ? threadOf(world).pullRequests : [] };
  }
  assert.equal(name, "t3_thread_read");
  if (args.view === "activity") {
    return { thread: threadOf(world), items: [], hasMore: false, earlierPosition: null };
  }
  const other = args.threadId !== "job";
  const thread = other
    ? { threadId: args.threadId, projectId: "p-1", title: "Other", latestRunId: "other-run:ordinal:1", runCount: 1 }
    : threadOf(world);
  const report = { position: 5, type: "assistant_message", runId: thread.latestRunId, text: "Ready to merge.", textTruncated: false };
  const recentRuns = [{ runId: thread.latestRunId, status: world.status, startedAt: world.at, completedAt: world.at }];
  return { thread, recentRuns, items: [report], nextPosition: 5, hasMore: false };
}

async function respond(world, req, res) {
  let body = "";
  for await (const chunk of req) body += chunk;
  const { id, method, params } = JSON.parse(body);
  let result;
  if (method === "events/poll") {
    const events = params.name === "thread.run_settled" ? world.events : [];
    result = {
      cursor: "c",
      events: events.map((data) => ({
        name: params.name,
        eventId: data.runId,
        data: { projectId: "p-1", occurredAt: world.at, outcome: world.status, ...data },
      })),
    };
  } else {
    result = { content: [{ type: "text", text: JSON.stringify(readTool(world, params.name, params.arguments)) }] };
  }
  res.end(JSON.stringify({ jsonrpc: "2.0", id, result }));
}

const sender = `#!/bin/sh
[ "$1" = send ] && printf '%s %s\\n' "$1" "$2" >> "$HOME/sends"
printf '{"taskId":"task-1","tasks":[]}\\n'
`;
// `pr view` only fills in the wake text. The check read is the graphql call.
const gh = `#!/bin/sh
[ "$1" = api ] || exit 1
printf '%s\\n' "$4" >> "$HOME/reads"
[ -e "$HOME/hang" ] && exec /bin/sleep 30
exec /bin/cat "$HOME/checks"
`;

const lines = (path) => fs.readFileSync(path, "utf8").split("\n").filter(Boolean).length;

async function scenario(name, script) {
  const root = fs.mkdtempSync(join(os.tmpdir(), "t3-wake-watch-"));
  const world = {
    run: 47,
    status: "completed",
    tasks: [watchTask],
    at: new Date(Date.now() - 90_000).toISOString(),
    events: [{ threadId: "job", runId: run(47) }],
  };
  let requestError;
  const server = createServer((req, res) => {
    respond(world, req, res).catch((error) => {
      requestError = error;
      res.writeHead(400).end();
    });
  });
  try {
    fs.writeFileSync(`${root}/routes.json`, JSON.stringify({ projects: { "p-1": { bot: "bot-lead" } } }));
    fs.writeFileSync(`${root}/token`, "placeholder", { mode: 0o600 });
    fs.writeFileSync(`${root}/openmausbot`, sender, { mode: 0o700 });
    fs.writeFileSync(`${root}/gh`, gh, { mode: 0o700 });
    for (const file of ["sends", "reads"]) fs.writeFileSync(`${root}/${file}`, "");
    server.listen(0, "127.0.0.1");
    await once(server, "listening");
    const env = {
      HOME: root,
      PATH: root,
      T3_WAKE_CONFIG_DIR: root,
      T3_WAKE_STATE_DIR: root,
      T3_WAKE_URL: `http://127.0.0.1:${server.address().port}/mcp`,
    };
    let log = "";
    // Runs `ticks` passes 70 seconds apart and returns the sends and check reads they made.
    const tick = async (ticks, answer) => {
      fs.rmSync(`${root}/hang`, { force: true });
      if (answer === "hang") fs.writeFileSync(`${root}/hang`, "");
      fs.writeFileSync(`${root}/checks`, answer);
      const before = [lines(`${root}/sends`), lines(`${root}/reads`)];
      for (let i = 0; i < ticks; i++) {
        const child = spawn(binary, ["--once"], { env, timeout: 20_000, stdio: ["ignore", "pipe", "pipe"] });
        for (const stream of [child.stdout, child.stderr]) {
          stream.setEncoding("utf8").on("data", (chunk) => (log += chunk));
        }
        const [code] = await once(child, "close");
        assert.ifError(requestError);
        assert.equal(code, 0, log);
        const path = `${root}/state.json`;
        const state = JSON.parse(fs.readFileSync(path, "utf8"));
        const age = (key, value) => (typeof value === "number" && value > 1e12 ? value - TICK_MS : value);
        if (state.watches) state.watches = JSON.parse(JSON.stringify(state.watches), age);
        fs.writeFileSync(path, JSON.stringify(state));
      }
      return { sends: lines(`${root}/sends`) - before[0], reads: lines(`${root}/reads`) - before[1] };
    };
    try {
      await script({ world, tick, log: () => log });
    } catch (error) {
      console.error(log);
      throw error;
    }
    console.log(`ok   ${name}`);
    return true;
  } catch (error) {
    console.error(`FAIL ${name}\n${error.message}`);
    return false;
  } finally {
    server.close();
    fs.rmSync(root, { recursive: true });
  }
}

const scenarios = {
  "#559: finished checks and one watch wake once, across restarts": async ({ world, tick, log }) => {
    assert.equal((await tick(3, CLEAR)).sends, 0, "the checks must stay finished for 3 minutes");
    assert.match(log(), /run=47 outcome=Completed -> skip\(NotParked\)/);
    assert.equal((await tick(1, CLEAR)).sends, 1);
    world.events = [];
    assert.deepEqual(await tick(4, CLEAR), { sends: 0, reads: 0 });
  },
  "a pending check holds the wake until it finishes, with no new run": async ({ tick }) => {
    assert.equal((await tick(5, PENDING)).sends, 0);
    assert.equal((await tick(3, CLEAR)).sends, 0);
    assert.equal((await tick(1, CLEAR)).sends, 1);
  },
  "a check that starts again restarts the wait": async ({ tick }) => {
    assert.equal((await tick(3, CLEAR)).sends, 0);
    assert.equal((await tick(1, PENDING)).sends, 0);
    assert.equal((await tick(3, CLEAR)).sends, 0);
    assert.equal((await tick(1, CLEAR)).sends, 1);
  },
  "other background work keeps the thread asleep until it ends": async ({ world, tick }) => {
    world.tasks = [commandTask, watchTask];
    assert.deepEqual(await tick(5, CLEAR), { sends: 0, reads: 0 });
    world.tasks = [watchTask];
    assert.equal((await tick(4, CLEAR)).sends, 1);
  },
  "a newer run replaces the old one and gets its own wait": async ({ world, tick, log }) => {
    assert.equal((await tick(3, CLEAR)).sends, 0);
    world.run = 48;
    world.events = [];
    assert.equal((await tick(3, CLEAR)).sends, 0);
    assert.equal((await tick(2, CLEAR)).sends, 1);
    assert.doesNotMatch(log(), /run=47 .*wake\(/);
  },
  "unknown check state never counts as finished": async ({ tick }) => {
    const missing = JSON.stringify({ data: { p0: { pullRequest: null } } });
    const odd = CLEAR.replace('"NEUTRAL"', '"SOMETHING_NEW"');
    for (const answer of ["", missing, odd]) assert.equal((await tick(5, answer)).sends, 0);
    assert.equal((await tick(4, CLEAR)).sends, 1);
  },
  "a run stopped on purpose stays asleep": async ({ world, tick }) => {
    world.status = "interrupted";
    assert.equal((await tick(6, CLEAR)).sends, 0);
  },
  "a hung check read does not hold back another thread's stop": async ({ world, tick }) => {
    world.events = [{ threadId: "other", runId: "other-run:ordinal:1" }];
    const started = Date.now();
    assert.equal((await tick(1, "hang")).sends, 1);
    assert.ok(Date.now() - started < 9_000, "the tick must end soon after its 5 second limit");
  },
};

(async () => {
  let failed = 0;
  for (const [name, script] of Object.entries(scenarios)) failed += (await scenario(name, script)) ? 0 : 1;
  console.log(failed ? `${failed} failed` : "watch replay passed");
  process.exitCode = failed ? 1 : 0;
})();
