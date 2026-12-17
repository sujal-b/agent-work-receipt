import { spawnSync } from "node:child_process";
import { existsSync, statSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import {
  build,
  DAEMON_EXE,
  NOTCH_EXE,
  repoRoot,
  sha256File,
  WEBVIEW2_LOADER,
} from "../scripts/build.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const skipBuild = process.argv.includes("--skip-build");
const setupExe = path.join(here, "AgentWorkReceipt-Setup.exe");

export function findMakensis() {
  const candidates = [
    process.env.MAKENSIS,
    "C:\\Program Files (x86)\\NSIS\\makensis.exe",
    "C:\\Program Files\\NSIS\\makensis.exe",
  ].filter(Boolean);
  for (const candidate of candidates) {
    if (existsSync(candidate)) return candidate;
  }
  const which = spawnSync("where", ["makensis"], { encoding: "utf8" });
  if (which.status === 0) {
    const first = (which.stdout ?? "")
      .split(/\r?\n/)
      .map((line) => line.trim())
      .find(Boolean);
    if (first) return first;
  }
  throw new Error("makensis.exe not found. Install NSIS 3.x or set MAKENSIS to makensis.exe.");
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    if (!skipBuild) build();
    const inputs = [
      NOTCH_EXE,
      WEBVIEW2_LOADER,
      DAEMON_EXE,
      path.join(repoRoot, "plugins", "opencode", "awr-bridge.js"),
      path.join(repoRoot, "tools", "awr-opencode.ps1"),
    ];
    for (const file of inputs) {
      if (!existsSync(file)) throw new Error(`missing installer input: ${file}`);
      console.log(
        `INPUT ${path.relative(repoRoot, file)} bytes=${statSync(file).size} sha256=${sha256File(file)}`,
      );
    }
    const makensis = findMakensis();
    const result = spawnSync(makensis, ["/V2", "installer.nsi"], { cwd: here, stdio: "inherit" });
    if (result.error) throw new Error(`makensis failed to start: ${result.error.message}`);
    if (result.status !== 0) throw new Error(`makensis exited with ${result.status}`);
    if (!existsSync(setupExe)) throw new Error(`missing installer output: ${setupExe}`);
    console.log(
      `INSTALLER ${path.relative(repoRoot, setupExe)} bytes=${statSync(setupExe).size} sha256=${sha256File(setupExe)}`,
    );
  } catch (error) {
    console.error(
      `INSTALLER_BUILD_FAILED ${error instanceof Error ? error.message : String(error)}`,
    );
    process.exit(1);
  }
}
