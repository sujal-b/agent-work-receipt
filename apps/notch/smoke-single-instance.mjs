import { spawn, spawnSync, execFileSync } from "node:child_process";
import { mkdtempSync, existsSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { writeOpenCodeSeedFile } from "./opencode-fixture.mjs";
import { ensureWebView2Loader } from "./webview2-loader.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const shellExe = path.resolve(process.argv[2] ?? path.join(here, "target/release/awr-notch.exe"));
const daemonExe = path.resolve(
  process.argv[3] ?? path.join(here, "../daemon/target/release/awr-daemon.exe"),
);
const pipeName = "agent-work-receipt-single-smoke";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function fnv1a32Hex(s) {
  let h = 0x811c9dc5;
  for (const b of Buffer.from(s, "utf8")) {
    h ^= b;
    h = Math.imul(h, 0x01000193);
  }
  return (h >>> 0).toString(16).padStart(8, "0");
}

ensureWebView2Loader(shellExe);

const tmp = mkdtempSync(path.join(tmpdir(), "awr-single-smoke-"));
const seedEvents = writeOpenCodeSeedFile(path.join(tmp, "opencode-seed.json"));
const journalPath = path.join(tmp, "journal.sqlite");
const daemonEnv = {
  ...process.env,
  AWR_RUST_JOURNAL: journalPath,
  AWR_RUST_JOURNAL_BACKEND: "sqlite",
  AWR_RUST_PIPE_NAME: pipeName,
};

let failures = 0;
const check = (label, cond, detail = "") => {
  console.log(`${cond ? "PASS" : "FAIL"} ${label}${detail ? " " + detail : ""}`);
  if (!cond) failures++;
};

const app = spawnSync(daemonExe, ["--append", seedEvents], { env: daemonEnv, encoding: "utf8" });
console.log(`append: ${(app.stdout ?? "").trim()} exit=${app.status}`);
if (app.status !== 0) {
  console.error("SMOKE_SINGLE_INSTANCE_FAILED seed append failed");
  process.exit(1);
}

const daemon = spawn(daemonExe, [], { env: daemonEnv, stdio: ["ignore", "pipe", "pipe"] });
daemon.stderr?.on("data", (c) => process.stderr.write(`[daemon-err] ${c}`));
await sleep(800);

function ps(script) {
  return execFileSync("powershell", ["-NoProfile", "-Command", script], {
    encoding: "utf8",
    timeout: 60000,
  });
}

const enumPs = [
  "Add-Type -TypeDefinition @'",
  "using System; using System.Collections.Generic; using System.Runtime.InteropServices; using System.Text;",
  "public static class AwEnum {",
  " public delegate bool EP(IntPtr h, IntPtr l);",
  ' [DllImport("user32.dll")] static extern bool EnumWindows(EP cb, IntPtr l);',
  ' [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);',
  ' [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);',
  ' [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);',
  ' [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);',
  " public struct RECT { public int Left,Top,Right,Bottom; }",
  " static List<string> rows;",
  ' static bool Cb(IntPtr h, IntPtr l) { var sb=new StringBuilder(128); GetClassName(h,sb,128); uint pid; GetWindowThreadProcessId(h,out pid); RECT r; GetWindowRect(h,out r); rows.Add(h.ToInt64()+"|"+pid+"|"+sb.ToString()+"|"+(IsWindowVisible(h)?1:0)+"|"+r.Left+","+r.Top+","+(r.Right-r.Left)+","+(r.Bottom-r.Top)); return true; }',
  ' public static string Snap(){ rows=new List<string>(); EnumWindows(Cb,IntPtr.Zero); return string.Join("\\n", rows); }',
  "}",
  "'@",
  "[AwEnum]::Snap()",
].join("\n");

function notchWindows() {
  const out = ps(enumPs);
  const rows = [];
  for (const line of out.trim().split(/\r?\n/).filter(Boolean)) {
    const [hwnd, pid, cls, vis, rect] = line.split("|");
    if (cls === "AwrNativeNotch" || cls === "AwrWebViewShellNotch") {
      const [x, y, w, h] = rect.split(",").map(Number);
      rows.push({ hwnd: Number(hwnd), pid: Number(pid), cls, visible: vis === "1", x, y, w, h });
    }
  }
  return rows;
}

async function waitFor(pred, timeoutMs, label) {
  const t0 = Date.now();
  while (Date.now() - t0 < timeoutMs) {
    try {
      if (await pred()) return true;
    } catch {}
    await sleep(250);
  }
  console.log(`TIMEOUT waiting for ${label}`);
  return false;
}

function logText(p) {
  try {
    return readFileSync(p, "utf8");
  } catch {
    return "";
  }
}

function shellEnvFor(logFile, extra = {}) {
  const env = {
    ...process.env,
    AWR_RUST_PIPE_NAME: pipeName,
    AWR_SHELL_TEST: "1",
    AWR_SHELL_LOG: logFile,
    AWR_SHELL_WEBVIEW_IDLE_MS: "3000",
    ...extra,
  };
  delete env.AWR_SHELL_NOTCH_AUTOEXPAND;
  delete env.AWR_SHELL_NOTCH_SMOKE;
  delete env.AWR_SHELL_NO_NAV;
  delete env.AWR_SHELL_NOTCH_GLASS;
  delete env.AWR_SHELL_NOTCH_SOLID;
  delete env.AWR_SHELL_FAKE_VERSION;
  delete env.AWR_SHELL_TAKEOVER_MS;
  for (const k of Object.keys(extra)) env[k] = extra[k];
  return env;
}

function spawnShell(name, extra = {}) {
  const logFile = path.join(tmp, `${name}.log`);
  writeFileSync(logFile, "");
  const child = spawn(shellExe, [], {
    env: shellEnvFor(logFile, extra),
    stdio: ["ignore", "pipe", "pipe"],
  });
  const rec = { name, child, logFile, pid: child.pid, exited: null };
  child.once("exit", (c, s) => {
    rec.exited = { c, s };
  });
  child.stdout?.on("data", () => {});
  child.stderr?.on("data", (c) => process.stderr.write(`[shell-${name}] ${c}`));
  return rec;
}

async function waitReady(rec, timeoutMs = 20000) {
  return waitFor(
    () => logText(rec.logFile).includes("WINDOW_READY") || rec.exited !== null,
    timeoutMs,
    `${rec.name} ready`,
  );
}

function killHard(pid) {
  if (!pid) return;
  try {
    execFileSync("taskkill", ["/PID", String(pid), "/T", "/F"], { timeout: 15000 });
  } catch {
    try {
      process.kill(pid, "SIGKILL");
    } catch {}
  }
}

const spawned = [];
try {
  const a = spawnShell("a");
  spawned.push(a);
  check("A ready", await waitReady(a), `pid=${a.pid}`);
  check(
    "one notch window after A",
    notchWindows().filter((w) => w.visible).length === 1,
    JSON.stringify(notchWindows()),
  );

  const b = spawnShell("b", { AWR_SHELL_TAKEOVER_MS: "3000" });
  spawned.push(b);
  const bExited = await waitFor(() => b.exited !== null, 15000, "B exit");
  check("B exits on duplicate launch", bExited && b.exited.c === 0, JSON.stringify(b.exited));
  check("still one shell process for A", a.exited === null);
  const winsAfterB = notchWindows().filter((w) => w.visible);
  check(
    "still one visible notch window after B",
    winsAfterB.length === 1 && winsAfterB[0]?.pid === a.pid,
    JSON.stringify(winsAfterB),
  );
  check(
    "B log records blocked launch",
    logText(b.logFile).includes("SINGLE_INSTANCE_BLOCKED"),
    logText(b.logFile).slice(0, 300),
  );
  const aExpanded = await waitFor(
    () => {
      const w = notchWindows().find((x) => x.pid === a.pid);
      return w && w.h > 150;
    },
    8000,
    "A expanded by B activation",
  );
  check("A expanded on activation", aExpanded === true, JSON.stringify(notchWindows()));

  killHard(a.pid);
  spawned.splice(spawned.indexOf(a), 1);
  await waitFor(() => !notchWindows().some((w) => w.pid === a.pid), 10000, "A window gone");
  const c = spawnShell("c");
  spawned.push(c);
  check("C ready after A killed hard", (await waitReady(c)) && c.exited === null, `pid=${c.pid}`);
  const winsC = notchWindows().filter((w) => w.visible);
  check(
    "one notch window owned by C",
    winsC.length === 1 && winsC[0]?.pid === c.pid,
    JSON.stringify(winsC),
  );

  killHard(c.pid);
  spawned.splice(spawned.indexOf(c), 1);
  await waitFor(() => !notchWindows().some((w) => w.pid === c.pid), 10000, "C window gone");
  const d = spawnShell("d", { AWR_SHELL_FAKE_VERSION: "1" });
  spawned.push(d);
  check("D ready with fake old version", (await waitReady(d)) && d.exited === null, `pid=${d.pid}`);
  const e = spawnShell("e", { AWR_SHELL_TAKEOVER_MS: "12000" });
  spawned.push(e);
  const eReady = await waitReady(e, 25000);
  check(
    "E takes over on version skew",
    eReady && e.exited === null,
    `pid=${e.pid} exited=${JSON.stringify(e.exited)}`,
  );
  await waitFor(() => d.exited !== null, 8000, "D closed by takeover");
  check("D exited after polite close", d.exited !== null, JSON.stringify(d.exited));
  const winsE = notchWindows().filter((w) => w.visible);
  check(
    "one notch window owned by E",
    winsE.length === 1 && winsE[0]?.pid === e.pid,
    JSON.stringify(winsE),
  );
  check(
    "E log records takeover",
    logText(e.logFile).includes("SINGLE_INSTANCE_TAKEOVER"),
    logText(e.logFile).slice(0, 400),
  );

  killHard(e.pid);
  spawned.splice(spawned.indexOf(e), 1);
  await waitFor(() => !notchWindows().some((w) => w.pid === e.pid), 10000, "E window gone");

  const mutexName = `Local\\AwrNotch_${fnv1a32Hex(pipeName)}`;
  const stubLines = [
    "Add-Type -TypeDefinition @'",
    "using System; using System.Runtime.InteropServices; using System.Threading;",
    "public static class AwStub {",
    ' [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern ushort RegisterClassW(ref WNDCLASS wc);',
    ' [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr CreateWindowExW(uint ex, string cls, string title, uint style, int x, int y, int w, int h, IntPtr parent, IntPtr menu, IntPtr inst, IntPtr param);',
    ' [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr h, int cmd);',
    ' [DllImport("user32.dll")] static extern IntPtr DefWindowProcW(IntPtr h, uint msg, IntPtr w, IntPtr l);',
    " delegate IntPtr Proc(IntPtr h, uint m, IntPtr w, IntPtr l);",
    " static Proc proc = (h, m, w, l) => DefWindowProcW(h, m, w, l);",
    " [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)] struct WNDCLASS { public uint style; public IntPtr proc; public int c1; public int c2; public IntPtr hInst; public IntPtr hIcon; public IntPtr hCursor; public IntPtr hBrush; public string menuName; public string className; }",
    " static Mutex mtx;",
    ` public static IntPtr Run(string mutexName){ mtx=new Mutex(false, mutexName); mtx.WaitOne(0); var wc=new WNDCLASS(); wc.proc=Marshal.GetFunctionPointerForDelegate(proc); wc.className="AwrNativeNotch"; RegisterClassW(ref wc); var hwnd=CreateWindowExW(8, "AwrNativeNotch", "Agent Work Receipt", unchecked((uint)0x80000000), 900, 0, 300, 64, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero); ShowWindow(hwnd, 4); return hwnd; }`,
    "}",
    "'@",
    `[AwStub]::Run("${mutexName}") | ForEach-Object { Write-Output "STUB_READY hwnd=$_" }`,
    "while ($true) { Start-Sleep -Seconds 1 }",
  ];
  const stub = spawn("powershell", ["-NoProfile", "-Command", stubLines.join("\n")], {
    stdio: ["ignore", "pipe", "pipe"],
  });
  spawned.push({ name: "stub", child: stub, pid: stub.pid });
  stub.stderr?.on("data", (c) => process.stderr.write(`[stub-err] ${c}`));
  const stubUp = await waitFor(
    () => notchWindows().some((w) => w.pid === stub.pid && w.cls === "AwrNativeNotch"),
    20000,
    "stub window",
  );
  check("hung stub window up", stubUp === true, `pid=${stub.pid} mutex=${mutexName}`);

  const f = spawnShell("f", { AWR_SHELL_TAKEOVER_MS: "2500" });
  spawned.push(f);
  const fExited = await waitFor(() => f.exited !== null, 30000, "F exit against hung owner");
  check("F exits against hung owner", fExited && f.exited.c === 0, JSON.stringify(f.exited));
  const winsF = notchWindows().filter((w) => w.visible);
  check(
    "no stacked window against hung owner",
    winsF.length === 1 && winsF[0]?.pid === stub.pid,
    JSON.stringify(winsF),
  );
  check(
    "F log records single-instance outcome",
    /SINGLE_INSTANCE_(BLOCKED|TAKEOVER_FAILED|ACTIVATE_TIMEOUT)/.test(logText(f.logFile)),
    logText(f.logFile).slice(0, 400),
  );
} finally {
  for (const rec of spawned) killHard(rec.pid ?? rec.child?.pid);
  if (daemon.exitCode === null) {
    try {
      daemon.kill("SIGTERM");
    } catch {}
  }
  await sleep(500);
  if (daemon.exitCode === null) killHard(daemon.pid);
}

console.log(`SMOKE_SINGLE_INSTANCE failures=${failures} tmp=${tmp}`);
process.exit(failures === 0 ? 0 : 1);
