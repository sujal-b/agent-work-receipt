import { spawn, spawnSync, execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  existsSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  statSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const setupExe = path.join(here, "AgentWorkReceipt-Setup.exe");
const pipeName = "agent-work-receipt-installer-smoke";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const tmpRoot = realpathSync.native(mkdtempSync(path.join(tmpdir(), "awr-installer-smoke-")));
const installDir = path.join(tmpRoot, "install");
const fakeProfile = path.join(tmpRoot, "fake-profile");
const isolatedHome = path.join(tmpRoot, "home");
const isolatedLocalAppData = path.join(tmpRoot, "localappdata");
const isolatedXdgDataHome = path.join(tmpRoot, "xdg-data");
const isolatedOpenCodeDataDir = path.join(tmpRoot, "opencode-data");
const journalPath = path.join(tmpRoot, "journal.sqlite");
const spoolPath = path.join(tmpRoot, "opencode-spool.jsonl");
const shellExe = path.join(installDir, "awr-notch.exe");
const daemonExe = path.join(installDir, "awr-daemon.exe");
const uninstallExe = path.join(installDir, "uninstall.exe");
const helperExe = path.join(installDir, "install-opencode-plugin.cmd");
const installedPlugin = path.join(installDir, "plugins", "opencode", "awr-bridge.js");
const profileDir = path.join(installDir, "webview2-profile");
const defaultShellLog = path.join(tmpRoot, "shell-default.log");
const expandedShellLog = path.join(tmpRoot, "shell-expanded.log");
const uninstallShellLog = path.join(tmpRoot, "shell-uninstall.log");

const realDataDir = process.env.LOCALAPPDATA
  ? path.join(process.env.LOCALAPPDATA, "AgentWorkReceipt")
  : null;
const realPluginPath = process.env.USERPROFILE
  ? path.join(process.env.USERPROFILE, ".config", "opencode", "plugins", "awr-bridge.js")
  : null;

let failures = 0;
const check = (label, cond, detail = "") => {
  console.log(`${cond ? "PASS" : "FAIL"} ${label}${detail ? " " + detail : ""}`);
  if (!cond) failures++;
};

function ps(script) {
  return execFileSync("powershell", ["-NoProfile", "-Command", script], {
    encoding: "utf8",
    timeout: 60000,
  });
}
function dirSize(dir) {
  let total = 0;
  const walk = (d) => {
    for (const e of readdirSync(d, { withFileTypes: true })) {
      const p = path.join(d, e.name);
      if (e.isDirectory()) walk(p);
      else total += statSync(p).size;
    }
  };
  if (existsSync(dir)) walk(dir);
  return total;
}
function fileSize(p) {
  return existsSync(p) ? statSync(p).size : -1;
}
function sha256File(p) {
  return createHash("sha256").update(readFileSync(p)).digest("hex");
}
function pidAlive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}
function treeMembers(rootPid) {
  const out = ps(
    "Get-CimInstance Win32_Process | ForEach-Object { Write-Output ($_.ProcessId.ToString()+','+$_.ParentProcessId.ToString()+','+$_.Name) }",
  );
  const children = new Map();
  const names = new Map();
  for (const line of out.split(/\r?\n/)) {
    const [a, b, name] = line.trim().split(",", 3);
    const pid = Number(a);
    const ppid = Number(b);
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
  return members;
}
function procsUnderInstallDir() {
  const esc = installDir.replace(/'/g, "''");
  try {
    const out = ps(
      `$target='${esc}'; Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($target) } | ForEach-Object { Write-Output ($_.ProcessId.ToString()+','+$_.Name+','+$_.ExecutablePath) }`,
    );
    return out
      .split(/\r?\n/)
      .map((l) => l.trim())
      .filter(Boolean);
  } catch (e) {
    return [`<query failed: ${e.message}>`];
  }
}
function snapshotDir(dir) {
  if (!dir || !existsSync(dir)) return { exists: false, entries: [] };
  // The live app/OpenCode may legitimately append to these files while the
  // smoke runs. Compare their presence (creation/deletion is still caught)
  // but not their size/mtime so a real running session cannot flake the test.
  const liveFiles = /^(journal\.sqlite(-wal|-shm)?|opencode-spool\.jsonl(\.\d+)?)$/;
  return {
    exists: true,
    entries: readdirSync(dir)
      .sort()
      .map((name) => {
        try {
          const st = statSync(path.join(dir, name));
          if (st.isFile() && liveFiles.test(name)) return `${name}:<live>`;
          return `${name}:${st.size}:${st.mtimeMs}`;
        } catch {
          return `${name}:<stat failed>`;
        }
      }),
  };
}
function tempProfileDirs() {
  const temp = process.env.TEMP || process.env.TMP;
  if (!temp || !existsSync(temp)) return [];
  return readdirSync(temp)
    .filter((name) => name.startsWith("awr-notch-profile-") || name.startsWith("awr-notch-lazy-"))
    .sort();
}
async function waitFor(pred, timeoutMs, label) {
  const t0 = Date.now();
  while (Date.now() - t0 < timeoutMs) {
    if (pred()) return true;
    await sleep(250);
  }
  console.log(`WAIT_TIMEOUT ${label}`);
  return false;
}
function runWait(exe, args, timeoutMs = 180000, env = process.env) {
  const r = spawnSync(exe, args, { encoding: "utf8", timeout: timeoutMs, env });
  return {
    status: r.status,
    stdout: r.stdout ?? "",
    stderr: r.stderr ?? "",
    error: r.error ? String(r.error) : "",
  };
}
function shortcutTarget(linkPath) {
  const esc = linkPath.replace(/'/g, "''");
  try {
    const out = ps(
      `$ws = New-Object -ComObject WScript.Shell; $s = $ws.CreateShortcut('${esc}'); Write-Output $s.TargetPath`,
    );
    return out.trim().split(/\r?\n/).filter(Boolean).pop() ?? "";
  } catch (e) {
    return `<failed: ${e.message}>`;
  }
}
function registryValue(name) {
  const out = ps(
    `$v = (Get-ItemProperty -Path 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\AgentWorkReceipt' -Name '${name}' -ErrorAction SilentlyContinue).${name}; if ($null -ne $v) { Write-Output $v }`,
  );
  return out.trim().split(/\r?\n/).filter(Boolean).pop() ?? "";
}
function postClose(hwnd) {
  const out = ps(`
    Add-Type -Namespace awrSmoke -Name U32 -MemberDefinition '[DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint msg, IntPtr w, IntPtr l);';
    [awrSmoke.U32]::PostMessageW([IntPtr]${hwnd}, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null;
    Write-Output "CLOSE_SENT"`);
  return out.includes("CLOSE_SENT");
}
function logText(p) {
  try {
    return readFileSync(p, "utf8");
  } catch {
    return "";
  }
}

const inheritedDiscoveryEnvKeys = new Set([
  "AWR_RUST_AUTO_DISCOVER",
  "AWR_RUST_ADAPTERS",
  "AWR_RUST_WATCH",
  "AWR_RUST_WATCH_MS",
]);

function isolateRuntimeEnv(env) {
  // Keep OpenCode discovery and app data paths inside tmpRoot for the daemon
  // and notch shell (including any auto-spawned daemon), matching
  // apps/daemon/smoke-opencode-spool.mjs. Inherited discovery knobs are
  // cleared so the real environment cannot redirect discovery.
  env.USERPROFILE = isolatedHome;
  env.HOME = isolatedHome;
  env.LOCALAPPDATA = isolatedLocalAppData;
  env.XDG_DATA_HOME = isolatedXdgDataHome;
  env.OPENCODE_DATA_DIR = isolatedOpenCodeDataDir;
  for (const key of Object.keys(env)) {
    if (inheritedDiscoveryEnvKeys.has(key.toUpperCase())) delete env[key];
  }
  return env;
}

function shellEnvFor(logFile, extra = {}) {
  const env = { ...process.env };
  for (const key of [
    "WEBVIEW2_USER_DATA_FOLDER",
    "AWR_SHELL_TEST",
    "AWR_SHELL_NOTCH_SMOKE",
    "AWR_SHELL_NOTCH_AUTOEXPAND",
    "AWR_SHELL_NOTCH_SOLID",
    "AWR_SHELL_NOTCH_GLASS",
    "AWR_SHELL_WEBVIEW_IDLE_MS",
    "AWR_SHELL_NOTCH_HTML",
    "AWR_SHELL_NO_NAV",
    "AWR_SHELL_NO_AUTO_DAEMON",
    "AWR_DAEMON_EXE",
  ]) {
    delete env[key];
  }
  isolateRuntimeEnv(env);
  env.AWR_RUST_PIPE_NAME = pipeName;
  env.AWR_SHELL_LOG = logFile;
  // Even if the shell decides to auto-spawn its sibling daemon, keep every
  // data path inside the smoke temp dir instead of the real user profile or
  // LOCALAPPDATA.
  env.AWR_RUST_JOURNAL = journalPath;
  env.AWR_RUST_JOURNAL_BACKEND = "sqlite";
  env.AWR_OPENCODE_SPOOL = spoolPath;
  for (const [key, value] of Object.entries(extra)) env[key] = value;
  return env;
}

function spawnShell(logFile, extra = {}) {
  const shell = spawn(shellExe, [], {
    env: shellEnvFor(logFile, extra),
    stdio: ["ignore", "pipe", "pipe"],
  });
  const exit = new Promise((resolve) =>
    shell.once("exit", (code, signal) => resolve({ code, signal })),
  );
  let stdout = "";
  shell.stdout?.on("data", (chunk) => {
    stdout += chunk.toString();
    process.stdout.write(`[shell] ${chunk}`);
  });
  shell.stderr?.on("data", (chunk) => process.stderr.write(`[shell-err] ${chunk}`));
  return { shell, exit, stdout: () => stdout };
}

async function waitForShellReady(run, timeoutMs = 30000) {
  return waitFor(
    () => {
      const text = run.stdout() + logText(run.logFile);
      return text.includes("NOTCH_NATIVE_READY") && /WINDOW_READY hwnd=\d+/.test(text);
    },
    timeoutMs,
    "NOTCH_NATIVE_READY",
  );
}

function hwndFrom(run) {
  const match = (run.stdout() + logText(run.logFile)).match(/WINDOW_READY hwnd=(\d+)/);
  return match ? Number(match[1]) : 0;
}

const desktopDir = ps("[Environment]::GetFolderPath('Desktop')").trim();
const startMenuDir = path.join(
  process.env.APPDATA,
  "Microsoft",
  "Windows",
  "Start Menu",
  "Programs",
  "AgentWorkReceipt",
);
const desktopLink = path.join(desktopDir, "Agent Work Receipt.lnk");
const startMenuLink = path.join(startMenuDir, "Agent Work Receipt.lnk");
const helperLink = path.join(startMenuDir, "Install OpenCode Plugin.lnk");
const uninstallLink = path.join(startMenuDir, "Uninstall Agent Work Receipt.lnk");
const hkcuKey = "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\AgentWorkReceipt";
const appKey = "HKCU:\\Software\\AgentWorkReceipt";

console.log(`setup=${setupExe}`);
console.log(`tmpRoot=${tmpRoot}`);
console.log(`installDir=${installDir}`);
console.log(`desktopLink=${desktopLink}`);

const realDataBefore = snapshotDir(realDataDir);
const realPluginBefore =
  realPluginPath && existsSync(realPluginPath)
    ? { exists: true, bytes: fileSize(realPluginPath), sha256: sha256File(realPluginPath) }
    : { exists: false };
const tempProfileDirsBefore = tempProfileDirs();

let daemonRun = null;
let shellRun = null;
let exitCode = 0;
try {
  check("setup exe exists", existsSync(setupExe), `bytes=${fileSize(setupExe)}`);
  const preProcs = procsUnderInstallDir();
  console.log(`pre-existing procs under future installDir: ${JSON.stringify(preProcs)}`);

  // Silent installs default to the core only; each optional component is
  // opted in with an explicit switch. /AWR_PLUGIN is deliberately absent: a
  // silent install must never write into an OpenCode profile without opt-in
  // (the helper test below covers opt-in with a throwaway USERPROFILE).
  const inst = runWait(setupExe, ["/S", "/AWR_DESKTOP", "/AWR_STARTUP", `/D=${installDir}`]);
  console.log(`install exit=${inst.status} error=${inst.error}`);
  if (inst.stdout) console.log(`install stdout:\n${inst.stdout}`);
  if (inst.stderr) console.log(`install stderr:\n${inst.stderr}`);
  check("silent install exit 0", inst.status === 0);

  const expected = [
    "awr-notch.exe",
    "WebView2Loader.dll",
    "awr-daemon.exe",
    "install-opencode-plugin.cmd",
    "tools/awr-opencode.ps1",
    "plugins/opencode/awr-bridge.js",
    "LICENSE",
    "THIRD_PARTY_NOTICES.md",
    "uninstall.exe",
  ];
  for (const rel of expected) {
    const p = path.join(installDir, rel);
    check(`installed file ${rel}`, existsSync(p), `bytes=${fileSize(p)}`);
  }
  check(
    "legacy launch-awr.cmd is not installed",
    !existsSync(path.join(installDir, "launch-awr.cmd")),
  );
  check("no webview2 profile before first launch", !existsSync(profileDir));
  const postInstallProcs = procsUnderInstallDir();
  check(
    "silent install did not auto-launch the notch",
    postInstallProcs.length === 0,
    JSON.stringify(postInstallProcs),
  );
  console.log(`INSTALLED_SIZE_PRELAUNCH_BYTES ${dirSize(installDir)}`);

  check("start menu shortcut created", existsSync(startMenuLink));
  check("helper shortcut created", existsSync(helperLink));
  check("uninstall shortcut created", existsSync(uninstallLink));
  check("desktop shortcut created", existsSync(desktopLink));
  check(
    "start menu shortcut targets notch exe",
    path.resolve(shortcutTarget(startMenuLink)).toLowerCase() === shellExe.toLowerCase(),
    `target=${shortcutTarget(startMenuLink)}`,
  );
  check(
    "desktop shortcut targets notch exe",
    path.resolve(shortcutTarget(desktopLink)).toLowerCase() === shellExe.toLowerCase(),
    `target=${shortcutTarget(desktopLink)}`,
  );
  check(
    "helper shortcut targets helper script",
    path.resolve(shortcutTarget(helperLink)).toLowerCase() === helperExe.toLowerCase(),
    `target=${shortcutTarget(helperLink)}`,
  );
  check(
    "uninstall shortcut targets uninstaller",
    path.resolve(shortcutTarget(uninstallLink)).toLowerCase() === uninstallExe.toLowerCase(),
    `target=${shortcutTarget(uninstallLink)}`,
  );

  check("HKCU uninstall key created", ps(`Test-Path '${hkcuKey}'`).trim() === "True");
  check("HKCU app key created", ps(`Test-Path '${appKey}'`).trim() === "True");
  const runValue = ps(
    `(Get-ItemProperty -Path 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run' -Name 'AgentWorkReceipt' -ErrorAction SilentlyContinue).AgentWorkReceipt`,
  ).trim();
  check(
    "Start with Windows Run value registered",
    runValue.toLowerCase().includes(shellExe.toLowerCase()),
    `value=${runValue}`,
  );
  const fakePlugin = path.join(fakeProfile, ".config", "opencode", "plugins", "awr-bridge.js");
  check("silent install did not write the plugin into a profile", !existsSync(fakePlugin));
  check("DisplayName registered", registryValue("DisplayName") === "Agent Work Receipt");
  check("DisplayVersion registered", registryValue("DisplayVersion") === "0.1.0");
  check("Publisher registered", registryValue("Publisher") === "Agent Work Receipt");
  check(
    "InstallLocation registered",
    path.resolve(registryValue("InstallLocation")).toLowerCase() === installDir.toLowerCase(),
    `value=${registryValue("InstallLocation")}`,
  );
  check(
    "DisplayIcon registered",
    registryValue("DisplayIcon").toLowerCase().startsWith(shellExe.toLowerCase()),
    `value=${registryValue("DisplayIcon")}`,
  );
  check(
    "UninstallString registered",
    registryValue("UninstallString").toLowerCase().includes(uninstallExe.toLowerCase()),
    `value=${registryValue("UninstallString")}`,
  );
  check(
    "QuietUninstallString registered",
    registryValue("QuietUninstallString").toLowerCase().includes(uninstallExe.toLowerCase()) &&
      registryValue("QuietUninstallString").includes("/S"),
    `value=${registryValue("QuietUninstallString")}`,
  );
  const estimatedSize = Number(registryValue("EstimatedSize"));
  const installedKb = Math.ceil(dirSize(installDir) / 1024);
  check(
    "EstimatedSize is populated",
    Number.isFinite(estimatedSize) && estimatedSize > 0,
    `EstimatedSize=${estimatedSize} installedKb=${installedKb}`,
  );
  check(
    "NoModify/NoRepair registered",
    ps(
      `$k = Get-ItemProperty 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\AgentWorkReceipt'; Write-Output ("$($k.NoModify),$($k.NoRepair)")`,
    ).trim() === "1,1",
  );

  // The helper script is what users run to add, check, or remove the bridge
  // after installation. Point USERPROFILE at a throwaway directory so the real
  // user profile is never touched, and verify the registry record it writes.
  const helper = runWait("cmd.exe", ["/d", "/c", helperExe, "install"], 30000, {
    ...process.env,
    USERPROFILE: fakeProfile,
  });
  console.log(`helper install exit=${helper.status} error=${helper.error}`);
  if (helper.stdout) console.log(`helper stdout:\n${helper.stdout}`);
  if (helper.stderr) console.log(`helper stderr:\n${helper.stderr}`);
  check("helper script exit 0", helper.status === 0);
  check("helper copies plugin to isolated profile", existsSync(fakePlugin), fakePlugin);
  check(
    "helper copy is byte-identical",
    existsSync(fakePlugin) && sha256File(fakePlugin) === sha256File(installedPlugin),
  );
  check(
    "helper records plugin path for uninstall",
    path
      .resolve(
        ps(
          `$v = (Get-ItemProperty -Path '${appKey}' -Name InstalledOpenCodePlugin -ErrorAction SilentlyContinue).InstalledOpenCodePlugin; if ($v) { Write-Output $v }`,
        ).trim(),
      )
      .toLowerCase() === fakePlugin.toLowerCase(),
    `recorded=${ps(`(Get-ItemProperty -Path '${appKey}' -Name InstalledOpenCodePlugin).InstalledOpenCodePlugin`).trim()}`,
  );

  const helperStatus = runWait("cmd.exe", ["/d", "/c", helperExe, "status"], 30000, {
    ...process.env,
    USERPROFILE: fakeProfile,
  });
  check("helper status exit 0", helperStatus.status === 0);
  check(
    "helper status reports installed and matching",
    helperStatus.stdout.includes("installed, matches bundled copy") &&
      helperStatus.stdout.includes("AWR_OPENCODE_PLUGIN=present"),
    helperStatus.stdout.trim().split(/\r?\n/).slice(-3).join(" | "),
  );

  const helperRemove = runWait("cmd.exe", ["/d", "/c", helperExe, "remove"], 30000, {
    ...process.env,
    USERPROFILE: fakeProfile,
  });
  console.log(`helper remove exit=${helperRemove.status}`);
  check("helper remove exit 0", helperRemove.status === 0);
  check("helper remove deletes installed plugin copy", !existsSync(fakePlugin));
  check(
    "helper remove clears recorded plugin path",
    ps(
      `$v = (Get-ItemProperty -Path '${appKey}' -Name InstalledOpenCodePlugin -ErrorAction SilentlyContinue).InstalledOpenCodePlugin; if ($v) { Write-Output $v }`,
    ).trim() === "",
  );

  // Re-install so the uninstaller has a recorded plugin path to leave alone.
  const helperReinstall = runWait("cmd.exe", ["/d", "/c", helperExe, "install"], 30000, {
    ...process.env,
    USERPROFILE: fakeProfile,
  });
  check("helper reinstall exit 0", helperReinstall.status === 0);
  check("helper reinstall restores plugin copy", existsSync(fakePlugin));

  const daemonEnv = isolateRuntimeEnv({
    ...process.env,
    AWR_RUST_JOURNAL: journalPath,
    AWR_RUST_JOURNAL_BACKEND: "sqlite",
    AWR_RUST_PIPE_NAME: pipeName,
    AWR_OPENCODE_SPOOL: spoolPath,
  });
  const daemon = spawn(daemonExe, [], { env: daemonEnv, stdio: ["ignore", "pipe", "pipe"] });
  const daemonExit = new Promise((resolve) =>
    daemon.once("exit", (code, signal) => resolve({ code, signal })),
  );
  let daemonOut = "";
  daemon.stdout?.on("data", (chunk) => {
    daemonOut += chunk.toString();
    process.stdout.write(`[daemon] ${chunk}`);
  });
  daemon.stderr?.on("data", (chunk) => process.stderr.write(`[daemon-err] ${chunk}`));
  daemonRun = { process: daemon, exit: daemonExit };
  if (daemon.pid === undefined) throw new Error("daemon spawn failed");
  check("daemon READY", await waitFor(() => daemonOut.includes("READY"), 20000, "daemon READY"));
  console.log(`daemonPid=${daemon.pid}`);

  // Default production launch: native pill only, no explicit WebView2 profile.
  shellRun = spawnShell(defaultShellLog);
  shellRun.logFile = defaultShellLog;
  if (shellRun.shell.pid === undefined) throw new Error("shell spawn failed");
  console.log(`default shellPid=${shellRun.shell.pid}`);
  check("default shell ready", await waitForShellReady(shellRun));
  const defaultHwnd = hwndFrom(shellRun);
  check("default shell HWND non-zero", defaultHwnd > 0, `hwnd=${defaultHwnd}`);
  await sleep(3500);
  check(
    "default native launch does not create webview2-profile",
    !existsSync(profileDir),
    `exists=${existsSync(profileDir)}`,
  );
  check("default shell alive after 5s", pidAlive(shellRun.shell.pid));
  const defaultMembers = treeMembers(shellRun.shell.pid);
  console.log(`default shell tree: ${JSON.stringify(defaultMembers)}`);
  check("default shell owns no webview children", defaultMembers.length === 1);
  check("default close posted", postClose(defaultHwnd));
  const defaultExit = await Promise.race([shellRun.exit, sleep(20000).then(() => null)]);
  check("default shell exited after WM_CLOSE", defaultExit !== null, JSON.stringify(defaultExit));
  check("default shell exit code 0", defaultExit?.code === 0);
  check(
    "default shell EXIT_CLEAN",
    (shellRun.stdout() + logText(defaultShellLog)).includes("EXIT_CLEAN"),
  );
  shellRun = null;

  // Expanded run without WEBVIEW2_USER_DATA_FOLDER must create the persistent
  // profile beside the installed executable, not a throwaway temp profile.
  shellRun = spawnShell(expandedShellLog, { AWR_SHELL_NOTCH_AUTOEXPAND: "1" });
  shellRun.logFile = expandedShellLog;
  if (shellRun.shell.pid === undefined) throw new Error("expanded shell spawn failed");
  console.log(`expanded shellPid=${shellRun.shell.pid}`);
  check("expanded shell ready", await waitForShellReady(shellRun));
  const expandedHwnd = hwndFrom(shellRun);
  check("expanded shell HWND non-zero", expandedHwnd > 0, `hwnd=${expandedHwnd}`);
  const lazyInit = await waitFor(
    () => (shellRun.stdout() + logText(expandedShellLog)).includes("NOTCH_WEBVIEW_LAZY_INIT"),
    45000,
    "NOTCH_WEBVIEW_LAZY_INIT",
  );
  check("lazy WebView2 initialized", lazyInit);
  check(
    "webview2-profile created beside installed exe",
    existsSync(profileDir),
    `path=${profileDir}`,
  );
  console.log(
    `WEBVIEW2_PROFILE_EXISTS ${existsSync(profileDir)} bytes=${existsSync(profileDir) ? dirSize(profileDir) : 0}`,
  );
  check(
    "webview2-profile has browser state",
    existsSync(path.join(profileDir, "EBWebView")) || dirSize(profileDir) > 0,
  );
  check("expanded close posted", postClose(expandedHwnd));
  const expandedExit = await Promise.race([shellRun.exit, sleep(25000).then(() => null)]);
  check(
    "expanded shell exited after WM_CLOSE",
    expandedExit !== null,
    JSON.stringify(expandedExit),
  );
  check("expanded shell exit code 0", expandedExit?.code === 0);
  check(
    "expanded shell EXIT_CLEAN",
    (shellRun.stdout() + logText(expandedShellLog)).includes("EXIT_CLEAN"),
  );
  check(
    "webview2-profile persists after exit",
    existsSync(profileDir),
    `exists=${existsSync(profileDir)}`,
  );
  shellRun = null;

  // Relaunch both binaries and leave them running so the uninstaller has to stop
  // them itself. This exercises the process-stop path that protects upgrades.
  shellRun = spawnShell(uninstallShellLog);
  shellRun.logFile = uninstallShellLog;
  if (shellRun.shell.pid === undefined) throw new Error("uninstall shell spawn failed");
  console.log(`uninstall shellPid=${shellRun.shell.pid}`);
  check("uninstall shell ready", await waitForShellReady(shellRun));
  await sleep(1000);
  const running = procsUnderInstallDir();
  console.log(`procs under installDir before uninstall: ${JSON.stringify(running)}`);
  check(
    "shell and daemon running before uninstall",
    running.some((line) => line.includes("awr-notch.exe")) &&
      running.some((line) => line.includes("awr-daemon.exe")),
  );

  const un = runWait(uninstallExe, ["/S"]);
  console.log(`uninstall exit=${un.status} error=${un.error}`);
  if (un.stdout) console.log(`uninstall stdout:\n${un.stdout}`);
  if (un.stderr) console.log(`uninstall stderr:\n${un.stderr}`);
  check("silent uninstall exit 0", un.status === 0);
  const uninstalled = await waitFor(
    () =>
      !existsSync(installDir) && !pidAlive(shellRun.shell.pid) && !pidAlive(daemonRun.process.pid),
    30000,
    "uninstall cleanup",
  );
  check("uninstaller stopped installed processes and removed files", uninstalled);
  const shellExitAfter = await Promise.race([shellRun.exit, sleep(5000).then(() => null)]);
  const daemonExitAfter = await Promise.race([daemonRun.exit, sleep(5000).then(() => null)]);
  console.log(`shell exit after uninstall: ${JSON.stringify(shellExitAfter)}`);
  console.log(`daemon exit after uninstall: ${JSON.stringify(daemonExitAfter)}`);
  check("shell exited during uninstall", shellExitAfter !== null);
  check("daemon exited during uninstall", daemonExitAfter !== null);
  check("install dir gone after uninstall", !existsSync(installDir));
  if (existsSync(installDir))
    console.log(`LEFTOVER_CONTENTS ${JSON.stringify(readdirSync(installDir))}`);
  check("start menu dir gone", !existsSync(startMenuDir));
  check("desktop shortcut gone", !existsSync(desktopLink));
  check("HKCU uninstall key gone", ps(`Test-Path '${hkcuKey}'`).trim() === "False");
  check("HKCU app key gone", ps(`Test-Path '${appKey}'`).trim() === "False");
  const runValueAfter = ps(
    `(Get-ItemProperty -Path 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run' -Name 'AgentWorkReceipt' -ErrorAction SilentlyContinue).AgentWorkReceipt`,
  ).trim();
  check("Start with Windows Run value removed", runValueAfter === "", `value=${runValueAfter}`);
  const afterProcs = procsUnderInstallDir();
  console.log(`procs under installDir after uninstall: ${JSON.stringify(afterProcs)}`);
  check("no processes remain after uninstall", afterProcs.length === 0);

  const tempProfileDirsAfter = tempProfileDirs();
  check(
    "no new temp webview profiles created",
    JSON.stringify(tempProfileDirsAfter) === JSON.stringify(tempProfileDirsBefore),
    `before=${JSON.stringify(tempProfileDirsBefore)} after=${JSON.stringify(tempProfileDirsAfter)}`,
  );

  const realDataAfter = snapshotDir(realDataDir);
  check(
    "real LOCALAPPDATA data untouched by custom-dir uninstall",
    JSON.stringify(realDataAfter) === JSON.stringify(realDataBefore),
    `realDataDir=${realDataDir}`,
  );
  const realPluginAfter =
    realPluginPath && existsSync(realPluginPath)
      ? { exists: true, bytes: fileSize(realPluginPath), sha256: sha256File(realPluginPath) }
      : { exists: false };
  check(
    "real OpenCode plugin untouched",
    JSON.stringify(realPluginAfter) === JSON.stringify(realPluginBefore),
    `path=${realPluginPath}`,
  );

  // --- setup.ps1 unattended cycle -------------------------------------------
  // The repo-level one-command setup script drives the same installer with
  // silent flags. Exercise install (-SkipBuild, no plugin/shortcut/startup/
  // launch), -Check, and -Uninstall against another throwaway directory.
  const setupScript = path.resolve(here, "..", "scripts", "setup.ps1");
  const setupDir = path.join(tmpRoot, "setup-install");
  // Fresh throwaway profile so the earlier helper test's plugin copy in
  // fakeProfile cannot mask an unexpected plugin write here.
  const setupProfile = path.join(tmpRoot, "setup-profile");
  const runSetup = (args) =>
    runWait(
      "powershell.exe",
      ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", setupScript, ...args],
      180000,
      { ...process.env, USERPROFILE: setupProfile },
    );
  const setupInstall = runSetup([
    "-Silent",
    "-SkipBuild",
    "-Force",
    "-NoPlugin",
    "-NoShortcut",
    "-NoStartup",
    "-NoLaunch",
    "-InstallDir",
    setupDir,
  ]);
  console.log(`setup install exit=${setupInstall.status} error=${setupInstall.error}`);
  if (setupInstall.stdout) console.log(`setup install stdout:\n${setupInstall.stdout}`);
  if (setupInstall.stderr) console.log(`setup install stderr:\n${setupInstall.stderr}`);
  check("setup.ps1 silent install exit 0", setupInstall.status === 0);
  check("setup.ps1 reports SETUP_RESULT=ok", setupInstall.stdout.includes("SETUP_RESULT=ok"));
  check(
    "setup.ps1 installed binaries and helper",
    [
      "awr-notch.exe",
      "awr-daemon.exe",
      "WebView2Loader.dll",
      "install-opencode-plugin.cmd",
      "tools/awr-opencode.ps1",
    ].every((rel) => existsSync(path.join(setupDir, rel))),
  );
  check("setup.ps1 skipped desktop shortcut", !existsSync(desktopLink));
  check(
    "setup.ps1 skipped startup registration",
    ps(
      `(Get-ItemProperty -Path 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run' -Name 'AgentWorkReceipt' -ErrorAction SilentlyContinue).AgentWorkReceipt`,
    ).trim() === "",
  );
  check(
    "setup.ps1 skipped plugin with throwaway profile",
    !existsSync(path.join(setupProfile, ".config", "opencode", "plugins", "awr-bridge.js")),
  );
  const setupCheck = runSetup(["-Check", "-Silent", "-InstallDir", setupDir]);
  check("setup.ps1 -Check exit 0", setupCheck.status === 0, setupCheck.stdout.trim());
  check("setup.ps1 -Check reports SETUP_CHECK=ok", setupCheck.stdout.includes("SETUP_CHECK=ok"));
  check(
    "setup.ps1 -Check reports plugin status",
    setupCheck.stdout.includes("AWR_OPENCODE_PLUGIN="),
  );
  const setupUninstall = runSetup(["-Uninstall", "-Silent", "-InstallDir", setupDir]);
  console.log(`setup uninstall exit=${setupUninstall.status}`);
  check("setup.ps1 -Uninstall exit 0", setupUninstall.status === 0);
  check(
    "setup.ps1 -Uninstall reports uninstalled",
    setupUninstall.stdout.includes("SETUP_RESULT=uninstalled"),
  );
  await waitFor(
    () => !existsSync(setupDir) && !existsSync(startMenuDir),
    15000,
    "setup uninstall cleanup",
  );
  check("setup.ps1 -Uninstall removed install dir", !existsSync(setupDir));
  check("setup.ps1 -Uninstall removed start menu dir", !existsSync(startMenuDir));
  check(
    "setup.ps1 -Uninstall removed uninstall registry key",
    ps(`Test-Path '${hkcuKey}'`).trim() === "False",
  );
  const realDataFinal = snapshotDir(realDataDir);
  check(
    "real LOCALAPPDATA data untouched by setup.ps1 cycle",
    JSON.stringify(realDataFinal) === JSON.stringify(realDataBefore),
    `realDataDir=${realDataDir}`,
  );
} catch (e) {
  exitCode = 1;
  console.error(`SMOKE_FAILED ${e instanceof Error ? e.message : String(e)}`);
} finally {
  for (const run of [shellRun, daemonRun]) {
    const child = run?.process ?? run?.shell;
    if (child && child.pid !== undefined && child.exitCode === null) {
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
    `shellExited=${shellRun ? shellRun.shell.exitCode !== null : "n/a"} daemonExited=${daemonRun ? daemonRun.process.exitCode !== null : "n/a"}`,
  );
  try {
    rmSync(tmpRoot, { recursive: true, force: true });
    console.log(`TMP_CLEANED ${tmpRoot} exists=${existsSync(tmpRoot)}`);
  } catch (e) {
    console.log(`TMP_CLEAN_FAILED ${e.message}`);
  }
  console.log(`SMOKE_INSTALLER failures=${failures}`);
  process.exit(failures > 0 ? 1 : exitCode);
}
