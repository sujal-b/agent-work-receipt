import { spawn, spawnSync, execFile, execFileSync } from "node:child_process";
import { promisify } from "node:util";
import { mkdtempSync, existsSync, statSync, readFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { writeOpenCodeSeedFile } from "./opencode-fixture.mjs";
import { ensureWebView2Loader } from "./webview2-loader.mjs";

const execFileAsync = promisify(execFile);
const here = path.dirname(fileURLToPath(import.meta.url));
const shellExe = path.resolve(process.argv[2] ?? path.join(here, "target/release/awr-notch.exe"));
const daemonExe = path.resolve(
  process.argv[3] ?? path.join(here, "../daemon/target/release/awr-daemon.exe"),
);
const pipeName = "agent-work-receipt-rust-spike-notchpolishmeasure";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const median = (v) => {
  const s = [...v].sort((a, b) => a - b);
  const m = Math.floor(s.length / 2);
  return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2;
};
const p95 = (v) => {
  const s = [...v].sort((a, b) => a - b);
  return s[Math.min(s.length - 1, Math.ceil(0.95 * s.length) - 1)];
};

ensureWebView2Loader(shellExe);

const exeBytes = statSync(shellExe).size;
const exeSha = createHash("sha256").update(readFileSync(shellExe)).digest("hex").toUpperCase();

const tmp = mkdtempSync(path.join(tmpdir(), "awr-notch-polish-measure-"));
const seedEvents = writeOpenCodeSeedFile(path.join(tmp, "opencode-seed.json"));
const journalPath = path.join(tmp, "journal.sqlite");
const daemonEnv = {
  ...process.env,
  AWR_RUST_JOURNAL: journalPath,
  AWR_RUST_JOURNAL_BACKEND: "sqlite",
  AWR_RUST_PIPE_NAME: pipeName,
};
const app = spawnSync(daemonExe, ["--append", seedEvents], { env: daemonEnv, encoding: "utf8" });
console.log(`append: ${app.stdout.trim()} exit=${app.status}`);
if (app.status !== 0) {
  console.error("MEASURE_FAILED append failed");
  process.exit(1);
}

const daemon = spawn(daemonExe, [], { env: daemonEnv, stdio: ["ignore", "pipe", "pipe"] });
daemon.stdout?.on("data", () => {});
daemon.stderr?.on("data", () => {});

async function treeForRoot(rootPid) {
  const { stdout } = await execFileAsync(
    "powershell",
    [
      "-NoProfile",
      "-Command",
      "Get-CimInstance Win32_Process | ForEach-Object { Write-Output ($_.ProcessId.ToString()+','+$_.ParentProcessId.ToString()+','+$_.Name) }",
    ],
    { timeout: 30000, maxBuffer: 10 * 1024 * 1024 },
  );
  const children = new Map();
  const names = new Map();
  for (const line of stdout.split(/\r?\n/)) {
    const [a, b, name] = line.trim().split(",", 3);
    const pid = Number(a),
      ppid = Number(b);
    if (!Number.isFinite(pid)) continue;
    names.set(pid, name);
    if (!children.has(ppid)) children.set(ppid, []);
    children.get(ppid).push(pid);
  }
  const members = [];
  const seen = new Set();
  const q = [rootPid];
  while (q.length) {
    const pid = q.shift();
    if (seen.has(pid)) continue;
    seen.add(pid);
    members.push({ pid, name: names.get(pid) ?? "?" });
    for (const c of children.get(pid) ?? []) q.push(c);
  }
  const ids = members.map((m) => m.pid).join(",");
  const { stdout: out2 } = await execFileAsync(
    "powershell",
    [
      "-NoProfile",
      "-Command",
      `$ids='${ids}'.Split(','); foreach($i in $ids){ try { $p=Get-Process -Id ([int]$i) -ErrorAction Stop; Write-Output ($p.Id.ToString()+','+$p.PrivateMemorySize64.ToString()) } catch {} }`,
    ],
    { timeout: 30000 },
  );
  const perPid = [];
  let total = 0;
  for (const line of out2.split(/\r?\n/)) {
    const [a, b] = line.trim().split(",");
    const pid = Number(a),
      bytes = Number(b);
    if (Number.isFinite(pid) && Number.isFinite(bytes)) {
      perPid.push({
        pid,
        name: members.find((m) => m.pid === pid)?.name ?? "?",
        privateBytes: bytes,
        privateMiB: Number((bytes / (1024 * 1024)).toFixed(3)),
      });
      total += bytes;
    }
  }
  return { members: members.length, perPid, totalBytes: total, totalMiB: total / (1024 * 1024) };
}

function killTree(pid) {
  if (!pid) return;
  try {
    execFileSync("taskkill", ["/PID", String(pid), "/T", "/F"], {
      timeout: 15000,
      stdio: "ignore",
    });
  } catch {}
}

function closeShell(hwnd) {
  if (!hwnd) return;
  try {
    execFileSync(
      "powershell",
      [
        "-NoProfile",
        "-Command",
        `Add-Type -Namespace wnc -Name U32 -MemberDefinition '[DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint msg, IntPtr w, IntPtr l);'; [wnc.U32]::PostMessageW([IntPtr]${hwnd}, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null`,
      ],
      { timeout: 15000 },
    );
  } catch {}
}

async function sampleState(label, extraEnv, readyPred) {
  const t0 = Date.now();
  const shell = spawn(shellExe, [], {
    env: {
      ...process.env,
      ...extraEnv,
      AWR_RUST_PIPE_NAME: pipeName,
      AWR_SHELL_NOTCH_SOLID: "0",
      AWR_SHELL_WEBVIEW_IDLE_MS: "30000",
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
  let out = "";
  shell.stdout?.on("data", (c) => {
    out += c.toString();
  });
  shell.stderr?.on("data", () => {});
  let firstRectAt = null;
  let hwnd = 0;
  const scan = setInterval(() => {
    if (firstRectAt === null && out.includes("NOTCH_RECT ")) firstRectAt = Date.now() - t0;
    const m = out.match(/WINDOW_READY hwnd=(\d+)/);
    if (m) hwnd = Number(m[1]);
  }, 20);
  const ok = await (async () => {
    const deadline = Date.now() + 60000;
    while (Date.now() < deadline) {
      if (readyPred(out)) return true;
      await sleep(200);
    }
    return false;
  })();
  clearInterval(scan);
  if (!ok) {
    console.error(`MEASURE_FAILED ${label} not ready; tail=${out.slice(-500)}`);
    killTree(shell.pid);
    return null;
  }
  await sleep(3000);
  const samples = [],
    daemonSamples = [];
  let last = null;
  for (let i = 0; i < 7; i++) {
    last = await treeForRoot(shell.pid);
    const d = await treeForRoot(daemon.pid);
    samples.push(last.totalMiB);
    daemonSamples.push(d.totalMiB);
    console.log(
      `${label} sample${i} shellTree=${last.totalMiB.toFixed(3)} MiB (${last.members} pids) daemon=${d.totalMiB.toFixed(3)} MiB`,
    );
    if (i < 6) await sleep(500);
  }
  closeShell(hwnd);
  const exitInfo = await Promise.race([
    new Promise((res) => shell.once("exit", (c) => res({ c }))),
    sleep(15000).then(() => null),
  ]);
  if (exitInfo === null) {
    killTree(shell.pid);
  } else if (exitInfo.c !== 0) console.error(`MEASURE_NOTE ${label} exit code=${exitInfo.c}`);
  const outTail = out
    .split(/\r?\n/)
    .filter(
      (l) =>
        l.startsWith("NOTCH_RECT ") ||
        l.startsWith("NOTCH_EXPANDED") ||
        l.startsWith("NOTCH_WEBVIEW_LAZY_INIT"),
    )
    .slice(-3)
    .join(" | ");
  console.log(
    `${label} exit=${JSON.stringify(exitInfo)} firstRectMs=${firstRectAt} logTail=${outTail}`,
  );
  const rectLine =
    out
      .split(/\r?\n/)
      .filter((l) => l.startsWith(`NOTCH_RECT expanded=${label === "MEASURE_STATE_EXPANDED"}`))
      .pop() ?? "";
  return {
    label,
    logTail: outTail,
    rectLine,
    launchLatencyMsToFirstNotchRect: firstRectAt,
    settleMs: 3000,
    n: samples.length,
    shellTree: {
      medianMiB: Number(median(samples).toFixed(3)),
      p95MiB: Number(p95(samples).toFixed(3)),
      maxMiB: Number(Math.max(...samples).toFixed(3)),
      minMiB: Number(Math.min(...samples).toFixed(3)),
      samplesMiB: samples.map((v) => Number(v.toFixed(3))),
      membersLast: last.members,
      perPidLast: last.perPid,
    },
    daemonAlone: {
      medianMiB: Number(median(daemonSamples).toFixed(3)),
      samplesMiB: daemonSamples.map((v) => Number(v.toFixed(3))),
    },
    exit: exitInfo,
  };
}

let exitCode = 0;
try {
  if (daemon.pid === undefined) throw new Error("daemon spawn failed");
  console.log(
    `daemonPid=${daemon.pid}\nshell=${shellExe}\nexeBytes=${exeBytes}\nexeSha256=${exeSha}\ntmp=${tmp}`,
  );
  const collapsed = await sampleState(
    "MEASURE_STATE_COLLAPSED",
    {},
    (out) => out.includes("NOTCH_NATIVE_READY") && /NOTCH_RECT expanded=false /.test(out),
  );
  const expanded = await sampleState(
    "MEASURE_STATE_EXPANDED",
    { AWR_SHELL_NOTCH_AUTOEXPAND: "1" },
    (out) => out.includes("NOTCH_EXPANDED mode=lazy") && out.includes("NOTCH_WEBVIEW_LAZY_INIT"),
  );
  if (!collapsed || !expanded) throw new Error("sample run failed");
  const report = {
    instrument:
      "Win32_Process tree walk + (Get-Process -Id pid).PrivateMemorySize64 summed per tree",
    arrangement:
      "native notch host (collapsed idle; expanded lazy WebView2) + seeded daemon sidecar",
    artifact: { exeBytes, exeSha256: exeSha },
    collapsed: {
      rect: "native collapsed (see rectLine)",
      ...collapsed,
      combinedMedianMiB: Number(
        (collapsed.shellTree.medianMiB + collapsed.daemonAlone.medianMiB).toFixed(3),
      ),
    },
    expanded: {
      rect: "native expanded with lazy WebView2 (see rectLine)",
      ...expanded,
      combinedMedianMiB: Number(
        (expanded.shellTree.medianMiB + expanded.daemonAlone.medianMiB).toFixed(3),
      ),
    },
  };
  console.log("MEASURE_JSON " + JSON.stringify(report, null, 2));
  console.log(
    `MEASURE notch-collapsed shellTree median=${report.collapsed.shellTree.medianMiB} MiB members=${report.collapsed.shellTree.membersLast} firstRectMs=${report.collapsed.launchLatencyMsToFirstNotchRect} | notch-expanded shellTree median=${report.expanded.shellTree.medianMiB} MiB members=${report.expanded.shellTree.membersLast} firstRectMs=${report.expanded.launchLatencyMsToFirstNotchRect} | exeBytes=${exeBytes} sha256=${exeSha}`,
  );
} catch (e) {
  exitCode = 1;
  console.error(`MEASURE_FAILED ${e instanceof Error ? e.message : String(e)}`);
} finally {
  if (daemon.pid !== undefined && daemon.exitCode === null) {
    try {
      execFileSync("taskkill", ["/PID", String(daemon.pid), "/T", "/F"], { timeout: 15000 });
    } catch {
      try {
        daemon.kill("SIGKILL");
      } catch {}
    }
  }
  await sleep(800);
  console.log(`daemonExited=${daemon.exitCode !== null} tmp=${tmp}`);
  process.exit(exitCode);
}
