import { spawn, spawnSync, execFileSync } from "node:child_process";
import { mkdtempSync, existsSync, readFileSync } from "node:fs";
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
const pipeName = "agent-work-receipt-rust-spike-notchpolishsmoke";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const glass = process.env.AWR_SHELL_NOTCH_GLASS === "1";
const solid = process.env.AWR_SHELL_NOTCH_SOLID === "1";
const padX = solid ? 0 : 56;
const padHCollapsed = solid ? 0 : 26;
const padHExpanded = solid ? 0 : 56;

ensureWebView2Loader(shellExe);

const tmp = mkdtempSync(path.join(tmpdir(), "awr-notch-smoke-"));
const seedEvents = writeOpenCodeSeedFile(path.join(tmp, "opencode-seed.json"));
const journalPath = path.join(tmp, "journal.sqlite");
const shellLog = path.join(tmp, "shell.log");
const daemonEnv = {
  ...process.env,
  AWR_RUST_JOURNAL: journalPath,
  AWR_RUST_JOURNAL_BACKEND: "sqlite",
  AWR_RUST_PIPE_NAME: pipeName,
};
console.log(
  `tmp=${tmp}\nshell=${shellExe}\ndaemon=${daemonExe}\nshellLog=${shellLog}\nmode=${solid ? "forced-solid" : glass ? "dwm-acrylic" : "transparent"}`,
);
const app = spawnSync(daemonExe, ["--append", seedEvents], { env: daemonEnv, encoding: "utf8" });
console.log(`append: ${app.stdout.trim()} exit=${app.status}`);
if (app.status !== 0) {
  console.error("SMOKE_FAILED seed append failed");
  process.exit(1);
}

const daemon = spawn(daemonExe, [], { env: daemonEnv, stdio: ["ignore", "pipe", "pipe"] });
const daemonExit = new Promise((res) => daemon.once("exit", (c, s) => res({ c, s })));
daemon.stdout?.on("data", (c) => process.stdout.write(`[daemon] ${c}`));
daemon.stderr?.on("data", (c) => process.stderr.write(`[daemon-err] ${c}`));

const shell = spawn(shellExe, [], {
  env: {
    ...process.env,
    AWR_RUST_PIPE_NAME: pipeName,
    AWR_SHELL_NOTCH_SMOKE: "1",
    AWR_SHELL_PROBE_DACL: "1",
    AWR_SHELL_TEST: "1",
    AWR_SHELL_LOG: shellLog,
  },
  stdio: ["ignore", "pipe", "pipe"],
});
const shellExit = new Promise((res) => shell.once("exit", (c, s) => res({ c, s })));
let shellOut = "";
let shellErr = "";
shell.stdout?.on("data", (c) => {
  shellOut += c.toString();
  process.stdout.write(`[shell] ${c}`);
});
shell.stderr?.on("data", (c) => {
  shellErr += c.toString();
  process.stderr.write(`[shell-err] ${c}`);
});

let failures = 0;
const check = (label, cond, detail = "") => {
  console.log(`${cond ? "PASS" : "FAIL"} ${label}${detail ? " " + detail : ""}`);
  if (!cond) failures++;
};
async function waitFor(pred, timeoutMs) {
  const t0 = Date.now();
  while (Date.now() - t0 < timeoutMs) {
    if (pred()) return true;
    await sleep(250);
  }
  return false;
}
function ps(script) {
  return execFileSync("powershell", ["-NoProfile", "-Command", script], {
    encoding: "utf8",
    timeout: 30000,
  });
}
function lines(text) {
  return text.split(/\r?\n/).filter(Boolean);
}
function findLine(prefix) {
  return lines(shellOut).find((l) => l.startsWith(prefix)) ?? "";
}
function parseRect(label) {
  const line = findLine(`NOTCH_SMOKE_RECT_${label} `);
  const m = line.match(/x=(-?\d+) y=(-?\d+) w=(\d+) h=(\d+)/);
  return m ? { raw: line, x: +m[1], y: +m[2], w: +m[3], h: +m[4] } : null;
}
function workArea() {
  const out = ps(`
    Add-Type -Namespace wa -Name U32 -MemberDefinition '[DllImport("user32.dll")] public static extern bool SystemParametersInfo(uint action, uint param, out RECT rect, uint flags); [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }';
    $r = New-Object wa.U32+RECT; [wa.U32]::SystemParametersInfo(0x30, 0, [ref]$r, 0) | Out-Null;
    Write-Output ($r.Left.ToString()+","+$r.Top.ToString()+","+$r.Right.ToString()+","+$r.Bottom.ToString())`);
  const [l, t, r, b] = out.trim().split("\n").pop().split(",").map(Number);
  return { left: l, top: t, right: r, bottom: b, width: r - l };
}
function windowRect(pid, hwndFromLog) {
  const out = ps(`
    Add-Type -Namespace wn -Name U32 -MemberDefinition '[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r); [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left; public int Top; public int Right; public int Bottom; }';
    $r = New-Object wn.U32+RECT; [wn.U32]::GetWindowRect([IntPtr]${hwndFromLog}, [ref]$r) | Out-Null;
    Write-Output ($r.Left.ToString()+","+$r.Top.ToString()+","+$r.Right.ToString()+","+$r.Bottom.ToString())`);
  const [l, t, r, b] = out.trim().split("\n").pop().split(",").map(Number);
  return { left: l, top: t, right: r, bottom: b, width: r - l, height: b - t };
}

let exitCode = 0;
try {
  if (shell.pid === undefined || daemon.pid === undefined) throw new Error("spawn failed");
  console.log(`shellPid=${shell.pid} daemonPid=${daemon.pid}`);
  const wa = workArea();
  console.log(`WORKAREA left=${wa.left} top=${wa.top} right=${wa.right} bottom=${wa.bottom}`);

  const gotAll = await waitFor(() => shellOut.includes("NOTCH_SMOKE_RECT_PEEK_END"), 90000);
  check("native smoke timeline completed (COLLAPSED + PEEK_END rect seen)", gotAll);
  await waitFor(() => shellOut.includes("NOTCH_SMOKE_STYLE"), 5000);

  const dpiMatch = shellOut.match(/NOTCH_DPI dpi=(\d+) scale=([\d.]+)/);
  check("DPI line present", !!dpiMatch, dpiMatch?.[0] ?? "");
  const scale = dpiMatch ? parseFloat(dpiMatch[2]) : 1;
  const expW = (n) => Math.round(n * scale);
  const center = (w) => wa.left + Math.floor((wa.width - w) / 2);

  const rectInitial = parseRect("INITIAL");
  const rectExpanded = parseRect("EXPANDED");
  const rectMax = parseRect("METRICS_MAX");
  const rectMin = parseRect("METRICS_MIN");
  const rectCollapsed = parseRect("COLLAPSED");
  const rectPeek = parseRect("PEEK");
  const rectPeekEnd = parseRect("PEEK_END");
  for (const [name, r] of [
    ["INITIAL", rectInitial],
    ["EXPANDED", rectExpanded],
    ["METRICS_MAX", rectMax],
    ["METRICS_MIN", rectMin],
    ["COLLAPSED", rectCollapsed],
    ["PEEK", rectPeek],
    ["PEEK_END", rectPeekEnd],
  ]) {
    console.log(`RECT_${name} ${r?.raw ?? "(missing)"}`);
  }
  const initialMetrics = lines(shellOut).filter((l) => l.startsWith("NOTCH_METRICS "));
  const initCw = Number(
    initialMetrics[initialMetrics.length - 1]?.match(/ cw=(\d+(?:\.\d+)?)/)?.[1] ?? 340,
  );
  check(
    "INITIAL collapsed height 38+pad",
    !!rectInitial &&
      rectInitial.h === expW(38 + padHCollapsed) &&
      rectInitial.y === wa.top &&
      rectInitial.w >= expW(170 + padX) &&
      rectInitial.w <= expW(560 + padX),
  );
  const expandedIdx = shellOut.indexOf("NOTCH_SMOKE_RECT_EXPANDED");
  const metricsBeforeExpand = lines(
    expandedIdx < 0 ? shellOut : shellOut.slice(0, expandedIdx),
  ).filter((l) => l.startsWith("NOTCH_METRICS recv_w="));
  const pageWidth = Number(
    metricsBeforeExpand[metricsBeforeExpand.length - 1]?.match(/ width=(\d+(?:\.\d+)?)/)?.[1] ??
      540,
  );
  const pageHeight = Number(
    metricsBeforeExpand[metricsBeforeExpand.length - 1]?.match(/ height=(\d+(?:\.\d+)?)/)?.[1] ??
      300,
  );
  console.log(
    `PAGE_METRICS ${pageWidth}x${pageHeight} cw=${initCw} (from ${metricsBeforeExpand.length} pre-expand metrics lines)`,
  );
  check(
    `EXPANDED exact ${pageWidth}+pad x ${pageHeight}+pad`,
    !!rectExpanded &&
      rectExpanded.w === expW(pageWidth + padX) &&
      rectExpanded.h === expW(pageHeight + padHExpanded) &&
      rectExpanded.x === center(rectExpanded.w) &&
      rectExpanded.y === wa.top,
  );
  check(
    "METRICS_MAX clamped to 680x480 (+pad)",
    !!rectMax &&
      rectMax.w === expW(680 + padX) &&
      rectMax.h === expW(480 + padHExpanded) &&
      rectMax.x === center(rectMax.w),
  );
  check(
    "METRICS_MIN clamped to 380x140 (+pad)",
    !!rectMin &&
      rectMin.w === expW(380 + padX) &&
      rectMin.h === expW(140 + padHExpanded) &&
      rectMin.x === center(rectMin.w),
  );
  check(
    "COLLAPSED height 38+pad",
    !!rectCollapsed &&
      rectCollapsed.h === expW(38 + padHCollapsed) &&
      rectCollapsed.x === center(rectCollapsed.w),
  );
  const padHPeek = solid ? 0 : 36;
  check(
    "PEEK popup expanded height 64..116+pad",
    !!rectPeek &&
      rectPeek.h >= expW(64 + padHPeek) &&
      rectPeek.h <= expW(116 + padHPeek) &&
      rectPeek.w >= expW(456 + padX) &&
      rectPeek.x === center(rectPeek.w),
  );
  check(
    "PEEK_END retracted to collapsed height 38+pad",
    !!rectPeekEnd &&
      rectPeekEnd.h === expW(38 + padHCollapsed) &&
      rectPeekEnd.x === center(rectPeekEnd.w),
  );

  const metricLines = lines(shellOut).filter((l) => l.startsWith("NOTCH_METRICS recv_w="));
  for (const l of metricLines) console.log(`METRICS_LINE ${l}`);
  check(
    "metrics max clamp logged 9999 -> 680x480",
    metricLines.some((l) => l.includes("recv_w=9999 recv_h=9999 width=680 height=480")),
  );
  check(
    "metrics min clamp logged 100 -> 380x140",
    metricLines.some((l) => l.includes("recv_w=100 recv_h=10 width=380 height=140")),
  );

  const animLines = lines(shellOut).filter((l) => l.startsWith("NOTCH_ANIM "));
  for (const l of animLines) console.log(`ANIM_LINE ${l}`);
  check(
    "expand anim compositor-spring",
    animLines.some((l) => l.includes("mode=compositor-spring") && l.includes("expanded=true")),
  );
  check(
    "collapse anim compositor-spring",
    animLines.some((l) => l.includes("mode=compositor-spring") && l.includes("expanded=false")),
  );
  check(
    "collapse settle logged",
    lines(shellOut).some((l) => l.startsWith("NOTCH_ANIM_DONE")),
  );
  check(
    "animation from/to sizes logged",
    animLines.every((l) => /from_h=\d+ to_h=\d+ from_w=\d+ to_w=\d+/.test(l)),
  );

  const glassLine = findLine("NOTCH_GLASS ");
  console.log(`GLASS_LINE ${glassLine}`);
  check(
    "NOTCH_GLASS logged",
    /^NOTCH_GLASS rung=\S+ hresult=0x[0-9A-F]{8} forced_solid=[01]$/.test(glassLine),
    glassLine,
  );
  const daclLine = findLine("PIPE_DACL_PROBE ");
  console.log(`DACL_LINE ${daclLine || "<none>"}`);
  check("PIPE_DACL_PROBE logged", daclLine.startsWith("PIPE_DACL_PROBE sddl="), daclLine);
  if (solid) {
    check(
      "forced-solid uses page rung",
      glassLine.includes("rung=page") && glassLine.includes("forced_solid=1"),
    );
    check(
      "opaque background color forced",
      findLine("WEBVIEW_BG_SOLID_FORCED").includes("color=10,10,13"),
    );
  } else if (glass) {
    check("transparent background applied", shellOut.includes("WEBVIEW_BG_TRANSPARENT"));
    check(
      "DWM acrylic rung selected",
      glassLine.includes("rung=dwm-acrylic") && glassLine.includes("hresult=0x00000000"),
    );
  } else {
    check("transparent background applied", shellOut.includes("WEBVIEW_BG_TRANSPARENT"));
    check(
      "transparent DWM rung selected",
      glassLine.includes("rung=transparent") && glassLine.includes("hresult=0x00000000"),
    );
  }

  const titleLine = findLine("WEBVIEW_TITLE ");
  console.log(`TITLE_LINE ${titleLine}`);

  const lineLine = findLine("NOTCH_LINE ");
  if (lineLine) console.log(`NOTCH_LINE_VERBATIM ${lineLine}`);
  const detailLine = findLine("NOTCH_DETAIL ");
  if (detailLine) console.log(`NOTCH_DETAIL_VERBATIM ${detailLine.slice(0, 400)}`);
  else
    console.log(
      "NOTE no NOTCH_DETAIL (page does not emit detail without a real click; native expand asserted instead)",
    );
  const styleLine = findLine("NOTCH_SMOKE_STYLE ");
  if (styleLine) console.log(`STYLE_LINE ${styleLine}`);

  const hwndMatch = shellOut.match(/WINDOW_READY hwnd=(\d+)/);
  const hwnd = hwndMatch ? Number(hwndMatch[1]) : 0;
  check("WINDOW_READY hwnd logged", hwnd !== 0, hwndMatch?.[0] ?? "");
  if (hwnd) {
    const styleOut = ps(`
      Add-Type -Namespace ws -Name U32 -MemberDefinition '[DllImport("user32.dll")] public static extern int GetWindowLongW(IntPtr h, int idx);';
      $style = [ws.U32]::GetWindowLongW([IntPtr]${hwnd}, -16);
      $ex = [ws.U32]::GetWindowLongW([IntPtr]${hwnd}, -20);
      Write-Output ("STYLE=" + ('0x{0:X8}' -f $style));
      Write-Output ("EXSTYLE=" + ('0x{0:X8}' -f $ex))`);
    console.log(styleOut.trim());
    const styleVal = parseInt(styleOut.match(/STYLE=0x([0-9A-F]+)/)?.[1] ?? "0", 16);
    const exVal = parseInt(styleOut.match(/EXSTYLE=0x([0-9A-F]+)/)?.[1] ?? "0", 16);
    check("WS_POPUP bit set (0x80000000)", (styleVal & 0x80000000) !== 0);
    check("WS_EX_TOPMOST set (0x8)", (exVal & 0x8) !== 0);
    check("WS_EX_TOOLWINDOW set (0x80)", (exVal & 0x80) !== 0);
    let external = windowRect(shell.pid, hwnd);
    for (let i = 0; i < 24 && !(external.height === expW(38 + padHCollapsed)); i++) {
      await sleep(250);
      external = windowRect(shell.pid, hwnd);
    }
    console.log(`external final rect: ${JSON.stringify(external)}`);
    check(
      "external final rect matches collapsed height 38+pad",
      external.height === expW(38 + padHCollapsed) && external.top === wa.top,
    );
  }

  check(
    "stdout stream captured [shell] lines",
    shellOut.includes("SHELL_START pid=") &&
      shellOut.includes("NOTCH_RECT ") &&
      shellOut.includes("NOTCH_SMOKE_RECT_INITIAL"),
  );
  check("stdout reports no console window", shellOut.includes("console_hwnd=0"));
  check("stderr empty", shellErr.trim() === "");

  const closeScript = `
    Add-Type -Namespace wnc -Name U32 -MemberDefinition '[DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint msg, IntPtr w, IntPtr l);';
    [wnc.U32]::PostMessageW([IntPtr]${hwnd}, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null;
    Write-Output "CLOSE_SENT"`;
  console.log(ps(closeScript));
  const exitInfo = await Promise.race([shellExit, sleep(15000).then(() => null)]);
  check("shell exited cleanly code 0", exitInfo?.c === 0, JSON.stringify(exitInfo));
  check("EXIT_CLEAN printed", shellOut.includes("EXIT_CLEAN code=0"));
  await sleep(500);

  check("AWR_SHELL_LOG file exists", existsSync(shellLog));
  if (existsSync(shellLog)) {
    const fileText = readFileSync(shellLog, "utf8");
    check(
      "log file has NOTCH_RECT + NOTCH_SMOKE_RECT_* + EXIT_CLEAN",
      [
        "NOTCH_RECT ",
        "NOTCH_SMOKE_RECT_INITIAL",
        "NOTCH_SMOKE_RECT_COLLAPSED",
        "EXIT_CLEAN code=0",
      ].every((s) => fileText.includes(s)),
    );
    check(
      "log file has same SHELL_START line as stdout",
      fileText.split(/\r?\n/).find((l) => l.startsWith("SHELL_START ")) ===
        findLine("SHELL_START "),
    );
  }

  await sleep(1000);
  const existsPid = (pid) => {
    try {
      ps(`Get-Process -Id ${pid} -ErrorAction Stop | Out-Null`);
      return true;
    } catch {
      return false;
    }
  };
  const treeOut = ps(
    "Get-CimInstance Win32_Process | ForEach-Object { Write-Output ($_.ProcessId.ToString()+','+$_.ParentProcessId.ToString()) }",
  );
  const children = new Map();
  for (const l of treeOut.split(/\r?\n/)) {
    const [a, b] = l.trim().split(",").map(Number);
    if (!Number.isFinite(a)) continue;
    if (!children.has(b)) children.set(b, []);
    children.get(b).push(a);
  }
  const members = [];
  const seen = new Set();
  const q = [shell.pid];
  while (q.length) {
    const pid = q.shift();
    if (seen.has(pid)) continue;
    seen.add(pid);
    members.push(pid);
    for (const c of children.get(pid) ?? []) q.push(c);
  }
  const survivors = members.filter((p) => p !== shell.pid && existsPid(p));
  console.log(`orphan survivors: ${JSON.stringify(survivors)}`);
  check("no orphan children after exit", survivors.length === 0);

  console.log(`SMOKE_NOTCH mode=${solid ? "solid" : "transparent"} failures=${failures}`);
  if (failures > 0) exitCode = 1;
} catch (e) {
  exitCode = 1;
  console.error(`SMOKE_NOTCH_FAILED ${e instanceof Error ? e.message : String(e)}`);
} finally {
  for (const child of [shell, daemon]) {
    if (child.pid !== undefined && child.exitCode === null) {
      try {
        execFileSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], { timeout: 15000 });
      } catch {
        try {
          child.kill("SIGKILL");
        } catch {}
      }
    }
  }
  await sleep(800);
  console.log(
    `shellExited=${shell.exitCode !== null} daemonExited=${daemon.exitCode !== null} tmp=${tmp}`,
  );
  process.exit(exitCode);
}
