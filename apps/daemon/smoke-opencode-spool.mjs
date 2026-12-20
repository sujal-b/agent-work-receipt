import { spawn, execFileSync } from "node:child_process";
import { createConnection } from "node:net";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const daemonExe = path.resolve(
  process.argv[2] ?? path.join(here, "target", "release", "awr-daemon.exe"),
);
const pipeName = "agent-work-receipt-spool-smoke";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const tmp = mkdtempSync(path.join(tmpdir(), "awr-spool-smoke-"));
const journalPath = path.join(tmp, "journal.sqlite");
const spoolPath = path.join(tmp, "opencode-spool.jsonl");
const sid = "ses_spooltest0001";
const t0 = Date.now();
const line = (seq, type, extra = {}) =>
  JSON.stringify({
    v: 1,
    boot: 111,
    seq,
    at: t0 + seq * 1000,
    type,
    sessionID: sid,
    parentID: null,
    title: "Spool test session",
    cwd: tmp.replace(/\\/g, "/"),
    agent: "build",
    ...extra,
  });
const fixture = [
  JSON.stringify({ v: 1, boot: 111, seq: 1, at: t0, type: "boot" }),
  line(2, "created"),
  line(3, "prompt", { text: "hello" }),
  line(4, "tool_after", {
    tool: "edit",
    status: "completed",
    exit: null,
    filePath: "src/spool.ts",
    command: null,
    callID: "call1",
    output: "",
  }),
  line(5, "tool_after", {
    tool: "bash",
    status: "completed",
    exit: 0,
    filePath: null,
    command: "npm test",
    callID: "call2",
    output: "3 passed, 0 failed",
  }),
  line(6, "waiting", { action: "edit src/spool.ts" }),
];
writeFileSync(spoolPath, fixture.join("\n") + "\n");

let failures = 0;
const check = (label, cond, detail = "") => {
  console.log(`${cond ? "PASS" : "FAIL"} ${label}${detail ? " " + detail : ""}`);
  if (!cond) failures++;
};

const env = {
  ...process.env,
  // Keep auto-discovery (if enabled by an inherited env var) away from real
  // user OpenCode homes/databases; every path points inside this temp dir.
  USERPROFILE: path.join(tmp, "home"),
  HOME: path.join(tmp, "home"),
  XDG_DATA_HOME: path.join(tmp, "xdg-data"),
  LOCALAPPDATA: path.join(tmp, "localappdata"),
  OPENCODE_DATA_DIR: path.join(tmp, "opencode-data"),
  AWR_RUST_JOURNAL: journalPath,
  AWR_RUST_JOURNAL_BACKEND: "sqlite",
  AWR_RUST_PIPE_NAME: pipeName,
  AWR_OPENCODE_SPOOL: spoolPath,
};
delete env.AWR_RUST_AUTO_DISCOVER;

const daemon = spawn(daemonExe, [], { env, stdio: ["ignore", "pipe", "pipe"] });
let daemonLog = "";
daemon.stdout?.on("data", (c) => {
  daemonLog += c.toString();
});
daemon.stderr?.on("data", (c) => {
  daemonLog += c.toString();
});

async function connectPipe(timeoutMs = 20000) {
  const full = `\\\\.\\pipe\\${pipeName}`;
  const t0 = Date.now();
  while (Date.now() - t0 < timeoutMs) {
    try {
      const sock = await new Promise((resolve, reject) => {
        const c = createConnection(full);
        c.once("error", (e) => {
          c.destroy();
          reject(e);
        });
        c.once("connect", () => resolve(c));
      });
      return sock;
    } catch {
      await sleep(150);
    }
  }
  throw new Error("pipe connect timeout");
}

function makeRpc(sock) {
  let buf = "";
  const waiters = [];
  const queue = [];
  sock.on("data", (chunk) => {
    buf += chunk.toString("utf8");
    let idx;
    while ((idx = buf.indexOf("\n")) >= 0) {
      const l = buf.slice(0, idx).replace(/\r$/, "");
      buf = buf.slice(idx + 1);
      if (waiters.length) waiters.shift()(l);
      else queue.push(l);
    }
  });
  sock.on("end", () => {
    while (waiters.length) waiters.shift()(null);
  });
  let seq = 0;
  return async (method, params) => {
    seq++;
    const payload = { id: `sp-${seq}`, method, params };
    sock.write(JSON.stringify(payload) + "\n");
    const line = await new Promise((resolve, reject) => {
      if (queue.length) return resolve(queue.shift());
      const t = setTimeout(() => reject(new Error(`timeout ${method}`)), 10000);
      waiters.push((l) => {
        clearTimeout(t);
        resolve(l);
      });
    });
    if (line === null) throw new Error(`EOF on ${method}`);
    return JSON.parse(line);
  };
}

try {
  const sock = await connectPipe();
  const rpc = makeRpc(sock);
  const list = await rpc("list_sessions", { limit: 50 });
  const sessions = list?.result?.sessions ?? list?.result ?? [];
  const mine = (Array.isArray(sessions) ? sessions : []).find((s) => s.session_id === sid);
  check("spool session listed", !!mine, JSON.stringify(sessions).slice(0, 400));
  check("spool session title", mine?.title === "Spool test session", JSON.stringify(mine?.title));
  check(
    "spool session waiting after permission ask",
    mine?.lifecycle === "waiting_reported",
    JSON.stringify(mine?.lifecycle),
  );
  const recResp = await rpc("get_receipt", { session_id: sid });
  const rec = recResp?.result ?? {};
  check(
    "receipt changed_paths has edited file",
    Array.isArray(rec.changed_paths) && rec.changed_paths.includes("src/spool.ts"),
    JSON.stringify(rec.changed_paths),
  );
  const chk = Array.isArray(rec.checks) ? rec.checks[0] : undefined;
  check(
    "receipt check from bash tool_after",
    !!chk && chk.runner === "npm test" && chk.passed === 3,
    JSON.stringify(chk),
  );
  sock.destroy();
} catch (e) {
  check("spool smoke completed", false, String(e) + " daemonLog=" + daemonLog.slice(0, 600));
} finally {
  if (daemon.exitCode === null) {
    try {
      daemon.kill("SIGTERM");
    } catch {}
  }
  await sleep(400);
  if (daemon.exitCode === null) {
    try {
      execFileSync("taskkill", ["/PID", String(daemon.pid), "/F"], { timeout: 15000 });
    } catch {
      try {
        daemon.kill("SIGKILL");
      } catch {}
    }
  }
}

console.log(`SMOKE_OPENCODE_SPOOL failures=${failures} tmp=${tmp}`);
process.exit(failures === 0 ? 0 : 1);
