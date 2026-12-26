import { spawn, execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, writeFileSync, appendFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { makeSpoolEntry } from "./opencode-fixture.mjs";
import { ensureWebView2Loader } from "./webview2-loader.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const shellExe = path.resolve(process.argv[2] ?? path.join(here, "target/release/awr-notch.exe"));
const daemonExe = path.resolve(
  process.argv[3] ?? path.join(here, "../daemon/target/release/awr-daemon.exe"),
);
const outDir = path.resolve(process.argv[4] ?? mkdtempSync(path.join(tmpdir(), "awr-macro-")));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
ensureWebView2Loader(shellExe);
mkdirSync(outDir, { recursive: true });

function fixtureLines(kind, cwd) {
  // Timestamps are relative to each state's own capture so later states do not
  // inherit stale fixtures from earlier ones.
  const now = Date.now();
  const tS = now - 120000,
    tM = now - 90000,
    tE = now - 60000;
  const old = Date.parse("2026-01-01T10:00:00.000Z"),
    old2 = Date.parse("2026-01-01T10:01:00.000Z");
  const labels = {
    quiet: { title: "legacy-cleanup", prompt: "Archive unused route helpers" },
    ready: { title: "config-parser", prompt: "Validate TOML override loader" },
    active: { title: "auth-refresh", prompt: "Update token refresh error handling" },
    waiting: { title: "auth-refresh", prompt: "Update token refresh error handling" },
    "waiting-form": { title: "db-migrations", prompt: "Add index migration for sessions" },
    "finished-live": { title: "vitest-suite", prompt: "Run auth unit tests after refactor" },
    "finished-pass": { title: "vitest-suite", prompt: "Run auth unit tests after refactor" },
    "active-fail": { title: "api-tests", prompt: "Verify session pagination edge cases" },
    stale: { title: "checkout-flow", prompt: "Refactor cart discount rounding" },
  };
  const meta = labels[kind] || { title: kind, prompt: "Inspect workspace session" };
  const sid = `ses_demo_${kind}`;
  const title = meta.title;
  const boot = JSON.stringify({
    v: 1,
    boot: 111,
    seq: 1,
    at: kind === "quiet" ? old : tS,
    type: "boot",
  });
  const created = makeSpoolEntry(2, "created", sid, title, cwd, kind === "quiet" ? old : tS);
  const prompt = makeSpoolEntry(3, "prompt", sid, title, cwd, kind === "quiet" ? old : tS, {
    text: meta.prompt,
  });
  if (kind === "quiet")
    return [
      boot,
      created,
      prompt,
      makeSpoolEntry(4, "tool_after", sid, title, cwd, old2, {
        tool: "edit",
        status: "completed",
        filePath: "src/old.ts",
      }),
    ];
  if (kind === "active")
    return [
      boot,
      created,
      prompt,
      makeSpoolEntry(4, "tool_after", sid, title, cwd, tM, {
        tool: "edit",
        status: "completed",
        filePath: "src/live.ts",
      }),
    ];
  if (kind === "waiting")
    return [
      boot,
      created,
      prompt,
      makeSpoolEntry(4, "waiting", sid, title, cwd, tM, { action: "edit src/auth.ts" }),
    ];
  if (kind === "waiting-form")
    return [
      boot,
      created,
      prompt,
      makeSpoolEntry(4, "waiting", sid, title, cwd, tM, {
        waitingKind: "form",
        action: "Which migration strategy should I use?",
      }),
    ];
  if (kind === "ready")
    return [
      boot,
      created,
      prompt,
      makeSpoolEntry(4, "idle", sid, title, cwd, now - 5000, { outcome: "succeeded" }),
    ];
  if (kind === "finished-live")
    return [
      boot,
      created,
      prompt,
      makeSpoolEntry(4, "tool_after", sid, title, cwd, now - 20000, {
        tool: "bash",
        status: "completed",
        exit: 0,
        command: "vitest run",
        output: "Tests: 3 passed (3)",
      }),
      makeSpoolEntry(5, "idle", sid, title, cwd, now - 5000, { outcome: "succeeded" }),
    ];
  if (kind === "finished-pass")
    return [
      boot,
      created,
      prompt,
      makeSpoolEntry(4, "tool_after", sid, title, cwd, tM, {
        tool: "bash",
        status: "completed",
        exit: 0,
        command: "vitest run",
        output: "Tests: 3 passed (3)",
      }),
      makeSpoolEntry(5, "idle", sid, title, cwd, tE, { outcome: "succeeded" }),
    ];
  if (kind === "active-fail")
    return [
      boot,
      created,
      prompt,
      makeSpoolEntry(4, "tool_after", sid, title, cwd, tM, {
        tool: "bash",
        status: "error",
        exit: 1,
        command: "vitest run",
        output: "Tests: 1 failed, 7 passed (8)",
      }),
    ];
  if (kind === "stale")
    return [
      boot,
      created,
      prompt,
      makeSpoolEntry(4, "tool_after", sid, title, cwd, tM, {
        tool: "bash",
        status: "completed",
        exit: 0,
        command: "vitest run",
        output: "Tests: 3 passed (3)",
      }),
      makeSpoolEntry(5, "tool_after", sid, title, cwd, tE, {
        tool: "edit",
        status: "completed",
        filePath: "src/after-check.ts",
      }),
    ];
  return [];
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
    Add-Type -Namespace capM -Name U32 -MemberDefinition '[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r); [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }'
    $r = New-Object capM.U32+RECT
    [capM.U32]::GetWindowRect([IntPtr]${hwnd}, [ref]$r) | Out-Null
    $w = $r.Right - $r.Left; $h = $r.Bottom - $r.Top
    $bmp = New-Object System.Drawing.Bitmap($w, $h)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($r.Left, $r.Top, 0, 0, $bmp.Size)
    $bmp.Save('${pngPath.replaceAll("\\", "/")}')
    $g.Dispose(); $bmp.Dispose()
    Write-Output "$($r.Left),$($r.Top),$w,$h"`);
  return out.trim().split(/\r?\n/).filter(Boolean).pop();
}
function postTo(hwnd, msg, lParamExpr) {
  ps(`
    Add-Type -Namespace pmM -Name U32 -MemberDefinition '[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r); [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l); [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }'
    $r = New-Object pmM.U32+RECT
    [pmM.U32]::GetWindowRect([IntPtr]${hwnd}, [ref]$r) | Out-Null
    $cx = [int](($r.Right - $r.Left) / 2); $cy = [int](($r.Bottom - $r.Top) / 2)
    $lp = [IntPtr](($cy -shl 16) -bor $cx)
    [pmM.U32]::PostMessage([IntPtr]${hwnd}, ${msg}, [IntPtr]::Zero, $lp) | Out-Null`);
}
function postForeignActivate(hwnd) {
  ps(`
    Add-Type -Namespace faM -Name U32 -MemberDefinition '[DllImport("user32.dll")] public static extern IntPtr FindWindow(string cls, string win); [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);'
    $other = [faM.U32]::FindWindow('Shell_TrayWnd', $null)
    [faM.U32]::PostMessage([IntPtr]${hwnd}, 0x0006, [IntPtr]::Zero, $other) | Out-Null`);
}
function postClose(hwnd) {
  ps(`
    Add-Type -Namespace pcM -Name U32 -MemberDefinition '[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);'
    [pcM.U32]::PostMessage([IntPtr]${hwnd}, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null`);
}
async function waitFor(pred, timeoutMs, label) {
  const t0 = Date.now();
  while (Date.now() - t0 < timeoutMs) {
    if (pred()) return true;
    await sleep(250);
  }
  console.log(`TIMEOUT ${label}`);
  return false;
}

let failures = 0;
const check = (label, cond, detail = "") => {
  console.log(`${cond ? "PASS" : "FAIL"} ${label}${detail ? " " + detail : ""}`);
  if (!cond) failures++;
};

async function runState(spec) {
  const dir = path.join(outDir, spec.name);
  const home = path.join(dir, "home");
  const localApp = path.join(dir, "localapp");
  const repo = path.join(home, "repos", "opencode-workspace");
  const spoolDir = path.join(localApp, "AgentWorkReceipt");
  mkdirSync(spoolDir, { recursive: true });
  mkdirSync(repo, { recursive: true });
  const spoolPath = path.join(spoolDir, "opencode-spool.jsonl");
  if (spec.kind) writeFileSync(spoolPath, fixtureLines(spec.kind, repo).join("\n") + "\n");
  const pipeName = `awr-macro-${spec.name}-${process.pid}`;
  const baseEnv = {
    SystemRoot: process.env.SystemRoot,
    WINDIR: process.env.WINDIR,
    COMSPEC: process.env.COMSPEC,
    PATH: process.env.PATH,
    TEMP: dir,
    TMP: dir,
    USERPROFILE: home,
    HOME: home,
    LOCALAPPDATA: localApp,
    APPDATA: path.join(dir, "appdata"),
  };
  let daemon = null;
  if (!spec.offline) {
    const daemonEnv = {
      ...baseEnv,
      AWR_RUST_JOURNAL: path.join(dir, "journal.sqlite"),
      AWR_RUST_JOURNAL_BACKEND: "sqlite",
      AWR_RUST_PIPE_NAME: pipeName,
      AWR_RUST_AUTO_DISCOVER: "1",
      AWR_OPENCODE_SPOOL: spec.kind ? spoolPath : "off",
    };
    daemon = spawn(daemonExe, [], { env: daemonEnv, stdio: ["ignore", "pipe", "pipe"] });
    daemon.stdout?.on("data", () => {});
    daemon.stderr?.on("data", () => {});
    await sleep(900);
  }
  const shellEnv = {
    ...baseEnv,
    AWR_RUST_PIPE_NAME: pipeName,
    AWR_SHELL_LOG: path.join(dir, "shell.log"),
  };
  if (spec.offline) shellEnv.AWR_SHELL_NO_AUTO_DAEMON = "1";
  if (spec.solid) shellEnv.AWR_SHELL_NOTCH_SOLID = "1";
  const shell = spawn(shellExe, [], { env: shellEnv, stdio: ["ignore", "pipe", "pipe"] });
  const shellExit = new Promise((res) => shell.once("exit", (c, s) => res({ c, s })));
  let shellOut = "";
  shell.stdout?.on("data", (c) => {
    shellOut += c.toString();
  });
  shell.stderr?.on("data", (c) => {
    shellOut += c.toString();
  });
  const shot = (suffix) =>
    screenshot(
      Number(shellOut.match(/WINDOW_READY hwnd=(\d+)/)?.[1] ?? 0),
      path.join(dir, `${spec.name}-${suffix}.png`),
    );
  try {
    const ready = await waitFor(
      () => shellOut.includes("NOTCH_NATIVE_READY"),
      15000,
      `${spec.name} ready`,
    );
    check(`${spec.name} native ready`, ready);
    if (!ready) return;
    const hwnd = Number(shellOut.match(/WINDOW_READY hwnd=(\d+)/)?.[1] ?? 0);
    await sleep(spec.settleMs ?? 3200);
    if (spec.peekTransition) {
      const evType = spec.peekTransition === "finished" ? "idle" : "waiting";
      appendFileSync(
        spoolPath,
        makeSpoolEntry(
          9,
          evType,
          `ses_demo_${spec.kind}`,
          spec.kind,
          repo,
          Date.now(),
          evType === "waiting" ? { action: "edit src/auth.ts" } : { outcome: "succeeded" },
        ) + "\n",
      );
      const pk = await waitFor(
        () => shellOut.includes("NOTCH_PEEK active=true"),
        25000,
        `${spec.name} peek`,
      );
      check(`${spec.name} peek triggered`, pk);
      await sleep(1200);
      console.log(`SHOT ${spec.name}-peek ${shot("peek")}`);
      check(
        `${spec.name} peek dismissed`,
        await waitFor(
          () => shellOut.includes("NOTCH_PEEK_DISMISSED"),
          15000,
          `${spec.name} peek dismiss`,
        ),
        "",
      );
      await sleep(1200);
    }
    try {
      postForeignActivate(hwnd);
    } catch {}
    await sleep(600);
    let crect = shot("collapsed");
    console.log(`SHOT ${spec.name}-collapsed ${crect}`);
    const cdims = (crect ?? "").split(",").map(Number);
    if (!(cdims.length === 4 && cdims[2] <= 560 && cdims[3] <= 110)) {
      console.log(`INTERFERENCE_RETRY ${spec.name} rect=${crect}`);
      try {
        postForeignActivate(hwnd);
      } catch {}
      await sleep(1500);
      crect = shot("collapsed");
      console.log(`SHOT ${spec.name}-collapsed-retry ${crect}`);
    }
    if (spec.offline) {
      await sleep(3000);
      console.log(`SHOT ${spec.name}-collapsed-late ${shot("collapsed-late")}`);
    }
    if (spec.hover) {
      postTo(hwnd, "0x0200");
      await sleep(700);
      console.log(`SHOT ${spec.name}-hover ${shot("hover")}`);
    }
    if (!spec.skipExpand) {
      postTo(hwnd, "0x0201");
      postTo(hwnd, "0x0202");
      if (spec.midAnim) {
        await sleep(180);
        console.log(`SHOT ${spec.name}-midanim ${shot("midanim")}`);
      }
      const lz = await waitFor(
        () => shellOut.includes("NOTCH_WEBVIEW_LAZY_INIT"),
        25000,
        `${spec.name} lazy`,
      );
      check(`${spec.name} lazy expanded`, lz);
      await sleep(2200);
      console.log(`SHOT ${spec.name}-expanded ${shot("expanded")}`);
    }
  } catch (e) {
    console.log(`STATE_ERROR ${spec.name} ${e instanceof Error ? e.message : String(e)}`);
    failures++;
  } finally {
    const hwndM = shellOut.match(/WINDOW_READY hwnd=(\d+)/);
    if (hwndM && shell.exitCode === null) {
      try {
        postClose(Number(hwndM[1]));
      } catch {}
    }
    const exited = await Promise.race([shellExit.then(() => true), sleep(8000).then(() => false)]);
    if (!exited && shell.exitCode === null) shell.kill("SIGKILL");
    if (daemon && daemon.exitCode === null) {
      daemon.kill("SIGTERM");
      await sleep(400);
    }
    if (daemon && daemon.exitCode === null) daemon.kill("SIGKILL");
    writeFileSync(path.join(dir, "shell-stdout.txt"), shellOut);
  }
}

const states = [
  { name: "empty" },
  { name: "offline", offline: true },
  { name: "quiet", kind: "quiet" },
  { name: "ready", kind: "ready" },
  { name: "active", kind: "active", hover: true, midAnim: true },
  { name: "waiting", kind: "waiting", midAnim: true },
  { name: "waiting-form", kind: "waiting-form" },
  { name: "waiting-solid", kind: "waiting", solid: true, skipExpand: true },
  { name: "finished-live", kind: "finished-live" },
  { name: "finished-pass", kind: "finished-pass" },
  { name: "active-fail", kind: "active-fail" },
  { name: "stale", kind: "stale" },
  { name: "peek-finished", kind: "active", peekTransition: "finished", settleMs: 4500 },
];
for (const spec of states) {
  console.log(`STATE ${spec.name}`);
  await runState(spec);
}

function montage(pngFiles, sheetPath, cellW, cellH, cols) {
  const rows = Math.ceil(pngFiles.length / cols);
  const entries = pngFiles.map((f) => `'${f.replaceAll("\\", "/")}'`).join(",");
  ps(`
    Add-Type -AssemblyName System.Drawing
    $files = @(${entries})
    $sheet = New-Object System.Drawing.Bitmap($(${cols} * ${cellW}), $(${rows} * ${cellH}))
    $g = [System.Drawing.Graphics]::FromImage($sheet)
    $g.Clear([System.Drawing.Color]::FromArgb(32, 32, 36))
    $font = New-Object System.Drawing.Font("Arial", 13)
    $brush = [System.Drawing.Brushes]::White
    for ($i = 0; $i -lt $files.Count; $i++) {
      $col = $i % ${cols}; $row = [int][Math]::Floor($i / ${cols})
      $x = $col * ${cellW}; $y = $row * ${cellH}
      $g.DrawString([System.IO.Path]::GetFileName($files[$i]), $font, $brush, $x + 8, $y + 6)
      if (Test-Path $files[$i]) {
        $img = [System.Drawing.Image]::FromFile($files[$i])
        $scale = [Math]::Min((${cellW} - 16) / $img.Width, (${cellH} - 40) / $img.Height)
        $w = [int]($img.Width * $scale); $h = [int]($img.Height * $scale)
        $g.DrawImage($img, $x + 8, $y + 32, $w, $h)
        $img.Dispose()
      }
    }
    $g.Dispose()
    $sheet.Save('${sheetPath.replaceAll("\\", "/")}')
    $sheet.Dispose()
    Write-Output "sheet ${sheetPath}"`);
}

const allPng = [];
for (const s of states) {
  for (const suf of ["collapsed", "collapsed-late", "hover", "midanim", "expanded", "peek"]) {
    const p = path.join(outDir, s.name, `${s.name}-${suf}.png`);
    if (existsSync(p)) allPng.push(p);
  }
}
const collapsedSet = allPng.filter((p) => !p.includes("expanded"));
const expandedSet = allPng.filter((p) => p.includes("expanded"));
montage(collapsedSet, path.join(outDir, "sheet-collapsed.png"), 640, 200, 2);
montage(expandedSet, path.join(outDir, "sheet-expanded.png"), 660, 470, 2);
console.log(
  `MANIFEST collapsed=${collapsedSet.length} expanded=${expandedSet.length} outDir=${outDir}`,
);
console.log(`MACRO_VISUAL failures=${failures}`);
process.exit(failures > 0 ? 1 : 0);
