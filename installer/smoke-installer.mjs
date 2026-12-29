import { spawn, spawnSync, execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmdirSync,
  rmSync,
  statSync,
  unlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
  APP_VERSION,
  SURFACES,
  SmokePreflightError,
  activeInstallAfterUninstallCheck,
  appKeyOwnership,
  assertSmokePreflightClear,
  diffSnapshots,
  executePowerShell,
  fingerprintUninstaller,
  getRunValue,
  installedComponentManifestsEqual,
  lstatPresence,
  postClose,
  preflightSmoke,
  probeSmokeSurfaces,
  registryKeyExists,
  registryValue,
  runOwnedUninstall,
  runPropertyExists,
  shortcutTarget,
  snapshotInstalledComponents,
  snapshotPluginSiblings,
  snapshotRealData,
  uninstallKeyOwnership,
  uninstallerFingerprintMatches,
  uninstallKeySnapshotsEqual,
  validateOwnership,
} from "./smoke-guard.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const setupExe = path.join(here, "AgentWorkReceipt-Setup.exe");
const pipeName = "agent-work-receipt-installer-smoke";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

let preflight;
try {
  preflight = preflightSmoke();
} catch (error) {
  const message =
    error instanceof SmokePreflightError
      ? error.message
      : `SMOKE_PREFLIGHT_REFUSED\nSMOKE_PREFLIGHT_UNVERIFIABLE ${error instanceof Error ? error.message : String(error)}`;
  console.error(message);
  process.exit(2);
}

let tmpRoot;
try {
  tmpRoot = realpathSync.native(mkdtempSync(path.join(tmpdir(), "awr-installer-smoke-")));
} catch (error) {
  preflight.lock.release();
  throw error;
}
const childTemp = path.join(tmpRoot, "child-temp");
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

const realDataDir = preflight.realDataDir;
const realPluginDir = preflight.realPluginDir;

let failures = 0;
const check = (label, cond, detail = "") => {
  console.log(`${cond ? "PASS" : "FAIL"} ${label}${detail ? " " + detail : ""}`);
  if (!cond) failures++;
};

function childEnv(extra = {}) {
  return { ...process.env, TEMP: childTemp, TMP: childTemp, ...extra };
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
  const out = executePowerShell(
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
  try {
    const out = executePowerShell(
      `$ErrorActionPreference = 'Stop'; Get-CimInstance Win32_Process -ErrorAction Stop | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($env:AWR_SMOKE_INSTALL_DIR) } | ForEach-Object { Write-Output ($_.ProcessId.ToString()+','+$_.Name+','+$_.ExecutablePath) }`,
      { AWR_SMOKE_INSTALL_DIR: installDir },
    );
    return out
      .split(/\r?\n/)
      .map((l) => l.trim())
      .filter(Boolean);
  } catch (e) {
    return [`<query failed: ${e.message}>`];
  }
}
function checkSnapshot(label, before, after) {
  const differences = diffSnapshots(before, after);
  check(
    label,
    differences.length === 0,
    differences.length > 0 ? `diff=${JSON.stringify(differences)}` : "",
  );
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
function runWait(exe, args, timeoutMs = 180000, env = childEnv()) {
  const r = spawnSync(exe, args, { encoding: "utf8", timeout: timeoutMs, env });
  return {
    status: r.status,
    stdout: r.stdout ?? "",
    stderr: r.stderr ?? "",
    error: r.error ? String(r.error) : "",
  };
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
  env.TEMP = childTemp;
  env.TMP = childTemp;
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

const desktopDir = preflight.desktopDir;
const startMenuDir = preflight.startMenuDir;
const desktopLink = preflight.desktopLink;
const startMenuLink = path.join(startMenuDir, SURFACES.startMenuLinkName);
const helperLink = path.join(startMenuDir, SURFACES.helperLinkName);
const uninstallLink = path.join(startMenuDir, SURFACES.uninstallLinkName);
const hkcuKey = SURFACES.uninstallKey;
const appKey = SURFACES.appKey;

console.log(`setup=${setupExe}`);
console.log(`tmpRoot=${tmpRoot}`);
console.log(`installDir=${installDir}`);
console.log(`desktopLink=${desktopLink}`);

let realDataBefore;
let realPluginBefore;
let tempProfileDirsBefore;
let daemonRun = null;
let shellRun = null;
let exitCode = 0;
let phase = "preflight-complete";
let activeInstall = null;

function componentSnapshotOptions(install) {
  return install.expectedDataFiles ? { expectedDataFiles: install.expectedDataFiles } : {};
}

function currentOwnership(install) {
  const installStat = lstatSync(install.dir);
  if (!installStat.isDirectory() || installStat.isSymbolicLink()) {
    throw new Error("smoke install directory is absent, replaced, or not a real directory");
  }
  const uninstallerCurrent = fingerprintUninstaller(path.join(install.dir, "uninstall.exe"));
  const componentCurrent = snapshotInstalledComponents(
    install.dir,
    componentSnapshotOptions(install),
  );
  const uninstallKey = uninstallKeyOwnership();
  const registrations = Object.fromEntries(
    (uninstallKey.values ?? []).map((entry) => [entry.name, entry.value]),
  );
  const shortcut = (linkPath) => {
    if (!lstatPresence(linkPath)) return null;
    const target = shortcutTarget(linkPath);
    if (!target || target.startsWith("<failed:")) {
      throw new Error(`shortcut ownership is unverifiable: ${linkPath}`);
    }
    return target;
  };
  return validateOwnership({
    installDir: install.dir,
    shellExe: path.join(install.dir, "awr-notch.exe"),
    uninstallExe: path.join(install.dir, "uninstall.exe"),
    helperExe: path.join(install.dir, "install-opencode-plugin.cmd"),
    registrations,
    uninstallKey,
    uninstallKeyBaseline: install.uninstallKeyBaseline,
    appKey: appKeyOwnership(),
    allowedPluginPaths: install.allowedPluginPaths,
    uninstallerBaseline: install.uninstallerBaseline,
    uninstallerCurrent,
    componentBaseline: install.componentBaseline,
    componentCurrent,
    expectDesktop: install.expectDesktop,
    expectRun: install.expectRun,
    runPresent: runPropertyExists(),
    runValue: getRunValue(),
    shortcuts: {
      desktop: shortcut(desktopLink),
      startMenu: shortcut(startMenuLink),
      helper: shortcut(helperLink),
      uninstall: shortcut(uninstallLink),
    },
  });
}

function fixedStateConflicts() {
  // Read-only and lock-free: covers uninstall/app/Run, Desktop/StartMenu,
  // named awr processes anywhere, and both global notch window classes.
  return probeSmokeSurfaces().issues.map((item) => `${item.code} ${item.surface}: ${item.detail}`);
}
function checkFixedStateClear(label) {
  const conflicts = fixedStateConflicts();
  check(label, conflicts.length === 0, conflicts.length > 0 ? JSON.stringify(conflicts) : "");
}

function validSmokePluginPaths(install) {
  return (
    Array.isArray(install.allowedPluginPaths) &&
    install.allowedPluginPaths.every((candidate) => {
      if (!path.isAbsolute(candidate)) return false;
      const relative = path.relative(tmpRoot, path.resolve(candidate));
      return (
        relative !== "" &&
        relative !== ".." &&
        !relative.startsWith(`..${path.sep}`) &&
        !path.isAbsolute(relative)
      );
    })
  );
}

function runInstallerMutation(
  kind,
  install,
  exe,
  args,
  env = childEnv(),
  helperExpectation = null,
) {
  if (phase === "installing" || phase === "uninstalling" || phase === "helper-mutating") {
    throw new Error(`SMOKE_MUTATION_REFUSED overlapping mutation in phase ${phase}`);
  }
  if (kind === "install") {
    if (!validSmokePluginPaths(install)) {
      throw new Error("SMOKE_MUTATION_REFUSED expected plugin path is outside tmpRoot");
    }
    // This is deliberately repeated after tmpRoot creation and immediately
    // before the first (and every later) NSIS mutation.
    assertSmokePreflightClear();
    activeInstall = {
      ...install,
      uninstallerBaseline: null,
      uninstallKeyBaseline: null,
      componentBaseline: null,
    };
  } else if (kind === "uninstall" || kind === "helper") {
    if (
      !activeInstall ||
      path.resolve(activeInstall.dir).toLowerCase() !== path.resolve(install.dir).toLowerCase() ||
      !activeInstall.uninstallerBaseline ||
      !activeInstall.uninstallKeyBaseline ||
      !activeInstall.componentBaseline
    ) {
      throw new Error("SMOKE_CLEANUP_REFUSED missing post-install ownership baseline");
    }
    install = activeInstall;
  } else {
    throw new Error(`unknown installer mutation: ${kind}`);
  }

  phase =
    kind === "install" ? "installing" : kind === "uninstall" ? "uninstalling" : "helper-mutating";
  try {
    const execute = () => runWait(exe, args, 180000, env);
    const result =
      kind !== "install"
        ? runOwnedUninstall(() => {
            const ownership = currentOwnership(install);
            if (
              ownership.ok &&
              !uninstallKeySnapshotsEqual(install.uninstallKeyBaseline, uninstallKeyOwnership())
            ) {
              return { ok: false, issues: ["uninstall registry state changed before execution"] };
            }
            if (
              ownership.ok &&
              kind === "uninstall" &&
              !installedComponentManifestsEqual(
                install.componentBaseline,
                snapshotInstalledComponents(install.dir, componentSnapshotOptions(install)),
              )
            ) {
              return { ok: false, issues: ["installed components changed before execution"] };
            }
            if (
              ownership.ok &&
              kind === "uninstall" &&
              !uninstallerFingerprintMatches(
                install.uninstallerBaseline,
                fingerprintUninstaller(path.join(install.dir, "uninstall.exe")),
              )
            ) {
              return { ok: false, issues: ["uninstall.exe changed before execution"] };
            }
            return ownership;
          }, execute)
        : execute();
    if (kind === "install" && result.status === 0) {
      // Capture before any helper/runtime step can alter install state. Every
      // later uninstaller invocation must match this digest and file identity.
      activeInstall.uninstallerBaseline = fingerprintUninstaller(
        path.join(activeInstall.dir, "uninstall.exe"),
      );
      activeInstall.uninstallKeyBaseline = uninstallKeyOwnership();
      activeInstall.componentBaseline = snapshotInstalledComponents(
        activeInstall.dir,
        componentSnapshotOptions(activeInstall),
      );
    }
    if (kind === "helper" && result.status === 0) {
      const app = appKeyOwnership();
      const expectedPath = helperExpectation?.path ?? null;
      const recordMatches =
        app.present === true &&
        app.pluginPresent === (expectedPath !== null) &&
        (expectedPath === null ||
          (typeof app.pluginPath === "string" &&
            path.resolve(app.pluginPath).toLowerCase() ===
              path.resolve(expectedPath).toLowerCase()));
      if (!recordMatches) throw new Error("SMOKE_HELPER_UNEXPECTED_RECORD_TRANSITION");
    }
    phase = kind === "uninstall" ? "uninstalled" : "installed";
    if (kind === "uninstall") {
      activeInstall = activeInstallAfterUninstallCheck(
        activeInstall,
        result.status,
        lstatPresence(install.dir),
      );
    }
    return result;
  } catch (error) {
    phase = "failed";
    throw error;
  }
}

try {
  mkdirSync(childTemp, { recursive: true });
  realDataBefore = snapshotRealData(realDataDir);
  realPluginBefore = snapshotPluginSiblings(realPluginDir);
  tempProfileDirsBefore = tempProfileDirs();
  check("setup exe exists", existsSync(setupExe), `bytes=${fileSize(setupExe)}`);
  if (!existsSync(setupExe)) throw new Error("setup executable is missing");
  const preProcs = procsUnderInstallDir();
  console.log(`pre-existing procs under future installDir: ${JSON.stringify(preProcs)}`);

  // Silent installs default to the core only; each optional component is
  // opted in with an explicit switch. /AWR_PLUGIN is deliberately absent: a
  // silent install must never write into an OpenCode profile without opt-in
  // (the helper test below covers opt-in with a throwaway USERPROFILE).
  const inst = runInstallerMutation(
    "install",
    {
      dir: installDir,
      expectDesktop: true,
      expectRun: true,
      allowedPluginPaths: [
        path.join(fakeProfile, ".config", "opencode", "plugins", "awr-bridge.js"),
      ],
    },
    setupExe,
    ["/S", "/AWR_DESKTOP", "/AWR_STARTUP", `/D=${installDir}`],
  );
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

  check("HKCU uninstall key created", registryKeyExists(hkcuKey));
  check("HKCU app key created", registryKeyExists(appKey));
  const runValue = getRunValue();
  check(
    "Start with Windows Run value registered",
    runValue.toLowerCase().includes(shellExe.toLowerCase()),
    `value=${runValue}`,
  );
  const fakePlugin = path.join(fakeProfile, ".config", "opencode", "plugins", "awr-bridge.js");
  check("silent install did not write the plugin into a profile", !existsSync(fakePlugin));
  check("DisplayName registered", registryValue("DisplayName") === "Agent Work Receipt");
  check("DisplayVersion registered", registryValue("DisplayVersion") === APP_VERSION);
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
    executePowerShell(
      `$ErrorActionPreference = 'Stop'; $k = Get-ItemProperty -LiteralPath $env:AWR_SMOKE_REGISTRY_PATH -ErrorAction Stop; Write-Output ([string]$k.PSObject.Properties[$env:AWR_SMOKE_VALUE_NAME_A].Value + ',' + [string]$k.PSObject.Properties[$env:AWR_SMOKE_VALUE_NAME_B].Value)`,
      {
        AWR_SMOKE_REGISTRY_PATH: hkcuKey,
        AWR_SMOKE_VALUE_NAME_A: "NoModify",
        AWR_SMOKE_VALUE_NAME_B: "NoRepair",
      },
    ).trim() === "1,1",
  );

  // The helper script is what users run to add, check, or remove the bridge
  // after installation. Point USERPROFILE at a throwaway directory so the real
  // user profile is never touched, and verify the registry record it writes.
  const helper = runInstallerMutation(
    "helper",
    { dir: installDir },
    "cmd.exe",
    ["/d", "/c", helperExe, "install"],
    childEnv({ USERPROFILE: fakeProfile }),
    { path: fakePlugin },
  );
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
    path.resolve(registryValue("InstalledOpenCodePlugin", appKey)).toLowerCase() ===
      fakePlugin.toLowerCase(),
    `recorded=${registryValue("InstalledOpenCodePlugin", appKey)}`,
  );

  const helperStatus = runWait("cmd.exe", ["/d", "/c", helperExe, "status"], 30000, {
    ...childEnv(),
    USERPROFILE: fakeProfile,
  });
  check("helper status exit 0", helperStatus.status === 0);
  check(
    "helper status reports installed and matching",
    helperStatus.stdout.includes("installed, matches bundled copy") &&
      helperStatus.stdout.includes("AWR_OPENCODE_PLUGIN=present"),
    helperStatus.stdout.trim().split(/\r?\n/).slice(-3).join(" | "),
  );

  const helperRemove = runInstallerMutation(
    "helper",
    { dir: installDir },
    "cmd.exe",
    ["/d", "/c", helperExe, "remove"],
    childEnv({ USERPROFILE: fakeProfile }),
    { path: null },
  );
  console.log(`helper remove exit=${helperRemove.status}`);
  check("helper remove exit 0", helperRemove.status === 0);
  check("helper remove deletes installed plugin copy", !existsSync(fakePlugin));
  check(
    "helper remove clears recorded plugin path",
    registryValue("InstalledOpenCodePlugin", appKey) === "",
  );

  // A manually placed byte-identical plugin with no ownership record must
  // remain unowned across install and must not be deleted by ordinary remove.
  mkdirSync(path.dirname(fakePlugin), { recursive: true });
  writeFileSync(fakePlugin, readFileSync(installedPlugin));
  const helperManualInstall = runInstallerMutation(
    "helper",
    { dir: installDir },
    "cmd.exe",
    ["/d", "/c", helperExe, "install"],
    childEnv({ USERPROFILE: fakeProfile }),
    { path: null },
  );
  check("manual identical plugin install exit 0", helperManualInstall.status === 0);
  check(
    "manual identical plugin install reports installed",
    helperManualInstall.stdout.includes("AWR_OPENCODE_PLUGIN=installed"),
  );
  check(
    "manual identical plugin install leaves ownership unrecorded",
    registryValue("InstalledOpenCodePlugin", appKey) === "",
    `recorded=${registryValue("InstalledOpenCodePlugin", appKey)}`,
  );
  const helperManualRemove = runInstallerMutation(
    "helper",
    { dir: installDir },
    "cmd.exe",
    ["/d", "/c", helperExe, "remove"],
    childEnv({ USERPROFILE: fakeProfile }),
    { path: null },
  );
  check("ordinary remove refuses unowned identical plugin", helperManualRemove.status !== 0);
  check(
    "unowned identical plugin bytes survive ordinary remove",
    existsSync(fakePlugin) && sha256File(fakePlugin) === sha256File(installedPlugin),
  );
  check(
    "unowned identical plugin stays unrecorded after refused remove",
    registryValue("InstalledOpenCodePlugin", appKey) === "",
  );
  unlinkSync(fakePlugin);

  // Run the fresh install twice: ownership must be recorded on the actual copy
  // and preserved on the identical repeat install, and ordinary remove must work.
  const helperReinstall = runInstallerMutation(
    "helper",
    { dir: installDir },
    "cmd.exe",
    ["/d", "/c", helperExe, "install"],
    childEnv({ USERPROFILE: fakeProfile }),
    { path: fakePlugin },
  );
  check("helper reinstall exit 0", helperReinstall.status === 0);
  check("helper reinstall restores plugin copy", existsSync(fakePlugin));
  check(
    "helper reinstall records plugin path",
    path.resolve(registryValue("InstalledOpenCodePlugin", appKey)).toLowerCase() ===
      fakePlugin.toLowerCase(),
  );

  const helperReinstallRepeat = runInstallerMutation(
    "helper",
    { dir: installDir },
    "cmd.exe",
    ["/d", "/c", helperExe, "install"],
    childEnv({ USERPROFILE: fakeProfile }),
    { path: fakePlugin },
  );
  check("helper repeat install exit 0", helperReinstallRepeat.status === 0);
  check(
    "helper repeat install reports installed",
    helperReinstallRepeat.stdout.includes("AWR_OPENCODE_PLUGIN=installed"),
  );
  check(
    "helper repeat install preserves recorded plugin path",
    path.resolve(registryValue("InstalledOpenCodePlugin", appKey)).toLowerCase() ===
      fakePlugin.toLowerCase(),
  );

  const helperReinstallRemove = runInstallerMutation(
    "helper",
    { dir: installDir },
    "cmd.exe",
    ["/d", "/c", helperExe, "remove"],
    childEnv({ USERPROFILE: fakeProfile }),
    { path: null },
  );
  check("helper remove after repeat install exit 0", helperReinstallRemove.status === 0);
  check("helper remove after repeat install deletes plugin copy", !existsSync(fakePlugin));
  check(
    "helper remove after repeat install clears recorded path",
    registryValue("InstalledOpenCodePlugin", appKey) === "",
  );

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

  const un = runInstallerMutation("uninstall", { dir: installDir }, uninstallExe, ["/S"]);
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
  // NSIS may return before its copied uninstaller finishes removing INSTDIR.
  // Reconcile only after the post-uninstall wait has verified directory removal.
  activeInstall = activeInstallAfterUninstallCheck(
    activeInstall,
    un.status,
    lstatPresence(installDir),
  );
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
  check("HKCU uninstall key gone", !registryKeyExists(hkcuKey));
  check("HKCU app key gone", !registryKeyExists(appKey));
  check("Start with Windows Run value removed", !runPropertyExists());
  const afterProcs = procsUnderInstallDir();
  console.log(`procs under installDir after uninstall: ${JSON.stringify(afterProcs)}`);
  check("no processes remain after uninstall", afterProcs.length === 0);
  checkFixedStateClear("direct uninstall leaves all seven fixed process/window surfaces clear");

  const tempProfileDirsAfter = tempProfileDirs();
  check(
    "no new temp webview profiles created",
    JSON.stringify(tempProfileDirsAfter) === JSON.stringify(tempProfileDirsBefore),
    `before=${JSON.stringify(tempProfileDirsBefore)} after=${JSON.stringify(tempProfileDirsAfter)}`,
  );

  const realDataAfter = snapshotRealData(realDataDir);
  checkSnapshot(
    "real LOCALAPPDATA scoped snapshot unchanged after custom-dir uninstall (live logs and WebView2 contents excluded)",
    realDataBefore,
    realDataAfter,
  );
  const realPluginAfter = snapshotPluginSiblings(realPluginDir);
  checkSnapshot(
    "real OpenCode awr-bridge.js sibling snapshot unchanged after custom-dir uninstall",
    realPluginBefore,
    realPluginAfter,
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
  const setupArgs = (args) => [
    "-NoProfile",
    "-NonInteractive",
    "-ExecutionPolicy",
    "Bypass",
    "-File",
    setupScript,
    ...args,
  ];
  const runSetupCheck = (args) => runWait("powershell.exe", setupArgs(args), 180000, childEnv());
  // Seed unrelated sentinel files with the six local-data filenames inside
  // the custom install directory before install. Uninstall must preserve all
  // six bytes untouched because setupDir is not %LOCALAPPDATA%\AgentWorkReceipt.
  const customDirSentinels = [
    ["journal.sqlite", "custom-dir-sentinel-journal-sqlite"],
    ["journal.sqlite-wal", "custom-dir-sentinel-journal-wal"],
    ["journal.sqlite-shm", "custom-dir-sentinel-journal-shm"],
    ["opencode-spool.jsonl", "custom-dir-sentinel-opencode-spool"],
    ["opencode-spool.jsonl.1", "custom-dir-sentinel-opencode-spool-1"],
    ["notch-prefs.json", "custom-dir-sentinel-notch-prefs"],
  ];
  const customDirSentinelNames = customDirSentinels.map(([name]) => name);
  mkdirSync(setupDir, { recursive: true });
  for (const [name, content] of customDirSentinels) {
    writeFileSync(path.join(setupDir, name), content);
  }
  const setupInstall = runInstallerMutation(
    "install",
    {
      dir: setupDir,
      expectDesktop: false,
      expectRun: false,
      expectedDataFiles: customDirSentinelNames,
      allowedPluginPaths: [
        path.join(setupProfile, ".config", "opencode", "plugins", "awr-bridge.js"),
      ],
    },
    "powershell.exe",
    setupArgs([
      "-Silent",
      "-SkipBuild",
      "-Force",
      "-NoPlugin",
      "-NoShortcut",
      "-NoStartup",
      "-NoLaunch",
      "-InstallDir",
      setupDir,
    ]),
    childEnv(),
  );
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
  check("setup.ps1 skipped startup registration", !runPropertyExists());
  check(
    "setup.ps1 skipped plugin with throwaway profile",
    !existsSync(path.join(setupProfile, ".config", "opencode", "plugins", "awr-bridge.js")),
  );
  const setupCheck = runSetupCheck(["-Check", "-Silent", "-InstallDir", setupDir]);
  check("setup.ps1 -Check exit 0", setupCheck.status === 0, setupCheck.stdout.trim());
  check("setup.ps1 -Check reports SETUP_CHECK=ok", setupCheck.stdout.includes("SETUP_CHECK=ok"));
  check(
    "setup.ps1 -Check reports plugin status",
    setupCheck.stdout.includes("AWR_OPENCODE_PLUGIN="),
  );
  console.log(
    `setup ownership paths=${JSON.stringify({
      startMenuDir,
      entries: existsSync(startMenuDir) ? readdirSync(startMenuDir) : null,
      targets: {
        startMenu: shortcutTarget(startMenuLink),
        helper: shortcutTarget(helperLink),
        uninstall: shortcutTarget(uninstallLink),
      },
    })}`,
  );
  const setupUninstall = runInstallerMutation(
    "uninstall",
    { dir: setupDir },
    "powershell.exe",
    setupArgs(["-Uninstall", "-Silent", "-InstallDir", setupDir]),
    childEnv(),
  );
  console.log(`setup uninstall exit=${setupUninstall.status}`);
  check("setup.ps1 -Uninstall exit 0", setupUninstall.status === 0);
  check(
    "setup.ps1 -Uninstall reports uninstalled",
    setupUninstall.stdout.includes("SETUP_RESULT=uninstalled"),
  );
  const setupBinariesRemoved = await waitFor(
    () => !existsSync(path.join(setupDir, "uninstall.exe")) && !existsSync(startMenuDir),
    15000,
    "setup uninstall binary and start menu cleanup",
  );
  check("setup.ps1 uninstall removed uninstaller and start menu dir", setupBinariesRemoved);
  for (const rel of [
    "awr-notch.exe",
    "awr-daemon.exe",
    "WebView2Loader.dll",
    "install-opencode-plugin.cmd",
    "tools/awr-opencode.ps1",
    "plugins/opencode/awr-bridge.js",
    "LICENSE",
    "THIRD_PARTY_NOTICES.md",
    "uninstall.exe",
  ]) {
    check(`setup.ps1 -Uninstall removed ${rel}`, !existsSync(path.join(setupDir, rel)));
  }
  for (const [name, expectedContent] of customDirSentinels) {
    const sentinelPath = path.join(setupDir, name);
    const survived =
      existsSync(sentinelPath) && readFileSync(sentinelPath, "utf8") === expectedContent;
    check(`setup.ps1 -Uninstall preserved ${name}`, survived);
  }
  if (setupBinariesRemoved) {
    for (const [name] of customDirSentinels) {
      const sentinelPath = path.join(setupDir, name);
      if (existsSync(sentinelPath)) unlinkSync(sentinelPath);
    }
    if (existsSync(setupDir) && readdirSync(setupDir).length === 0) {
      rmdirSync(setupDir);
    }
  }
  const setupUninstalled = await waitFor(
    () => !existsSync(setupDir) && !existsSync(startMenuDir),
    15000,
    "setup uninstall cleanup",
  );
  activeInstall = activeInstallAfterUninstallCheck(
    activeInstall,
    setupUninstall.status,
    lstatPresence(setupDir),
  );
  check("setup.ps1 uninstall cleanup wait completed", setupUninstalled);
  check("setup.ps1 -Uninstall removed install dir", !existsSync(setupDir));
  check("setup.ps1 -Uninstall removed start menu dir", !existsSync(startMenuDir));
  check("setup.ps1 -Uninstall removed desktop shortcut", !lstatPresence(desktopLink));
  check("setup.ps1 -Uninstall removed uninstall registry key", !registryKeyExists(hkcuKey));
  check("setup.ps1 -Uninstall removed app registry key", !registryKeyExists(appKey));
  check("setup.ps1 -Uninstall removed Run value", !runPropertyExists());
  checkFixedStateClear("setup.ps1 uninstall leaves all seven fixed process/window surfaces clear");
  const realDataFinal = snapshotRealData(realDataDir);
  checkSnapshot(
    "real LOCALAPPDATA scoped snapshot unchanged after setup.ps1 cycle (live logs and WebView2 contents excluded)",
    realDataBefore,
    realDataFinal,
  );
  const realPluginFinal = snapshotPluginSiblings(realPluginDir);
  checkSnapshot(
    "real OpenCode awr-bridge.js sibling snapshot unchanged after setup.ps1 cycle",
    realPluginBefore,
    realPluginFinal,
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

  phase = "cleanup";
  if (activeInstall) {
    try {
      const ownedUninstaller = path.join(activeInstall.dir, "uninstall.exe");
      if (!lstatPresence(ownedUninstaller)) {
        throw new Error("owned uninstall.exe is absent; fixed-state cleanup is unsafe");
      }
      const cleanup = runInstallerMutation("uninstall", activeInstall, ownedUninstaller, ["/S"]);
      if (cleanup.status === 0) {
        const trackedExits = [shellRun?.exit, daemonRun?.exit].filter(Boolean);
        await Promise.race([Promise.all(trackedExits), sleep(15000)]);
        await waitFor(
          () => {
            activeInstall = activeInstallAfterUninstallCheck(
              activeInstall,
              cleanup.status,
              lstatPresence(path.dirname(ownedUninstaller)),
            );
            return activeInstall === null && fixedStateConflicts().length === 0;
          },
          15000,
          "best-effort uninstall async surfaces",
        );
      }
      console.log(`best-effort owned uninstall exit=${cleanup.status} error=${cleanup.error}`);
      if (cleanup.status !== 0) exitCode = 1;
    } catch (error) {
      exitCode = 1;
      console.error(
        `SMOKE_CLEANUP_REFUSED ${error instanceof Error ? error.message : String(error)}`,
      );
    }
  }
  try {
    const leftovers = fixedStateConflicts();
    if (leftovers.length > 0) {
      exitCode = 1;
      console.error(`SMOKE_LEFTOVER_STATE ${JSON.stringify(leftovers)}`);
    }
  } catch (error) {
    exitCode = 1;
    console.error(
      `SMOKE_LEFTOVER_STATE UNVERIFIABLE ${error instanceof Error ? error.message : String(error)}`,
    );
  }

  try {
    rmSync(tmpRoot, { recursive: true, force: true });
    console.log(`TMP_CLEANED ${tmpRoot} exists=${existsSync(tmpRoot)}`);
  } catch (e) {
    exitCode = 1;
    console.log(`TMP_CLEAN_FAILED ${e.message}`);
  }
  try {
    preflight.lock.release();
  } catch (error) {
    exitCode = 1;
    console.error(error instanceof Error ? error.message : String(error));
  }
  console.log(`SMOKE_INSTALLER failures=${failures} phase=${phase}`);
  process.exit(failures > 0 ? 1 : exitCode);
}
