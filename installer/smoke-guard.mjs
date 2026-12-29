import { execFileSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import {
  closeSync,
  linkSync,
  lstatSync,
  openSync,
  readFileSync,
  readdirSync,
  readlinkSync,
  renameSync,
  unlinkSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { createHash } from "node:crypto";

export const SURFACES = Object.freeze({
  uninstallKey: "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\AgentWorkReceipt",
  appKey: "HKCU:\\Software\\AgentWorkReceipt",
  runKey: "HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run",
  runValue: "AgentWorkReceipt",
  desktopLinkName: "Agent Work Receipt.lnk",
  startMenuFolderName: "AgentWorkReceipt",
  startMenuLinkName: "Agent Work Receipt.lnk",
  helperLinkName: "Install OpenCode Plugin.lnk",
  uninstallLinkName: "Uninstall Agent Work Receipt.lnk",
});

export const APP_VERSION = JSON.parse(
  readFileSync(
    path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "package.json"),
    "utf8",
  ),
).version;

export const POWER_SHELL_PROBES = Object.freeze({
  knownFolder: `$ErrorActionPreference = 'Stop'; $p = [Environment]::GetFolderPath($env:AWR_SMOKE_KNOWN_FOLDER); if ([string]::IsNullOrWhiteSpace($p)) { throw 'Known folder returned a blank path' }; Write-Output ($p)`,
  registryKey: `$ErrorActionPreference = 'Stop'; if (Test-Path -LiteralPath $env:AWR_SMOKE_REGISTRY_PATH -ErrorAction Stop) { Write-Output ('TRUE') } else { Write-Output ('FALSE') }`,
  registryProperty: `$ErrorActionPreference = 'Stop'; if (-not (Test-Path -LiteralPath $env:AWR_SMOKE_REGISTRY_PATH -ErrorAction Stop)) { Write-Output ('FALSE'); return }; $item = Get-ItemProperty -LiteralPath $env:AWR_SMOKE_REGISTRY_PATH -ErrorAction Stop; if ($item.PSObject.Properties.Name -contains $env:AWR_SMOKE_VALUE_NAME) { Write-Output ('TRUE') } else { Write-Output ('FALSE') }`,
  process: `$ErrorActionPreference = 'Stop'; $found = @(Get-CimInstance Win32_Process -ErrorAction Stop | Where-Object { $_.Name -ieq $env:AWR_SMOKE_PROCESS_NAME_A -or $_.Name -ieq $env:AWR_SMOKE_PROCESS_NAME_B }).Count -gt 0; if ($found) { Write-Output ('TRUE') } else { Write-Output ('FALSE') }`,
  window: `$ErrorActionPreference = 'Stop'; Add-Type -Namespace AwrSmokeGuard -Name User32 -MemberDefinition '[DllImport("user32.dll")] public static extern IntPtr FindWindowW(string className, string windowName);'; $a = [AwrSmokeGuard.User32]::FindWindowW($env:AWR_SMOKE_WINDOW_CLASS_A, $null); $b = [AwrSmokeGuard.User32]::FindWindowW($env:AWR_SMOKE_WINDOW_CLASS_B, $null); if ($a -ne [IntPtr]::Zero -or $b -ne [IntPtr]::Zero) { Write-Output ('TRUE') } else { Write-Output ('FALSE') }`,
});

export const POWER_SHELL_SCRIPTS = Object.freeze({
  ...POWER_SHELL_PROBES,
  registryValue: `$ErrorActionPreference = 'Stop'; if (-not (Test-Path -LiteralPath $env:AWR_SMOKE_REGISTRY_PATH -ErrorAction Stop)) { return }; $item = Get-ItemProperty -LiteralPath $env:AWR_SMOKE_REGISTRY_PATH -ErrorAction Stop; $property = $item.PSObject.Properties[$env:AWR_SMOKE_VALUE_NAME]; if ($null -ne $property -and $null -ne $property.Value) { Write-Output $property.Value }`,
  appKeyOwnership: `$ErrorActionPreference = 'Stop'; if (-not (Test-Path -LiteralPath $env:AWR_SMOKE_REGISTRY_PATH -ErrorAction Stop)) { Write-Output ('{"present":false}'); return }; $item = Get-ItemProperty -LiteralPath $env:AWR_SMOKE_REGISTRY_PATH -ErrorAction Stop; $systemNames = @('PSPath','PSParentPath','PSChildName','PSDrive','PSProvider'); $unexpected = @($item.PSObject.Properties.Name | Where-Object { $systemNames -notcontains $_ -and $_ -ne $env:AWR_SMOKE_INSTALL_DIR_NAME -and $_ -ne $env:AWR_SMOKE_PLUGIN_VALUE_NAME }); $subkeys = @(Get-ChildItem -LiteralPath $env:AWR_SMOKE_REGISTRY_PATH -ErrorAction Stop | ForEach-Object { $_.PSChildName }); $installProperty = $item.PSObject.Properties[$env:AWR_SMOKE_INSTALL_DIR_NAME]; $pluginProperty = $item.PSObject.Properties[$env:AWR_SMOKE_PLUGIN_VALUE_NAME]; $result = [ordered]@{ present = $true; installDir = $(if ($null -eq $installProperty) { $null } else { [string]$installProperty.Value }); pluginPresent = ($null -ne $pluginProperty); pluginPath = $(if ($null -eq $pluginProperty) { $null } else { [string]$pluginProperty.Value }); unexpectedValues = $unexpected; subkeys = $subkeys }; Write-Output (($result | ConvertTo-Json -Compress -Depth 3))`,
  uninstallKeyOwnership: `$ErrorActionPreference = 'Stop'; if (-not (Test-Path -LiteralPath $env:AWR_SMOKE_REGISTRY_PATH -ErrorAction Stop)) { Write-Output ('{"present":false}'); return }; $key = Get-Item -LiteralPath $env:AWR_SMOKE_REGISTRY_PATH -ErrorAction Stop; $values = @($key.GetValueNames() | Sort-Object | ForEach-Object { $name = $_; $kind = $key.GetValueKind($name).ToString(); $value = $key.GetValue($name, $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames); [ordered]@{ name = [string]$name; type = $kind; value = $value } }); $subkeys = @($key.GetSubKeyNames() | Sort-Object); $result = [ordered]@{ present = $true; values = $values; subkeys = $subkeys }; Write-Output (($result | ConvertTo-Json -Compress -Depth 5))`,
  shortcutTarget: `$ErrorActionPreference = 'Stop'; $ws = New-Object -ComObject WScript.Shell; $s = $ws.CreateShortcut($env:AWR_SMOKE_SHORTCUT_PATH); Write-Output $s.TargetPath`,
  postClose: `Add-Type -Namespace awrSmoke -Name U32 -MemberDefinition '[DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint msg, IntPtr w, IntPtr l);'; [awrSmoke.U32]::PostMessageW([IntPtr][long]$env:AWR_SMOKE_HWND, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null; Write-Output "CLOSE_SENT"`,
});

export class SmokePreflightError extends Error {
  constructor(issues) {
    super(formatPreflightIssues(issues));
    this.name = "SmokePreflightError";
    this.issues = issues;
  }
}

function trimLineEndings(value) {
  return value.replace(/(?:\r\n|\r|\n)+$/u, "");
}

function validAbsolutePath(value) {
  return (
    typeof value === "string" &&
    value.length > 0 &&
    value.trim() === value &&
    !/[\0\r\n]/u.test(value) &&
    path.win32.isAbsolute(value)
  );
}

function issue(code, surface, detail) {
  return { code, surface, detail };
}

export function powerShellTransportCommand(script) {
  if (!/^[\x00-\x7f]*$/u.test(script)) throw new Error("PowerShell script must be ASCII");
  return `$ErrorActionPreference = 'Stop'; $awrSmokeItems = @(& { ${script} }); $awrSmokeText = [string]::Join([Environment]::NewLine, [string[]]$awrSmokeItems); [Console]::Out.Write([Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($awrSmokeText)))`;
}

export function decodePowerShellTransport(output) {
  const encoded = trimLineEndings(String(output));
  if (
    encoded.length % 4 !== 0 ||
    !/^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/u.test(encoded)
  ) {
    throw new Error("invalid PowerShell Base64 transport");
  }
  const bytes = Buffer.from(encoded, "base64");
  if (bytes.toString("base64") !== encoded)
    throw new Error("non-canonical PowerShell Base64 transport");
  return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
}

export function executePowerShell(script, extraEnv = {}, exec = execFileSync) {
  const output = exec(
    "powershell.exe",
    ["-NoProfile", "-NonInteractive", "-Command", powerShellTransportCommand(script)],
    {
      encoding: "utf8",
      timeout: 60000,
      env: { ...process.env, ...extraEnv },
    },
  );
  return decodePowerShellTransport(output);
}

function runPowerShell(script, extraEnv, exec = execFileSync) {
  return executePowerShell(script, extraEnv, exec);
}

function exactBoolean(output) {
  const value = trimLineEndings(String(output));
  if (value !== "TRUE" && value !== "FALSE") {
    throw new Error(`unrecognized PowerShell output: ${JSON.stringify(value.slice(0, 120))}`);
  }
  return value === "TRUE";
}

export function registryKeyExists(key, extraEnv = {}) {
  return exactBoolean(
    runPowerShell(POWER_SHELL_PROBES.registryKey, {
      AWR_SMOKE_REGISTRY_PATH: key,
      ...extraEnv,
    }),
  );
}

export function runPropertyExists() {
  return exactBoolean(
    runPowerShell(POWER_SHELL_PROBES.registryProperty, {
      AWR_SMOKE_REGISTRY_PATH: SURFACES.runKey,
      AWR_SMOKE_VALUE_NAME: SURFACES.runValue,
    }),
  );
}

export function registryValue(name, key = SURFACES.uninstallKey) {
  const out = runPowerShell(POWER_SHELL_SCRIPTS.registryValue, {
    AWR_SMOKE_REGISTRY_PATH: key,
    AWR_SMOKE_VALUE_NAME: name,
  });
  return out.trim().split(/\r?\n/).filter(Boolean).pop() ?? "";
}

export function getRunValue() {
  return registryValue(SURFACES.runValue, SURFACES.runKey);
}

export function appKeyOwnership(key = SURFACES.appKey) {
  const out = trimLineEndings(
    runPowerShell(POWER_SHELL_SCRIPTS.appKeyOwnership, {
      AWR_SMOKE_REGISTRY_PATH: key,
      AWR_SMOKE_INSTALL_DIR_NAME: "InstallDir",
      AWR_SMOKE_PLUGIN_VALUE_NAME: "InstalledOpenCodePlugin",
    }),
  );
  let snapshot;
  try {
    snapshot = JSON.parse(out);
  } catch {
    throw new Error("unrecognized HKCU app-key ownership output");
  }
  if (snapshot?.present === false) return { present: false };
  if (
    snapshot?.present !== true ||
    typeof snapshot.pluginPresent !== "boolean" ||
    !Array.isArray(snapshot.unexpectedValues) ||
    !snapshot.unexpectedValues.every((name) => typeof name === "string") ||
    !Array.isArray(snapshot.subkeys) ||
    !snapshot.subkeys.every((name) => typeof name === "string")
  ) {
    throw new Error("invalid HKCU app-key ownership output");
  }
  return snapshot;
}

export function uninstallKeyOwnership(key = SURFACES.uninstallKey) {
  const out = trimLineEndings(
    runPowerShell(POWER_SHELL_SCRIPTS.uninstallKeyOwnership, {
      AWR_SMOKE_REGISTRY_PATH: key,
    }),
  );
  let snapshot;
  try {
    snapshot = JSON.parse(out);
  } catch {
    throw new Error("unrecognized uninstall-key ownership output");
  }
  if (snapshot?.present === false) return { present: false };
  if (
    snapshot?.present !== true ||
    !Array.isArray(snapshot.values) ||
    !snapshot.values.every(
      (entry) =>
        entry &&
        typeof entry.name === "string" &&
        typeof entry.type === "string" &&
        Object.prototype.hasOwnProperty.call(entry, "value"),
    ) ||
    !Array.isArray(snapshot.subkeys) ||
    !snapshot.subkeys.every((name) => typeof name === "string")
  ) {
    throw new Error("invalid uninstall-key ownership output");
  }
  return snapshot;
}

export function shortcutTarget(linkPath) {
  try {
    const out = runPowerShell(POWER_SHELL_SCRIPTS.shortcutTarget, {
      AWR_SMOKE_SHORTCUT_PATH: linkPath,
    });
    return out.trim().split(/\r?\n/).filter(Boolean).pop() ?? "";
  } catch (e) {
    return `<failed: ${e.message}>`;
  }
}

export function postClose(hwnd) {
  const out = runPowerShell(POWER_SHELL_SCRIPTS.postClose, {
    AWR_SMOKE_HWND: String(hwnd),
  });
  return out.includes("CLOSE_SENT");
}

function probePs(probes, label, script, env, exec, surface, conflictDetail) {
  try {
    const present = exactBoolean(runPowerShell(script, env, exec));
    if (present) probes.push(issue("CONFLICT", surface, conflictDetail));
  } catch (error) {
    probes.push(
      issue(
        "UNVERIFIABLE",
        surface,
        `${label}: ${error instanceof Error ? error.message : String(error)}`,
      ),
    );
  }
}

export function lstatPresence(filePath, lstat = lstatSync) {
  try {
    lstat(filePath);
    return true;
  } catch (error) {
    if (error && (error.code === "ENOENT" || error.code === "ENOTDIR")) return false;
    throw error;
  }
}

export function probeSmokeSurfaces(options = {}) {
  const env = options.env ?? process.env;
  const exec = options.execFileSync ?? execFileSync;
  const lstat = options.lstatSync ?? lstatSync;
  const issues = [];
  const paths = {};

  for (const name of ["APPDATA", "LOCALAPPDATA", "USERPROFILE"]) {
    if (!validAbsolutePath(env[name])) {
      issues.push(
        issue("UNVERIFIABLE", name, "required environment path is missing, blank, or relative"),
      );
    }
  }

  for (const [name, folder] of [
    ["desktopDir", "Desktop"],
    ["programsDir", "Programs"],
  ]) {
    try {
      const output = trimLineEndings(
        String(
          runPowerShell(POWER_SHELL_PROBES.knownFolder, { AWR_SMOKE_KNOWN_FOLDER: folder }, exec),
        ),
      );
      if (!validAbsolutePath(output)) throw new Error("known-folder API returned an invalid path");
      paths[name] = output;
    } catch (error) {
      issues.push(
        issue(
          "UNVERIFIABLE",
          name,
          `Windows known-folder query failed: ${error instanceof Error ? error.message : String(error)}`,
        ),
      );
    }
  }

  if (paths.desktopDir) {
    paths.desktopLink = path.win32.join(paths.desktopDir, SURFACES.desktopLinkName);
  }
  if (paths.programsDir) {
    paths.startMenuDir = path.win32.join(paths.programsDir, SURFACES.startMenuFolderName);
  }
  if (validAbsolutePath(env.LOCALAPPDATA)) {
    paths.realDataDir = path.win32.join(env.LOCALAPPDATA, "AgentWorkReceipt");
  }
  if (validAbsolutePath(env.USERPROFILE)) {
    paths.realPluginDir = path.win32.join(env.USERPROFILE, ".config", "opencode", "plugins");
    paths.realPluginPath = path.win32.join(paths.realPluginDir, "awr-bridge.js");
  }

  for (const [surface, registryPath] of [
    ["HKCU uninstall key", SURFACES.uninstallKey],
    ["HKCU app key", SURFACES.appKey],
  ]) {
    probePs(
      issues,
      "registry key probe failed",
      POWER_SHELL_PROBES.registryKey,
      { AWR_SMOKE_REGISTRY_PATH: registryPath },
      exec,
      surface,
      registryPath,
    );
  }
  probePs(
    issues,
    "Run value probe failed",
    POWER_SHELL_PROBES.registryProperty,
    {
      AWR_SMOKE_REGISTRY_PATH: SURFACES.runKey,
      AWR_SMOKE_VALUE_NAME: SURFACES.runValue,
    },
    exec,
    "Run\\AgentWorkReceipt",
    "property exists (including an empty value)",
  );
  probePs(
    issues,
    "process probe failed",
    POWER_SHELL_PROBES.process,
    {
      AWR_SMOKE_PROCESS_NAME_A: "awr-notch.exe",
      AWR_SMOKE_PROCESS_NAME_B: "awr-daemon.exe",
    },
    exec,
    "running awr-notch/awr-daemon process",
    "NSIS may stop the process or close its global notch window",
  );
  probePs(
    issues,
    "window probe failed",
    POWER_SHELL_PROBES.window,
    {
      AWR_SMOKE_WINDOW_CLASS_A: "AwrNativeNotch",
      AWR_SMOKE_WINDOW_CLASS_B: "AwrWebViewShellNotch",
    },
    exec,
    "global notch window",
    "AwrNativeNotch or AwrWebViewShellNotch receives NSIS WM_CLOSE broadcasts",
  );

  for (const [surface, filePath] of [
    ["Desktop shortcut", paths.desktopLink],
    ["Start Menu folder", paths.startMenuDir],
  ]) {
    if (!filePath) continue;
    try {
      if (lstatPresence(filePath, lstat)) {
        issues.push(issue("CONFLICT", surface, filePath));
      }
    } catch (error) {
      issues.push(
        issue(
          "UNVERIFIABLE",
          surface,
          `lstat failed for ${filePath}: ${error instanceof Error ? error.message : String(error)}`,
        ),
      );
    }
  }

  return { issues, paths };
}

export function formatPreflightIssues(issues) {
  const lines = ["SMOKE_PREFLIGHT_REFUSED fixed user state is not verifiably clean"];
  for (const item of issues) {
    lines.push(`SMOKE_PREFLIGHT_${item.code} ${item.surface}: ${item.detail}`);
  }
  lines.push(
    "SMOKE_PREFLIGHT_REMEDIATION close Agent Work Receipt, uninstall or move the existing per-user install, remove its Desktop/Start Menu shortcuts and Run registration, repair unreadable probes, and ensure no other installer smoke is running; then retry",
  );
  return lines.join("\n");
}

export function acquireSmokeLock(options = {}) {
  const lockPath =
    options.lockPath ?? path.join(tmpdir(), "agent-work-receipt-installer-smoke.lock");
  const open = options.openSync ?? openSync;
  const write = options.writeFileSync ?? writeFileSync;
  const close = options.closeSync ?? closeSync;
  const unlink = options.unlinkSync ?? unlinkSync;
  const read = options.readFileSync ?? readFileSync;
  const lstat = options.lstatSync ?? lstatSync;
  const rename = options.renameSync ?? renameSync;
  const link = options.linkSync ?? linkSync;
  const token = randomUUID();
  let fd;
  try {
    fd = open(lockPath, "wx", 0o600);
    write(fd, JSON.stringify({ pid: process.pid, token }), "utf8");
    close(fd);
    fd = undefined;
  } catch (error) {
    if (fd !== undefined) {
      try {
        close(fd);
      } catch {}
    }
    // Never unlink lockPath after a failed acquisition: another owner may have
    // replaced it after open/write. A partial owned lock safely refuses later runs.
    throw new SmokePreflightError([
      issue(
        "CONFLICT",
        "installer smoke lock",
        `${lockPath}: ${error instanceof Error ? error.message : String(error)}`,
      ),
    ]);
  }

  let released = false;
  return {
    lockPath,
    release() {
      if (released) return;
      released = true;
      const quarantinePath = `${lockPath}.${token}.release`;
      try {
        // Atomically move the object out of the contested lock name before any
        // check or deletion. A new owner's lockPath can never be unlinked here.
        rename(lockPath, quarantinePath);
        const st = lstat(quarantinePath);
        if (!st.isFile() || st.isSymbolicLink()) {
          throw new Error(`quarantined lock is not a regular file: ${quarantinePath}`);
        }
        const record = JSON.parse(read(quarantinePath, "utf8"));
        if (record.token !== token) {
          // Restore only with an atomic no-overwrite hard link. If a new owner
          // already exists, leave the ambiguous object quarantined and untouched.
          try {
            link(quarantinePath, lockPath);
            unlink(quarantinePath);
          } catch {}
          throw new Error(`lock owner token changed; ambiguous state at ${quarantinePath}`);
        }
        unlink(quarantinePath);
      } catch (error) {
        throw new Error(
          `SMOKE_LOCK_RELEASE_REFUSED ${lockPath}: ${error instanceof Error ? error.message : String(error)}`,
        );
      }
    },
  };
}

export function preflightSmoke(options = {}) {
  const { issues, paths } = probeSmokeSurfaces(options);
  if (issues.length > 0) throw new SmokePreflightError(issues);
  const lock = acquireSmokeLock(options);
  return { ...paths, lock };
}

export function assertSmokePreflightClear(options = {}) {
  const { issues, paths } = probeSmokeSurfaces(options);
  if (issues.length > 0) throw new SmokePreflightError(issues);
  return paths;
}

function fileDigest(filePath, readFile) {
  return createHash("sha256").update(readFile(filePath)).digest("hex");
}

function stableMtime(value) {
  if (!Number.isFinite(value)) throw new Error("UNVERIFIABLE non-finite mtime");
  // String(number) is the shortest round-trip representation; rounding here
  // would hide distinct observable filesystem timestamps.
  return String(value);
}

function sortedEntries(dir, readdir) {
  return readdir(dir, { withFileTypes: false })
    .slice()
    .sort((a, b) => a.localeCompare(b));
}

export function snapshotRealData(root, io = {}) {
  const lstat = io.lstatSync ?? lstatSync;
  const readdir = io.readdirSync ?? readdirSync;
  const readFile = io.readFileSync ?? readFileSync;
  const readlink = io.readlinkSync ?? readlinkSync;
  const entries = Object.create(null);
  const liveFiles = /^(journal\.sqlite(?:-wal|-shm)?|opencode-spool\.jsonl(?:\.\d+)?)$/u;

  let rootStat;
  try {
    rootStat = lstat(root);
  } catch (error) {
    if (error && (error.code === "ENOENT" || error.code === "ENOTDIR")) {
      return { exists: false, entries };
    }
    throw new Error(`UNVERIFIABLE real data root: ${error.message}`, { cause: error });
  }
  if (rootStat.isSymbolicLink() || !rootStat.isDirectory()) {
    throw new Error("UNVERIFIABLE real data root is not a real directory");
  }

  const walk = (dir, relative, depth) => {
    let names;
    try {
      names = sortedEntries(dir, readdir);
    } catch (error) {
      throw new Error(`UNVERIFIABLE readdir ${relative || "."}: ${error.message}`, {
        cause: error,
      });
    }
    for (const name of names) {
      const rel = relative ? `${relative}/${name}` : name;
      const full = path.join(dir, name);
      let st;
      try {
        st = lstat(full);
      } catch (error) {
        throw new Error(`UNVERIFIABLE lstat ${rel}: ${error.message}`, { cause: error });
      }
      if (depth === 0 && st.isFile() && liveFiles.test(name)) {
        entries[rel] = "live-file:presence-only";
        continue;
      }
      if (depth === 0 && name === "webview2-profile") {
        if (!st.isDirectory() || st.isSymbolicLink()) {
          entries[rel] =
            `unexpected-webview-root:type=${st.isSymbolicLink() ? "link" : "other"};mtime=${stableMtime(st.mtimeMs)}`;
          continue;
        }
        let children;
        try {
          children = sortedEntries(full, readdir);
        } catch (error) {
          throw new Error(`UNVERIFIABLE readdir ${rel}: ${error.message}`, { cause: error });
        }
        entries[rel] = `webview-directory:immediate-names=${JSON.stringify(children)}`;
        continue;
      }
      if (st.isSymbolicLink()) {
        let target;
        try {
          target = readlink(full);
        } catch (error) {
          throw new Error(`UNVERIFIABLE readlink ${rel}: ${error.message}`, { cause: error });
        }
        entries[rel] =
          `link:size=${st.size};mtime=${stableMtime(st.mtimeMs)};target=${JSON.stringify(target)}`;
      } else if (st.isDirectory()) {
        entries[rel] = `directory:mtime=${stableMtime(st.mtimeMs)}`;
        walk(full, rel, depth + 1);
      } else if (st.isFile()) {
        let digest;
        try {
          digest = fileDigest(full, readFile);
        } catch (error) {
          throw new Error(`UNVERIFIABLE read ${rel}: ${error.message}`, { cause: error });
        }
        entries[rel] = `file:size=${st.size};mtime=${stableMtime(st.mtimeMs)};sha256=${digest}`;
      } else {
        entries[rel] = `other:size=${st.size};mtime=${stableMtime(st.mtimeMs)}`;
      }
    }
  };

  walk(root, "", 0);
  return { exists: true, entries };
}

export function snapshotPluginSiblings(pluginDir, io = {}) {
  const lstat = io.lstatSync ?? lstatSync;
  const readdir = io.readdirSync ?? readdirSync;
  const readFile = io.readFileSync ?? readFileSync;
  const readlink = io.readlinkSync ?? readlinkSync;
  const entries = Object.create(null);
  try {
    const rootStat = lstat(pluginDir);
    if (rootStat.isSymbolicLink() || !rootStat.isDirectory()) {
      throw new Error("plugin path is not a real directory");
    }
  } catch (error) {
    if (error && (error.code === "ENOENT" || error.code === "ENOTDIR")) {
      return { exists: false, entries };
    }
    throw new Error(`UNVERIFIABLE OpenCode plugin directory: ${error.message}`, { cause: error });
  }
  let names;
  try {
    names = sortedEntries(pluginDir, readdir).filter((name) =>
      name.toLowerCase().startsWith("awr-bridge.js"),
    );
  } catch (error) {
    throw new Error(`UNVERIFIABLE OpenCode plugin directory: ${error.message}`, { cause: error });
  }
  const walk = (full, relative) => {
    let st;
    try {
      st = lstat(full);
    } catch (error) {
      throw new Error(`UNVERIFIABLE plugin lstat ${relative}: ${error.message}`, { cause: error });
    }
    if (st.isSymbolicLink()) {
      let target;
      try {
        target = readlink(full);
      } catch (error) {
        throw new Error(`UNVERIFIABLE plugin readlink ${relative}: ${error.message}`, {
          cause: error,
        });
      }
      entries[relative] = `link:mtime=${stableMtime(st.mtimeMs)};target=${JSON.stringify(target)}`;
      return;
    }
    if (st.isFile()) {
      let digest;
      try {
        digest = fileDigest(full, readFile);
      } catch (error) {
        throw new Error(`UNVERIFIABLE plugin read ${relative}: ${error.message}`, { cause: error });
      }
      entries[relative] = `file:size=${st.size};mtime=${stableMtime(st.mtimeMs)};sha256=${digest}`;
      return;
    }
    if (st.isDirectory()) {
      entries[relative] = `directory:mtime=${stableMtime(st.mtimeMs)}`;
      let children;
      try {
        children = sortedEntries(full, readdir);
      } catch (error) {
        throw new Error(`UNVERIFIABLE plugin readdir ${relative}: ${error.message}`, {
          cause: error,
        });
      }
      for (const child of children) {
        walk(path.join(full, child), `${relative}/${child}`);
      }
      return;
    }
    entries[relative] = `other:size=${st.size};mtime=${stableMtime(st.mtimeMs)}`;
  };
  for (const name of names) walk(path.join(pluginDir, name), name);
  return { exists: true, entries };
}

function boundedMetadata(value) {
  const text = String(value);
  return text.length > 240 ? `${text.slice(0, 240)}...[truncated]` : text;
}

export function diffSnapshots(before, after, limit = 20) {
  if (!before || !after || before.exists !== after.exists) {
    return [
      {
        path: "<root>",
        before: before?.exists ?? "unverifiable",
        after: after?.exists ?? "unverifiable",
      },
    ];
  }
  const names = [...new Set([...Object.keys(before.entries), ...Object.keys(after.entries)])].sort(
    (a, b) => a.localeCompare(b),
  );
  const differences = [];
  for (const name of names) {
    const oldValue = before.entries[name] ?? "<absent>";
    const newValue = after.entries[name] ?? "<absent>";
    if (oldValue !== newValue) {
      differences.push({
        path: boundedMetadata(name),
        before: boundedMetadata(oldValue),
        after: boundedMetadata(newValue),
      });
      if (differences.length >= limit) break;
    }
  }
  return differences;
}

function normalized(value) {
  if (!validAbsolutePath(value)) return "<invalid>";
  return path.win32
    .resolve(value)
    .replace(/[\\/]+$/u, "")
    .toLowerCase();
}

function commandIdentifies(value, expected) {
  if (typeof value !== "string" || !validAbsolutePath(expected)) return false;
  const text = value.trim();
  const match = text.startsWith('"')
    ? /^"([^"]+)"(?:\s+.*)?$/u.exec(text)
    : /^(\S+)(?:\s+.*)?$/u.exec(text);
  return match?.[1] !== undefined && normalized(match[1]) === normalized(expected);
}

function iconIdentifies(value, expected) {
  if (typeof value !== "string" || !validAbsolutePath(expected)) return false;
  const text = value.trim();
  let iconPath;
  if (text.startsWith('"')) {
    const match = /^"([^"]+)"(?:\s*,\s*-?\d+)?$/u.exec(text);
    iconPath = match?.[1];
  } else {
    const match = /^(.*?)(?:\s*,\s*-?\d+)?$/u.exec(text);
    iconPath = match?.[1]?.trim();
  }
  return iconPath !== undefined && normalized(iconPath) === normalized(expected);
}

function identityPart(value) {
  if (typeof value === "bigint") return value.toString();
  if (typeof value === "number" && Number.isFinite(value)) return String(value);
  throw new Error("UNVERIFIABLE uninstaller file identity");
}

export function fingerprintUninstaller(filePath, io = {}) {
  const lstat = io.lstatSync ?? lstatSync;
  const readFile = io.readFileSync ?? readFileSync;
  const before = lstat(filePath);
  if (!before.isFile() || before.isSymbolicLink()) {
    throw new Error("UNVERIFIABLE uninstall.exe is not a regular file");
  }
  const sha256 = fileDigest(filePath, readFile);
  const after = lstat(filePath);
  for (const name of ["dev", "ino", "size", "mtimeMs", "ctimeMs"]) {
    if (identityPart(before[name]) !== identityPart(after[name])) {
      throw new Error(`UNVERIFIABLE uninstall.exe changed during ${name} fingerprint`);
    }
  }
  return {
    dev: identityPart(before.dev),
    ino: identityPart(before.ino),
    size: identityPart(before.size),
    sha256,
  };
}

export const REQUIRED_INSTALL_FILES = Object.freeze([
  "LICENSE",
  "THIRD_PARTY_NOTICES.md",
  "awr-daemon.exe",
  "awr-notch.exe",
  "install-opencode-plugin.cmd",
  "plugins/opencode/awr-bridge.js",
  "tools/awr-opencode.ps1",
  "uninstall.exe",
  "WebView2Loader.dll",
]);

export function snapshotInstalledComponents(root, io = {}) {
  const lstat = io.lstatSync ?? lstatSync;
  const readdir = io.readdirSync ?? readdirSync;
  const readFile = io.readFileSync ?? readFileSync;
  const expectedDataFiles = new Set(io.expectedDataFiles ?? []);
  const entries = Object.create(null);
  const rootStat = lstat(root);
  if (!rootStat.isDirectory() || rootStat.isSymbolicLink()) {
    throw new Error("UNVERIFIABLE install root is not a real directory");
  }
  const walk = (dir, relative) => {
    for (const name of sortedEntries(dir, readdir)) {
      const rel = relative ? `${relative}/${name}` : name;
      const full = path.join(dir, name);
      const st = lstat(full);
      if (st.isSymbolicLink()) throw new Error(`UNVERIFIABLE install link ${rel}`);
      if (!relative && name === "webview2-profile") {
        if (!st.isDirectory()) throw new Error("UNVERIFIABLE webview2-profile type");
        continue;
      }
      if (!relative && expectedDataFiles.has(name) && !st.isFile()) {
        throw new Error(`UNVERIFIABLE expected data file ${rel} is not a regular file`);
      }
      if (st.isDirectory()) {
        entries[rel] = `directory:dev=${identityPart(st.dev)};ino=${identityPart(st.ino)}`;
        walk(full, rel);
      } else if (st.isFile()) {
        entries[rel] =
          `file:dev=${identityPart(st.dev)};ino=${identityPart(st.ino)};size=${identityPart(st.size)};sha256=${fileDigest(full, readFile)}`;
      } else {
        throw new Error(`UNVERIFIABLE install component type ${rel}`);
      }
    }
  };
  walk(root, "");
  for (const name of expectedDataFiles) {
    if (!entries[name]?.startsWith("file:")) {
      throw new Error(`UNVERIFIABLE expected data file missing: ${name}`);
    }
  }
  const files = Object.keys(entries)
    .filter((rel) => entries[rel].startsWith("file:") && !expectedDataFiles.has(rel))
    .sort((a, b) => a.localeCompare(b));
  if (
    JSON.stringify(files) !==
    JSON.stringify(REQUIRED_INSTALL_FILES.slice().sort((a, b) => a.localeCompare(b)))
  ) {
    throw new Error("UNVERIFIABLE installed static component set differs from expected payload");
  }
  return { entries };
}

export function installedComponentManifestsEqual(baseline, current) {
  if (!baseline?.entries || !current?.entries) return false;
  const canonical = (manifest) =>
    JSON.stringify(
      Object.keys(manifest.entries)
        .sort((a, b) => a.localeCompare(b))
        .map((name) => [name, manifest.entries[name]]),
    );
  return canonical(baseline) === canonical(current);
}

export function uninstallerFingerprintMatches(baseline, current) {
  return (
    baseline &&
    current &&
    ["dev", "ino", "size", "sha256"].every(
      (name) => typeof baseline[name] === "string" && baseline[name] === current[name],
    )
  );
}

function validUninstallKeySnapshot(snapshot) {
  return (
    snapshot?.present === true &&
    Array.isArray(snapshot.values) &&
    snapshot.values.every(
      (entry) =>
        entry &&
        typeof entry.name === "string" &&
        typeof entry.type === "string" &&
        Object.prototype.hasOwnProperty.call(entry, "value"),
    ) &&
    Array.isArray(snapshot.subkeys) &&
    snapshot.subkeys.every((name) => typeof name === "string")
  );
}

function uninstallKeySignature(snapshot) {
  if (!validUninstallKeySnapshot(snapshot)) return null;
  const names = snapshot.values.map((entry) => entry.name);
  if (new Set(names).size !== names.length) return null;
  return JSON.stringify({
    values: snapshot.values
      .map((entry) => ({ name: entry.name, type: entry.type, value: entry.value }))
      .sort((a, b) => a.name.localeCompare(b.name)),
    subkeys: snapshot.subkeys.slice().sort((a, b) => a.localeCompare(b)),
  });
}

export function uninstallKeySnapshotsEqual(baseline, current) {
  const before = uninstallKeySignature(baseline);
  return before !== null && before === uninstallKeySignature(current);
}

function uninstallValueMap(snapshot) {
  const values = new Map();
  if (!validUninstallKeySnapshot(snapshot)) return values;
  for (const entry of snapshot.values) values.set(entry.name, entry);
  return values;
}

function completeUninstallKeyIssues(snapshot, baseline, installDir, shellExe, uninstallExe) {
  const issues = [];
  if (!validUninstallKeySnapshot(snapshot)) {
    return ["uninstall registry key is absent or its complete state is unverifiable"];
  }
  if (snapshot.subkeys.length > 0)
    issues.push("uninstall registry key contains unexpected subkeys");
  const values = uninstallValueMap(snapshot);
  const expected = {
    DisplayName: "Agent Work Receipt",
    DisplayVersion: APP_VERSION,
    Publisher: "Agent Work Receipt",
    InstallLocation: installDir,
    UninstallString: `"${uninstallExe}"`,
    QuietUninstallString: `"${uninstallExe}" /S`,
  };
  const expectedNames = new Set([
    ...Object.keys(expected),
    "DisplayIcon",
    "EstimatedSize",
    "NoModify",
    "NoRepair",
  ]);
  if (
    values.size !== expectedNames.size ||
    [...values.keys()].some((name) => !expectedNames.has(name))
  ) {
    issues.push("uninstall registry key contains missing or unexpected values");
  }
  for (const [name, expectedValue] of Object.entries(expected)) {
    const entry = values.get(name);
    if (entry?.type !== "String" || entry.value !== expectedValue) {
      issues.push(`${name} has an unexpected type or value`);
    }
  }
  const displayIcon = values.get("DisplayIcon");
  if (displayIcon?.type !== "String" || !iconIdentifies(displayIcon.value, shellExe)) {
    issues.push("DisplayIcon has an unexpected type or value");
  }
  const baselineEstimated = uninstallValueMap(baseline).get("EstimatedSize");
  const estimated = values.get("EstimatedSize");
  if (
    estimated?.type !== "DWord" ||
    typeof estimated.value !== "number" ||
    estimated.value <= 0 ||
    baselineEstimated?.type !== "DWord" ||
    baselineEstimated.value !== estimated.value
  ) {
    issues.push("EstimatedSize has an unexpected type or value");
  }
  for (const name of ["NoModify", "NoRepair"]) {
    const entry = values.get(name);
    if (entry?.type !== "DWord" || entry.value !== 1) {
      issues.push(`${name} has an unexpected type or value`);
    }
  }
  if (!uninstallKeySnapshotsEqual(baseline, snapshot)) {
    issues.push("complete uninstall registry state differs from the post-install baseline");
  }
  return issues;
}

export function runOwnedUninstall(validate, execute) {
  const ownership = validate();
  if (!ownership?.ok) {
    const issues = Array.isArray(ownership?.issues)
      ? ownership.issues.join("; ")
      : "unverifiable ownership";
    throw new Error(`SMOKE_CLEANUP_REFUSED ${issues}`);
  }
  return execute();
}

export function activeInstallAfterUninstallCheck(activeInstall, status, directoryPresent) {
  return status === 0 && directoryPresent === false ? null : activeInstall;
}

export function validateOwnership(manifest) {
  const issues = [];
  const {
    installDir,
    shellExe,
    uninstallExe,
    helperExe,
    registrations,
    uninstallKey,
    uninstallKeyBaseline,
    appKey,
    allowedPluginPaths,
    uninstallerBaseline,
    uninstallerCurrent,
    componentBaseline,
    componentCurrent,
    expectDesktop,
    expectRun,
    runPresent,
    runValue,
    shortcuts,
  } = manifest;
  if (
    !validAbsolutePath(installDir) ||
    normalized(uninstallExe) !== normalized(path.join(installDir, "uninstall.exe"))
  ) {
    issues.push("owned uninstall.exe path does not match the unique smoke install directory");
  }
  issues.push(
    ...completeUninstallKeyIssues(
      uninstallKey,
      uninstallKeyBaseline,
      installDir,
      shellExe,
      uninstallExe,
    ),
  );
  const uninstallValueNames = new Set(
    Array.isArray(uninstallKey?.values) ? uninstallKey.values.map((entry) => entry.name) : [],
  );
  const registrationNames = registrations ? Object.keys(registrations) : [];
  if (
    registrationNames.length !== uninstallValueNames.size ||
    registrationNames.some((name) => !uninstallValueNames.has(name))
  ) {
    issues.push("uninstall registry projection contains missing or unexpected value names");
  }
  if (
    !registrations ||
    normalized(registrations.InstallLocation ?? "") !== normalized(installDir)
  ) {
    issues.push("InstallLocation is absent or identifies another installation");
  }
  if (!appKey || appKey.present !== true) {
    issues.push("HKCU app key is absent or unverifiable");
  } else {
    if (normalized(appKey.installDir ?? "") !== normalized(installDir)) {
      issues.push("HKCU app key InstallDir is absent or identifies another installation");
    }
    if (!Array.isArray(appKey.unexpectedValues) || appKey.unexpectedValues.length > 0) {
      issues.push("HKCU app key contains unexpected values or an unverifiable value set");
    }
    if (!Array.isArray(appKey.subkeys) || appKey.subkeys.length > 0) {
      issues.push("HKCU app key contains unexpected subkeys or an unverifiable subkey set");
    }
    if (appKey.pluginPresent === true) {
      const allowed = Array.isArray(allowedPluginPaths) ? allowedPluginPaths : [];
      if (
        typeof appKey.pluginPath !== "string" ||
        !allowed.some(
          (candidate) =>
            validAbsolutePath(candidate) && normalized(candidate) === normalized(appKey.pluginPath),
        )
      ) {
        issues.push("InstalledOpenCodePlugin is blank, unexpected, or outside the smoke profile");
      }
    } else if (appKey.pluginPresent !== false) {
      issues.push("InstalledOpenCodePlugin presence is unverifiable");
    }
  }
  if (!uninstallerFingerprintMatches(uninstallerBaseline, uninstallerCurrent)) {
    issues.push("uninstall.exe identity or SHA-256 differs from the post-install baseline");
  }
  if (!installedComponentManifestsEqual(componentBaseline, componentCurrent)) {
    issues.push("installed static components differ from the post-install manifest");
  }
  for (const name of ["UninstallString", "QuietUninstallString"]) {
    if (!commandIdentifies(registrations?.[name], uninstallExe)) {
      issues.push(`${name} is absent or identifies another uninstaller`);
    }
  }
  if (!iconIdentifies(registrations?.DisplayIcon, shellExe)) {
    issues.push("DisplayIcon is absent or identifies another installation");
  }
  if (typeof expectRun !== "boolean" || runPresent !== expectRun) {
    issues.push("Run\\AgentWorkReceipt presence differs from this installation's expected state");
  }
  if (runPresent && !commandIdentifies(runValue, shellExe)) {
    issues.push("Run\\AgentWorkReceipt is blank or identifies another installation");
  }
  if (typeof expectDesktop !== "boolean") {
    issues.push("Desktop shortcut expectation is unverifiable");
  }
  const expected = {
    desktop: shellExe,
    startMenu: shellExe,
    helper: helperExe,
    uninstall: uninstallExe,
  };
  for (const name of ["startMenu", "helper", "uninstall"]) {
    const target = shortcuts?.[name];
    if (typeof target !== "string") {
      issues.push(`mandatory ${name} shortcut is absent or unreadable`);
    } else if (normalized(target) !== normalized(expected[name])) {
      issues.push(`${name} shortcut identifies another installation`);
    }
  }
  const desktop = shortcuts?.desktop;
  if (expectDesktop === true && typeof desktop !== "string") {
    issues.push("mandatory desktop shortcut is absent or unreadable");
  } else if (expectDesktop === false && desktop !== null && desktop !== undefined) {
    issues.push("Desktop shortcut exists despite this installation opting out");
  } else if (
    expectDesktop === true &&
    typeof desktop === "string" &&
    normalized(desktop) !== normalized(shellExe)
  ) {
    issues.push("desktop shortcut identifies another installation");
  }
  return { ok: issues.length === 0, issues };
}
