import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmSync,
  symlinkSync,
  unlinkSync,
  utimesSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { pathToFileURL } from "node:url";
import {
  GUARD,
  GUARD_CONSTANTS,
  REPO_ROOT,
  SMOKE,
  runRealSmokeEntrypoint,
  type VirtualWindows,
} from "./smoke-harness.ts";

const GUARD_URL = pathToFileURL(GUARD).href;
const APP_VERSION = GUARD_CONSTANTS.APP_VERSION;

interface JsResult {
  status: number | null;
  stdout: string;
  stderr: string;
}

function runJsResult(source: string, input?: unknown): JsResult {
  const script = `import * as guard from ${JSON.stringify(GUARD_URL)};\nconst input = JSON.parse(process.argv[1] ?? "null");\n${source}`;
  const result = spawnSync(
    process.execPath,
    ["--input-type=module", "-e", script, JSON.stringify(input ?? null)],
    {
      encoding: "utf8",
      timeout: 30_000,
      cwd: REPO_ROOT,
    },
  );
  assert.equal(result.error, undefined);
  return { status: result.status, stdout: result.stdout, stderr: result.stderr };
}

function runJs<T>(source: string, input?: unknown): T {
  const result = runJsResult(source, input);
  assert.equal(result.status, 0, result.stderr || result.stdout);
  return JSON.parse(result.stdout) as T;
}

function withTemp(run: (root: string) => void): void {
  const root = mkdtempSync(path.join(tmpdir(), "awr-smoke-guard-test-"));
  try {
    run(root);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

interface Snapshot {
  exists: boolean;
  entries: Record<string, string>;
}

function dataSnapshot(root: string): Snapshot {
  return runJs<Snapshot>(`console.log(JSON.stringify(guard.snapshotRealData(input)))`, root);
}

function pluginSnapshot(root: string): Snapshot {
  return runJs<Snapshot>(`console.log(JSON.stringify(guard.snapshotPluginSiblings(input)))`, root);
}

function differences(before: Snapshot, after: Snapshot): Array<{ path: string }> {
  return runJs<Array<{ path: string }>>(
    `console.log(JSON.stringify(guard.diffSnapshots(input.before, input.after)))`,
    { before, after },
  );
}

interface ProbeConfig {
  conflicts?: string[];
  fsErrors?: string[];
  psErrors?: string[];
  invalidOutput?: string;
  envOverrides?: Record<string, string>;
  omitEnv?: string[];
  knownFolderOverrides?: Record<string, string>;
}

interface ProbeIssue {
  code: string;
  surface: string;
  detail: string;
}

function probe(config: ProbeConfig = {}): { issues: ProbeIssue[]; calls: string[] } {
  return runJs<{ issues: ProbeIssue[]; calls: string[] }>(
    `
const config = input;
const calls = [];
const baseEnv = {
  APPDATA: "C:\\\\Users\\\\Smoke\\\\AppData\\\\Roaming",
  LOCALAPPDATA: "C:\\\\Users\\\\Smoke\\\\AppData\\\\Local",
  USERPROFILE: "C:\\\\Users\\\\Smoke",
  ...config.envOverrides,
};
for (const name of config.omitEnv ?? []) delete baseEnv[name];
const execFileSync = (exe, args, options) => {
  if (exe !== "powershell.exe" || !args.includes("-NonInteractive")) throw new Error("unsafe PowerShell invocation");
  const env = options.env;
  let surface = "process";
  let output = "FALSE\\r\\n";
  if (env.AWR_SMOKE_KNOWN_FOLDER) {
    surface = env.AWR_SMOKE_KNOWN_FOLDER;
    output = config.knownFolderOverrides?.[surface] ?? (surface === "Desktop" ? "C:\\\\Users\\\\Smoke\\\\Desktop" : "C:\\\\Users\\\\Smoke\\\\AppData\\\\Roaming\\\\Microsoft\\\\Windows\\\\Start Menu\\\\Programs");
  } else if (env.AWR_SMOKE_VALUE_NAME === "AgentWorkReceipt") {
    surface = "run";
  } else if (env.AWR_SMOKE_REGISTRY_PATH?.includes("\\\\Uninstall\\\\")) {
    surface = "uninstallKey";
  } else if (env.AWR_SMOKE_REGISTRY_PATH) {
    surface = "appKey";
  } else if (env.AWR_SMOKE_WINDOW_CLASS_A) {
    surface = "window";
  }
  calls.push(surface);
  if (config.psErrors?.includes(surface)) throw new Error("mock PowerShell failure");
  if (config.invalidOutput === surface) return Buffer.from("MAYBE\\r\\n", "utf8").toString("base64");
  if (config.conflicts?.includes(surface)) return Buffer.from("TRUE\\r\\n", "utf8").toString("base64");
  return Buffer.from(output, "utf8").toString("base64");
};
const lstatSync = (filePath) => {
  const surface = filePath.endsWith(".lnk") ? "desktop" : "startMenu";
  calls.push(surface);
  if (config.fsErrors?.includes(surface)) {
    const error = new Error("mock access denied");
    error.code = "EACCES";
    throw error;
  }
  if (config.conflicts?.includes(surface)) return { isSymbolicLink: () => true };
  const error = new Error("mock absent");
  error.code = "ENOENT";
  throw error;
};
const result = guard.probeSmokeSurfaces({ env: baseEnv, execFileSync, lstatSync });
console.log(JSON.stringify({ issues: result.issues, calls }));
`,
    config,
  );
}

void test("smoke guard and orchestration scripts pass Node syntax checks", () => {
  for (const file of [GUARD, SMOKE]) {
    const result = spawnSync(process.execPath, ["--check", file], { encoding: "utf8" });
    assert.equal(result.status, 0, result.stderr);
  }
});

void test("real guard entrypoint completes both uninstall cycles cleanly and releases its lock", async () => {
  const result = await runRealSmokeEntrypoint();
  assert.equal(result.exit, 0, result.logs);
  assert.equal(result.vfs.get(result.lockPath), undefined, "smoke lock must be released");
  assert.ok(
    result.logs.includes(
      "PASS direct uninstall leaves all seven fixed process/window surfaces clear",
    ),
  );
  assert.ok(
    result.logs.includes(
      "PASS setup.ps1 uninstall leaves all seven fixed process/window surfaces clear",
    ),
  );
  assert.ok(
    result.logs.includes(
      "PASS real LOCALAPPDATA scoped snapshot unchanged after custom-dir uninstall (live logs and WebView2 contents excluded)",
    ),
  );
  assert.ok(
    result.logs.includes(
      "PASS real OpenCode awr-bridge.js sibling snapshot unchanged after custom-dir uninstall",
    ),
  );
});

for (const cycle of ["direct", "setup"] as const) {
  for (const surface of ["process", "window"] as const) {
    void test(`${cycle} uninstall entrypoint fails nonzero on persistent ${surface} conflict`, async () => {
      const inject = (windows: VirtualWindows) => {
        if (surface === "process") {
          windows.addProcess("awr-notch.exe", "C:\\iso\\external\\awr-notch.exe", 999);
        } else {
          windows.windowClasses.add("AwrWebViewShellNotch");
        }
      };
      const result = await runRealSmokeEntrypoint({
        hooks:
          cycle === "direct" ? { afterDirectUninstall: inject } : { afterSetupUninstall: inject },
      });
      assert.notEqual(result.exit, 0, result.logs);
      const detectedSurface =
        surface === "process"
          ? "CONFLICT running awr-notch/awr-daemon process"
          : "CONFLICT global notch window";
      assert.ok(result.logs.includes(detectedSurface), result.logs);
      const label =
        cycle === "direct"
          ? "FAIL direct uninstall leaves all seven fixed process/window surfaces clear"
          : "FAIL setup.ps1 uninstall leaves all seven fixed process/window surfaces clear";
      assert.ok(result.logs.includes(label), result.logs);
    });
  }
}

for (const helperExternal of ["install", "remove", "reinstall"] as const) {
  void test(`real entrypoint refuses external app-key replacement before helper ${helperExternal}`, async () => {
    const result = await runRealSmokeEntrypoint({
      hooks: {
        onPhase(phase, windows, args) {
          if (phase !== "pre-helper-check") return;
          const { install, remove, status } = windows.helperCalls;
          const trigger =
            (helperExternal === "install" && install === 0 && args?.includes("install")) ||
            (helperExternal === "remove" &&
              install === 1 &&
              remove === 0 &&
              args?.includes("remove")) ||
            (helperExternal === "reinstall" &&
              install === 1 &&
              remove === 1 &&
              status === 1 &&
              args?.includes("install"));
          if (!trigger) return;
          const appKey = GUARD_CONSTANTS.SURFACES["appKey"]!;
          windows.setValue(appKey, "InstallDir", "String", "C:\\Users\\Real\\AgentWorkReceipt");
          windows.setValue(
            appKey,
            "InstalledOpenCodePlugin",
            "String",
            "C:\\Users\\Real\\.config\\opencode\\plugins\\awr-bridge.js",
          );
        },
      },
    });
    assert.notEqual(result.exit, 0, result.logs);
    assert.ok(result.logs.includes("SMOKE_FAILED"), result.logs);
    if (helperExternal === "install") {
      assert.deepEqual(result.helperCalls, { install: 0, remove: 0, status: 0 });
    } else if (helperExternal === "remove") {
      assert.deepEqual(result.helperCalls, { install: 1, remove: 0, status: 1 });
    } else {
      assert.deepEqual(result.helperCalls, { install: 1, remove: 1, status: 1 });
    }
  });
}

void test("final cleanup waits for deferred fixed-surface removal before auditing", async () => {
  const result = await runRealSmokeEntrypoint({
    hooks: {
      failDaemonSpawn: true,
      afterDirectUninstall(windows) {
        windows.deferredCleanup = true;
      },
    },
  });
  assert.notEqual(result.exit, 0, result.logs);
  assert.ok(result.windows.windowProbeCount >= 3, result.logs);
  assert.ok(!result.logs.includes("SMOKE_LEFTOVER_STATE"), result.logs);
  assert.ok(!result.logs.includes("SMOKE_CLEANUP_REFUSED"), result.logs);
});

void test("pre-install fixed-state re-check catches a late conflict and fails if removed", async () => {
  const conflict = "AwrWebViewShellNotch";
  const hooks = {
    onPhase(phase: string, windows: VirtualWindows) {
      if (phase === "pre-install-check") windows.windowClasses.add(conflict);
    },
    beforeInstall(_exe: string, _args: string[], windows: VirtualWindows) {
      windows.windowClasses.delete(conflict);
    },
  };
  const guarded = await runRealSmokeEntrypoint({ hooks });
  assert.notEqual(guarded.exit, 0, guarded.logs);
  assert.ok(guarded.logs.includes("SMOKE_PREFLIGHT_REFUSED"), guarded.logs);

  const unguarded = await runRealSmokeEntrypoint({
    hooks,
    patchEntrypoint: (source) => source.replace("assertSmokePreflightClear();", "void 0;"),
  });
  assert.equal(
    unguarded.exit,
    0,
    "test must detect removal of the pre-install fixed-state re-check",
  );
});

void test("uninstall ownership re-check catches a changed uninstall.exe immediately before execution", async () => {
  let injected = false;
  const hooks = {
    onPhase(phase: string, windows: VirtualWindows) {
      if (phase === "pre-uninstall-check" && !injected) {
        injected = true;
        const installExe = path.win32.join(
          windows.vfs.lastMkdtemp ?? "",
          "install",
          "uninstall.exe",
        );
        windows.vfs.addFile(installExe, "externally-replaced-uninstaller");
      }
    },
  };
  const guarded = await runRealSmokeEntrypoint({ hooks });
  assert.notEqual(guarded.exit, 0, guarded.logs);
  assert.ok(guarded.logs.includes("SMOKE_CLEANUP_REFUSED"), guarded.logs);

  const unguarded = await runRealSmokeEntrypoint({
    hooks,
    patchEntrypoint: (source) =>
      source.replace("!uninstallerFingerprintMatches(", "false && !uninstallerFingerprintMatches("),
  });
  assert.equal(unguarded.exit, 0, "test must detect removal of the uninstall.exe TOCTOU re-check");
});

void test("real-data snapshot wiring catches a real-data mutation and fails if disabled", async () => {
  let injected = false;
  const hooks = {
    beforeUninstall(_exe: string, _args: string[], windows: VirtualWindows) {
      if (injected) return;
      injected = true;
      windows.vfs.addFile(path.win32.join(windows.realDataDir, "state.json"), "external-mutation");
    },
  };
  const guarded = await runRealSmokeEntrypoint({ hooks });
  assert.notEqual(guarded.exit, 0, guarded.logs);
  assert.ok(
    guarded.logs.includes("FAIL real LOCALAPPDATA scoped snapshot unchanged"),
    guarded.logs,
  );

  const disabled = await runRealSmokeEntrypoint({
    hooks,
    patchEntrypoint: (source) =>
      source.replace(
        "const differences = diffSnapshots(before, after);",
        "const differences = [];",
      ),
  });
  assert.equal(disabled.exit, 0, "test must detect disabling snapshot comparisons");
});

void test("real-data plugin snapshot wiring catches an awr-bridge.js sibling mutation", async () => {
  let injected = false;
  const hooks = {
    beforeUninstall(_exe: string, _args: string[], windows: VirtualWindows) {
      if (injected) return;
      injected = true;
      windows.vfs.addFile(
        path.win32.join(windows.realPluginDir, "awr-bridge.js.removed"),
        "external",
      );
    },
  };
  const result = await runRealSmokeEntrypoint({ hooks });
  assert.notEqual(result.exit, 0, result.logs);
  assert.ok(result.logs.includes("FAIL real OpenCode awr-bridge.js sibling snapshot"), result.logs);
});

const conflictCases = [
  ["uninstallKey", "HKCU uninstall key"],
  ["appKey", "HKCU app key"],
  ["run", "Run\\AgentWorkReceipt"],
  ["desktop", "Desktop shortcut"],
  ["startMenu", "Start Menu folder"],
  ["process", "running awr-notch/awr-daemon process"],
  ["window", "global notch window"],
] as const;

for (const [conflict, surface] of conflictCases) {
  void test(`preflight refuses ${conflict} without short-circuiting other probes`, () => {
    const result = probe({ conflicts: [conflict] });
    assert.deepEqual(
      result.issues.map((item) => item.code),
      ["CONFLICT"],
    );
    assert.equal(result.issues[0]?.surface, surface);
    for (const expected of [
      "Desktop",
      "Programs",
      "uninstallKey",
      "appKey",
      "run",
      "process",
      "window",
      "desktop",
      "startMenu",
    ]) {
      assert.ok(result.calls.includes(expected), `missing probe ${expected}`);
    }
  });
}

void test("preflight reports all combined conflicts and remediation", () => {
  const conflicts = conflictCases.map(([name]) => name);
  const result = probe({ conflicts });
  assert.equal(result.issues.length, conflicts.length);
  const formatted = runJs<string>(
    `console.log(JSON.stringify(guard.formatPreflightIssues(input)))`,
    result.issues,
  );
  for (const [, surface] of conflictCases) assert.ok(formatted.includes(surface));
  assert.ok(formatted.includes("SMOKE_PREFLIGHT_REMEDIATION"));
});

void test("an empty Run value still counts as an existing property", () => {
  const result = probe({ conflicts: ["run"] });
  assert.equal(result.issues[0]?.surface, "Run\\AgentWorkReceipt");
  assert.ok(result.issues[0]?.detail.includes("including an empty value"));
});

void test("broken links use lstat presence and filesystem errors are unverifiable", () => {
  const broken = probe({ conflicts: ["desktop"] });
  assert.equal(broken.issues[0]?.code, "CONFLICT");
  const denied = probe({ fsErrors: ["desktop", "startMenu"] });
  assert.deepEqual(
    denied.issues.map((item) => item.code),
    ["UNVERIFIABLE", "UNVERIFIABLE"],
  );
  const genuineAbsence = runJs<boolean>(
    `const error = new Error("absent"); error.code = "ENOENT"; console.log(JSON.stringify(guard.lstatPresence("C:\\\\isolated\\\\missing", () => { throw error; })))`,
  );
  assert.equal(genuineAbsence, false);
});

void test("preflight rejects missing protected-path environment variables", () => {
  for (const name of ["APPDATA", "LOCALAPPDATA", "USERPROFILE"]) {
    const result = probe({ omitEnv: [name] });
    assert.ok(result.issues.some((item) => item.surface === name));
    assert.ok(result.calls.includes("run"));
    assert.ok(result.calls.includes("window"));
  }
});

for (const name of ["APPDATA", "LOCALAPPDATA", "USERPROFILE"]) {
  for (const value of ["", "relative/path"]) {
    void test(`preflight rejects ${name}=${JSON.stringify(value)}`, () => {
      const result = probe({ envOverrides: { [name]: value } });
      assert.ok(result.issues.some((item) => item.surface === name));
      assert.equal(result.calls.filter((call) => call === "process").length, 1);
      assert.equal(result.calls.filter((call) => call === "window").length, 1);
    });
  }
}

void test("known-folder paths must be nonempty absolute single values", () => {
  for (const value of ["", "relative\\Desktop", "C:\\Desktop\r\nextra"]) {
    const result = probe({ knownFolderOverrides: { Desktop: value } });
    assert.ok(result.issues.some((item) => item.surface === "desktopDir"));
  }
});

void test("real Windows PowerShell preserves non-ASCII paths and detects a disposable conflicting shortcut", () => {
  withTemp((root) => {
    const desktop = path.join(root, "æ¡Œé¢");
    const link = path.join(desktop, "Agent Work Receipt.lnk");
    mkdirSync(desktop);
    writeFileSync(link, "disposable-conflict");
    const result = runJs<{ decoded: string; conflict: boolean }>(
      `const decoded = guard.executePowerShell("Write-Output $env:AWR_SMOKE_TEST_PATH", { AWR_SMOKE_TEST_PATH: input.desktop }); console.log(JSON.stringify({ decoded, conflict: guard.lstatPresence(input.link) }))`,
      { desktop, link },
    );
    assert.equal(result.decoded, desktop);
    assert.equal(result.conflict, true);
  });
});

void test("PowerShell exceptions and invalid output fail closed without hiding later conflicts", () => {
  const result = probe({
    psErrors: ["appKey"],
    invalidOutput: "run",
    conflicts: ["window"],
  });
  assert.ok(
    result.issues.some((item) => item.surface === "HKCU app key" && item.code === "UNVERIFIABLE"),
  );
  assert.ok(
    result.issues.some(
      (item) => item.surface === "Run\\AgentWorkReceipt" && item.code === "UNVERIFIABLE",
    ),
  );
  assert.ok(
    result.issues.some(
      (item) => item.surface === "global notch window" && item.code === "CONFLICT",
    ),
  );
});

void test("real smoke entrypoint refuses before lock, temp creation, or installer spawn", () => {
  const source = `
import vm from "node:vm";
import path from "node:path";
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
const smokePath = process.argv[1];
const calls = { preflight: 0, lock: 0, temp: 0, spawn: 0, exit: [] };
const context = vm.createContext({
  console: { log() {}, error() {} },
  process: {
    env: {},
    exit(code) { calls.exit.push(code); throw new Error("EXPECTED_EXIT_" + code); },
  },
});
function synthetic(identifier, values) {
  return new vm.SyntheticModule(Object.keys(values), function() {
    for (const [name, value] of Object.entries(values)) this.setExport(name, value);
  }, { context, identifier });
}
class ForcedRefusal extends Error {}
const noop = () => { throw new Error("unexpected post-refusal call"); };
const guard = {
  APP_VERSION: "0.1.0", SURFACES: {}, SmokePreflightError: ForcedRefusal,
  preflightSmoke() { calls.preflight++; throw new ForcedRefusal("forced dirty state"); },
  acquireSmokeLock() { calls.lock++; },
  activeInstallAfterUninstallCheck: noop, appKeyOwnership: noop, assertSmokePreflightClear: noop,
  probeSmokeSurfaces: noop, diffSnapshots: noop, executePowerShell: noop,
  fingerprintUninstaller: noop, getRunValue: noop, installedComponentManifestsEqual: noop,
  lstatPresence: noop, postClose: noop,
  registryKeyExists: noop, registryValue: noop,
  runOwnedUninstall: noop, runPropertyExists: noop, shortcutTarget: noop,
  snapshotInstalledComponents: noop, snapshotPluginSiblings: noop, snapshotRealData: noop,
  uninstallKeyOwnership: noop, uninstallerFingerprintMatches: noop,
  uninstallKeySnapshotsEqual: noop, validateOwnership: noop,
};
const fs = {
  existsSync: noop, lstatSync: noop, mkdirSync: noop,
  mkdtempSync() { calls.temp++; return "unused"; },
  readdirSync: noop, readFileSync: noop, realpathSync: noop, rmdirSync: noop, rmSync: noop, statSync: noop,
  unlinkSync: noop, writeFileSync: noop,
};
const child = {
  spawn() { calls.spawn++; }, spawnSync() { calls.spawn++; }, execFileSync() { calls.spawn++; },
};
const modules = {
  "node:child_process": child,
  "node:crypto": { createHash: noop },
  "node:fs": fs,
  "node:os": { tmpdir: () => "C:\\\\isolated-temp" },
  "node:path": { default: path },
  "node:url": { fileURLToPath: () => smokePath },
  "./smoke-guard.mjs": guard,
};
const entrypoint = new vm.SourceTextModule(readFileSync(smokePath, "utf8"), {
  context,
  identifier: pathToFileURL(smokePath).href,
  initializeImportMeta(meta) { meta.url = pathToFileURL(smokePath).href; },
});
await entrypoint.link(async (specifier) => {
  const module = modules[specifier];
  if (!module) throw new Error("unexpected import " + specifier);
  return synthetic(specifier, module);
});
try { await entrypoint.evaluate(); } catch (error) {
  if (!String(error).includes("EXPECTED_EXIT_2")) throw error;
}
console.log(JSON.stringify(calls));
`;
  const result = spawnSync(
    process.execPath,
    ["--experimental-vm-modules", "--input-type=module", "-e", source, SMOKE],
    { encoding: "utf8", timeout: 30_000, cwd: REPO_ROOT },
  );
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(JSON.parse(result.stdout), {
    preflight: 1,
    lock: 0,
    temp: 0,
    spawn: 0,
    exit: [2],
  });
});

void test("real dirty preflight never attempts lock acquisition", () => {
  const result = runJs<{ refused: boolean; lockCalls: number }>(
    `
let lockCalls = 0;
let refused = false;
try {
  guard.preflightSmoke({
    env: { APPDATA: "C:\\\\A", LOCALAPPDATA: "C:\\\\B", USERPROFILE: "C:\\\\C" },
    execFileSync(exe, args, options) {
      const output = options.env.AWR_SMOKE_KNOWN_FOLDER ? (options.env.AWR_SMOKE_KNOWN_FOLDER === "Desktop" ? "C:\\\\Desktop" : "C:\\\\Programs") : (options.env.AWR_SMOKE_REGISTRY_PATH?.includes("AgentWorkReceipt") && !options.env.AWR_SMOKE_VALUE_NAME ? "TRUE" : "FALSE");
      return Buffer.from(output, "utf8").toString("base64");
    },
    lstatSync() { const error = new Error("absent"); error.code = "ENOENT"; throw error; },
    openSync() { lockCalls++; return 1; },
  });
} catch { refused = true; }
console.log(JSON.stringify({ refused, lockCalls }));
`,
  );
  assert.deepEqual(result, { refused: true, lockCalls: 0 });
});

void test("atomic lock refuses existing/stale runs and only its owner releases it", () => {
  withTemp((root) => {
    const lockPath = path.join(root, "smoke.lock");
    writeFileSync(lockPath, "stale");
    const existing = runJsResult(`guard.acquireSmokeLock({ lockPath: input })`, lockPath);
    assert.notEqual(existing.status, 0);
    assert.ok(existing.stderr.includes("installer smoke lock"));
    unlinkSync(lockPath);

    const result = runJs<{
      secondRefused: boolean;
      lockAbsentAfterRelease: boolean;
      replacedRefused: boolean;
    }>(
      `
import { existsSync, readFileSync, writeFileSync } from "node:fs";
const first = guard.acquireSmokeLock({ lockPath: input });
let secondRefused = false;
try { guard.acquireSmokeLock({ lockPath: input }) } catch { secondRefused = true; }
first.release();
const lockAbsentAfterRelease = !existsSync(input);
const second = guard.acquireSmokeLock({ lockPath: input });
const record = JSON.parse(readFileSync(input, "utf8"));
writeFileSync(input, JSON.stringify({ ...record, token: "external-replacement" }));
let replacedRefused = false;
try { second.release() } catch { replacedRefused = true; }
console.log(JSON.stringify({ secondRefused, lockAbsentAfterRelease, replacedRefused }));
`,
      lockPath,
    );
    assert.deepEqual(result, {
      secondRefused: true,
      lockAbsentAfterRelease: true,
      replacedRefused: true,
    });
    assert.equal(readFileSync(lockPath, "utf8").includes("external-replacement"), true);
  });
});

void test("lock release cannot delete an incoming owner between verification and deletion", () => {
  withTemp((root) => {
    const lockPath = path.join(root, "smoke.lock");
    const result = runJs<{ lockIntactForIncomingOwner: boolean; quarantineCount: number }>(
      `
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
const lock = guard.acquireSmokeLock({
  lockPath: input,
  readFileSync(filePath, encoding) {
    const result = readFileSync(filePath, encoding);
    // Replace the public lock after ownership verification but before deletion.
    writeFileSync(input, JSON.stringify({ pid: 999, token: "incoming-owner" }));
    return result;
  },
});
lock.release();
const names = readdirSync(path.dirname(input));
console.log(JSON.stringify({
  lockIntactForIncomingOwner: existsSync(input) && JSON.parse(readFileSync(input, "utf8")).token === "incoming-owner",
  quarantineCount: names.filter((name) => name.includes(".release")).length,
}));
`,
      lockPath,
    );
    assert.deepEqual(result, {
      lockIntactForIncomingOwner: true,
      quarantineCount: 0,
    });
  });
});

const nestedMutations = ["edit", "touch", "rename", "delete", "create", "type"] as const;

for (const mutation of nestedMutations) {
  void test(`recursive data snapshot detects nested ${mutation}`, () => {
    withTemp((root) => {
      const nested = path.join(root, "nested");
      mkdirSync(nested);
      const file = path.join(nested, "state.txt");
      writeFileSync(file, "before");
      const before = dataSnapshot(root);
      if (mutation === "edit") {
        const stat = readFileSync(file);
        assert.equal(stat.toString(), "before");
        writeFileSync(file, "after!");
        const date = new Date("2020-01-01T00:00:00Z");
        utimesSync(file, date, date);
      } else if (mutation === "touch") {
        utimesSync(file, new Date("2021-01-01"), new Date("2021-01-01"));
      } else if (mutation === "rename") {
        renameSync(file, path.join(nested, "renamed.txt"));
      } else if (mutation === "delete") {
        unlinkSync(file);
      } else if (mutation === "create") {
        writeFileSync(path.join(nested, "created.txt"), "new");
      } else {
        unlinkSync(file);
        mkdirSync(file);
      }
      const after = dataSnapshot(root);
      assert.ok(differences(before, after).length > 0, mutation);
    });
  });
}

void test("real __proto__ files and directories detect create, delete, rename, and type changes", () => {
  withTemp((root) => {
    const magic = path.join(root, "__proto__");
    const renamed = path.join(root, "__proto__.renamed");
    const empty = dataSnapshot(root);
    writeFileSync(magic, "one");
    const created = dataSnapshot(root);
    assert.equal(Object.prototype.hasOwnProperty.call(created.entries, "__proto__"), true);
    assert.ok(differences(empty, created).some((item) => item.path === "__proto__"));
    renameSync(magic, renamed);
    const afterRename = dataSnapshot(root);
    assert.ok(differences(created, afterRename).some((item) => item.path === "__proto__"));
    renameSync(renamed, magic);
    const restored = dataSnapshot(root);
    unlinkSync(magic);
    const deleted = dataSnapshot(root);
    assert.ok(differences(restored, deleted).some((item) => item.path === "__proto__"));
    mkdirSync(magic);
    const directory = dataSnapshot(root);
    assert.ok(differences(deleted, directory).some((item) => item.path === "__proto__"));
    rmSync(magic, { recursive: true });
    const directoryDeleted = dataSnapshot(root);
    assert.ok(differences(directory, directoryDeleted).some((item) => item.path === "__proto__"));
    writeFileSync(magic, "file-again");
    const fileAgain = dataSnapshot(root);
    unlinkSync(magic);
    mkdirSync(magic);
    const changedType = dataSnapshot(root);
    assert.ok(differences(fileAgain, changedType).some((item) => item.path === "__proto__"));
    for (const name of ["constructor", "prototype"]) {
      const before = dataSnapshot(root);
      writeFileSync(path.join(root, name), name);
      const after = dataSnapshot(root);
      assert.equal(Object.prototype.hasOwnProperty.call(after.entries, name), true);
      assert.ok(differences(before, after).some((item) => item.path === name));
    }
  });
});

void test("real __proto__ changes inside matching plugin directories are visible", () => {
  withTemp((root) => {
    const sibling = path.join(root, "awr-bridge.js.d");
    const magic = path.join(sibling, "__proto__");
    mkdirSync(sibling);
    const empty = pluginSnapshot(root);
    writeFileSync(magic, "one");
    const created = pluginSnapshot(root);
    assert.equal(
      Object.prototype.hasOwnProperty.call(created.entries, "awr-bridge.js.d/__proto__"),
      true,
    );
    assert.ok(
      differences(empty, created).some((item) => item.path === "awr-bridge.js.d/__proto__"),
    );
    unlinkSync(magic);
    mkdirSync(magic);
    const changedType = pluginSnapshot(root);
    assert.ok(differences(created, changedType).length > 0);
    renameSync(magic, path.join(sibling, "constructor"));
    assert.ok(differences(changedType, pluginSnapshot(root)).length > 0);
  });
});

void test("content hash detects same-metadata edits and diffs never expose file contents", () => {
  withTemp((root) => {
    const file = path.join(root, "nested.txt");
    writeFileSync(file, "AAAA");
    const date = new Date("2022-02-02T00:00:00Z");
    utimesSync(file, date, date);
    const before = dataSnapshot(root);
    writeFileSync(file, "BBBB");
    utimesSync(file, date, date);
    const after = dataSnapshot(root);
    const diff = differences(before, after);
    assert.equal(diff.length, 1);
    assert.ok(!JSON.stringify(diff).includes("AAAA"));
    assert.ok(!JSON.stringify(diff).includes("BBBB"));
  });
});

void test("distinct representable mtimeMs values never collapse", () => {
  const pairs = [
    [1000, 1000.0001],
    [1797968739950.458, 1797968739950.4583],
  ];
  for (const [beforeMtime, afterMtime] of pairs) {
    const result = runJs<{ count: number; serialized: string }>(
      `
const snapshot = (mtimeMs) => guard.snapshotRealData("C:\\\\isolated", {
  lstatSync(filePath) {
    const directory = filePath === "C:\\\\isolated";
    return { isSymbolicLink: () => false, isDirectory: () => directory, isFile: () => !directory, size: 1, mtimeMs };
  },
  readdirSync: () => ["state.txt"],
  readFileSync: () => "same-content",
});
const before = snapshot(input[0]);
const after = snapshot(input[1]);
console.log(JSON.stringify({ count: guard.diffSnapshots(before, after).length, serialized: after.entries["state.txt"] }));
`,
      [beforeMtime, afterMtime],
    );
    assert.equal(result.count, 1);
    assert.ok(result.serialized.includes(`mtime=${String(afterMtime)};`));
  }
});

void test("snapshots never recurse through junctions or links", () => {
  withTemp((root) => {
    const target = path.join(root, "target");
    const watched = path.join(root, "watched");
    mkdirSync(target);
    mkdirSync(watched);
    writeFileSync(path.join(target, "secret.txt"), "one");
    symlinkSync(target, path.join(watched, "linked"), "junction");
    const before = dataSnapshot(watched);
    assert.ok(before.entries["linked"]?.startsWith("link:"));
    assert.equal(before.entries["linked/secret.txt"], undefined);
    writeFileSync(path.join(target, "secret.txt"), "two");
    const after = dataSnapshot(watched);
    assert.deepEqual(differences(before, after), []);
  });
});

void test("live files are presence-only while WebView2 records immediate names only", () => {
  withTemp((root) => {
    const webview = path.join(root, "webview2-profile");
    mkdirSync(webview);
    mkdirSync(path.join(webview, "EBWebView"));
    writeFileSync(path.join(webview, "EBWebView", "state"), "one");
    writeFileSync(path.join(root, "journal.sqlite"), "one");
    writeFileSync(path.join(root, "opencode-spool.jsonl.2"), "one");
    const before = dataSnapshot(root);
    writeFileSync(path.join(root, "journal.sqlite"), "two");
    writeFileSync(path.join(root, "opencode-spool.jsonl.2"), "two");
    writeFileSync(path.join(webview, "EBWebView", "state"), "two");
    assert.deepEqual(differences(before, dataSnapshot(root)), []);
    writeFileSync(path.join(webview, "new-child"), "new");
    assert.ok(
      differences(before, dataSnapshot(root)).some((item) => item.path === "webview2-profile"),
    );
    unlinkSync(path.join(root, "journal.sqlite"));
    assert.ok(
      differences(before, dataSnapshot(root)).some((item) => item.path === "journal.sqlite"),
    );
  });
});

void test("plugin snapshot covers content, mtime, backups, deletion, and ignores unrelated files", () => {
  withTemp((root) => {
    const plugin = path.join(root, "awr-bridge.js");
    const backup = path.join(root, "awr-bridge.js.removed");
    const unrelated = path.join(root, "other.js");
    writeFileSync(plugin, "one");
    writeFileSync(backup, "backup");
    writeFileSync(unrelated, "one");
    const before = pluginSnapshot(root);
    assert.deepEqual(Object.keys(before.entries).sort(), [
      "awr-bridge.js",
      "awr-bridge.js.removed",
    ]);
    writeFileSync(unrelated, "two");
    assert.deepEqual(differences(before, pluginSnapshot(root)), []);
    writeFileSync(plugin, "two");
    assert.ok(
      differences(before, pluginSnapshot(root)).some((item) => item.path === "awr-bridge.js"),
    );
    const contentBaseline = pluginSnapshot(root);
    utimesSync(plugin, new Date("2024-01-01"), new Date("2024-01-01"));
    assert.ok(differences(contentBaseline, pluginSnapshot(root)).length > 0);
    unlinkSync(backup);
    assert.ok(
      differences(contentBaseline, pluginSnapshot(root)).some(
        (item) => item.path === "awr-bridge.js.removed",
      ),
    );
    writeFileSync(path.join(root, "awr-bridge.js.tmp"), "temp");
    assert.ok(
      differences(contentBaseline, pluginSnapshot(root)).some(
        (item) => item.path === "awr-bridge.js.tmp",
      ),
    );
  });
});

void test("Windows-case plugin variants detect creation, modification, backups, and deletion", () => {
  withTemp((root) => {
    const upper = path.join(root, "AWR-BRIDGE.JS");
    const backup = path.join(root, "AwR-BrIdGe.Js.ReMoVeD");
    const empty = pluginSnapshot(root);
    writeFileSync(upper, "one");
    writeFileSync(backup, "backup");
    const created = pluginSnapshot(root);
    assert.deepEqual(Object.keys(created.entries).sort(), [
      "AWR-BRIDGE.JS",
      "AwR-BrIdGe.Js.ReMoVeD",
    ]);
    assert.equal(differences(empty, created).length, 2);
    writeFileSync(upper, "two");
    const modified = pluginSnapshot(root);
    assert.ok(differences(created, modified).some((item) => item.path === "AWR-BRIDGE.JS"));
    unlinkSync(backup);
    const backupDeleted = pluginSnapshot(root);
    assert.ok(
      differences(modified, backupDeleted).some((item) => item.path === "AwR-BrIdGe.Js.ReMoVeD"),
    );
    unlinkSync(upper);
    assert.ok(
      differences(backupDeleted, pluginSnapshot(root)).some(
        (item) => item.path === "AWR-BRIDGE.JS",
      ),
    );
  });
});

void test("plugin directory siblings recursively detect nested content, touch, rename, create, delete, and type changes", () => {
  withTemp((root) => {
    const sibling = path.join(root, "awr-bridge.js.d");
    const nested = path.join(sibling, "nested");
    const file = path.join(nested, "state.txt");
    mkdirSync(nested, { recursive: true });
    writeFileSync(file, "one");
    let before = pluginSnapshot(root);
    const expectChange = (label: string) => {
      const after = pluginSnapshot(root);
      assert.ok(differences(before, after).length > 0, label);
      before = after;
    };
    writeFileSync(file, "two");
    expectChange("content");
    utimesSync(file, new Date("2020-01-01"), new Date("2020-01-01"));
    expectChange("mtime");
    renameSync(file, path.join(nested, "renamed.txt"));
    expectChange("rename");
    writeFileSync(path.join(nested, "created.txt"), "new");
    expectChange("create");
    unlinkSync(path.join(nested, "created.txt"));
    expectChange("delete");
    unlinkSync(path.join(nested, "renamed.txt"));
    mkdirSync(path.join(nested, "renamed.txt"));
    expectChange("type");
  });
});

void test("plugin directory recursion never follows links", () => {
  withTemp((root) => {
    const sibling = path.join(root, "awr-bridge.js.d");
    const target = path.join(root, "target");
    mkdirSync(sibling);
    mkdirSync(target);
    writeFileSync(path.join(target, "secret.txt"), "one");
    symlinkSync(target, path.join(sibling, "linked"), "junction");
    const before = pluginSnapshot(root);
    assert.ok(before.entries["awr-bridge.js.d/linked"]?.startsWith("link:"));
    assert.equal(before.entries["awr-bridge.js.d/linked/secret.txt"], undefined);
    writeFileSync(path.join(target, "secret.txt"), "two");
    assert.deepEqual(differences(before, pluginSnapshot(root)), []);
  });
});

void test("snapshot stat, read, and readdir failures are UNVERIFIABLE instead of stable entries", () => {
  const cases = [
    `guard.snapshotRealData("C:\\\\isolated", { lstatSync: () => { const e = new Error("denied"); e.code = "EACCES"; throw e; } })`,
    `guard.snapshotPluginSiblings("C:\\\\isolated", { lstatSync: () => { const e = new Error("denied"); e.code = "EACCES"; throw e; } })`,
  ];
  for (const source of cases) {
    const result = runJsResult(source);
    assert.notEqual(result.status, 0);
    assert.ok(result.stderr.includes("UNVERIFIABLE"));
  }
  withTemp((root) => {
    writeFileSync(path.join(root, "file.txt"), "secret");
    const readFailure = runJsResult(
      `guard.snapshotRealData(input, { readFileSync: () => { throw new Error("read failed") } })`,
      root,
    );
    assert.notEqual(readFailure.status, 0);
    assert.ok(readFailure.stderr.includes("UNVERIFIABLE read file.txt"));
    const readdirFailure = runJsResult(
      `guard.snapshotPluginSiblings(input, { readdirSync: () => { throw new Error("readdir failed") } })`,
      root,
    );
    assert.notEqual(readdirFailure.status, 0);
    assert.ok(readdirFailure.stderr.includes("UNVERIFIABLE OpenCode plugin directory"));
  });
});

interface UninstallKeySnapshot {
  present: boolean;
  values?: Array<{ name: string; type: string; value: unknown }>;
  subkeys?: string[];
}

interface OwnershipManifest {
  installDir: string;
  shellExe: string;
  uninstallExe: string;
  helperExe: string;
  registrations: Record<string, string>;
  uninstallKey: UninstallKeySnapshot;
  uninstallKeyBaseline: UninstallKeySnapshot;
  appKey: {
    present: boolean;
    installDir?: string;
    pluginPresent?: boolean;
    pluginPath?: string | null;
    unexpectedValues?: string[];
    subkeys?: string[];
  };
  allowedPluginPaths: string[];
  uninstallerBaseline: Record<string, string>;
  uninstallerCurrent: Record<string, string>;
  componentBaseline: { entries: Record<string, string> };
  componentCurrent: { entries: Record<string, string> };
  expectDesktop: boolean;
  expectRun: boolean;
  runPresent: boolean;
  runValue: string;
  shortcuts: Record<string, string | null>;
}

function expectedUninstallKey(
  installDir: string,
  shellExe: string,
  uninstallExe: string,
): UninstallKeySnapshot {
  const strings: Record<string, string> = {
    DisplayName: "Agent Work Receipt",
    DisplayVersion: APP_VERSION,
    Publisher: "Agent Work Receipt",
    InstallLocation: installDir,
    DisplayIcon: `${shellExe},0`,
    UninstallString: `"${uninstallExe}"`,
    QuietUninstallString: `"${uninstallExe}" /S`,
  };
  return {
    present: true,
    values: [
      ...Object.entries(strings).map(([name, value]) => ({ name, type: "String", value })),
      { name: "EstimatedSize", type: "DWord", value: 1 },
      { name: "NoModify", type: "DWord", value: 1 },
      { name: "NoRepair", type: "DWord", value: 1 },
    ],
    subkeys: [],
  };
}

function ownershipManifest(): OwnershipManifest {
  const installDir = "C:\\Temp\\awr-smoke-unique\\install";
  const shellExe = `${installDir}\\awr-notch.exe`;
  const uninstallExe = `${installDir}\\uninstall.exe`;
  return {
    installDir,
    shellExe,
    uninstallExe,
    helperExe: `${installDir}\\install-opencode-plugin.cmd`,
    registrations: {
      DisplayName: "Agent Work Receipt",
      DisplayVersion: APP_VERSION,
      Publisher: "Agent Work Receipt",
      InstallLocation: installDir,
      UninstallString: `"${uninstallExe}"`,
      QuietUninstallString: `"${uninstallExe}" /S`,
      DisplayIcon: `${shellExe},0`,
      EstimatedSize: "1",
      NoModify: "1",
      NoRepair: "1",
    },
    uninstallKey: expectedUninstallKey(installDir, shellExe, uninstallExe),
    uninstallKeyBaseline: expectedUninstallKey(installDir, shellExe, uninstallExe),
    appKey: {
      present: true,
      installDir,
      pluginPresent: false,
      pluginPath: null,
      unexpectedValues: [],
      subkeys: [],
    },
    allowedPluginPaths: [`${installDir}\\..\\smoke-profile\\awr-bridge.js`],
    uninstallerBaseline: { dev: "1", ino: "2", size: "3", sha256: "abc" },
    uninstallerCurrent: { dev: "1", ino: "2", size: "3", sha256: "abc" },
    componentBaseline: { entries: { static: "same" } },
    componentCurrent: { entries: { static: "same" } },
    expectDesktop: true,
    expectRun: true,
    runPresent: true,
    runValue: `"${shellExe}"`,
    shortcuts: {
      desktop: shellExe,
      startMenu: shellExe,
      helper: `${installDir}\\install-opencode-plugin.cmd`,
      uninstall: uninstallExe,
    },
  };
}

void test("ownership accepts only the current smoke registration and matching shortcut targets", () => {
  const result = runJs<{ ok: boolean; issues: string[] }>(
    `console.log(JSON.stringify(guard.validateOwnership(input)))`,
    ownershipManifest(),
  );
  assert.equal(result.ok, true, result.issues.join("; "));
});

void test("extra, changed, mistyped, missing, or subkey uninstall-registry state prevents spawn without leaking values", () => {
  const cases = [
    "extra",
    "projectionExtra",
    "changed",
    "estimated",
    "mistyped",
    "missing",
    "subkey",
  ];
  for (const mutation of cases) {
    const manifest = ownershipManifest();
    const values = manifest.uninstallKey.values;
    assert.ok(values);
    if (mutation === "extra") {
      values.push({ name: "ExternalUserValue", type: "String", value: "must-not-be-deleted" });
      manifest.registrations.ExternalUserValue = "must-not-be-deleted";
    } else if (mutation === "projectionExtra") {
      manifest.registrations.ExternalUserValue = "must-not-be-deleted";
    } else if (mutation === "changed") {
      const entry = values.find((entry) => entry.name === "DisplayName");
      assert.ok(entry);
      entry.value = "external replacement";
    } else if (mutation === "estimated") {
      const entry = values.find((entry) => entry.name === "EstimatedSize");
      assert.ok(entry);
      entry.value = 2;
    } else if (mutation === "mistyped") {
      const entry = values.find((entry) => entry.name === "NoModify");
      assert.ok(entry);
      entry.type = "String";
      entry.value = "1";
    } else if (mutation === "missing") {
      manifest.uninstallKey.values = values.filter((entry) => entry.name !== "DisplayIcon");
    } else {
      manifest.uninstallKey.subkeys = ["ExternalSubkey"];
    }
    const result = runJs<{ ok: boolean; spawnCalls: number; issues: string[] }>(
      `let spawnCalls = 0; let ownership; try { guard.runOwnedUninstall(() => guard.validateOwnership(input), () => { spawnCalls++; }); ownership = { ok: true, issues: [] }; } catch (error) { ownership = { ok: false, issues: [String(error)] }; } console.log(JSON.stringify({ ...ownership, spawnCalls }))`,
      manifest,
    );
    assert.equal(result.ok, false, mutation);
    assert.equal(result.spawnCalls, 0, mutation);
    assert.ok(!JSON.stringify(result).includes("must-not-be-deleted"));
    assert.ok(!JSON.stringify(result).includes("external replacement"));
  }
});

void test("app-key replacement, unexpected state, or external plugin path prevents uninstaller spawn", () => {
  const mutations = [
    "missing",
    "externalInstallDir",
    "unexpectedValue",
    "subkey",
    "externalPlugin",
  ];
  for (const mutation of mutations) {
    const manifest = ownershipManifest();
    if (mutation === "missing") {
      manifest.appKey = { present: false };
    } else if (mutation === "externalInstallDir") {
      manifest.appKey.installDir = "C:\\Users\\Real\\AgentWorkReceipt";
    } else if (mutation === "unexpectedValue") {
      manifest.appKey.unexpectedValues = ["ExternalValue"];
    } else if (mutation === "subkey") {
      manifest.appKey.subkeys = ["ExternalSubkey"];
    } else {
      manifest.appKey.pluginPresent = true;
      manifest.appKey.pluginPath = "C:\\Users\\Real\\.config\\opencode\\plugins\\awr-bridge.js";
    }
    const result = runJs<{ ok: boolean; spawnCalls: number; issues: string[] }>(
      `let spawnCalls = 0; let ownership; try { guard.runOwnedUninstall(() => guard.validateOwnership(input), () => { spawnCalls++; }); ownership = { ok: true, issues: [] }; } catch (error) { ownership = { ok: false, issues: [String(error)] }; } console.log(JSON.stringify({ ...ownership, spawnCalls }))`,
      manifest,
    );
    assert.equal(result.ok, false, mutation);
    assert.equal(result.spawnCalls, 0, mutation);
    assert.ok(
      result.issues.some(
        (item) => item.includes("app key") || item.includes("InstalledOpenCodePlugin"),
      ),
    );
  }
});

void test("deleted, replaced, extra, or type-changed static components prevent uninstall spawn", () => {
  for (const mutation of ["delete", "content", "type", "extra"]) {
    withTemp((root) => {
      for (const relative of GUARD_CONSTANTS.REQUIRED_INSTALL_FILES) {
        const file = path.join(root, ...relative.split("/"));
        mkdirSync(path.dirname(file), { recursive: true });
        writeFileSync(file, `payload:${relative}`);
      }
      const baseline = runJs<{ entries: Record<string, string> }>(
        `console.log(JSON.stringify(guard.snapshotInstalledComponents(input)))`,
        root,
      );
      if (mutation === "delete") unlinkSync(path.join(root, "awr-notch.exe"));
      else if (mutation === "content") writeFileSync(path.join(root, "awr-daemon.exe"), "replaced");
      else if (mutation === "extra") writeFileSync(path.join(root, "unexpected.dll"), "external");
      else {
        unlinkSync(path.join(root, "WebView2Loader.dll"));
        mkdirSync(path.join(root, "WebView2Loader.dll"));
      }
      const manifest = ownershipManifest();
      manifest.componentBaseline = baseline;
      const result = runJs<{ ok: boolean; spawnCalls: number }>(
        `
let spawnCalls = 0;
let ok = false;
try {
  const current = guard.snapshotInstalledComponents(input.root);
  const manifest = input.manifest;
  manifest.componentCurrent = current;
  guard.runOwnedUninstall(() => guard.validateOwnership(manifest), () => { spawnCalls++; });
  ok = true;
} catch {}
console.log(JSON.stringify({ ok, spawnCalls }));
`,
        { root, manifest },
      );
      assert.equal(result.ok, false, mutation);
      assert.equal(result.spawnCalls, 0, mutation);
    });
  }
});

void test("runtime WebView2 state does not invalidate the static component manifest", () => {
  withTemp((root) => {
    for (const relative of GUARD_CONSTANTS.REQUIRED_INSTALL_FILES) {
      const file = path.join(root, ...relative.split("/"));
      mkdirSync(path.dirname(file), { recursive: true });
      writeFileSync(file, relative);
    }
    const baseline = runJs<{ entries: Record<string, string> }>(
      `console.log(JSON.stringify(guard.snapshotInstalledComponents(input)))`,
      root,
    );
    mkdirSync(path.join(root, "webview2-profile", "EBWebView"), { recursive: true });
    writeFileSync(path.join(root, "webview2-profile", "EBWebView", "state"), "runtime");
    const current = runJs<{ entries: Record<string, string> }>(
      `console.log(JSON.stringify(guard.snapshotInstalledComponents(input)))`,
      root,
    );
    const equal = runJs<boolean>(
      `console.log(JSON.stringify(guard.installedComponentManifestsEqual(input.before, input.after)))`,
      { before: baseline, after: current },
    );
    assert.equal(equal, true);
  });
});

void test("expectedDataFiles stays opt-in and verifies exact sentinel files", () => {
  withTemp((root) => {
    for (const relative of GUARD_CONSTANTS.REQUIRED_INSTALL_FILES) {
      const file = path.join(root, ...relative.split("/"));
      mkdirSync(path.dirname(file), { recursive: true });
      writeFileSync(file, relative);
    }
    const sentinel = path.join(root, "journal.sqlite");
    writeFileSync(sentinel, "unrelated-db-v1");
    const rejectedByDefault = runJsResult(`guard.snapshotInstalledComponents(input)`, root);
    assert.notEqual(rejectedByDefault.status, 0);
    assert.ok(rejectedByDefault.stderr.includes("UNVERIFIABLE installed static component set"));

    const baseline = runJs<{ entries: Record<string, string> }>(
      `console.log(JSON.stringify(guard.snapshotInstalledComponents(input, { expectedDataFiles: ["journal.sqlite"] })))`,
      root,
    );
    assert.ok(baseline.entries["journal.sqlite"]?.startsWith("file:"));

    writeFileSync(sentinel, "unrelated-db-v2");
    const tampered = runJs<{ entries: Record<string, string> }>(
      `console.log(JSON.stringify(guard.snapshotInstalledComponents(input, { expectedDataFiles: ["journal.sqlite"] })))`,
      root,
    );
    const equalAfterTamper = runJs<boolean>(
      `console.log(JSON.stringify(guard.installedComponentManifestsEqual(input.before, input.after)))`,
      { before: baseline, after: tampered },
    );
    assert.equal(equalAfterTamper, false);

    const missing = runJsResult(
      `guard.snapshotInstalledComponents(input, { expectedDataFiles: ["journal.sqlite", "notch-prefs.json"] })`,
      root,
    );
    assert.notEqual(missing.status, 0);
    assert.ok(missing.stderr.includes("UNVERIFIABLE expected data file missing"));

    writeFileSync(path.join(root, "unexpected.dll"), "extra");
    const extraRejected = runJsResult(
      `guard.snapshotInstalledComponents(input, { expectedDataFiles: ["journal.sqlite"] })`,
      root,
    );
    assert.notEqual(extraRejected.status, 0);
    assert.ok(extraRejected.stderr.includes("UNVERIFIABLE installed static component set"));
  });
});

void test("overwritten uninstall.exe fails digest/identity ownership and never spawns", () => {
  withTemp((root) => {
    const uninstaller = path.join(root, "uninstall.exe");
    writeFileSync(uninstaller, "original-smoke-uninstaller");
    const baseline = runJs<Record<string, string>>(
      `console.log(JSON.stringify(guard.fingerprintUninstaller(input)))`,
      uninstaller,
    );
    const acceptedManifest = ownershipManifest();
    acceptedManifest.uninstallerBaseline = baseline;
    acceptedManifest.uninstallerCurrent = baseline;
    const accepted = runJs<{ ok: boolean }>(
      `console.log(JSON.stringify(guard.validateOwnership(input)))`,
      acceptedManifest,
    );
    assert.equal(accepted.ok, true);

    writeFileSync(uninstaller, "externally-replaced-uninstaller");
    const current = runJs<Record<string, string>>(
      `console.log(JSON.stringify(guard.fingerprintUninstaller(input)))`,
      uninstaller,
    );
    const manifest = ownershipManifest();
    manifest.uninstallerBaseline = baseline;
    manifest.uninstallerCurrent = current;
    const result = runJs<{ ok: boolean; spawnCalls: number; issues: string[] }>(
      `let spawnCalls = 0; let ownership; try { guard.runOwnedUninstall(() => guard.validateOwnership(input), () => { spawnCalls++; }); ownership = { ok: true, issues: [] }; } catch (error) { ownership = { ok: false, issues: [String(error)] }; } console.log(JSON.stringify({ ...ownership, spawnCalls }))`,
      manifest,
    );
    assert.equal(result.ok, false);
    assert.equal(result.spawnCalls, 0);
    assert.ok(result.issues.some((item) => item.includes("SHA-256")));
  });
});

void test("missing uninstaller baseline fails closed", () => {
  const manifest = ownershipManifest();
  manifest.uninstallerBaseline = {};
  const result = runJs<{ ok: boolean }>(
    `console.log(JSON.stringify(guard.validateOwnership(input)))`,
    manifest,
  );
  assert.equal(result.ok, false);
});

void test("explicitly expected smoke-isolated plugin path is accepted", () => {
  const manifest = ownershipManifest();
  manifest.appKey.pluginPresent = true;
  manifest.appKey.pluginPath = manifest.allowedPluginPaths[0] ?? null;
  const result = runJs<{ ok: boolean; issues: string[] }>(
    `console.log(JSON.stringify(guard.validateOwnership(input)))`,
    manifest,
  );
  assert.equal(result.ok, true, result.issues.join("; "));
});

for (const replacement of ["InstallLocation", "UninstallString", "desktop", "uninstall"]) {
  void test(`external replacement of ${replacement} refuses fixed-state cleanup`, () => {
    const manifest = ownershipManifest();
    if (replacement === "desktop" || replacement === "uninstall") {
      manifest.shortcuts[replacement] = "C:\\Users\\Real\\AgentWorkReceipt\\target.exe";
    } else {
      manifest.registrations[replacement] = "C:\\Users\\Real\\AgentWorkReceipt";
    }
    const result = runJs<{ ok: boolean; cleanupCalls: number; issues: string[] }>(
      `const ownership = guard.validateOwnership(input); let cleanupCalls = 0; if (ownership.ok) cleanupCalls++; console.log(JSON.stringify({ ...ownership, cleanupCalls }))`,
      manifest,
    );
    assert.equal(result.ok, false);
    assert.equal(result.cleanupCalls, 0);
    assert.ok(result.issues.length > 0);
  });
}

void test("DisplayIcon accepts complete quoted or unquoted paths containing spaces", () => {
  const installDir = "C:\\Temp Path\\awr smoke unique\\install";
  const shellExe = `${installDir}\\awr-notch.exe`;
  for (const icon of [`${shellExe},0`, `"${shellExe}",0`, `"${shellExe}"`, `"${shellExe}",1`]) {
    const manifest = ownershipManifest();
    manifest.installDir = installDir;
    manifest.shellExe = shellExe;
    manifest.uninstallExe = `${installDir}\\uninstall.exe`;
    manifest.helperExe = `${installDir}\\install-opencode-plugin.cmd`;
    manifest.registrations.InstallLocation = installDir;
    manifest.registrations.UninstallString = `"${manifest.uninstallExe}"`;
    manifest.registrations.QuietUninstallString = `"${manifest.uninstallExe}" /S`;
    manifest.registrations.DisplayIcon = icon;
    manifest.uninstallKey = expectedUninstallKey(installDir, shellExe, manifest.uninstallExe);
    manifest.uninstallKeyBaseline = expectedUninstallKey(
      installDir,
      shellExe,
      manifest.uninstallExe,
    );
    for (const snapshot of [manifest.uninstallKey, manifest.uninstallKeyBaseline]) {
      const entry = snapshot.values?.find((entry) => entry.name === "DisplayIcon");
      assert.ok(entry);
      entry.value = icon;
    }
    manifest.appKey.installDir = installDir;
    manifest.runValue = `"${shellExe}"`;
    manifest.shortcuts = {
      desktop: shellExe,
      startMenu: shellExe,
      helper: manifest.helperExe,
      uninstall: manifest.uninstallExe,
    };
    const result = runJs<{ ok: boolean; issues: string[] }>(
      `console.log(JSON.stringify(guard.validateOwnership(input)))`,
      manifest,
    );
    assert.equal(result.ok, true, result.issues.join("; "));
  }
});

void test("external DisplayIcon in a complete snapshot is rejected", () => {
  const manifest = ownershipManifest();
  const entry = manifest.uninstallKey.values?.find((entry) => entry.name === "DisplayIcon");
  assert.ok(entry);
  entry.value = "C:\\Users\\Real\\AgentWorkReceipt\\awr-notch.exe,0";
  const result = runJs<{ ok: boolean }>(
    `console.log(JSON.stringify(guard.validateOwnership(input)))`,
    manifest,
  );
  assert.equal(result.ok, false);
});

void test("async NSIS uninstall clears active state only after verified directory removal", () => {
  const active = { dir: "C:\\Temp\\smoke\\install", baseline: "recorded" };
  const immediate = runJs<{ retained: boolean; baseline: string | null }>(
    `const active = guard.activeInstallAfterUninstallCheck(input.active, 0, true); console.log(JSON.stringify({ retained: active !== null, baseline: active?.baseline ?? null }))`,
    { active },
  );
  assert.deepEqual(immediate, { retained: true, baseline: "recorded" });
  const afterWait = runJs<{ cleared: boolean }>(
    `console.log(JSON.stringify({ cleared: guard.activeInstallAfterUninstallCheck(input.active, 0, false) === null }))`,
    { active },
  );
  assert.deepEqual(afterWait, { cleared: true });
  const failed = runJs<{ retained: boolean }>(
    `console.log(JSON.stringify({ retained: guard.activeInstallAfterUninstallCheck(input.active, 1, false) !== null }))`,
    { active },
  );
  assert.deepEqual(failed, { retained: true });
});

void test("an externally replaced or blank Run value refuses cleanup", () => {
  for (const runValue of ["", "C:\\Users\\Real\\AgentWorkReceipt\\awr-notch.exe"]) {
    const manifest = ownershipManifest();
    manifest.runValue = runValue;
    const result = runJs<{ ok: boolean; issues: string[] }>(
      `console.log(JSON.stringify(guard.validateOwnership(input)))`,
      manifest,
    );
    assert.equal(result.ok, false);
    assert.ok(result.issues.some((item) => item.includes("Run\\AgentWorkReceipt")));
  }
});

function setupOwnershipManifest(): OwnershipManifest {
  const manifest = ownershipManifest();
  manifest.expectDesktop = false;
  manifest.expectRun = false;
  manifest.runPresent = false;
  manifest.runValue = "";
  manifest.shortcuts.desktop = null;
  return manifest;
}

void test("setup ownership allows intentional Desktop/Run absence but keeps mandatory Start Menu state", () => {
  const manifest = setupOwnershipManifest();
  const accepted = runJs<{ ok: boolean; issues: string[] }>(
    `console.log(JSON.stringify(guard.validateOwnership(input)))`,
    manifest,
  );
  assert.equal(accepted.ok, true, accepted.issues.join("; "));
  manifest.shortcuts.startMenu = null;
  const refused = runJs<{ ok: boolean }>(
    `console.log(JSON.stringify(guard.validateOwnership(input)))`,
    manifest,
  );
  assert.equal(refused.ok, false);
});

void test("missing direct-install mandatory shell or registration state prevents uninstaller spawn", () => {
  const cases = ["startMenu", "helper", "uninstall", "desktop", "run", "DisplayIcon"];
  for (const missing of cases) {
    const manifest = ownershipManifest();
    if (missing === "run") {
      manifest.runPresent = false;
      manifest.runValue = "";
    } else if (missing === "DisplayIcon") {
      manifest.registrations.DisplayIcon = "";
    } else {
      manifest.shortcuts[missing] = null;
    }
    const result = runJs<{ ok: boolean; spawnCalls: number }>(
      `let spawnCalls = 0; let ok = true; try { guard.runOwnedUninstall(() => guard.validateOwnership(input), () => { spawnCalls++; }); } catch { ok = false; } console.log(JSON.stringify({ ok, spawnCalls }))`,
      manifest,
    );
    assert.equal(result.ok, false, missing);
    assert.equal(result.spawnCalls, 0, missing);
  }
});

void test("setup cycle refuses unexpected Desktop or Run state", () => {
  for (const unexpected of ["desktop", "run"]) {
    const manifest = setupOwnershipManifest();
    if (unexpected === "desktop") manifest.shortcuts.desktop = manifest.shellExe;
    else manifest.runPresent = true;
    const result = runJs<{ ok: boolean }>(
      `console.log(JSON.stringify(guard.validateOwnership(input)))`,
      manifest,
    );
    assert.equal(result.ok, false, unexpected);
  }
});

function realPowerShell(script: string, extraEnv: Record<string, string> = {}): string {
  return execFileSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command", script], {
    encoding: "utf8",
    env: { ...process.env, ...extraEnv },
  }).trim();
}

function guardPowerShell(script: string, extraEnv: Record<string, string> = {}): string {
  return runJs<string>(
    `console.log(JSON.stringify(guard.executePowerShell(input.script, input.extraEnv)))`,
    { script, extraEnv },
  );
}

function guardShortcutTarget(link: string): string {
  return runJs<string>(`console.log(JSON.stringify(guard.shortcutTarget(input)))`, link);
}

void test("all production PowerShell scripts parse cleanly in real Windows PowerShell", () => {
  const parseScript = `$errors = $null; [void][System.Management.Automation.Language.Parser]::ParseInput($env:AWR_SMOKE_SCRIPT_TEXT, [ref]$null, [ref]$errors); if ($errors.Count -gt 0) { throw 'PowerShell parse failed' }; Write-Output 'PARSE_OK'`;
  for (const [name, script] of Object.entries(GUARD_CONSTANTS.POWER_SHELL_SCRIPTS)) {
    assert.equal(realPowerShell(parseScript, { AWR_SMOKE_SCRIPT_TEXT: script }), "PARSE_OK", name);
  }
  for (const script of [
    GUARD_CONSTANTS.SURFACES["uninstallKey"]!,
    "$ErrorActionPreference = 'Stop'; $k = Get-ItemProperty -LiteralPath $env:AWR_SMOKE_REGISTRY_PATH -ErrorAction Stop; Write-Output ([string]$k.PSObject.Properties[$env:AWR_SMOKE_VALUE_NAME_A].Value + ',' + [string]$k.PSObject.Properties[$env:AWR_SMOKE_VALUE_NAME_B].Value)",
    "Get-CimInstance Win32_Process | ForEach-Object { Write-Output ($_.ProcessId.ToString()+','+$_.ParentProcessId.ToString()+','+$_.Name) }",
    "$ErrorActionPreference = 'Stop'; Get-CimInstance Win32_Process -ErrorAction Stop | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($env:AWR_SMOKE_INSTALL_DIR) } | ForEach-Object { Write-Output ($_.ProcessId.ToString()+','+$_.Name+','+$_.ExecutablePath) }",
  ]) {
    assert.equal(realPowerShell(parseScript, { AWR_SMOKE_SCRIPT_TEXT: script }), "PARSE_OK");
  }
});

void test("real Windows PowerShell executes production registry, process, window and shortcut probes", () => {
  const probeKey = `HKCU:\\Software\\AgentWorkReceiptSmokeProbe-${randomUUID()}`;
  const subKey = `${probeKey}\\SubProbe`;
  const installDir = "C:\\iso\\probe-install";
  const pluginPath = "C:\\iso\\probe-profile\\awr-bridge.js";
  try {
    realPowerShell(
      `$ErrorActionPreference = 'Stop'; New-Item -Path $env:AWR_SMOKE_PROBE_KEY -Force | Out-Null; New-Item -Path $env:AWR_SMOKE_SUB_KEY -Force | Out-Null; New-ItemProperty -Path $env:AWR_SMOKE_PROBE_KEY -Name InstallDir -Value $env:AWR_SMOKE_INSTALL_DIR -PropertyType String | Out-Null; New-ItemProperty -Path $env:AWR_SMOKE_PROBE_KEY -Name InstalledOpenCodePlugin -Value $env:AWR_SMOKE_PLUGIN_PATH -PropertyType String | Out-Null; New-ItemProperty -Path $env:AWR_SMOKE_PROBE_KEY -Name EmptyValue -Value '' -PropertyType String | Out-Null; New-ItemProperty -Path $env:AWR_SMOKE_PROBE_KEY -Name Flag -Value 1 -PropertyType DWord | Out-Null`,
      {
        AWR_SMOKE_PROBE_KEY: probeKey,
        AWR_SMOKE_SUB_KEY: subKey,
        AWR_SMOKE_INSTALL_DIR: installDir,
        AWR_SMOKE_PLUGIN_PATH: pluginPath,
      },
    );

    assert.equal(
      runJs<boolean>(`console.log(JSON.stringify(guard.registryKeyExists(input)))`, probeKey),
      true,
    );
    assert.equal(
      runJs<string>(`console.log(JSON.stringify(guard.registryValue(input.name, input.key)))`, {
        key: probeKey,
        name: "InstallDir",
      }),
      installDir,
    );
    assert.equal(
      runJs<{
        pluginPresent: boolean;
        pluginPath: string;
        unexpectedValues: string[];
        subkeys: string[];
      }>(`console.log(JSON.stringify(guard.appKeyOwnership(input.key)))`, { key: probeKey })
        .pluginPath,
      pluginPath,
    );
    const uninstallSnapshot = runJs<{
      present: boolean;
      values: Array<{ name: string; type: string; value: unknown }>;
      subkeys: string[];
    }>(`console.log(JSON.stringify(guard.uninstallKeyOwnership(input.key)))`, { key: probeKey });
    assert.equal(uninstallSnapshot.present, true);
    assert.ok(
      uninstallSnapshot.values.some(
        (entry) => entry.name === "Flag" && entry.type === "DWord" && entry.value === 1,
      ),
    );
    assert.ok(
      uninstallSnapshot.values.some((entry) => entry.name === "EmptyValue" && entry.value === ""),
    );
    assert.ok(uninstallSnapshot.subkeys.includes("SubProbe"));

    assert.equal(
      guardPowerShell(GUARD_CONSTANTS.POWER_SHELL_PROBES["registryProperty"]!, {
        AWR_SMOKE_REGISTRY_PATH: probeKey,
        AWR_SMOKE_VALUE_NAME: "EmptyValue",
      }).trim(),
      "TRUE",
    );
    assert.equal(
      guardPowerShell(GUARD_CONSTANTS.POWER_SHELL_PROBES["registryProperty"]!, {
        AWR_SMOKE_REGISTRY_PATH: probeKey,
        AWR_SMOKE_VALUE_NAME: "AbsentValue",
      }).trim(),
      "FALSE",
    );

    const knownFolder = guardPowerShell(GUARD_CONSTANTS.POWER_SHELL_PROBES["knownFolder"]!, {
      AWR_SMOKE_KNOWN_FOLDER: "Desktop",
    }).trim();
    assert.equal(
      knownFolder.toLowerCase(),
      realPowerShell("[Environment]::GetFolderPath('Desktop')").toLowerCase(),
    );
    assert.equal(
      guardPowerShell(GUARD_CONSTANTS.POWER_SHELL_PROBES["process"]!, {
        AWR_SMOKE_PROCESS_NAME_A: "awr-smoke-nonexistent-probe.exe",
        AWR_SMOKE_PROCESS_NAME_B: "awr-smoke-nonexistent-probe.exe",
      }).trim(),
      "FALSE",
    );
    assert.equal(
      guardPowerShell(GUARD_CONSTANTS.POWER_SHELL_PROBES["process"]!, {
        AWR_SMOKE_PROCESS_NAME_A: "powershell.exe",
        AWR_SMOKE_PROCESS_NAME_B: "awr-smoke-nonexistent-probe.exe",
      }).trim(),
      "TRUE",
    );
    assert.equal(
      guardPowerShell(GUARD_CONSTANTS.POWER_SHELL_PROBES["window"]!, {
        AWR_SMOKE_WINDOW_CLASS_A: "AwrSmokeNonexistentWindowClass",
        AWR_SMOKE_WINDOW_CLASS_B: "AwrSmokeNonexistentWindowClass",
      }).trim(),
      "FALSE",
    );
    assert.equal(
      guardPowerShell(GUARD_CONSTANTS.POWER_SHELL_SCRIPTS["postClose"]!, {
        AWR_SMOKE_HWND: "10289500",
      }).trim(),
      "CLOSE_SENT",
    );
  } finally {
    realPowerShell(
      `$ErrorActionPreference = 'Stop'; Remove-Item -LiteralPath $env:AWR_SMOKE_PROBE_KEY -Recurse -Force -ErrorAction SilentlyContinue`,
      {
        AWR_SMOKE_PROBE_KEY: probeKey,
      },
    );
  }
});

void test("real Windows PowerShell resolves a disposable .lnk shortcut with shortcutTarget", () => {
  withTemp((root) => {
    const target = path.join(root, "awr-notch.exe");
    const link = path.join(root, "Agent Work Receipt.lnk");
    writeFileSync(target, "disposable-target");
    realPowerShell(
      `$ErrorActionPreference = 'Stop'; $ws = New-Object -ComObject WScript.Shell; $s = $ws.CreateShortcut($env:AWR_SMOKE_LINK); $s.TargetPath = $env:AWR_SMOKE_TARGET; $s.Save()`,
      { AWR_SMOKE_LINK: link, AWR_SMOKE_TARGET: target },
    );
    assert.equal(realpathSync.native(guardShortcutTarget(link)), realpathSync.native(target));
    assert.equal(guardShortcutTarget(path.join(root, "missing.lnk")), "");
    const broken = path.join(root, "broken.lnk");
    writeFileSync(broken, "not-a-shortcut");
    assert.equal(guardShortcutTarget(broken), "");
  });
});
