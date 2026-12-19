// Bind once in the trusted caller. Jobs supply only the operation arguments.
import { execFile } from "node:child_process";
import { isAbsolute } from "node:path";

export function dispatcher(binary, directory) {
  if (!isAbsolute(binary) || !isAbsolute(directory)) throw new Error("Absolute dispatch paths required");
  function invoke(name, args) {
    return new Promise((resolve, reject) => {
      const env = { ...process.env, T3_DISPATCH_DIR: directory };
      const child = execFile(binary, [], { env }, (error, stdout, stderr) => {
        if (error) return reject(new Error(stderr.trim() || "Dispatch failed"));
        try {
          resolve(JSON.parse(stdout));
        } catch {
          reject(new Error("Invalid dispatch response"));
        }
      });
      child.stdin.on("error", reject);
      child.stdin.end(JSON.stringify({ name, arguments: args }));
    });
  }
  const send = (args) => invoke("t3_thread_send", args);
  return Object.freeze({
    launch: (args) => invoke("t3_thread_launch", args),
    configure: (args) => invoke("t3_thread_configure", args),
    send,
    followUp: send,
    recover: send,
  });
}
