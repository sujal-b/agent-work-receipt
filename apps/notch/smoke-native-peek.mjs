import { spawn, execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, writeFileSync, appendFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { makeSpoolEntry } from "./opencode-fixture.mjs";
import { ensureWebView2Loader } from "./webview2-loader.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const shellExe = path.resolve(process.argv[2] ?? path.join(here, "target/release/awr-notch.exe"));
ensureWebView2Loader(shellExe);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const tmp = mkdtempSync(path.join(tmpdir(), "awr-peek-smoke-"));
const userHome = path.join(tmp, "home");
const localApp = path.join(tmp, "localapp");
const spoolDir = path.join(localApp, "AgentWorkReceipt");
const alphaRepo = path.join(userHome, "repos", "peek-repo");
mkdirSync(spoolDir, { recursive: true });
mkdirSync(alphaRepo, { recursive: true });
const spoolPath = path.join(spoolDir, "opencode-spool.jsonl");
const now = Date.now();
writeFileSync(
  spoolPath,
  [
    JSON.stringify({ v: 1, boot: 111, seq: 1, at: now - 120000, type: "boot" }),
    makeSpoolEntry(2, "created", "ses_peek_1", "peek-repo", alphaRepo, now - 110000),
    makeSpoolEntry(3, "prompt", "ses_peek_1", "peek-repo", alphaRepo, now - 90000, {
      text: "peek smoke",
    }),
  ].join("\n") + "\n",
);

const pipeName = `awr-peek-${process.pid}`;
const env = {
  SystemRoot: process.env.SystemRoot,
  WINDIR: process.env.WINDIR,
  COMSPEC: process.env.COMSPEC,
  PATH: process.env.PATH,
  TEMP: tmp,
  TMP: tmp,
  USERPROFILE: userHome,
  HOME: userHome,
  LOCALAPPDATA: localApp,
  APPDATA: path.join(tmp, "appdata"),
  AWR_RUST_PIPE_NAME: pipeName,
  AWR_OPENCODE_SPOOL: spoolPath,
  AWR_SHELL_LOG: path.join(tmp, "shell.log"),
};
console.log(`tmp=${tmp}\nshell=${shellExe}`);
const shell = spawn(shellExe, [], { env, stdio: ["ignore", "pipe", "pipe"] });
const shellExit = new Promise((res) => shell.once("exit", (c, s) => res({ c, s })));
let shellOut = "";
shell.stdout?.on("data", (c) => {
  shellOut += c.toString();
});
shell.stderr?.on("data", (c) => {
  shellOut += c.toString();
});

let failures = 0;
const check = (label, cond, detail = "") => {
  console.log(`${cond ? "PASS" : "FAIL"} ${label}${detail ? " " + detail : ""}`);
  if (!cond) failures++;
};
async function waitFor(pred, timeoutMs, label) {
  const t0 = Date.now();
  while (Date.now() - t0 < timeoutMs) {
    if (pred()) return true;
    await sleep(250);
  }
  console.log(`TIMEOUT ${label}`);
  return false;
}
function ps(script) {
  return execFileSync("powershell", ["-NoProfile", "-Command", script], {
    encoding: "utf8",
    timeout: 30000,
  });
}
function screenshot(hwnd, pngPath) {
  const out = ps(`
    Add-Type -AssemblyName System.Drawing
    Add-Type -Namespace cap4 -Name U32 -MemberDefinition '[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r); [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }'
    $r = New-Object cap4.U32+RECT
    [cap4.U32]::GetWindowRect([IntPtr]${hwnd}, [ref]$r) | Out-Null
    $w = $r.Right - $r.Left; $h = $r.Bottom - $r.Top
    $bmp = New-Object System.Drawing.Bitmap($w, $h)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($r.Left, $r.Top, 0, 0, $bmp.Size)
    $bmp.Save('${pngPath.replaceAll("\\", "/")}')
    $g.Dispose(); $bmp.Dispose()
    Write-Output "$($r.Left),$($r.Top),$w,$h"`);
  return out.trim().split(/\r?\n/).filter(Boolean).pop();
}

try {
  check(
    "native ready",
    await waitFor(() => shellOut.includes("NOTCH_NATIVE_READY"), 15000, "ready"),
  );
  check(
    "daemon auto-spawned",
    await waitFor(() => shellOut.includes("AUTO_DAEMON_SPAWNED"), 15000, "autodaemon"),
  );
  const hwnd = Number(shellOut.match(/WINDOW_READY hwnd=(\d+)/)?.[1] ?? 0);
  check("hwnd captured", hwnd > 0, `hwnd=${hwnd}`);
  await sleep(4500);
  check("no peek before transition", !shellOut.includes("NOTCH_PEEK active=true"));
  appendFileSync(
    spoolPath,
    makeSpoolEntry(4, "waiting", "ses_peek_1", "peek-repo", alphaRepo, Date.now(), {
      action: "edit src/peek.ts",
    }) + "\n",
  );
  check(
    "peek triggered on waiting transition",
    await waitFor(() => shellOut.includes("NOTCH_PEEK active=true"), 25000, "peek"),
  );
  await sleep(2600);
  const peekPng = path.join(tmp, "native-peek.png");
  const rect = screenshot(hwnd, peekPng);
  console.log(`PEEK_PNG ${peekPng} rect=${rect}`);
  check("peek screenshot captured", existsSync(peekPng));
  const dims = (rect ?? "").split(",").map(Number);
  const dpiScale = Number(shellOut.match(/NOTCH_DPI dpi=(\d+)/)?.[1] ?? 96) / 96;
  check(
    "peek still expanded after later polls",
    dims.length === 4 &&
      dims[2] >= Math.round(440 * dpiScale) &&
      dims[3] >= Math.round(68 * dpiScale) &&
      dims[3] <= Math.round(90 * dpiScale),
    rect ?? "",
  );
  // Exact padding-free HWND bounds (456x74 logical): lamp sits near (22,23) and headline starts at x=38.
  const rx0 = Math.round(16 * dpiScale);
  const rx1 = Math.round(140 * dpiScale);
  const ry0 = Math.round(12 * dpiScale);
  const ry1 = Math.round(38 * dpiScale);
  const amberCount = Number(
    ps(`
    Add-Type -AssemblyName System.Drawing
    $bmp = [System.Drawing.Bitmap]::FromFile('${peekPng.replaceAll("\\", "/")}')
    $count = 0
    for ($x = ${rx0}; $x -le ${rx1}; $x += 2) {
      for ($y = ${ry0}; $y -le ${ry1}; $y += 2) {
        $px = $bmp.GetPixel($x, $y)
        if ($px.R -gt 180 -and $px.G -gt 100 -and $px.B -lt 140) { $count++ }
      }
    }
    $bmp.Dispose()
    Write-Output $count`)
      .trim()
      .split(/\r?\n/)
      .filter(Boolean)
      .pop(),
  );
  check("peek amber lamp/headline pixels rendered", amberCount >= 10, `amberSamples=${amberCount}`);
  check(
    "peek auto-dismissed on timeout",
    await waitFor(
      () => shellOut.includes("NOTCH_PEEK_DISMISSED reason=timeout"),
      15000,
      "peek dismiss",
    ),
  );
} catch (e) {
  console.log(`SMOKE_PEEK_ERROR ${e instanceof Error ? e.message : String(e)}`);
  failures++;
} finally {
  const hwndM = shellOut.match(/WINDOW_READY hwnd=(\d+)/);
  if (hwndM && shell.exitCode === null) {
    try {
      ps(
        `Add-Type -Namespace cls4 -Name U32 -MemberDefinition '[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);'; [cls4.U32]::PostMessage([IntPtr]${hwndM[1]}, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null`,
      );
    } catch {}
  }
  const exited = await Promise.race([shellExit.then(() => true), sleep(8000).then(() => false)]);
  console.log(`shellExited=${exited}`);
  if (!exited) failures++;
  if (shell.exitCode === null) shell.kill("SIGKILL");
  const dm = shellOut.match(/AUTO_DAEMON_SPAWNED pid=(\d+)/);
  if (dm) {
    await sleep(800);
    let alive = true;
    try {
      execFileSync(
        "powershell",
        ["-NoProfile", "-Command", `Get-Process -Id ${dm[1]} -ErrorAction Stop | Out-Null`],
        { stdio: "ignore" },
      );
    } catch {
      alive = false;
    }
    check("job object cleaned auto daemon", !alive, `pid=${dm[1]}`);
  }
  console.log("--- shell stdout tail ---");
  console.log(shellOut.split(/\r?\n/).slice(-12).join("\n"));
}
console.log(`SMOKE_NATIVE_PEEK failures=${failures}`);
process.exit(failures > 0 ? 1 : 0);
