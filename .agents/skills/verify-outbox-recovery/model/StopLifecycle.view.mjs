export const title = "Stop lifecycle across feed reads, gaps, restarts, and sends";

export const colors = {
  feed: "blue",
  gap: "orange",
  sending: "yellow",
  done: "teal",
};

const handled = (v) =>
  v.diskCursor === 2 &&
  !v.diskGap &&
  v.inFlight === 0 &&
  v.pendingAck === 0 &&
  v.diskWake[1] !== "none" &&
  v.diskWake[2] !== "none";

const anyOutbox = (v) => v.diskOutbox[1] !== "none" || v.diskOutbox[2] !== "none";
const anyOpening = (v) => v.diskOutbox[1] === "opening" || v.diskOutbox[2] === "opening";

export const state = (v) => {
  if (handled(v)) return "All stops delivered or recorded";
  if (v.pendingAck !== 0) return "Accepted by bot, awaiting save";
  if (v.inFlight !== 0) return "Sending (checkpointed on disk)";
  if (v.diskGap) return "Feed gap open";
  if (anyOpening(v) || anyOutbox(v)) return "Pending in outbox";
  return "Waiting for feed";
};

export const group = (v) => {
  if (handled(v)) return "done";
  if (v.inFlight !== 0 || v.pendingAck !== 0) return "sending";
  if (v.diskGap) return "gap";
  return "feed";
};

export const step = (action, from, to) => {
  switch (action) {
    case "PollStop":
      return "poll reads next stop";
    case "PollHoldCursor":
      return "poll queues stop while sibling defers cursor";
    case "PollTruncated":
      return "poll truncates or fails, marks gap";
    case "ReconcileGap":
      return "reconcile recovers missed stops";
    case "CheckpointSendNew":
    case "CheckpointSendSaved":
      return "checkpoint and send";
    case "WireDeliverOk":
      return "bot accepts and answers";
    case "WireArrivedLost":
    case "WireUnreachable":
      return "send gets no answer";
    case "WireRefused":
      return "bot refuses, reason recorded";
    case "CommitDelivered":
      return "save delivery and conversation";
    case "CrashAndRestart":
      return "process restarts from saved state";
    case "Done":
      return "complete";
    default:
      return action;
  }
};
