import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { copyFileSync, existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));

export const repoRoot = path.resolve(here, "..");
export const DAEMON_RELEASE_DIR = path.join(repoRoot, "apps", "daemon", "target", "release");
export const NOTCH_RELEASE_DIR = path.join(repoRoot, "apps", "notch", "target", "release");
export const DAEMON_EXE = path.join(DAEMON_RELEASE_DIR, "awr-daemon.exe");
export const NOTCH_EXE = path.join(NOTCH_RELEASE_DIR, "awr-notch.exe");
export const WEBVIEW2_LOADER = path.join(NOTCH_RELEASE_DIR, "WebView2Loader.dll");

export function runChecked(cmd, args, options = {}) {
  const result = spawnSync(cmd, args, { stdio: "inherit", ...options });
  if (result.error) throw new Error(`${cmd} failed to start: ${result.error.message}`);
  if (result.status !== 0) throw new Error(`${cmd} ${args.join(" ")} exited with ${result.status}`);
}

export function sha256File(file) {
  return createHash("sha256").update(readFileSync(file)).digest("hex");
}

function findWebView2Loader() {
  const buildRoot = path.join(NOTCH_RELEASE_DIR, "build");
  if (existsSync(buildRoot)) {
    for (const entry of readdirSync(buildRoot).sort()) {
      if (!entry.startsWith("webview2-com-sys-")) continue;
      const candidate = path.join(buildRoot, entry, "out", "x64", "WebView2Loader.dll");
      if (existsSync(candidate)) return candidate;
    }
  }
  const cargoHome = process.env.CARGO_HOME || path.join(os.homedir(), ".cargo");
  const registryRoot = path.join(cargoHome, "registry", "src");
  if (existsSync(registryRoot)) {
    for (const indexDir of readdirSync(registryRoot).sort()) {
      const indexPath = path.join(registryRoot, indexDir);
      let crates = [];
      try {
        crates = readdirSync(indexPath);
      } catch {
        continue;
      }
      for (const crate of crates.sort()) {
        if (!crate.startsWith("webview2-com-sys-")) continue;
        const candidate = path.join(indexPath, crate, "x64", "WebView2Loader.dll");
        if (existsSync(candidate)) return candidate;
      }
    }
  }
  return null;
}

export function ensureWebView2Loader() {
  const source = findWebView2Loader();
  if (!source) {
    throw new Error(
      "WebView2Loader.dll not found in apps/notch/target/release/build or the Cargo registry; run `cargo build --release --manifest-path apps/notch/Cargo.toml` first",
    );
  }
  if (path.resolve(source) !== path.resolve(WEBVIEW2_LOADER)) {
    copyFileSync(source, WEBVIEW2_LOADER);
  }
  return WEBVIEW2_LOADER;
}

export function build() {
  if (process.platform !== "win32") {
    throw new Error("Agent Work Receipt targets Windows only (expected win32).");
  }
  runChecked("cargo", [
    "build",
    "--locked",
    "--release",
    "--manifest-path",
    path.join(repoRoot, "apps", "daemon", "Cargo.toml"),
  ]);
  runChecked("cargo", [
    "build",
    "--locked",
    "--release",
    "--manifest-path",
    path.join(repoRoot, "apps", "notch", "Cargo.toml"),
  ]);
  ensureWebView2Loader();
  for (const file of [DAEMON_EXE, NOTCH_EXE, WEBVIEW2_LOADER]) {
    if (!existsSync(file)) throw new Error(`missing build output: ${file}`);
    console.log(
      `BUILT ${path.relative(repoRoot, file)} bytes=${statSync(file).size} sha256=${sha256File(file)}`,
    );
  }
  return { daemonExe: DAEMON_EXE, notchExe: NOTCH_EXE, webview2Loader: WEBVIEW2_LOADER };
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    build();
  } catch (error) {
    console.error(`BUILD_FAILED ${error instanceof Error ? error.message : String(error)}`);
    process.exit(1);
  }
}
