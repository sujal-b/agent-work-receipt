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
| A human with a published release | [Option A: prebuilt installer](#option-a-prebuilt-installer) |
| A human with this repo and a terminal | [Option B: one-command source setup](#option-b-one-command-source-setup) |
| An AI agent asked to set it up | [Unattended setup for AI agents](#unattended-setup-for-ai-agents) |
| Adding/removing the OpenCode plugin | [OpenCode bridge plugin helper](#opencode-bridge-plugin-helper) |

## Requirements

| Component | Needed for | Notes |
|---|---|---|
| Windows 10/11 x64 | everything | Windows-only product |
| Microsoft Edge WebView2 Runtime | expanded receipt card | Included with Windows 11 and most Windows 10 devices. The native notch strip works without it. |
| [OpenCode](https://opencode.ai) | live session data | Optional to install the app; required to see sessions |
| Node.js 24+ and npm | source build | Not needed after installing from a release |
| Rust stable (`cargo`, `rustc`, `rustfmt`, `clippy`) | source build | Not needed after installing from a release |
| [NSIS 3.x](https://nsis.sourceforge.io/) (`makensis`) | source build | Checks `PATH` and `C:\Program Files (x86)\NSIS\makensis.exe` |

Install missing build tools (then open a new terminal):

```powershell
winget install OpenJS.NodeJS.LTS
winget install Rustlang.Rustup
winget install NSIS.NSIS
```

## Option A: prebuilt installer

Prebuilt installers are attached to the **Releases** tab on GitHub when a
release is published. If no release exists yet, use
[Option B](#option-b-one-command-source-setup).

1. Download `AgentWorkReceipt-Setup.exe` and its SHA-256 checksum if provided.
2. Verify the download (optional but recommended — release binaries are not
   Authenticode-signed by default):

   ```powershell
   Get-FileHash .\AgentWorkReceipt-Setup.exe -Algorithm SHA256
   ```

3. Run the installer. Windows SmartScreen may warn because the binary is
   unsigned: choose **More info → Run anyway** only if you trust where you got
   it or built it yourself.
4. Choose components:
   - **Agent Work Receipt core** (required) — notch, daemon, WebView2 loader,
     plugin helper, license notices.
   - **Desktop shortcut** (optional, pre-ticked).
   - **OpenCode bridge plugin** (optional, pre-ticked when an OpenCode config
     folder is detected) — copies `awr-bridge.js` into
     `%USERPROFILE%\.config\opencode\plugins\`. Restart OpenCode afterwards.
   - **Start with Windows** (optional, pre-ticked) — adds a per-user sign-in
     entry so the notch is there after a reboot.
5. Finish: tick **Launch Agent Work Receipt now** (on by default) or start it
   later from the Start Menu folder **Agent Work Receipt**.

Default install directory: `%LOCALAPPDATA%\AgentWorkReceipt`.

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
can build from source, verifies files after install, and can check/uninstall.

## Option B: one-command source setup

From a terminal at the repo root (PowerShell, or double-click `setup.cmd`):

```powershell
.\setup.cmd
```

`setup.cmd` runs `scripts\setup.ps1` with PowerShell's execution policy bypassed
for that process only. It prints seven plain steps:

1. **Checking prerequisites** — Node.js 24+, Rust, NSIS, WebView2, OpenCode.
2. **Installing JavaScript tooling** — `npm ci --no-audit --no-fund` when
   `node_modules` is missing.
3. **Building release binaries** — `awr-daemon.exe` and `awr-notch.exe`, with
   `WebView2Loader.dll` staged beside the notch.
4. **Building the installer** — `installer\AgentWorkReceipt-Setup.exe`.
5. **Installing** — runs the installer for the current user.
6. **OpenCode bridge plugin** — asks whether to copy the plugin (default yes
   when OpenCode is detected, default no when it is not).
7. **Finishing up** — launches the notch if requested and prints the installed
   path, receipt path, check command, and uninstall command.

Interactive mode also enables **Start with Windows** by default (pass
`-NoStartup` to skip), creates the Desktop shortcut (pass `-NoShortcut` to
skip), and launches the notch at the end (pass `-NoLaunch` to skip). If an
existing install is found, it asks before reinstalling/repairing.

### Useful forms

```powershell
.\setup.cmd -NoPlugin -NoStartup -NoLaunch     # install without the optional extras
.\setup.cmd -NoShortcut -InstallDir D:\Apps\AWR
.\setup.cmd -SkipBuild                          # reuse an existing installer, skip toolchain checks
.\setup.cmd -Force                              # no prompts; refresh npm ci and overwrite
.\setup.cmd -Check                              # is it installed and healthy?
.\setup.cmd -Uninstall                          # run the uninstaller silently
.\setup.cmd -Help                               # summary of flags
```

When you pass arguments, `setup.cmd` does not pause at the end. Without
arguments it pauses so a double-clicked window stays open.

## Unattended setup for AI agents

Agents should invoke `scripts\setup.ps1` directly with arguments (so the
wrapper never pauses), or copy the prompt below to the user's AI assistant.

> You are in the Agent Work Receipt repository on Windows. Read `AGENTS.md` and
> `INSTALL.md`. Run `powershell.exe -NoProfile -ExecutionPolicy Bypass -File
> scripts\setup.ps1 -Silent -Check` first. If it reports not installed, run
> `powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\setup.ps1
> -Silent` to build and install the app for the current user. Do not install
> the OpenCode plugin, enable startup, or launch the app unless I explicitly ask
> (flags `-Plugin`, `-Startup`, `-Launch`). Never modify my real OpenCode config
> or `%LOCALAPPDATA%\AgentWorkReceipt` manually. Report the `SETUP_RESULT`,
> installed path, and whether the plugin/startup/launch were requested.

### Flags for `scripts\setup.ps1`

| Flag | Meaning |
|---|---|
| `-Silent` | Suppress banner/steps/progress; still prints final status and `SETUP_*` markers. No interactive prompts. |
| `-Check` | Verify installed files, registration, tools, plugin status, running processes, and spool; does not build or install. Prints `SETUP_CHECK=ok` (exit 0) or `SETUP_CHECK=not-installed` (exit 1). |
| `-Uninstall` | Runs the installed `uninstall.exe /S`, waits, and reports whether the install directory is gone. Prints `SETUP_RESULT=uninstalled` on success. |
| `-Plugin` | Install the OpenCode bridge plugin after installing the app (requires app install; not with `-NoPlugin`). |
| `-NoPlugin` | Never install the plugin, even interactively. |
| `-Startup` | Register **Start with Windows** for the installed copy. |
| `-NoStartup` | Do not register startup; also removes any previous `Run` value pointing to `awr-notch.exe`. |
| `-Launch` | Start `awr-notch.exe` after a successful install. |
| `-NoLaunch` | Do not start the notch after install. |
| `-NoShortcut` | Skip the Desktop shortcut. |
| `-InstallDir <path>` | Install somewhere other than `%LOCALAPPDATA%\AgentWorkReceipt`. |
| `-SkipBuild` | Reuse `installer\AgentWorkReceipt-Setup.exe`; skip `npm ci`, Rust builds, installer build, and toolchain checks. Fails if the installer is missing. |
| `-Force` | Skip the existing-install reinstall prompt and refresh `npm ci` instead of reusing `node_modules`. |
| `-Help` | Print usage and exit. |

**Unattended defaults are conservative.** Without `-Plugin` the plugin is never
written; without `-Startup` startup is never enabled (and a previous one is
removed); without `-Launch` nothing is started. The Desktop shortcut **is**
created in unattended installs unless `-NoShortcut` is passed. Interactive
mode is the opposite: it asks about the plugin and enables startup/launch by
default.

Conflict checks: `-Plugin` with `-NoPlugin` and `-Startup` with `-NoStartup`
fail immediately.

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
# Build and install quietly; no plugin, no startup, no launch
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\setup.ps1 -Silent

# Full opt-in install, then launch and verify
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\setup.ps1 -Silent -Plugin -Startup -Launch
powershell.exe -NoProfile -ExecutionPolicy Bypass -File scripts\setup.ps1 -Check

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
already matches the bundled one, it just records the path and says it is up to
date.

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
- Removes the WebView2 profile, bundled files, shortcuts, startup entry,
  uninstall entry, and known receipt data files **inside the install
  directory**. With the default directory this deletes
  `journal.sqlite*` and `opencode-spool.jsonl`.
- If you installed to a **custom** directory, uninstall does not touch
  `%LOCALAPPDATA%\AgentWorkReceipt`; delete that folder yourself if it exists
  and you want the receipt data gone.

## Data and privacy at a glance

Everything stays on this PC. There is no account, telemetry, cloud service,
network listener, or update checker.

| Location | Written by |
|---|---|
| `%LOCALAPPDATA%\AgentWorkReceipt\journal.sqlite` (+ `-wal`, `-shm`) | Rust daemon |
| `%LOCALAPPDATA%\AgentWorkReceipt\opencode-spool.jsonl` (+ `.1` rotation) | OpenCode bridge plugin |
| `%LOCALAPPDATA%\AgentWorkReceipt\notch-prefs.json` | Notch shell (only if you toggle mute/tuck controls via right-click or `•••`) |
| `%USERPROFILE%\.config\opencode\plugins\awr-bridge.js` | Only if you choose to install the plugin |
| `<install dir>\webview2-profile\` | WebView2 the first time you expand the receipt card |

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
| SmartScreen says Windows protected your PC | Expected for an unsigned pre-1.0 installer. Verify the SHA-256 or build from source, then **More info → Run anyway** if you trust it. |
| `setup.cmd` reports missing prerequisites | Install the listed tools with the `winget` commands above, open a **new** terminal, and rerun. Or pass `-SkipBuild` if you already have `installer\AgentWorkReceipt-Setup.exe`. |
| PowerShell refuses to run a downloaded `.ps1` | Use `.\setup.cmd`, which invokes PowerShell with `-ExecutionPolicy Bypass` for that process. If files were blocked by Mark-of-the-Web, `Unblock-File` them. |
| Installer says WebView2 Runtime was not detected | The native notch strip still works. Install **Microsoft Edge WebView2 Runtime (Evergreen)** from Microsoft, then restart the notch to enable the expanded receipt card. |
| No sessions appear | Confirm OpenCode is running and the plugin is installed (`install-opencode-plugin.cmd status`), then **restart OpenCode** and start a session. `--standalone`/`--server` OpenCode sessions do not appear on the shared SSE stream (known limitation). |
| "OpenCode plugin helper is missing" from setup | Reinstall the app with `.\setup.cmd -Force` or run the installer again so `tools\awr-opencode.ps1` is restored. |
| Plugin removal refuses | The file was modified or not recorded by this app. Back it up yourself, or run `install-opencode-plugin.cmd remove -Force` to back up and remove. |
| Notch not visible after launch | Check the top-center of the primary display; start **Agent Work Receipt** from the Start Menu; only one instance runs at a time. |
| Uninstalled from a custom directory but `%LOCALAPPDATA%\AgentWorkReceipt` remains | Expected: uninstall only removes data inside its own install directory. Delete that folder manually if desired. |
| `setup.cmd -Help` shows the flags | Run `.\setup.cmd -Help` for the quick list, or use this file for details. |

## Run without installing (developers)

```powershell
npm ci
node scripts/build.mjs
.\apps\notch\target\release\awr-notch.exe
```

The notch auto-spawns the companion daemon built at
`apps\daemon\target\release\awr-daemon.exe`. For normal use, prefer `setup.cmd`
or the installer so the WebView2 loader and profile locations are set up beside
the executables. Development verification is described in
[CONTRIBUTING.md](CONTRIBUTING.md).
