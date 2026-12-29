# Install, update, and uninstall Agent Work Receipt

Agent Work Receipt is a **Windows 10/11 x64** top-screen notch for
[OpenCode](https://opencode.ai). It installs per user — no administrator rights,
no services, no background network listener.

New here? Read [README.md](README.md) first for what the app does and real
screenshots. This file is the complete setup reference for humans and AI
agents.

## Pick your path

| You are… | Use |
|---|---|
| A human installing on Windows 10/11 x64 | [Install on Windows 10/11 x64](#install-on-windows-1011-x64) |
| A script or AI agent | [Scripted prebuilt install](#scripted-prebuilt-install) or [Unattended setup for AI agents](#unattended-setup-for-ai-agents) |
| Contributing or building from source | [Contributors: build from source](#contributors-build-from-source) |
| Adding/removing the OpenCode plugin | [OpenCode bridge plugin helper](#opencode-bridge-plugin-helper) |

## Install on Windows 10/11 x64

Prebuilt installers are attached to the
[GitHub Releases page](https://github.com/sujal-b/agent-work-receipt/releases/latest)
when a release is published.

1. Download `AgentWorkReceipt-Setup.exe` from the latest release.
2. Run it. It installs per-user (no administrator rights, no services) through a
   two-screen express flow:
   - **Options** — the Desktop shortcut and **Start with Windows** are
     pre-selected; **OpenCode bridge plugin** is opt-in (pre-ticked only when an
     OpenCode config or data folder is detected). The plugin copies
     `awr-bridge.js` to `%USERPROFILE%\.config\opencode\plugins\`; restart
     OpenCode afterwards.
   - **Install** — installs the app and auto-launches Agent Work Receipt when it
     finishes. There are no welcome, directory, or finish pages and no blocking
     WebView2 popup. The native notch strip works without the WebView2 Runtime;
     the expanded receipt card needs it.
3. Start Agent Work Receipt later from the Start Menu folder **Agent Work
   Receipt** or the Desktop shortcut.

Default install directory: `%LOCALAPPDATA%\AgentWorkReceipt`. To install
somewhere else from a terminal, pass `/D=<dir>` to the installer (must be the
last argument) or use `scripts\setup.ps1 -FromRelease -InstallDir <dir>`.

Release assets include `SHA256SUMS.txt` for an optional checksum audit:

```powershell
Get-FileHash .\AgentWorkReceipt-Setup.exe -Algorithm SHA256
```

`scripts\setup.ps1 -FromRelease` verifies the checksum automatically. The app
binaries and installer are Authenticode-signed only when the release workflow's
signing secrets are configured; otherwise they are unsigned (see
[packaging/signing/README.md](packaging/signing/README.md)). Unsigned builds may
trigger a Windows SmartScreen warning — choose **More info → Run anyway** only
if you trust the download. No winget package is published yet; a manifest
scaffold lives in [packaging/winget/README.md](packaging/winget/README.md), and
this guide will note when `winget install` becomes available.

### Scripted prebuilt install

From a terminal at the repo root:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\setup.ps1 -Silent -FromRelease
```

This downloads `AgentWorkReceipt-Setup.exe` and `SHA256SUMS.txt` from
`https://github.com/sujal-b/agent-work-receipt/releases/latest/download/`,
verifies the SHA-256, runs the silent installer, and checks the installed files.
It skips build-tool checks and builds; no Node.js, Rust, MSVC, Windows SDK, or
NSIS is needed.

```powershell
# With plugin, startup entry, and launch:
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\setup.ps1 -Silent -FromRelease -Plugin -Startup -Launch

# Custom install directory:
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\setup.ps1 -Silent -FromRelease -InstallDir D:\Apps\AWR
```

Unattended installs stay conservative: no plugin without `-Plugin`, no startup
entry without `-Startup`, no launch without `-Launch`. `-FromRelease` and
`-SkipBuild` cannot be combined for installs. Use `-ReleaseRepo <owner/repo>` to
target another repository's latest release. If the release is unavailable (404,
not yet published, or offline) or the checksum fails, setup stops with
`SETUP_FAILED` and `SETUP_RESULT=failed`; it does not fall back to a source
build. `-Check` and `-Uninstall` work without downloading or building.

### Silent installer flags (advanced)

The NSIS installer supports `/S` and three optional-component switches. They
must come before `/D=`, which must be the **last** argument:

```powershell
.\AgentWorkReceipt-Setup.exe /S /AWR_DESKTOP /AWR_STARTUP /D=C:\Users\me\Apps\AgentWorkReceipt
```

| Flag | Effect |
|---|---|
| `/S` | Silent install, no pages. Optional components are **off** unless switched on below. |
| `/AWR_DESKTOP` | Create the Desktop shortcut (Start Menu shortcuts are always created). |
| `/AWR_PLUGIN` | Install the OpenCode bridge plugin via the bundled helper. |
| `/AWR_STARTUP` | Register the app under `HKCU\...\Run` to start at sign-in. |
| `/D=<dir>` | Install directory. Must be last; no quotes needed unless the installer requires them for spaces. |

Prefer `scripts\setup.ps1` (below) for scripted installs: it wraps these flags,
verifies files after install, and can check/uninstall.

## Requirements

| Component | Needed for | Notes |
|---|---|---|
| Windows 10/11 x64 | everything | Windows-only product |
| Microsoft Edge WebView2 Runtime | expanded receipt card | Included with Windows 11 and most Windows 10 devices. The native notch strip works without it. |
| [OpenCode](https://opencode.ai) | live session data | Optional to install the app; required to see sessions |
| Build tools | source builds only | See [Contributors: build from source](#contributors-build-from-source); not needed with the release installer or `-FromRelease` |

## Contributors: build from source

Only needed to develop or build the repository. End users should use the
release installer or `setup.ps1 -FromRelease` above.

Requirements:

- **Windows 10/11 x64**
- **Node.js 24+** (`node`; npm for contributor checks/tests)
- **Rust stable** (`cargo`, `rustc`, `rustfmt`, `clippy`)
- **MSVC C++ build tools** and the **Windows 10/11 SDK** (Visual Studio Build
  Tools with the C++ workload, or Visual Studio with C++ tools)
- **[NSIS 3.x](https://nsis.sourceforge.io/)** (`makensis`; checks `PATH` and
  `C:\Program Files (x86)\NSIS\makensis.exe`)

Install missing build tools (then open a new terminal):

```powershell
winget install OpenJS.NodeJS.LTS
winget install Rustlang.Rustup
winget install Microsoft.VisualStudio.2022.BuildTools --override "--quiet --wait --norestart --add Microsoft.VisualStudio.Component.VC.Tools.x86.x64 --add Microsoft.VisualStudio.Component.Windows11SDK.22621"
winget install NSIS.NSIS
```

From a terminal at the repo root (PowerShell, or double-click `setup.cmd`):

```powershell
.\setup.cmd
```

`setup.cmd` runs `scripts\setup.ps1` with PowerShell's execution policy bypassed
for that process only. Source setup prints six plain steps:

1. **Checking prerequisites** — Node.js 24+, Rust, MSVC C++ build tools and the
   Windows 10/11 SDK, NSIS, WebView2, OpenCode.
2. **Building release binaries** — `awr-daemon.exe` and `awr-notch.exe`, with
   `WebView2Loader.dll` staged beside the notch.
3. **Building the installer** — `installer\AgentWorkReceipt-Setup.exe`.
4. **Installing** — runs the installer for the current user.
5. **OpenCode bridge plugin** — asks whether to copy the plugin (default yes
   when OpenCode is detected, default no when it is not).
6. **Finishing up** — launches the notch if requested and prints the installed
   path, receipt path, check command, and uninstall command.

`scripts/build.mjs` and `installer/build.mjs` use only Node built-ins, so source
setup does not run `npm ci`. Run `npm ci` separately only for the contributor
checks and tests in [CONTRIBUTING.md](CONTRIBUTING.md).

Interactive mode also enables **Start with Windows** by default (pass
`-NoStartup` to skip), creates the Desktop shortcut (pass `-NoShortcut` to
skip), and launches the notch at the end (pass `-NoLaunch` to skip). If an
existing install is found, it asks before reinstalling/repairing.

### Useful forms

```powershell
.\setup.cmd -NoPlugin -NoStartup -NoLaunch     # install without the optional extras
.\setup.cmd -NoShortcut -InstallDir D:\Apps\AWR
.\setup.cmd -SkipBuild                          # reuse an existing installer, skip toolchain checks
.\setup.cmd -Force                              # no reinstall prompt; overwrite/repair
.\setup.cmd -Check                              # is it installed and healthy?
.\setup.cmd -Uninstall                          # run the uninstaller silently
.\setup.cmd -Help                               # summary of flags
```

When you pass arguments, `setup.cmd` does not pause at the end. Without
arguments it pauses so a double-clicked window stays open.

### Run without installing (developers)

```powershell
node scripts/build.mjs
.\apps\notch\target\release\awr-notch.exe
```

The notch auto-spawns the companion daemon built at
`apps\daemon\target\release\awr-daemon.exe`. For normal use, prefer `setup.cmd`
or the installer so the WebView2 loader and profile locations are set up beside
the executables. Development checks and verification are described in
[CONTRIBUTING.md](CONTRIBUTING.md).

## Unattended setup for AI agents

Agents should invoke `scripts\setup.ps1` directly with arguments (so the
wrapper never pauses), or copy the prompt below to the user's AI assistant.

> You are in the Agent Work Receipt repository on Windows. Read `AGENTS.md` and
> `INSTALL.md`. Run `powershell.exe -NoProfile -ExecutionPolicy Bypass -File
> scripts\setup.ps1 -Silent -Check` first. If it reports not installed, run
> `powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\setup.ps1
> -Silent -FromRelease` to download, verify, and install the latest published
> release for the current user. Do not install Rust, MSVC/Visual Studio Build
> Tools, the Windows SDK, Node.js, or NSIS for an end-user install. If the
> release is unavailable (404/offline), stop and report "release unavailable"
> instead of building from source unless I explicitly ask for a source build.
> Do not install the OpenCode plugin, enable startup, or launch the app unless I
> explicitly ask (flags `-Plugin`, `-Startup`, `-Launch`). Never modify my real
> OpenCode config or `%LOCALAPPDATA%\AgentWorkReceipt` manually. Report the
> `SETUP_RESULT`, installed path, and whether the plugin/startup/launch were
> requested.

### Flags for `scripts\setup.ps1`

| Flag | Meaning |
|---|---|
| `-Silent` | Suppress banner/steps/progress; still prints final status and `SETUP_*` markers. No interactive prompts. |
| `-FromRelease` | Download `AgentWorkReceipt-Setup.exe` and `SHA256SUMS.txt` from `https://github.com/$ReleaseRepo/releases/latest/download/`, verify the SHA-256, and install. Skips all build-tool checks and builds. |
| `-ReleaseRepo <owner/repo>` | Repository whose latest release `-FromRelease` uses. Default `sujal-b/agent-work-receipt`. |
| `-Check` | Verify installed files, registration, tools, plugin status, running processes, and spool; does not build, download, or install. Prints `SETUP_CHECK=ok` (exit 0) or `SETUP_CHECK=not-installed` (exit 1). |
| `-Uninstall` | Runs the installed `uninstall.exe /S`, waits, and reports whether the install directory is gone. Prints `SETUP_RESULT=uninstalled` on success. |
| `-Plugin` | Install the OpenCode bridge plugin after installing the app (requires app install; not with `-NoPlugin`). |
| `-NoPlugin` | Never install the plugin, even interactively. |
| `-Startup` | Register **Start with Windows** for the installed copy. |
| `-NoStartup` | Do not register startup; also removes any previous `Run` value pointing to `awr-notch.exe`. |
| `-Launch` | Start `awr-notch.exe` after a successful install. |
| `-NoLaunch` | Do not start the notch after install. |
| `-NoShortcut` | Skip the Desktop shortcut. |
| `-InstallDir <path>` | Install somewhere other than `%LOCALAPPDATA%\AgentWorkReceipt`. |
| `-SkipBuild` | Source builds only: reuse `installer\AgentWorkReceipt-Setup.exe`; skip Rust and installer builds and toolchain checks. Fails if the installer is missing; cannot be combined with `-FromRelease` for installs. |
| `-Force` | Skip the existing-install reinstall prompt (overwrite/repair). |
| `-Help` | Print usage and exit. |

**Unattended defaults are conservative.** Without `-Plugin` the plugin is never
written; without `-Startup` startup is never enabled (and a previous one is
removed); without `-Launch` nothing is started. The Desktop shortcut **is**
created in unattended installs unless `-NoShortcut` is passed. Interactive
mode is the opposite: it asks about the plugin and enables startup/launch by
default.

Conflict checks: `-Plugin` with `-NoPlugin`, `-Startup` with `-NoStartup`, and
`-FromRelease` with `-SkipBuild` (for installs) fail immediately.

### Machine-readable output

| Line | From | Meaning |
|---|---|---|
| `SETUP_RESULT=ok` | setup | Install succeeded |
| `SETUP_RESULT=uninstalled` | setup | Uninstall succeeded |
| `SETUP_RESULT=cancelled` | setup | User declined the interactive reinstall prompt |
| `SETUP_RESULT=missing-prerequisites` | setup | Interactive run found missing tools |
| `SETUP_RESULT=failed` | setup | Setup failed; a `SETUP_FAILED <reason>` line precedes it |
| `SETUP_CHECK=ok` / `SETUP_CHECK=not-installed` | setup | Result of `-Check` |
| `AWR_OPENCODE_PLUGIN=installed` / `present` / `missing` / `removed` | helper | Plugin state after `install` / `status` / `remove` |
| `AWR_PLUGIN_ERROR <reason>` | helper | Helper action failed (exit 1) |

### Unattended examples

```powershell
# Prebuilt install quietly; no plugin, no startup, no launch
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\setup.ps1 -Silent -FromRelease

# Full opt-in prebuilt install, then launch and verify
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\setup.ps1 -Silent -FromRelease -Plugin -Startup -Launch
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\setup.ps1 -Check

# Contributor source build (requires build tools)
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\setup.ps1 -Silent

# Verify an existing install without rebuilding
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\setup.ps1 -Check

# Uninstall quietly
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\setup.ps1 -Silent -Uninstall
```

## OpenCode bridge plugin helper

The OpenCode bridge plugin is **optional** and opt-in. It is a single
dependency-free file, `awr-bridge.js`, copied to
`%USERPROFILE%\.config\opencode\plugins\awr-bridge.js`. OpenCode loads it on
next start. The plugin only appends redacted, bounded JSON lines to the local
spool — it never approves permissions, submits forms, or edits OpenCode data.

Three ways to run the helper:

- **Start Menu → Agent Work Receipt → Install OpenCode Plugin** (opens an
  interactive helper window).
- **`<install dir>\install-opencode-plugin.cmd`** with an optional action.
- Directly: `powershell.exe -NoProfile -ExecutionPolicy Bypass -File
  "<install dir>\tools\awr-opencode.ps1" <action>`.

```powershell
$cmd = "$env:LOCALAPPDATA\AgentWorkReceipt\install-opencode-plugin.cmd"
& $cmd              # install or update (same as 'install')
& $cmd status       # show bundled/installed state, OpenCode detection, spool path
& $cmd remove       # remove only if this app recorded installing it and it is unmodified
& $cmd remove -Force  # back up the installed copy, then remove it anyway
& $cmd help
```

In PowerShell, `install-opencode-plugin.cmd` needs `& $cmd status` (not
`.\install-opencode-plugin.cmd status`) when the path is stored in a variable;
or just run it from `cmd.exe`.

**Install** backs up any differing existing file to
`awr-bridge.js.bak-<yyyyMMdd-HHmmss>` before copying the bundled plugin, and
records the installed path under
`HKCU\Software\AgentWorkReceipt\InstalledOpenCodePlugin`. If the installed copy
already matches the bundled one, it leaves any ownership record unchanged and
says it is up to date.

**Status** reports whether the plugin is installed, whether it matches the
bundled copy, whether OpenCode's config directory/CLI was found, and the spool
path. It always exits 0 and ends with `AWR_OPENCODE_PLUGIN=present` or
`=missing`.

**Remove** refuses to delete a file this app did not record installing, or one
that differs from the bundled copy, unless you pass `-Force` (which first backs
it up to `awr-bridge.js.removed-<yyyyMMdd-HHmmss>`). Backups are never deleted
by the app or uninstaller. The helper is ASCII-only and works in Windows
PowerShell 5.1.

Restart OpenCode after installing or removing the plugin.

## What gets installed

Default layout under `%LOCALAPPDATA%\AgentWorkReceipt`:

| Path | What |
|---|---|
| `awr-notch.exe` | Notch shell (native Direct2D strip + lazy WebView2 card) |
| `awr-daemon.exe` | Local observer/daemon, auto-spawned by the notch |
| `WebView2Loader.dll` | Microsoft Edge WebView2 loader |
| `plugins\opencode\awr-bridge.js` | Bundled copy of the OpenCode bridge plugin |
| `tools\awr-opencode.ps1` | Plugin install/status/remove helper |
| `install-opencode-plugin.cmd` | Double-clickable wrapper for the helper |
| `uninstall.exe` | Per-user uninstaller |
| `LICENSE`, `THIRD_PARTY_NOTICES.md` | License and third-party notices |
| `webview2-profile\` | WebView2 profile, created on first expansion of the receipt card |
| `journal.sqlite` (+ `-wal`, `-shm`) | Receipt journal written by the daemon (default location) |
| `opencode-spool.jsonl` | Redacted bridge spool (default location, rotates at 16 MiB) |

Shortcuts and registry entries (all current-user, `HKCU`):

- Start Menu folder `Agent Work Receipt` with **Agent Work Receipt**,
  **Install OpenCode Plugin**, and **Uninstall Agent Work Receipt**.
- Desktop shortcut **Agent Work Receipt** (selected component).
- `HKCU\Software\AgentWorkReceipt` — `InstallDir`, and
  `InstalledOpenCodePlugin` when the helper installed the plugin.
- `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\AgentWorkReceipt`
  — Add/Remove Programs entry.
- `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\AgentWorkReceipt` — only
  when **Start with Windows** was selected.

## Check and uninstall

```powershell
.\setup.cmd -Check        # files, registration, tools, plugin status, processes, spool
.\setup.cmd -Uninstall    # silent uninstall of the installed copy
```

You can also uninstall from **Settings → Apps → Installed apps → Agent Work
Receipt** or the Start Menu folder's **Uninstall Agent Work Receipt**.

Uninstall safety:

- Stops the notch/daemon only for processes whose executable lives under the
  install directory.
- Removes the OpenCode plugin copy **only** when the installer/helper recorded
  installing it *and* the file is still byte-identical to the bundled copy.
  Modified copies and backups are kept; remove them yourself if you want.
- Removes the WebView2 profile, bundled files, shortcuts, startup entry, and
  uninstall entry. Known receipt data files (`journal.sqlite*`,
  `opencode-spool.jsonl*`, and `notch-prefs.json`) are deleted **only** when
  uninstalling from the default `%LOCALAPPDATA%\AgentWorkReceipt` directory.
- If you installed to a **custom** directory, uninstall keeps any files with
  those names inside the custom directory and does not touch
  `%LOCALAPPDATA%\AgentWorkReceipt`; delete that folder yourself if it exists
  and you want the receipt data gone.

## Data and privacy at a glance

Everything stays on this PC. There is no account, telemetry, cloud service,
network listener, or update checker.

| Location | Written by |
|---|---|
| `%LOCALAPPDATA%\AgentWorkReceipt\journal.sqlite` (+ `-wal`, `-shm`) | Rust daemon |
| `%LOCALAPPDATA%\AgentWorkReceipt\opencode-spool.jsonl` (+ `.1` rotation) | OpenCode bridge plugin |
| `%LOCALAPPDATA%\AgentWorkReceipt\notch-prefs.json` | Notch shell (created on first run to show the welcome peek, then updated when you toggle mute/tuck controls via right-click or `•••`) |
| `%USERPROFILE%\.config\opencode\plugins\awr-bridge.js` | Only if you choose to install the plugin |
| `<install dir>\webview2-profile\` | WebView2 profile, created the first time you expand the receipt card |

You can also adjust **Mute pop-up alerts**, **Tuck when idle**, **Tuck to top
edge**, **Start with Windows**, **OpenCode bridge plugin**, and **Quit**
directly from the notch via right-click on the strip or the `•••` button in the
expanded card.

Redaction is best-effort and runs in the bridge before spooling and again in
the daemon before journaling. See [SECURITY.md](SECURITY.md) for the full model
and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#environment-overrides) for
environment overrides used by tests/advanced setups.

## Troubleshooting

| Symptom | Fix |
|---|---|
| SmartScreen says Windows protected your PC | Expected when the release is unsigned (signing is optional and configured via release secrets). Verify the SHA-256 or build from source, then **More info → Run anyway** if you trust it. |
| `setup.cmd -FromRelease` fails | The release may not be published yet, the network may be offline, or the checksum did not match. Check the Releases page and rerun; setup does not fall back to a source build. Only use `.\setup.cmd` (source build) if you have the contributor tools. |
| `setup.cmd` reports missing prerequisites | Install the listed tools with the `winget` commands above (interactive setup prints the exact MSVC Build Tools command), open a **new** terminal, and rerun. For a prebuilt install without build tools, run `.\setup.cmd -FromRelease`; or pass `-SkipBuild` if you already have `installer\AgentWorkReceipt-Setup.exe`. |
| PowerShell refuses to run a downloaded `.ps1` | Use `.\setup.cmd`, which invokes PowerShell with `-ExecutionPolicy Bypass` for that process. If files were blocked by Mark-of-the-Web, `Unblock-File` them. |
| Expanded receipt card is blank or unavailable | The native notch strip works without WebView2. Install **Microsoft Edge WebView2 Runtime (Evergreen)** from Microsoft, then restart the notch to enable the expanded receipt card. |
| No sessions appear | Confirm OpenCode is running and the plugin is installed (`install-opencode-plugin.cmd status`), then **restart OpenCode** and start a session. `--standalone`/`--server` OpenCode sessions do not appear on the shared SSE stream (known limitation). |
| "OpenCode plugin helper is missing" from setup | Reinstall the app with `.\setup.cmd -Force` or run the installer again so `tools\awr-opencode.ps1` is restored. |
| Plugin removal refuses | The file was modified or not recorded by this app. Back it up yourself, or run `install-opencode-plugin.cmd remove -Force` to back up and remove. |
| Notch not visible after launch | Check the top-center of the primary display; start **Agent Work Receipt** from the Start Menu; only one instance runs at a time. |
| Uninstalled from a custom directory but `%LOCALAPPDATA%\AgentWorkReceipt` remains | Expected: uninstall only removes data inside its own install directory. Delete that folder manually if desired. |
| `setup.cmd -Help` shows the flags | Run `.\setup.cmd -Help` for the quick list, or use this file for details. |
