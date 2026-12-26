import { spawn, spawnSync, execFileSync } from "node:child_process";
import { mkdtempSync, existsSync } from "node:fs";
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
const pipeName = "agent-work-receipt-native-smoke";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

ensureWebView2Loader(shellExe);

const tmp = mkdtempSync(path.join(tmpdir(), "awr-native-smoke-"));
const seedEvents = writeOpenCodeSeedFile(path.join(tmp, "opencode-seed.json"));
const journalPath = path.join(tmp, "journal.sqlite");
const shellLog = path.join(tmp, "shell.log");
const collapsedPng = path.join(tmp, "native-collapsed.png");
const expandedPng = path.join(tmp, "native-expanded.png");
const daemonEnv = {
  ...process.env,
  AWR_RUST_JOURNAL: journalPath,
  AWR_RUST_JOURNAL_BACKEND: "sqlite",
  AWR_RUST_PIPE_NAME: pipeName,
};
const shellEnv = {
  ...process.env,
  AWR_RUST_PIPE_NAME: pipeName,
  AWR_SHELL_LOG: shellLog,
  AWR_SHELL_WEBVIEW_IDLE_MS: "3000",
};
delete shellEnv.AWR_SHELL_NOTCH_AUTOEXPAND;
delete shellEnv.AWR_SHELL_NOTCH_SMOKE;
delete shellEnv.AWR_SHELL_NO_NAV;
delete shellEnv.AWR_SHELL_NOTCH_GLASS;
delete shellEnv.AWR_SHELL_NOTCH_SOLID;
console.log(`tmp=${tmp}\nshell=${shellExe}\ndaemon=${daemonExe}\nshellLog=${shellLog}`);

const app = spawnSync(daemonExe, ["--append", seedEvents], { env: daemonEnv, encoding: "utf8" });
console.log(`append: ${(app.stdout ?? "").trim()} exit=${app.status}`);
if (app.status !== 0) {
  console.error("SMOKE_FAILED seed append failed");
  process.exit(1);
}

let failures = 0;
const check = (label, cond, detail = "") => {
  console.log(`${cond ? "PASS" : "FAIL"} ${label}${detail ? " " + detail : ""}`);
  if (!cond) failures++;
};

const daemon = spawn(daemonExe, [], { env: daemonEnv, stdio: ["ignore", "pipe", "pipe"] });
daemon.stdout?.on("data", (c) => process.stdout.write(`[daemon] ${c}`));
daemon.stderr?.on("data", (c) => process.stderr.write(`[daemon-err] ${c}`));
await sleep(800);

const shell = spawn(shellExe, [], { env: shellEnv, stdio: ["ignore", "pipe", "pipe"] });
const shellExit = new Promise((res) => shell.once("exit", (c, s) => res({ c, s })));
let shellOut = "";
shell.stdout?.on("data", (c) => {
  shellOut += c.toString();
});
shell.stderr?.on("data", (c) => {
  shellOut += c.toString();
  process.stderr.write(`[shell-err] ${c}`);
});

function ps(script) {
  return execFileSync("powershell", ["-NoProfile", "-Command", script], {
    encoding: "utf8",
    timeout: 30000,
  });
}
async function waitFor(pred, timeoutMs, label) {
  const t0 = Date.now();
  while (Date.now() - t0 < timeoutMs) {
    if (pred()) return true;
    await sleep(250);
  }
  console.log(`TIMEOUT waiting for ${label}`);
  return false;
}
function descendantsOf(rootPid) {
  const out = ps(
    `Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,Name | ConvertTo-Json -Compress`,
  );
  const list = JSON.parse(out.trim());
  const byParent = new Map();
  for (const p of list) {
    const arr = byParent.get(p.ParentProcessId) ?? [];
    arr.push(p);
    byParent.set(p.ParentProcessId, arr);
  }
  const found = [];
  const queue = [rootPid];
  while (queue.length) {
    const cur = queue.shift();
    for (const kid of byParent.get(cur) ?? []) {
      found.push(kid);
      queue.push(kid.ProcessId);
    }
  }
  return found;
}
function privateMiB(pid) {
  const out = ps(`(Get-Process -Id ${pid} -ErrorAction Stop).PrivateMemorySize64`);
  return Number(out.trim().split(/\r?\n/).filter(Boolean).pop()) / (1024 * 1024);
}
function screenshot(hwnd, pngPath) {
  const out = ps(`
    Add-Type -AssemblyName System.Drawing
    Add-Type -Namespace cap -Name U32 -MemberDefinition '[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r); [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }'
    $r = New-Object cap.U32+RECT
    [cap.U32]::GetWindowRect([IntPtr]${hwnd}, [ref]$r) | Out-Null
    $w = $r.Right - $r.Left; $h = $r.Bottom - $r.Top
    $bmp = New-Object System.Drawing.Bitmap($w, $h)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($r.Left, $r.Top, 0, 0, $bmp.Size)
    $bmp.Save('${pngPath.replaceAll("\\", "/")}')
    $g.Dispose(); $bmp.Dispose()
    Write-Output "$($r.Left),$($r.Top),$w,$h"`);
  return out.trim().split(/\r?\n/).filter(Boolean).pop();
}
function postClickCenter(hwnd) {
  ps(`
    Add-Type -Namespace clk -Name U32 -MemberDefinition '[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r); [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l); [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }'
    $r = New-Object clk.U32+RECT
    [clk.U32]::GetWindowRect([IntPtr]${hwnd}, [ref]$r) | Out-Null
    $cx = [int](($r.Right - $r.Left) / 2); $cy = [int](($r.Bottom - $r.Top) / 2)
    $lp = [IntPtr](($cy -shl 16) -bor $cx)
    [clk.U32]::PostMessage([IntPtr]${hwnd}, 0x0201, [IntPtr]1, $lp) | Out-Null
    [clk.U32]::PostMessage([IntPtr]${hwnd}, 0x0202, [IntPtr]::Zero, $lp) | Out-Null
    Write-Output "clicked $cx,$cy"`);
}
function postForeignActivate(hwnd) {
  ps(`
    Add-Type -Namespace act -Name U32 -MemberDefinition '[DllImport("user32.dll")] public static extern IntPtr FindWindow(string cls, string win); [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);'
    $other = [act.U32]::FindWindow('Shell_TrayWnd', $null)
    [act.U32]::PostMessage([IntPtr]${hwnd}, 0x0006, [IntPtr]::Zero, $other) | Out-Null
    Write-Output "activated other=$other"`);
}
function postClose(hwnd) {
  ps(`
    Add-Type -Namespace cls -Name U32 -MemberDefinition '[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);'
    [cls.U32]::PostMessage([IntPtr]${hwnd}, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null`);
}

try {
  const readyOk = await waitFor(
    () => shellOut.includes("NOTCH_NATIVE_READY"),
    15000,
    "NOTCH_NATIVE_READY",
  );
  check("native ready logged", readyOk);
  const readyMsMatch = shellOut.match(/NOTCH_NATIVE_READY ms=(\d+)/);
  const readyMs = readyMsMatch ? Number(readyMsMatch[1]) : -1;
  console.log(`NATIVE_READY_MS ${readyMs}`);
  check("native ready under 500ms", readyMs >= 0 && readyMs < 500, `ms=${readyMs}`);
  const hwndMatch = shellOut.match(/WINDOW_READY hwnd=(\d+)/);
  const hwnd = hwndMatch ? Number(hwndMatch[1]) : 0;
  check("window hwnd captured", hwnd > 0, `hwnd=${hwnd}`);
  if (!readyOk || hwnd === 0) throw new Error("native host did not come up");

  await sleep(2500);
  check("no expand while idle", !shellOut.includes("NOTCH_EXPANDED"));
  check(
    "no lazy webview init while idle",
    !shellOut.includes("NOTCH_WEBVIEW_LAZY_INIT") && !shellOut.includes("WEBVIEW_SETTINGS"),
  );
  check(
    "no renderer fallback to webview-only path",
    !shellOut.includes("NATIVE_RENDERER_FALLBACK"),
  );

  const idleKids = descendantsOf(shell.pid);
  const idleWebview = idleKids.filter((p) => p.Name === "msedgewebview2.exe");
  console.log(`IDLE_TREE shellPid=${shell.pid} descendants=${JSON.stringify(idleKids)}`);
  check("zero webview2 processes at idle", idleWebview.length === 0, `count=${idleWebview.length}`);
  check("zero child processes at idle", idleKids.length === 0, `count=${idleKids.length}`);

  const memSamples = [];
  for (let i = 0; i < 3; i++) {
    memSamples.push(privateMiB(shell.pid));
    await sleep(400);
  }
  const memMedian = memSamples.sort((a, b) => a - b)[1];
  console.log(
    `IDLE_PRIVATE_MIB median=${memMedian.toFixed(2)} samples=${memSamples.map((v) => v.toFixed(2)).join(",")}`,
  );
  check("idle private memory under 64 MiB", memMedian < 64, `median=${memMedian.toFixed(2)} MiB`);

  const capRect = screenshot(hwnd, collapsedPng);
  console.log(`COLLAPSED_PNG ${collapsedPng} rect=${capRect}`);
  check("collapsed screenshot captured", existsSync(collapsedPng));

  postClickCenter(hwnd);
  const lazyOk = await waitFor(
    () => shellOut.includes("NOTCH_WEBVIEW_LAZY_INIT"),
    25000,
    "NOTCH_WEBVIEW_LAZY_INIT",
  );
  check("lazy webview initialized on click", lazyOk);
  check("expand logged", shellOut.includes("NOTCH_EXPANDED mode=lazy"));
  const initMsMatch = shellOut.match(/NOTCH_WEBVIEW_LAZY_INIT ms=(\d+)/);
  console.log(`LAZY_INIT_MS ${initMsMatch ? initMsMatch[1] : -1}`);

  await sleep(1500);
  const expKids = descendantsOf(shell.pid);
  const expWebview = expKids.filter((p) => p.Name === "msedgewebview2.exe");
  console.log(`EXPANDED_TREE descendants=${expKids.length} webview2=${expWebview.length}`);
  check(
    "webview2 processes exist while expanded",
    expWebview.length >= 1,
    `count=${expWebview.length}`,
  );

  const expRect = screenshot(hwnd, expandedPng);
  console.log(`EXPANDED_PNG ${expandedPng} rect=${expRect}`);
  check("expanded screenshot captured", existsSync(expandedPng));

  postForeignActivate(hwnd);
  const collapsedOk = await waitFor(
    () => shellOut.includes("NOTCH_COLLAPSED"),
    15000,
    "NOTCH_COLLAPSED",
  );
  check("collapsed on foreign activate", collapsedOk);

  const destroyOk = await waitFor(
    () => shellOut.includes("NOTCH_WEBVIEW_IDLE_DESTROYED"),
    20000,
    "NOTCH_WEBVIEW_IDLE_DESTROYED",
  );
  check("lazy webview destroyed after idle", destroyOk);
  await sleep(1000);
  const afterKids = descendantsOf(shell.pid);
  const afterWebview = afterKids.filter((p) => p.Name === "msedgewebview2.exe");
  console.log(`AFTER_IDLE_TREE descendants=${JSON.stringify(afterKids)}`);
  check(
    "zero webview2 processes after idle destroy",
    afterWebview.length === 0,
    `count=${afterWebview.length}`,
  );
  check("native host still alive after destroy", shell.exitCode === null);

  postClose(hwnd);
  const exited = await Promise.race([shellExit.then(() => true), sleep(10000).then(() => false)]);
  check("shell exited on WM_CLOSE", exited);
  check("EXIT_CLEAN logged", shellOut.includes("EXIT_CLEAN"));
} catch (e) {
  console.log(`SMOKE_NATIVE_ERROR ${e instanceof Error ? e.message : String(e)}`);
  failures++;
} finally {
  if (shell.exitCode === null) {
    shell.kill("SIGKILL");
  }
  if (daemon.exitCode === null) {
    daemon.kill("SIGTERM");
    await sleep(600);
  }
  if (daemon.exitCode === null) {
    daemon.kill("SIGKILL");
  }
  console.log("--- shell stdout tail ---");
  console.log(shellOut.split(/\r?\n/).slice(-30).join("\n"));
}

console.log(`SMOKE_NATIVE_NOTCH failures=${failures}`);
process.exit(failures > 0 ? 1 : 0);
