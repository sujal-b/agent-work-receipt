import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { EventEmitter } from "node:events";
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import vm from "node:vm";

export const HERE = path.dirname(fileURLToPath(import.meta.url));
export const REPO_ROOT = path.resolve(HERE, "..", "..");
export const GUARD = path.join(REPO_ROOT, "installer", "smoke-guard.mjs");
export const SMOKE = path.join(REPO_ROOT, "installer", "smoke-installer.mjs");
const GUARD_URL = pathToFileURL(GUARD).href;

export const GUARD_CONSTANTS = JSON.parse(
  execFileSync(
    process.execPath,
    [
      "--input-type=module",
      "-e",
      `import * as g from ${JSON.stringify(GUARD_URL)}; console.log(JSON.stringify({
        APP_VERSION: g.APP_VERSION,
        SURFACES: g.SURFACES,
        POWER_SHELL_PROBES: g.POWER_SHELL_PROBES,
        POWER_SHELL_SCRIPTS: g.POWER_SHELL_SCRIPTS,
        REQUIRED_INSTALL_FILES: g.REQUIRED_INSTALL_FILES,
        powerShellTransportCommand: g.powerShellTransportCommand("__AWR_BODY__"),
      }))`,
    ],
    { encoding: "utf8" },
  ),
) as {
  APP_VERSION: string;
  SURFACES: Record<string, string>;
  POWER_SHELL_PROBES: Record<string, string>;
  POWER_SHELL_SCRIPTS: Record<string, string>;
  REQUIRED_INSTALL_FILES: string[];
  powerShellTransportCommand: string;
};

const [TRANSPORT_PREFIX, TRANSPORT_SUFFIX] = GUARD_CONSTANTS.powerShellTransportCommand.split(
  "__AWR_BODY__",
) as [string, string];

export function unwrapPowerShellTransport(command: string): string {
  if (!command.startsWith(TRANSPORT_PREFIX) || !command.endsWith(TRANSPORT_SUFFIX)) {
    throw new Error("unexpected PowerShell transport wrapper");
  }
  return command.slice(TRANSPORT_PREFIX.length, command.length - TRANSPORT_SUFFIX.length);
}

function absent(filePath: string): Error {
  const error = new Error(`absent: ${filePath}`);
  (error as NodeJS.ErrnoException).code = "ENOENT";
  return error;
}

export interface VNode {
  name: string;
  type: "file" | "dir" | "link";
  content: string;
  size: number;
  isFile?: () => boolean;
  isDirectory?: () => boolean;
  isSymbolicLink?: () => boolean;
  target: string;
  dev: number;
  ino: number;
  mtimeMs: number;
  ctimeMs: number;
}

export class Vfs {
  private readonly nodes = new Map<string, VNode>();
  private readonly fds = new Map<number, string>();
  private nextFd = 10;
  private nextIno = 1;
  lastMkdtemp: string | undefined;

  static key(filePath: string): string {
    const resolved = path.win32.resolve(filePath).toLowerCase();
    return resolved.length > 3 ? resolved.replace(/[\\/]+$/u, "") : resolved;
  }

  addDir(dirPath: string): void {
    const key = Vfs.key(dirPath);
    const parent = path.win32.dirname(dirPath);
    if (parent && Vfs.key(parent) !== key) this.addDir(parent);
    if (!this.nodes.has(key)) {
      this.nodes.set(key, {
        name: path.win32.basename(dirPath),
        type: "dir",
        content: "",
        size: 0,
        target: "",
        dev: 1,
        ino: this.nextIno++,
        mtimeMs: 1700000000000,
        ctimeMs: 1700000000000,
      });
    }
  }

  addFile(filePath: string, content: string): void {
    this.addDir(path.win32.dirname(filePath));
    this.nodes.set(Vfs.key(filePath), {
      name: path.win32.basename(filePath),
      type: "file",
      content,
      size: Buffer.byteLength(content, "utf8"),
      target: "",
      dev: 1,
      ino: this.nextIno++,
      mtimeMs: 1700000000000,
      ctimeMs: 1700000000000,
    });
  }

  addLink(linkPath: string, target: string): void {
    this.addDir(path.win32.dirname(linkPath));
    this.nodes.set(Vfs.key(linkPath), {
      name: path.win32.basename(linkPath),
      type: "link",
      content: "",
      size: 0,
      target,
      dev: 1,
      ino: this.nextIno++,
      mtimeMs: 1700000000000,
      ctimeMs: 1700000000000,
    });
  }

  remove(filePath: string): void {
    const key = Vfs.key(filePath);
    this.nodes.delete(key);
    for (const [child] of this.nodes) {
      if (child.startsWith(`${key}\\`)) this.nodes.delete(child);
    }
  }

  get(filePath: string): VNode | undefined {
    return this.nodes.get(Vfs.key(filePath));
  }

  private statView(node: VNode): VNode {
    return {
      ...node,
      isFile: () => node.type === "file",
      isDirectory: () => node.type === "dir",
      isSymbolicLink: () => node.type === "link",
    };
  }

  statSync = (filePath: string): VNode => {
    const node = this.get(filePath);
    if (!node) throw absent(filePath);
    if (node.type === "link") {
      const target = this.get(node.target);
      if (!target) throw absent(filePath);
      return this.statView(target);
    }
    return this.statView(node);
  };

  lstatSync = (filePath: string): VNode => {
    const node = this.get(filePath);
    if (!node) throw absent(filePath);
    return this.statView(node);
  };

  existsSync = (filePath: string): boolean => this.nodes.has(Vfs.key(filePath));

  readdirSync = (dirPath: string, options?: { withFileTypes?: boolean }): string[] | unknown[] => {
    const key = Vfs.key(dirPath);
    const dir = this.get(dirPath);
    if (!dir || dir.type !== "dir") throw absent(dirPath);
    const prefix = key === "c:\\" ? "c:\\" : `${key}\\`;
    const children: Array<{ name: string; node: VNode }> = [];
    for (const [childKey, node] of this.nodes) {
      if (!childKey.startsWith(prefix)) continue;
      const rest = childKey.slice(prefix.length);
      if (!rest || rest.includes("\\")) continue;
      children.push({ name: node.name || rest, node });
    }
    children.sort((a, b) => a.name.localeCompare(b.name));
    if (options?.withFileTypes) {
      return children.map(({ name, node }) => ({
        name,
        isFile: () => node.type === "file",
        isDirectory: () => node.type === "dir",
        isSymbolicLink: () => node.type === "link",
        isBlockDevice: () => false,
        isCharacterDevice: () => false,
        isFIFO: () => false,
        isSocket: () => false,
      }));
    }
    return children.map(({ name }) => name);
  };

  readFileSync = (filePath: string): string => {
    const node = this.statSync(filePath);
    if (node.type !== "file") throw absent(filePath);
    return node.content;
  };

  readlinkSync = (filePath: string): string => {
    const node = this.get(filePath);
    if (!node || node.type !== "link") throw absent(filePath);
    return node.target;
  };

  mkdirSync = (dirPath: string): void => this.addDir(dirPath);

  mkdtempSync = (prefix: string): string => {
    const base = path.win32.dirname(prefix);
    const name = path.win32.basename(prefix) + Math.random().toString(36).slice(2, 10);
    const full = path.win32.join(base, name);
    this.addDir(full);
    this.lastMkdtemp = full;
    return full;
  };

  rmSync = (filePath: string): void => this.remove(filePath);

  rmdirSync = (dirPath: string): void => {
    const children = this.readdirSync(dirPath) as string[];
    if (children.length > 0) {
      const error = new Error(`not empty: ${dirPath}`);
      (error as NodeJS.ErrnoException).code = "ENOTEMPTY";
      throw error;
    }
    this.remove(dirPath);
  };

  realpathSync: ((filePath: string) => string) & { native: (filePath: string) => string } =
    Object.assign((filePath: string) => filePath, { native: (filePath: string) => filePath });

  openSync = (filePath: string, flags: string): number => {
    if (flags.includes("wx") && this.nodes.has(Vfs.key(filePath))) {
      const error = new Error(`exists: ${filePath}`);
      (error as NodeJS.ErrnoException).code = "EEXIST";
      throw error;
    }
    const fd = this.nextFd++;
    this.fds.set(fd, Vfs.key(filePath));
    if (!flags.includes("r") || flags.includes("+") || flags.includes("w") || flags.includes("a")) {
      this.addFile(filePath, "");
    }
    return fd;
  };

  writeFileSync = (target: string | number, content: string): void => {
    const filePath = typeof target === "number" ? this.fds.get(target) : Vfs.key(target);
    if (!filePath) throw new Error("invalid virtual file descriptor");
    this.addFile(filePath, content);
  };

  closeSync = (fd: number): void => {
    this.fds.delete(fd);
  };

  renameSync = (from: string, to: string): void => {
    const source = this.get(from);
    if (!source) throw absent(from);
    this.remove(to);
    const toKey = Vfs.key(to);
    this.addDir(path.win32.dirname(to));
    this.nodes.set(toKey, { ...source, ino: this.nextIno++ });
    this.remove(from);
  };

  linkSync = (from: string, to: string): void => {
    const source = this.get(from);
    if (!source) throw absent(from);
    if (this.nodes.has(Vfs.key(to))) {
      const error = new Error(`exists: ${to}`);
      (error as NodeJS.ErrnoException).code = "EEXIST";
      throw error;
    }
    this.nodes.set(Vfs.key(to), { ...source, ino: source.ino });
  };

  unlinkSync = (filePath: string): void => {
    if (!this.nodes.has(Vfs.key(filePath))) throw absent(filePath);
    this.nodes.delete(Vfs.key(filePath));
  };
}

interface RegEntry {
  type: "String" | "DWord";
  value: string | number;
}

interface RegKey {
  values: Map<string, RegEntry>;
  subkeys: Set<string>;
}

export interface VirtualProcess {
  pid: number;
  ppid: number;
  name: string;
  executablePath: string;
}

export interface VirtualChild {
  pid: number;
  name: string;
  executablePath: string;
  exitCode: number | null;
  stdout: EventEmitter;
  stderr: EventEmitter;
  once: EventEmitter["once"];
  emit: EventEmitter["emit"];
  kill: () => void;
  finish: (code?: number) => void;
}

export interface SmokeHooks {
  beforeInstall?: (exe: string, args: string[], windows: VirtualWindows) => void;
  beforeUninstall?: (exe: string, args: string[], windows: VirtualWindows) => void;
  beforeHelper?: (exe: string, args: string[], windows: VirtualWindows) => void;
  afterDirectUninstall?: (windows: VirtualWindows) => void;
  afterSetupUninstall?: (windows: VirtualWindows) => void;
  onPhase?: (phase: string, windows: VirtualWindows, args?: string[]) => void;
  failDaemonSpawn?: boolean;
}

export interface SmokeRunOptions {
  hooks?: SmokeHooks;
  patchEntrypoint?: (source: string) => string;
}

export interface SmokeRunResult {
  exit: number | null;
  logs: string;
  helperCalls: { install: number; remove: number; status: number };
  fixedProbeCount: number;
  lockPath: string;
  vfs: Vfs;
  windows: VirtualWindows;
}

const SYSTEM_NAMES = new Set(["PSPath", "PSParentPath", "PSChildName", "PSDrive", "PSProvider"]);

export class VirtualWindows {
  readonly vfs = new Vfs();
  readonly registry = new Map<string, RegKey>();
  readonly shortcuts = new Map<string, string>();
  readonly processes: VirtualProcess[] = [];
  readonly children = new Map<number, VirtualChild>();
  readonly windowClasses = new Set<string>();
  readonly knownFolders: Record<string, string>;
  readonly helperCalls = { install: 0, remove: 0, status: 0 };
  readonly desktopDir = "C:\\iso\\Desktop";
  readonly programsDir = "C:\\iso\\Programs";
  readonly realDataDir = "C:\\iso\\AppData\\Local\\AgentWorkReceipt";
  readonly realPluginDir = "C:\\iso\\real-profile\\.config\\opencode\\plugins";
  readonly childTemp = "C:\\iso\\root\\child-temp";
  readonly fixProbesScript =
    "$ErrorActionPreference = 'Stop'; $k = Get-ItemProperty -LiteralPath $env:AWR_SMOKE_REGISTRY_PATH -ErrorAction Stop; Write-Output ([string]$k.PSObject.Properties[$env:AWR_SMOKE_VALUE_NAME_A].Value + ',' + [string]$k.PSObject.Properties[$env:AWR_SMOKE_VALUE_NAME_B].Value)";
  readonly processTreeScript =
    "Get-CimInstance Win32_Process | ForEach-Object { Write-Output ($_.ProcessId.ToString()+','+$_.ParentProcessId.ToString()+','+$_.Name) }";
  readonly installDirProcessesScript =
    "$ErrorActionPreference = 'Stop'; Get-CimInstance Win32_Process -ErrorAction Stop | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith($env:AWR_SMOKE_INSTALL_DIR) } | ForEach-Object { Write-Output ($_.ProcessId.ToString()+','+$_.Name+','+$_.ExecutablePath) }";

  uninstallerRevision = "v1";
  windowProbeCount = 0;
  fixedProbeCount = 0;
  deferredCleanup = false;
  deferredProbesRemaining = 0;
  hooks: SmokeHooks = {};

  constructor() {
    this.knownFolders = { Desktop: this.desktopDir, Programs: this.programsDir };
    this.vfs.addDir(this.desktopDir);
    this.vfs.addDir(this.realDataDir);
    this.vfs.addDir(path.win32.join(this.realDataDir, "webview2-profile", "EBWebView"));
    this.vfs.addFile(path.win32.join(this.realDataDir, "journal.sqlite"), "live-journal");
    this.vfs.addFile(path.win32.join(this.realDataDir, "state.json"), "stable-real-state");
    this.vfs.addDir(this.realPluginDir);
    this.vfs.addFile(path.win32.join(this.realPluginDir, "awr-bridge.js"), "real-bridge");
    this.vfs.addDir(this.childTemp);
  }

  private key(regPath: string): string {
    return regPath.toLowerCase();
  }

  private ensureKey(regPath: string): RegKey {
    const key = this.key(regPath);
    let entry = this.registry.get(key);
    if (!entry) {
      entry = { values: new Map(), subkeys: new Set() };
      this.registry.set(key, entry);
      const parent = path.win32.dirname(regPath);
      if (parent && parent !== regPath)
        this.ensureKey(parent).subkeys.add(path.win32.basename(regPath));
    }
    return entry;
  }

  setValue(regPath: string, name: string, type: RegEntry["type"], value: string | number): void {
    this.ensureKey(regPath).values.set(name, { type, value });
  }

  deleteValue(regPath: string, name: string): void {
    this.registry.get(this.key(regPath))?.values.delete(name);
  }

  deleteKey(regPath: string): void {
    const key = this.key(regPath);
    this.registry.delete(key);
    const parent = path.win32.dirname(regPath);
    if (parent && parent !== regPath) {
      this.registry.get(this.key(parent))?.subkeys.delete(path.win32.basename(regPath));
    }
    for (const other of [...this.registry.keys()]) {
      if (other.startsWith(`${key}\\`)) this.registry.delete(other);
    }
  }

  getValue(regPath: string, name: string): RegEntry | undefined {
    return this.registry.get(this.key(regPath))?.values.get(name);
  }

  hasKey(regPath: string): boolean {
    return this.registry.has(this.key(regPath));
  }

  setShortcut(linkPath: string, target: string): void {
    this.shortcuts.set(Vfs.key(linkPath), target);
    this.vfs.addDir(path.win32.dirname(linkPath));
    this.vfs.addFile(linkPath, "lnk");
  }

  removeShortcut(linkPath: string): void {
    this.shortcuts.delete(Vfs.key(linkPath));
    this.vfs.remove(linkPath);
  }

  shortcutTarget(linkPath: string): string | undefined {
    return this.shortcuts.get(Vfs.key(linkPath));
  }

  addProcess(name: string, executablePath: string, pid: number, ppid = 0): void {
    this.processes.push({ pid, ppid, name, executablePath });
  }

  removeProcessesUnder(dir: string): void {
    const prefix = path.win32.resolve(dir).toLowerCase();
    for (let i = this.processes.length - 1; i >= 0; i--) {
      const proc = this.processes[i]!;
      if (proc.executablePath.toLowerCase().startsWith(prefix)) this.processes.splice(i, 1);
    }
  }

  linkPaths(root: { desktopLink: string; startMenuDir: string }): {
    desktopLink: string;
    startMenuLink: string;
    helperLink: string;
    uninstallLink: string;
  } {
    const s = GUARD_CONSTANTS.SURFACES;
    return {
      desktopLink: root.desktopLink,
      startMenuLink: path.win32.join(root.startMenuDir, s["startMenuLinkName"]!),
      helperLink: path.win32.join(root.startMenuDir, s["helperLinkName"]!),
      uninstallLink: path.win32.join(root.startMenuDir, s["uninstallLinkName"]!),
    };
  }

  installInto(dir: string, opts: { desktop: boolean; run: boolean; startMenu: boolean }): void {
    const vfs = this.vfs;
    vfs.addDir(dir);
    for (const rel of GUARD_CONSTANTS.REQUIRED_INSTALL_FILES) {
      vfs.addFile(path.win32.join(dir, ...rel.split("/")), `payload:${rel}`);
    }
    vfs.addFile(path.win32.join(dir, "uninstall.exe"), `uninstaller-${this.uninstallerRevision}`);

    const s = GUARD_CONSTANTS.SURFACES;
    const shellExe = path.win32.join(dir, "awr-notch.exe");
    const uninstallExe = path.win32.join(dir, "uninstall.exe");
    const helperExe = path.win32.join(dir, "install-opencode-plugin.cmd");
    this.setValue(s["uninstallKey"]!, "DisplayName", "String", "Agent Work Receipt");
    this.setValue(s["uninstallKey"]!, "DisplayVersion", "String", GUARD_CONSTANTS.APP_VERSION);
    this.setValue(s["uninstallKey"]!, "Publisher", "String", "Agent Work Receipt");
    this.setValue(s["uninstallKey"]!, "InstallLocation", "String", dir);
    this.setValue(s["uninstallKey"]!, "DisplayIcon", "String", `${shellExe},0`);
    this.setValue(s["uninstallKey"]!, "UninstallString", "String", `"${uninstallExe}"`);
    this.setValue(s["uninstallKey"]!, "QuietUninstallString", "String", `"${uninstallExe}" /S`);
    this.setValue(s["uninstallKey"]!, "EstimatedSize", "DWord", 1);
    this.setValue(s["uninstallKey"]!, "NoModify", "DWord", 1);
    this.setValue(s["uninstallKey"]!, "NoRepair", "DWord", 1);
    this.setValue(s["appKey"]!, "InstallDir", "String", dir);

    const links = this.linkPaths({
      desktopLink: path.win32.join(this.desktopDir, s["desktopLinkName"]!),
      startMenuDir: path.win32.join(this.programsDir, s["startMenuFolderName"]!),
    });
    if (opts.desktop) this.setShortcut(links.desktopLink, shellExe);
    if (opts.startMenu) {
      this.setShortcut(links.startMenuLink, shellExe);
      this.setShortcut(links.helperLink, helperExe);
      this.setShortcut(links.uninstallLink, uninstallExe);
    }
    if (opts.run) this.setValue(s["runKey"]!, s["runValue"]!, "String", `"${shellExe}"`);
  }

  private finishChild(child: VirtualChild, code = 0): void {
    if (child.exitCode !== null) return;
    child.exitCode = code;
    if (child.name === "awr-notch.exe") child.stdout.emit("data", Buffer.from("EXIT_CLEAN\n"));
    child.emit("exit", code, null);
    const index = this.processes.findIndex((p) => p.pid === child.pid);
    if (index >= 0) this.processes.splice(index, 1);
  }

  uninstallFrom(dir: string): void {
    const s = GUARD_CONSTANTS.SURFACES;
    const prefix = path.win32.resolve(dir).toLowerCase();
    for (const child of [...this.children.values()]) {
      if (child.executablePath.toLowerCase().startsWith(prefix)) this.finishChild(child);
    }
    this.vfs.remove(path.win32.join(dir, "webview2-profile"));
    for (const rel of GUARD_CONSTANTS.REQUIRED_INSTALL_FILES) {
      this.vfs.remove(path.win32.join(dir, ...rel.split("/")));
    }
    for (const sub of ["plugins\\opencode", "plugins", "tools"]) {
      const subDir = path.win32.join(dir, sub);
      if (this.vfs.existsSync(subDir) && (this.vfs.readdirSync(subDir) as string[]).length === 0) {
        this.vfs.remove(subDir);
      }
    }
    if (Vfs.key(dir) === Vfs.key(this.realDataDir)) {
      for (const name of [
        "journal.sqlite",
        "journal.sqlite-wal",
        "journal.sqlite-shm",
        "opencode-spool.jsonl",
        "opencode-spool.jsonl.1",
        "notch-prefs.json",
      ]) {
        this.vfs.remove(path.win32.join(dir, name));
      }
    }
    if (this.vfs.existsSync(dir) && (this.vfs.readdirSync(dir) as string[]).length === 0) {
      this.vfs.remove(dir);
    }
    this.deleteKey(s["uninstallKey"]!);
    this.deleteKey(s["appKey"]!);
    this.deleteValue(s["runKey"]!, s["runValue"]!);
    const links = this.linkPaths({
      desktopLink: path.win32.join(this.desktopDir, s["desktopLinkName"]!),
      startMenuDir: path.win32.join(this.programsDir, s["startMenuFolderName"]!),
    });
    for (const link of Object.values(links)) this.removeShortcut(link);
    this.vfs.remove(path.win32.join(this.programsDir, s["startMenuFolderName"]!));
    this.removeProcessesUnder(dir);
    this.windowClasses.clear();
  }

  private tickDeferred(): void {
    if (this.deferredProbesRemaining > 0) {
      this.deferredProbesRemaining -= 1;
      if (this.deferredProbesRemaining === 0) this.windowClasses.delete("AwrNativeNotch");
    }
  }

  private respondPowerShell(script: string, env: Record<string, string | undefined>): string {
    const p = GUARD_CONSTANTS.POWER_SHELL_PROBES;
    const q = GUARD_CONSTANTS.POWER_SHELL_SCRIPTS;

    if (script === p["knownFolder"]) {
      const folder = env["AWR_SMOKE_KNOWN_FOLDER"] ?? "";
      const result = this.knownFolders[folder];
      if (!result) throw new Error(`unknown known folder: ${folder}`);
      return `${result}\r\n`;
    }
    if (script === p["registryKey"]) {
      return `${this.hasKey(env["AWR_SMOKE_REGISTRY_PATH"] ?? "") ? "TRUE" : "FALSE"}\r\n`;
    }
    if (script === p["registryProperty"]) {
      const exists = this.getValue(
        env["AWR_SMOKE_REGISTRY_PATH"] ?? "",
        env["AWR_SMOKE_VALUE_NAME"] ?? "",
      );
      return `${exists ? "TRUE" : "FALSE"}\r\n`;
    }
    if (script === p["process"]) {
      const a = (env["AWR_SMOKE_PROCESS_NAME_A"] ?? "").toLowerCase();
      const b = (env["AWR_SMOKE_PROCESS_NAME_B"] ?? "").toLowerCase();
      this.tickDeferred();
      return `${this.processes.some((x) => x.name.toLowerCase() === a || x.name.toLowerCase() === b) ? "TRUE" : "FALSE"}\r\n`;
    }
    if (script === p["window"]) {
      this.windowProbeCount += 1;
      const a = env["AWR_SMOKE_WINDOW_CLASS_A"] ?? "";
      const b = env["AWR_SMOKE_WINDOW_CLASS_B"] ?? "";
      this.tickDeferred();
      return `${this.windowClasses.has(a) || this.windowClasses.has(b) ? "TRUE" : "FALSE"}\r\n`;
    }
    if (script === q["registryValue"]) {
      const entry = this.getValue(
        env["AWR_SMOKE_REGISTRY_PATH"] ?? "",
        env["AWR_SMOKE_VALUE_NAME"] ?? "",
      );
      return entry ? `${entry.value}\r\n` : "";
    }
    if (script === q["appKeyOwnership"]) {
      const keyPath = env["AWR_SMOKE_REGISTRY_PATH"] ?? "";
      if (!this.hasKey(keyPath)) return '{"present":false}\r\n';
      const key = this.registry.get(this.key(keyPath))!;
      const unexpected = [...key.values.keys()].filter(
        (name) =>
          !SYSTEM_NAMES.has(name) &&
          name !== env["AWR_SMOKE_INSTALL_DIR_NAME"] &&
          name !== env["AWR_SMOKE_PLUGIN_VALUE_NAME"],
      );
      const install = key.values.get(env["AWR_SMOKE_INSTALL_DIR_NAME"] ?? "");
      const plugin = key.values.get(env["AWR_SMOKE_PLUGIN_VALUE_NAME"] ?? "");
      return `${JSON.stringify({
        present: true,
        installDir: install ? String(install.value) : null,
        pluginPresent: Boolean(plugin),
        pluginPath: plugin ? String(plugin.value) : null,
        unexpectedValues: unexpected,
        subkeys: [...key.subkeys],
      })}\r\n`;
    }
    if (script === q["uninstallKeyOwnership"]) {
      const keyPath = env["AWR_SMOKE_REGISTRY_PATH"] ?? "";
      if (!this.hasKey(keyPath)) return '{"present":false}\r\n';
      const key = this.registry.get(this.key(keyPath))!;
      return `${JSON.stringify({
        present: true,
        values: [...key.values.entries()]
          .sort(([a], [b]) => a.localeCompare(b))
          .map(([name, entry]) => ({ name, type: entry.type, value: entry.value })),
        subkeys: [...key.subkeys].sort(),
      })}\r\n`;
    }
    if (script === q["shortcutTarget"]) {
      const linkPath = env["AWR_SMOKE_SHORTCUT_PATH"] ?? "";
      const target = this.shortcutTarget(linkPath);
      if (target === undefined) throw new Error(`shortcut unavailable: ${linkPath}`);
      return `${target}\r\n`;
    }
    if (script === q["postClose"]) {
      for (const child of [...this.children.values()].reverse()) {
        if (child.name === "awr-notch.exe" && child.exitCode === null) {
          this.finishChild(child);
          break;
        }
      }
      return "CLOSE_SENT\r\n";
    }
    if (script === this.fixProbesScript) return "1,1\r\n";
    if (script === this.processTreeScript) {
      return this.processes
        .map((x) => `${x.pid},${x.ppid},${x.name}`)
        .concat("")
        .join("\r\n");
    }
    if (script === this.installDirProcessesScript) {
      const prefix = (env["AWR_SMOKE_INSTALL_DIR"] ?? "").toLowerCase();
      return this.processes
        .filter((x) => x.executablePath.toLowerCase().startsWith(prefix))
        .map((x) => `${x.pid},${x.name},${x.executablePath}`)
        .concat("")
        .join("\r\n");
    }
    throw new Error(`unsupported production PowerShell script: ${script.slice(0, 160)}`);
  }

  readonly execFileSync = (
    exe: string,
    args: string[],
    options: { env?: Record<string, string | undefined> } = {},
  ): string => {
    if (exe !== "powershell.exe" || !args.includes("-NonInteractive")) {
      throw new Error("unsafe PowerShell invocation");
    }
    const command = args[args.length - 1] ?? "";
    const inner = unwrapPowerShellTransport(command);
    const output = this.respondPowerShell(inner, options.env ?? {});
    return Buffer.from(output, "utf8").toString("base64");
  };

  readonly spawnSync = (
    exe: string,
    args: string[],
  ): { status: number; stdout: string; stderr: string } => {
    const s = GUARD_CONSTANTS.SURFACES;
    const root = this.vfs.lastMkdtemp ?? "C:\\iso\\root";
    const installDir = path.win32.join(root, "install");
    const setupDir = path.win32.join(root, "setup-install");
    const fakeProfile = path.win32.join(root, "fake-profile");
    const fakePlugin = path.win32.join(
      fakeProfile,
      ".config",
      "opencode",
      "plugins",
      "awr-bridge.js",
    );
    const installedPlugin = path.win32.join(installDir, "plugins", "opencode", "awr-bridge.js");
    let status = 0;
    let stdout = "";
    let stderr = "";
    if (exe === "C:\\iso\\installer\\AgentWorkReceipt-Setup.exe") {
      this.hooks.beforeInstall?.(exe, args, this);
      this.uninstallerRevision = "v1";
      this.installInto(installDir, { desktop: true, run: true, startMenu: true });
    } else if (exe === path.win32.join(installDir, "uninstall.exe")) {
      this.hooks.beforeUninstall?.(exe, args, this);
      this.uninstallFrom(installDir);
      this.hooks.afterDirectUninstall?.(this);
      if (this.deferredCleanup) {
        this.windowClasses.add("AwrNativeNotch");
        this.deferredProbesRemaining = 3;
      }
    } else if (exe === "cmd.exe") {
      this.hooks.beforeHelper?.(exe, args, this);
      if (args.includes("status")) {
        this.helperCalls.status++;
        stdout = "installed, matches bundled copy\nAWR_OPENCODE_PLUGIN=present\n";
      } else if (args.includes("remove")) {
        this.helperCalls.remove++;
        const sourceContent = this.vfs.readFileSync(installedPlugin);
        const recorded = this.getValue(s["appKey"]!, "InstalledOpenCodePlugin");
        const recordedPath = recorded ? String(recorded.value) : "";
        if (!this.vfs.existsSync(fakePlugin)) {
          this.deleteValue(s["appKey"]!, "InstalledOpenCodePlugin");
          stdout = "AWR_OPENCODE_PLUGIN=missing\n";
        } else if (
          !args.includes("-Force") &&
          (!recordedPath || Vfs.key(recordedPath) !== Vfs.key(fakePlugin))
        ) {
          status = 1;
          stderr =
            "AWR_PLUGIN_ERROR Not removing a plugin this app did not record installing. Use 'remove -Force' to remove it anyway.\n";
        } else if (
          !args.includes("-Force") &&
          this.vfs.readFileSync(fakePlugin) !== sourceContent
        ) {
          status = 1;
          stderr =
            "AWR_PLUGIN_ERROR The installed plugin differs from the bundled copy. Use 'remove -Force' to back it up and remove it.\n";
        } else {
          this.vfs.remove(fakePlugin);
          this.deleteValue(s["appKey"]!, "InstalledOpenCodePlugin");
          stdout = "AWR_OPENCODE_PLUGIN=removed\n";
        }
      } else if (args.includes("install")) {
        this.helperCalls.install++;
        const sourceContent = this.vfs.readFileSync(installedPlugin);
        const identical =
          this.vfs.existsSync(fakePlugin) && this.vfs.readFileSync(fakePlugin) === sourceContent;
        if (!identical) {
          this.vfs.addFile(fakePlugin, sourceContent);
          this.setValue(s["appKey"]!, "InstalledOpenCodePlugin", "String", fakePlugin);
        }
        stdout = "AWR_OPENCODE_PLUGIN=installed\n";
      }
    } else if (exe === "powershell.exe") {
      if (args.includes("-Check")) {
        stdout = "SETUP_CHECK=ok\nAWR_OPENCODE_PLUGIN=missing\n";
      } else if (args.includes("-Uninstall")) {
        this.uninstallFrom(setupDir);
        this.hooks.afterSetupUninstall?.(this);
        stdout = "SETUP_RESULT=uninstalled\n";
      } else {
        this.hooks.beforeInstall?.(exe, args, this);
        this.uninstallerRevision = "v2";
        this.installInto(setupDir, { desktop: false, run: false, startMenu: true });
        this.setValue(s["appKey"]!, "InstallDir", "String", setupDir);
        stdout = "SETUP_RESULT=ok\n";
      }
    }
    return { status, stdout, stderr };
  };

  readonly spawn = (
    exe: string,
    _args: string[],
    options: { env?: Record<string, string | undefined> },
  ): unknown => {
    const isDaemon = exe.endsWith("awr-daemon.exe");
    if (isDaemon && this.hooks.failDaemonSpawn) throw new Error("forced daemon spawn failure");
    const pid = isDaemon ? 101 : 200 + this.processes.length;
    const name = isDaemon ? "awr-daemon.exe" : "awr-notch.exe";
    this.addProcess(name, exe, pid, isDaemon ? 200 : 1);
    if (!isDaemon) {
      this.windowClasses.add("AwrNativeNotch");
      if (options.env?.["AWR_SHELL_NOTCH_AUTOEXPAND"]) {
        this.vfs.addDir(path.win32.join(path.win32.dirname(exe), "webview2-profile", "EBWebView"));
      }
    }
    const emitter = new EventEmitter();
    const child: VirtualChild = {
      pid,
      name,
      executablePath: exe,
      exitCode: null,
      stdout: new EventEmitter(),
      stderr: new EventEmitter(),
      once: emitter.once.bind(emitter),
      emit: emitter.emit.bind(emitter),
      kill: () => this.finishChild(child),
      finish: (code = 0) => this.finishChild(child, code),
    };
    this.children.set(pid, child);
    const readyText = isDaemon
      ? "READY\n"
      : "NOTCH_NATIVE_READY\nWINDOW_READY hwnd=123\n" +
        (options.env?.["AWR_SHELL_NOTCH_AUTOEXPAND"] ? "NOTCH_WEBVIEW_LAZY_INIT\n" : "");
    queueMicrotask(() => child.stdout.emit("data", Buffer.from(readyText)));
    return child;
  };
}

export async function runRealSmokeEntrypoint(
  options: SmokeRunOptions = {},
): Promise<SmokeRunResult> {
  const original = readFileSync(SMOKE, "utf8");
  let source = options.patchEntrypoint ? options.patchEntrypoint(original) : original;
  if (options.hooks?.onPhase) {
    source = source
      .replace(
        "const inst = runInstallerMutation(",
        '__AWR_SMOKE_HOOK("pre-install-check");\n  const inst = runInstallerMutation(',
      )
      .replace(
        "const execute = () => runWait(exe, args, 180000, env);",
        '__AWR_SMOKE_HOOK("pre-helper-check", args);\n    const execute = () => runWait(exe, args, 180000, env);',
      )
      .replace(
        "return ownership;",
        '__AWR_SMOKE_HOOK("pre-uninstall-check");\n            return ownership;',
      );
  }
  const windows = new VirtualWindows();
  windows.hooks = options.hooks ?? {};
  const { vfs } = windows;
  const lockPath = path.win32.join(
    "C:\\iso\\system-temp",
    "agent-work-receipt-installer-smoke.lock",
  );
  const setupExe = "C:\\iso\\installer\\AgentWorkReceipt-Setup.exe";
  const realTemp = "C:\\iso\\real-temp";
  vfs.addFile(setupExe, "setup-binary");
  vfs.addDir(realTemp);

  const logs: string[] = [];
  let exitCode: number | null = null;
  let virtualNow = Date.now();
  const context = vm.createContext({
    __AWR_SMOKE_HOOK: (phase: string, args?: string[]) =>
      options.hooks?.onPhase?.(phase, windows, args),
    Buffer,
    TextDecoder,
    Date: { now: () => virtualNow },
    console: {
      log: (line: unknown) => logs.push(String(line)),
      error: (line: unknown) => logs.push(String(line)),
    },
    setTimeout: (callback: () => void, ms = 0) => {
      virtualNow += Math.max(0, Math.min(ms, 1000));
      queueMicrotask(callback);
      return 1;
    },
    clearTimeout() {},
    process: {
      env: {
        TEMP: realTemp,
        TMP: realTemp,
        APPDATA: "C:\\iso\\AppData\\Roaming",
        LOCALAPPDATA: "C:\\iso\\AppData\\Local",
        USERPROFILE: "C:\\iso\\real-profile",
      },
      kill(pid: number) {
        if (!windows.processes.some((p) => p.pid === pid)) throw new Error("not alive");
        return true;
      },
      exit(code: number) {
        exitCode = code;
        throw new Error(`EXPECTED_EXIT_${code}`);
      },
      stdout: { write: (line: unknown) => logs.push(String(line)) },
      stderr: { write: (line: unknown) => logs.push(String(line)) },
    },
  });

  function synthetic(identifier: string, values: Record<string, unknown>): vm.SyntheticModule {
    return new vm.SyntheticModule(
      Object.keys(values),
      function () {
        for (const [name, value] of Object.entries(values)) this.setExport(name, value);
      },
      { context, identifier },
    );
  }

  const childProcess = {
    spawn: windows.spawn,
    spawnSync: windows.spawnSync,
    execFileSync: windows.execFileSync,
  };
  const virtualReadFileSync = (filePath: string): string => {
    if (!vfs.existsSync(filePath) && filePath.toLowerCase().endsWith("package.json")) {
      return readFileSync(filePath, "utf8");
    }
    return vfs.readFileSync(filePath);
  };
  const nodeFs = {
    existsSync: vfs.existsSync,
    lstatSync: vfs.lstatSync,
    statSync: vfs.statSync,
    mkdirSync: vfs.mkdirSync,
    mkdtempSync: vfs.mkdtempSync,
    readdirSync: vfs.readdirSync,
    readFileSync: virtualReadFileSync,
    realpathSync: vfs.realpathSync,
    rmdirSync: vfs.rmdirSync,
    rmSync: vfs.rmSync,
    openSync: vfs.openSync,
    writeFileSync: vfs.writeFileSync,
    closeSync: vfs.closeSync,
    renameSync: vfs.renameSync,
    linkSync: vfs.linkSync,
    unlinkSync: vfs.unlinkSync,
    readlinkSync: vfs.readlinkSync,
  };
  const modules: Record<string, vm.SyntheticModule> = {
    "node:child_process": synthetic("node:child_process", childProcess),
    "node:crypto": synthetic("node:crypto", { createHash, randomUUID: () => "smoke-token" }),
    "node:fs": synthetic("node:fs", nodeFs),
    "node:os": synthetic("node:os", { tmpdir: () => "C:\\iso\\system-temp" }),
    "node:path": synthetic("node:path", { default: path.win32 }),
    "node:url": synthetic("node:url", {
      fileURLToPath: (url: string) =>
        url === GUARD_URL ? fileURLToPath(GUARD_URL) : "C:\\iso\\installer\\smoke-installer.mjs",
    }),
  };

  const guardModule = new vm.SourceTextModule(readFileSync(GUARD, "utf8"), {
    context,
    identifier: GUARD_URL,
    initializeImportMeta(meta) {
      meta.url = GUARD_URL;
    },
  });
  const smokeUrl = pathToFileURL(SMOKE).href;
  const entrypoint = new vm.SourceTextModule(source, {
    context,
    identifier: smokeUrl,
    initializeImportMeta(meta) {
      meta.url = smokeUrl;
    },
  });

  const linker = (specifier: string): Promise<vm.Module> | vm.Module => {
    if (specifier === "./smoke-guard.mjs") return guardModule;
    const mod = modules[specifier];
    if (!mod) throw new Error(`unexpected import ${specifier}`);
    return mod;
  };
  await entrypoint.link(linker);
  try {
    await entrypoint.evaluate();
  } catch (error) {
    if (!String(error).startsWith("Error: EXPECTED_EXIT_")) throw error;
  }
  const probeLogs = logs.filter((line) =>
    line.includes("all seven fixed process/window surfaces clear"),
  );
  windows.fixedProbeCount = probeLogs.length;
  return {
    exit: exitCode,
    logs: logs.join("\n"),
    helperCalls: { ...windows.helperCalls },
    fixedProbeCount: windows.fixedProbeCount,
    lockPath,
    vfs,
    windows,
  };
}
