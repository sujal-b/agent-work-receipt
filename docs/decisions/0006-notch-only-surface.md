# Decision 0006 — Top-screen notch as sole desktop surface

**Date:** 2026-12-16 · **Updated:** 2026-12-17 · **Authority:** Product Owner · **Status:** Accepted

## Context

Earlier iterations explored a windowed desktop inbox/prototype alongside an OpenCode integration
and several pre-pivot experiments (Phase-0 research protocols, a React/Vite prototype, a
synthetic TypeScript reference daemon, and non-OpenCode adapter harnesses). Those experiments
are not part of the product.

## Decision

1. **Notch-only, OpenCode-centric surface.** The top-screen notch (`apps/notch`: native
   Direct2D/DirectWrite/DirectComposition collapsed and peek aperture in `src/native_notch.rs`,
   lazily expanding into the `notch.html` WebView2 receipt card) is the sole product UI surface.
   The product is focused on OpenCode (`apps/daemon`, `plugins/opencode/awr-bridge.js`, and the
   local `opencode.db`/spool observation path).
2. **Windowed prototype removed.** `apps/prototype` and the windowed host path in
   `apps/notch/src/main.rs` were permanently removed from the codebase, CI, and NSIS installer.
3. **Engine and OpenCode packages preserved.** `packages/{contracts,domain,opencode-adapter,storage}`,
   `plugins/opencode/`, `apps/daemon/`, `apps/notch/`, `installer/`, and
   `tests/security/opencode-stress.test.ts` remain the maintained implementation. Non-OpenCode
   agent adapters, the pre-pivot plan package, and synthetic reference daemons/harnesses were
   removed.
4. **Docs aligned.** `README.md` and `docs/` describe only the notch-only OpenCode product:
   architecture, installer behavior, notch design/quality, OpenCode compatibility, and this ADR.
   Superseded pre-pivot study protocols, gate registries, and milestone reports were retired.

## Consequences

- Release verification covers the Rust shell and daemon, the OpenCode bridge plugin, the
  TypeScript packages/fixtures, and the NSIS installer/uninstaller.
- The read-only observation boundary remains in force: the notch never approves permissions,
  submits forms, edits OpenCode configuration, or mutates OpenCode data.
- Product claims remain limited to observed local evidence; no user-validation or
  gate-passed claims are made.
