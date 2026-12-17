import { copyFileSync, existsSync, readdirSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));

/**
 * Ensure WebView2Loader.dll sits next to the notch executable before a smoke or
 * measurement run. Installed copies already carry the loader; dev runs resolve
 * it from the webview2-com-sys Cargo build output or the Cargo registry cache.
 */
export function ensureWebView2Loader(shellExe) {
  const loaderDst = path.join(path.dirname(shellExe), "WebView2Loader.dll");
  if (existsSync(loaderDst)) return loaderDst;

  const localCopy = path.join(here, "WebView2Loader.dll");
  if (existsSync(localCopy)) {
    copyFileSync(localCopy, loaderDst);
    return loaderDst;
  }

  const releaseBuildRoot = path.join(here, "target", "release", "build");
  if (existsSync(releaseBuildRoot)) {
    for (const entry of readdirSync(releaseBuildRoot).sort()) {
      if (!entry.startsWith("webview2-com-sys-")) continue;
      const candidate = path.join(releaseBuildRoot, entry, "out", "x64", "WebView2Loader.dll");
      if (existsSync(candidate)) {
        copyFileSync(candidate, loaderDst);
        return loaderDst;
      }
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
        if (existsSync(candidate)) {
          copyFileSync(candidate, loaderDst);
          return loaderDst;
        }
      }
    }
  }

  return null;
}
