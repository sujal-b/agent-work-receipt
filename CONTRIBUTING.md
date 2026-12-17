# Contributing to Agent Work Receipt

Thanks for your interest. This project is Windows-only and relatively small;
clear, focused changes are valued over volume.

## Prerequisites

- Windows 10/11 x64 with Microsoft Edge WebView2 Runtime (included with
  Windows 11 and most Windows 10 devices; required for the expanded receipt
  card, not for the native notch strip).
- Node.js **24 or newer** and npm.
- Rust stable toolchain with `rustfmt` and `clippy` (MSVC or GNU toolchain
  for `x86_64-pc-windows-msvc`/`-gnu`; release builds are tested with the
  installed stable toolchain).
- [NSIS 3.x](https://nsis.sourceforge.io/) (`makensis.exe` on `PATH` or at
  `C:\Program Files (x86)\NSIS\makensis.exe`) for installer builds.
- [OpenCode](https://opencode.ai) if you want to exercise the live bridge
  manually (optional).

## Setup

```powershell
npm ci
cargo build --locked --release --manifest-path apps/daemon/Cargo.toml
cargo build --locked --release --manifest-path apps/notch/Cargo.toml
```

`npm run build` (`node scripts/build.mjs`) runs both release builds and
stages `WebView2Loader.dll` beside `awr-notch.exe`.

## Verification before a pull request

```powershell
npm run typecheck
npm run lint
npm run format:check
npm run audit
npm test

cargo fmt --manifest-path apps/daemon/Cargo.toml --check
cargo fmt --manifest-path apps/notch/Cargo.toml --check
cargo clippy --manifest-path apps/daemon/Cargo.toml --all-targets --locked -- -D warnings
cargo clippy --manifest-path apps/notch/Cargo.toml --all-targets --locked -- -D warnings
cargo test --manifest-path apps/daemon/Cargo.toml --locked
cargo test --manifest-path apps/notch/Cargo.toml --locked
```

Windows GUI/integration checks require a build first:

```powershell
node scripts/build.mjs
node installer/build.mjs --skip-build
node installer/smoke-installer.mjs
node apps/daemon/smoke-opencode-spool.mjs
node apps/notch/smoke-notch.mjs
node apps/notch/smoke-native-notch.mjs
node apps/notch/smoke-native-peek.mjs
node apps/notch/smoke-single-instance.mjs
```

### Data-safety rules for tests and manual runs

- **Never** point tests or experiments at real user data:
  `%LOCALAPPDATA%\AgentWorkReceipt`, `%USERPROFILE%\.config\opencode`, or
  `%USERPROFILE%\.local\share\opencode\opencode.db`.
- Use isolated temp directories and the documented environment overrides
  (`AWR_RUST_JOURNAL`, `AWR_RUST_JOURNAL_BACKEND`, `AWR_RUST_PIPE_NAME`,
  `AWR_OPENCODE_SPOOL`, `AWR_SHELL_LOG`, `AWR_SHELL_TEST`). See
  [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#environment-overrides).
- `installer/smoke-installer.mjs` snapshots real user data and fails if it
  changes; keep it that way.
- Clean up test artifacts (temp dirs, registry keys under
  `HKCU\Software\AgentWorkReceipt`, Start Menu/Desktop shortcuts created by
  the installer smoke test).

## Code conventions

- **TypeScript packages** run directly on Node 24 type-stripping. Use
  erasable TypeScript only (no enums, namespaces, or parameter properties),
  ESM with explicit `.ts`/`.mjs` extensions, and `import type` for types.
  `npm run typecheck` uses `strict`, `noUncheckedIndexedAccess`, and
  `exactOptionalPropertyTypes`.
- **JavaScript** (`plugins/opencode/awr-bridge.js`, `*.mjs` harnesses) is
  plain ESM. The bridge is loaded inside OpenCode and must stay dependency-free.
- **Rust** is formatted with `rustfmt` and must pass `clippy -D warnings`.
  Avoid adding dependencies unless necessary; both crates are pinned with
  `--locked` and keep release profiles stripped.
- **Formatting/linting:** Prettier (`.prettierrc.json`), ESLint
  (`eslint.config.mjs`), `cargo fmt`, `cargo clippy`.
- **Docs:** keep links valid (`Markdown` relative links), keep claims
  accurate, and update [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) if
  you add a vendored asset or dependency.

## Product rules that must not regress

- **Notch-only surface:** the top-screen notch is the sole UI surface
  ([Decision 0006](docs/decisions/0006-notch-only-surface.md)).
- **Read-only boundary:** the notch and bridge must never approve
  permissions, submit forms, edit OpenCode configuration, or write to
  OpenCode data.
- **Honest copy:** never use `Verified` or `Task completed`; the canonical
  status vocabulary is `Needs approval`, `Input required`, `Working`,
  `Retrying`, `Compacting`, `Finished`, `Failed`, `Stopped`, `Ready`, `Quiet`,
  `Unknown`, and check/evidence vocabulary is `Observed pass`,
  `Observed failure`, `Agent-claimed pass`, `Agent-claimed failure`, `Stale`,
  `No check observed`, and `Unclear`. See
  [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#truthfulness-and-copy).
- **OpenCode contract:** bridge hooks/events must match the plugin API
  documented in
  [docs/engineering/opencode/OPENCODE_COMPATIBILITY.md](docs/engineering/opencode/OPENCODE_COMPATIBILITY.md).
- **Install/uninstall safety:** uninstall must only remove the plugin copy it
  recorded installing *and* that is still byte-identical, and must only touch
  data inside the install directory. Custom-dir uninstalls do not touch
  `%LOCALAPPDATA%\AgentWorkReceipt`.

## Submitting changes

1. Open an issue for larger changes so scope can be agreed first.
2. Keep pull requests focused; include a short description, test evidence,
   and any docs updates.
3. Fill out the pull request template checklist.
4. By contributing, you agree that your contributions are licensed under the
   repository's [MIT License](LICENSE). No CLA is required.

## Reporting security issues

Do not open public issues for vulnerabilities; follow [SECURITY.md](SECURITY.md).
