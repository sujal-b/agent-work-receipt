# Agent Work Receipt - one-command source setup, check, and uninstall.
# ASCII-only on purpose: Windows PowerShell 5.1 reads BOM-less UTF-8 as ANSI.
[CmdletBinding()]
param(
    [switch]$Check,
    [switch]$Uninstall,
    [switch]$Plugin,
    [switch]$NoPlugin,
    [switch]$NoLaunch,
    [switch]$NoShortcut,
    [switch]$Startup,
    [switch]$NoStartup,
    [switch]$Launch,
    [switch]$Silent,
    [switch]$SkipBuild,
    [switch]$Force,
    [switch]$Help,
    [string]$InstallDir = ""
)

$ErrorActionPreference = "Stop"
$AppName = "Agent Work Receipt"
$Version = "0.1.0"
$TotalSteps = 7
$Root = Split-Path -Parent $PSScriptRoot
# Prompts only appear on a real console. Piped/redirected sessions (AI agents,
# CI) fall back to safe unattended defaults instead of hanging on Read-Host.
$Interactive = (-not $Silent) -and (-not [Console]::IsInputRedirected)

if ($Help) {
    Write-Host ""
    Write-Host "  Agent Work Receipt $Version - local setup" -ForegroundColor Cyan
    Write-Host "  Builds from source and installs per-user to %LOCALAPPDATA%\AgentWorkReceipt." -ForegroundColor DarkGray
    Write-Host ""
    Write-Host "  Usage:"
    Write-Host "    .\setup.cmd                                 Build, install, launch (asks about the plugin)"
    Write-Host "    .\setup.cmd -Silent -Plugin -Startup -Launch Unattended install with plugin, startup, launch"
    Write-Host "    .\setup.cmd -NoPlugin -NoLaunch -NoStartup  Install without plugin, startup, or launching"
    Write-Host "    .\setup.cmd -Check                           Verify the install and print status"
    Write-Host "    .\setup.cmd -Uninstall                       Remove the app"
    Write-Host "    .\setup.cmd -NoShortcut                      Skip the Desktop shortcut"
    Write-Host "    .\setup.cmd -InstallDir <path>               Install somewhere other than the default"
    Write-Host "    .\setup.cmd -SkipBuild                       Reuse existing build outputs"
    Write-Host "    .\setup.cmd -Force                           Do not ask before repairing/overwriting"
    Write-Host ""
    Write-Host "  The OpenCode bridge plugin is copied only with explicit opt-in in"
    Write-Host "  unattended mode (-Plugin / -Silent). Interactive mode asks first."
    Write-Host ""
    exit 0
}

if ($Plugin -and $NoPlugin) {
    Write-Host "Cannot use -Plugin and -NoPlugin together." -ForegroundColor Red
    exit 1
}
if ($Startup -and $NoStartup) {
    Write-Host "Cannot use -Startup and -NoStartup together." -ForegroundColor Red
    exit 1
}
if ($env:OS -ne "Windows_NT") {
    Write-Host "SETUP_FAILED Agent Work Receipt targets Windows only." -ForegroundColor Red
    Write-Host "SETUP_RESULT=failed" -ForegroundColor Red
    exit 1
}
if (-not $InstallDir) {
    if (-not $env:LOCALAPPDATA) {
        Write-Host "SETUP_FAILED LOCALAPPDATA is not set; pass -InstallDir <dir>." -ForegroundColor Red
        Write-Host "SETUP_RESULT=failed" -ForegroundColor Red
        exit 1
    }
    $InstallDir = Join-Path $env:LOCALAPPDATA "AgentWorkReceipt"
}
$InstallDir = [System.IO.Path]::GetFullPath($InstallDir).TrimEnd("\")
if ($InstallDir -match "^[A-Za-z]:$") {
    Write-Host "SETUP_FAILED Refusing to install directly into a drive root: $InstallDir" -ForegroundColor Red
    Write-Host "SETUP_RESULT=failed" -ForegroundColor Red
    exit 1
}

function Write-Banner {
    if ($Silent) { return }
    Write-Host ""
    Write-Host "  $AppName $Version - local setup" -ForegroundColor Cyan
    Write-Host "  Windows-only notch for OpenCode. Everything stays on this PC." -ForegroundColor DarkGray
    Write-Host ""
}
function Write-Step([int]$Number, [string]$Text) {
    if ($Silent) { return }
    Write-Host ""
    Write-Host "[$Number/$TotalSteps] $Text" -ForegroundColor Cyan
}
function Write-Ok([string]$Text) {
    if ($Silent) { return }
    Write-Host "  ok   $Text" -ForegroundColor Green
}
function Write-Note([string]$Text) {
    if ($Silent) { return }
    Write-Host "  ---- $Text" -ForegroundColor DarkGray
}
function Write-Warn([string]$Text) {
    if ($Silent) { return }
    Write-Host "  warn $Text" -ForegroundColor Yellow
}
function Write-Info([string]$Text) {
    if ($Silent) { return }
    Write-Host "  info $Text" -ForegroundColor DarkGray
}
function Stop-Setup([string]$Message, [string]$Hint = "") {
    Write-Host ""
    Write-Host "SETUP_FAILED $Message" -ForegroundColor Red
    if ($Hint) {
        Write-Host ""
        Write-Host "Next step:" -ForegroundColor Yellow
        Write-Host "  $Hint"
    }
    Write-Host "SETUP_RESULT=failed" -ForegroundColor Red
    exit 1
}

function Get-NodeMajor {
    $cmd = Get-Command node -ErrorAction SilentlyContinue
    if (-not $cmd) { return 0 }
    try {
        $raw = (& node --version 2>$null | Out-String).Trim()
    } catch { return 0 }
    if ($raw -match "^v(\d+)") { return [int]$Matches[1] }
    return 0
}
function Find-Makensis {
    $candidates = @()
    if ($env:MAKENSIS) { $candidates += $env:MAKENSIS }
    $candidates += "C:\Program Files (x86)\NSIS\makensis.exe"
    $candidates += "C:\Program Files\NSIS\makensis.exe"
    foreach ($c in $candidates) {
        if ($c -and (Test-Path -LiteralPath $c)) { return $c }
    }
    $cmd = Get-Command makensis -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    return ""
}
function Test-WebView2 {
    $keys = @(
        "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
        "HKLM:\SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
        "HKCU:\Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
    )
    foreach ($key in $keys) {
        try {
            $pv = (Get-ItemProperty -Path $key -Name "pv" -ErrorAction Stop).pv
            if ($pv -and $pv -ne "0.0.0.0") { return $pv }
        } catch {}
    }
    return ""
}
function Test-OpenCode {
    $cmd = Get-Command opencode -ErrorAction SilentlyContinue
    $cfg = Join-Path $env:USERPROFILE ".config\opencode"
    return @{ Command = [bool]$cmd; Config = (Test-Path -LiteralPath $cfg); ConfigDir = $cfg }
}
function Invoke-Helper([string]$Action, [switch]$Quiet) {
    $script = Join-Path $InstallDir "tools\awr-opencode.ps1"
    if (-not (Test-Path -LiteralPath $script)) {
        Stop-Setup "OpenCode plugin helper is missing at $script" "Reinstall with .\setup.cmd -Force"
    }
    $helperArgs = @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", $script, $Action)
    if ($Quiet) { $helperArgs += "-Quiet" }
    # Send helper output to the console so it does not become part of the
    # function's return value (callers assign the exit code).
    & powershell.exe @helperArgs | Out-Host
    return $LASTEXITCODE
}

Write-Banner

if ($Uninstall) {
    if ($Silent) { Write-Host "Uninstalling $AppName from $InstallDir..." }
    $uninstaller = Join-Path $InstallDir "uninstall.exe"
    if (-not (Test-Path -LiteralPath $uninstaller)) {
        $regLoc = ""
        try {
            $regLoc = [string](Get-ItemProperty -Path "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\AgentWorkReceipt" -Name "InstallLocation" -ErrorAction Stop).InstallLocation
        } catch {}
        if ($regLoc -and (Test-Path -LiteralPath (Join-Path $regLoc "uninstall.exe"))) {
            $InstallDir = [System.IO.Path]::GetFullPath($regLoc).TrimEnd("\")
            $uninstaller = Join-Path $InstallDir "uninstall.exe"
        }
    }
    if (-not (Test-Path -LiteralPath $uninstaller)) {
        Stop-Setup "No installed uninstaller found at $uninstaller" "If it was installed somewhere else, pass -InstallDir <dir>."
    }
    $p = Start-Process -FilePath $uninstaller -ArgumentList "/S" -Wait -PassThru
    if ($p.ExitCode -ne 0) {
        Stop-Setup "Uninstaller exited with code $($p.ExitCode)" "Try Settings > Apps > Installed apps > Agent Work Receipt."
    }
    Start-Sleep -Milliseconds 500
    if (Test-Path -LiteralPath $InstallDir) {
        Write-Warn "Install directory still exists: $InstallDir"
    } else {
        Write-Ok "Removed $InstallDir"
    }
    Write-Host "Uninstalled $AppName." -ForegroundColor Green
    Write-Host "SETUP_RESULT=uninstalled"
    exit 0
}

if ($Check) {
    if (-not $PSBoundParameters.ContainsKey("InstallDir") -and -not (Test-Path -LiteralPath (Join-Path $InstallDir "awr-notch.exe"))) {
        $regLoc = ""
        try {
            $regLoc = [string](Get-ItemProperty -Path "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\AgentWorkReceipt" -Name "InstallLocation" -ErrorAction Stop).InstallLocation
        } catch {}
        if ($regLoc -and (Test-Path -LiteralPath (Join-Path $regLoc "awr-notch.exe"))) {
            $InstallDir = [System.IO.Path]::GetFullPath($regLoc).TrimEnd("\")
        }
    }
    Write-Host "Checking installation at $InstallDir" -ForegroundColor Cyan
    Write-Host ""
    $missing = 0
    $required = @("awr-notch.exe", "awr-daemon.exe", "WebView2Loader.dll", "install-opencode-plugin.cmd", "tools\awr-opencode.ps1")
    foreach ($rel in $required) {
        $path = Join-Path $InstallDir $rel
        if (Test-Path -LiteralPath $path) {
            Write-Ok "found $rel"
        } else {
            Write-Host "  MISSING $rel" -ForegroundColor Red
            $missing++
        }
    }
    $regLoc = ""
    try {
        $regLoc = [string](Get-ItemProperty -Path "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\AgentWorkReceipt" -Name "InstallLocation" -ErrorAction Stop).InstallLocation
    } catch {}
    if ($regLoc) { Write-Ok "registered install: $regLoc" }
    else { Write-Warn "not registered in Add/Remove Programs" }

    $nodeMajor = Get-NodeMajor
    if ($nodeMajor -ge 24) { Write-Ok "Node.js v$nodeMajor" } else { Write-Info "Node.js not found or older than 24 (not needed to run the installed app)" }
    $cargo = Get-Command cargo -ErrorAction SilentlyContinue
    if ($cargo) { Write-Ok "cargo found" } else { Write-Info "Rust not found (not needed to run the installed app)" }
    $wv = Test-WebView2
    if ($wv) { Write-Ok "WebView2 Runtime $wv" } else { Write-Warn "WebView2 Runtime not detected; expanded receipt card needs it" }

    $oc = Test-OpenCode
    if ($oc.Command) { Write-Ok "OpenCode CLI found" } else { Write-Info "OpenCode CLI not on PATH" }
    if ($oc.Config) { Write-Ok "OpenCode config found: $($oc.ConfigDir)" } else { Write-Info "OpenCode config not found: $($oc.ConfigDir)" }

    $helper = Join-Path $InstallDir "tools\awr-opencode.ps1"
    if (Test-Path -LiteralPath $helper) {
        Write-Host ""
        & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $helper status
    }

    $running = @()
    foreach ($name in @("awr-notch", "awr-daemon")) {
        $proc = Get-Process -Name $name -ErrorAction SilentlyContinue
        if ($proc) { $running += "$name(pid=$($proc.Id -join ','))" }
    }
    if ($running.Count -gt 0) { Write-Ok "running: $($running -join ' ')" }
    else { Write-Info "not running right now" }

    $spool = $env:AWR_OPENCODE_SPOOL
    if (-not $spool) { $spool = Join-Path $env:LOCALAPPDATA "AgentWorkReceipt\opencode-spool.jsonl" }
    if (Test-Path -LiteralPath $spool) {
        $size = (Get-Item -LiteralPath $spool).Length
        Write-Ok "spool exists: $spool ($size bytes)"
    } else {
        Write-Info "spool not created yet: $spool"
    }

    $journal = $env:AWR_RUST_JOURNAL
    if (-not $journal) { $journal = Join-Path $env:LOCALAPPDATA "AgentWorkReceipt\journal.sqlite" }
    if (Test-Path -LiteralPath $journal) {
        $jsize = (Get-Item -LiteralPath $journal).Length
        Write-Ok "journal exists: $journal ($jsize bytes)"
    } else {
        Write-Info "journal not created yet: $journal"
    }

    $ocProcs = Get-Process -Name "opencode" -ErrorAction SilentlyContinue
    if ($ocProcs) {
        Write-Info "OpenCode is currently running (pid=$($ocProcs.Id -join ',')) - restart it after installing or updating the plugin"
    }

    Write-Host ""
    if ($missing -eq 0) {
        Write-Host "SETUP_CHECK=ok" -ForegroundColor Green
        exit 0
    }
    Write-Host "SETUP_CHECK=not-installed" -ForegroundColor Yellow
    exit 1
}

# --- Install path -----------------------------------------------------------

$installerExe = Join-Path $Root "installer\AgentWorkReceipt-Setup.exe"

Write-Step 1 "Checking prerequisites"
if ($SkipBuild) {
    if (-not (Test-Path -LiteralPath $installerExe)) {
        Stop-Setup "-SkipBuild was set but $installerExe does not exist." "Run .\setup.cmd without -SkipBuild."
    }
    Write-Ok "existing installer found"
    Write-Note "toolchain checks skipped (-SkipBuild)"
} else {
    $nodeMajor = Get-NodeMajor
    $cargoCmd = Get-Command cargo -ErrorAction SilentlyContinue
    $rustcCmd = Get-Command rustc -ErrorAction SilentlyContinue
    $makensisPath = Find-Makensis
    $missingPrereqs = @()
    if ($nodeMajor -lt 24) { $missingPrereqs += "Node.js 24+" }
    if (-not $cargoCmd) { $missingPrereqs += "Rust (cargo)" }
    if (-not $rustcCmd) { $missingPrereqs += "Rust (rustc)" }
    if (-not $makensisPath) { $missingPrereqs += "NSIS 3.x (makensis)" }

    if ($missingPrereqs.Count -gt 0) {
        if ($Silent) {
            Stop-Setup "Missing prerequisites: $($missingPrereqs -join ', ')" "Install them and rerun setup."
        }
        Write-Warn "Missing: $($missingPrereqs -join ', ')"
        Write-Host ""
        Write-Host "Install the missing tools (winget, in a new terminal afterwards):" -ForegroundColor Yellow
        if ($nodeMajor -lt 24) { Write-Host "  winget install OpenJS.NodeJS.LTS" }
        if (-not $cargoCmd -or -not $rustcCmd) { Write-Host "  winget install Rustlang.Rustup" }
        if (-not $makensisPath) { Write-Host "  winget install NSIS.NSIS" }
        Write-Host ""
        Write-Host "Then run .\setup.cmd again. Or, once a release is published, use the prebuilt installer instead (no toolchain needed)." -ForegroundColor DarkGray
        Write-Host ""
        Write-Host "SETUP_RESULT=missing-prerequisites" -ForegroundColor Red
        exit 1
    }
    Write-Ok "Node.js v$nodeMajor"
    Write-Ok "Rust toolchain"
    Write-Ok "NSIS at $makensisPath"
}
$wv = Test-WebView2
if ($wv) { Write-Ok "WebView2 Runtime $wv" } else { Write-Warn "WebView2 Runtime not detected; the native notch still works, the expanded card needs it." }
$oc = Test-OpenCode
if ($oc.Config -or $oc.Command) { Write-Ok "OpenCode detected" } else { Write-Info "OpenCode not detected; you can still install the plugin now or later." }

if ($SkipBuild) {
    Write-Step 2 "Using existing installer"
    Write-Note "skipped npm ci, Rust build, and installer build (-SkipBuild)"
    Write-Step 3 "Skipped build"
    Write-Step 4 "Skipped installer build"
} else {
    Write-Step 2 "Installing JavaScript tooling"
    $nodeModules = Join-Path $Root "node_modules"
    if ((Test-Path -LiteralPath $nodeModules) -and -not $Force) {
        Write-Note "node_modules already present; pass -Force to refresh with npm ci"
    } else {
        Push-Location $Root
        try { & npm ci --no-audit --no-fund } finally { Pop-Location }
        if ($LASTEXITCODE -ne 0) { Stop-Setup "npm ci failed." "Check your network connection and Node.js 24 installation, then rerun." }
    }
    Write-Ok "dependencies ready"

    Write-Step 3 "Building release binaries"
    & node (Join-Path $Root "scripts\build.mjs")
    if ($LASTEXITCODE -ne 0) { Stop-Setup "Release build failed." "Run node scripts\build.mjs to see the full output." }
    Write-Ok "awr-notch.exe and awr-daemon.exe built"

    Write-Step 4 "Building the installer"
    & node (Join-Path $Root "installer\build.mjs") "--skip-build"
    if ($LASTEXITCODE -ne 0) { Stop-Setup "Installer build failed." "Check makensis is working: `"$makensisPath`"" }
    Write-Ok "installer/AgentWorkReceipt-Setup.exe built"
}

if ($Interactive -and -not $Force) {
    $existing = Join-Path $InstallDir "awr-notch.exe"
    if (Test-Path -LiteralPath $existing) {
        Write-Host ""
        $answer = Read-Host "Agent Work Receipt is already installed at $InstallDir. Reinstall/repair? [Y/n]"
        if ($answer -match "^[nN]") {
            Write-Host "SETUP_RESULT=cancelled"
            exit 0
        }
    }
}

Write-Step 5 "Installing to $InstallDir"
$wantStartup = $Startup -or ($Interactive -and -not $NoStartup)
# NSIS does not honour section names via /COMPONENTS; the installer reads
# these explicit switches in .onInit. /D must stay last.
$installerArgs = @()
if (-not $NoShortcut) { $installerArgs += "/AWR_DESKTOP" }
if ($wantStartup) { $installerArgs += "/AWR_STARTUP" }
$argLine = "/S " + ($installerArgs -join " ")
if ($argLine.Trim().Length -gt 0) { $argLine += " " }
$argLine += "/D=$InstallDir"
$p = Start-Process -FilePath $installerExe -ArgumentList $argLine -Wait -PassThru
if ($p.ExitCode -ne 0) {
    Stop-Setup "Installer exited with code $($p.ExitCode)." "Try running $installerExe interactively to see the error."
}
foreach ($rel in @("awr-notch.exe", "awr-daemon.exe", "WebView2Loader.dll")) {
    if (-not (Test-Path -LiteralPath (Join-Path $InstallDir $rel))) {
        Stop-Setup "Installed file is missing: $rel" "Run $installerExe interactively and check the install directory."
    }
}
Write-Ok "installed to $InstallDir"
if ($NoShortcut) { Write-Note "desktop shortcut skipped (-NoShortcut)" }
if ($wantStartup) {
    Write-Ok "start with Windows enabled"
} else {
    # Make -NoStartup (or an unattended install without -Startup) authoritative
    # even when a previous install registered itself to start at sign-in.
    try {
        $runKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
        $runVal = [string](Get-ItemProperty -Path $runKey -Name "AgentWorkReceipt" -ErrorAction Stop).AgentWorkReceipt
        if ($runVal -and $runVal.ToLowerInvariant().Contains("awr-notch.exe")) {
            Remove-ItemProperty -Path $runKey -Name "AgentWorkReceipt" -ErrorAction Stop
            Write-Ok "start with Windows disabled"
        } else {
            Write-Note "start with Windows not enabled"
        }
    } catch {
        Write-Note "start with Windows not enabled"
    }
}

Write-Step 6 "OpenCode bridge plugin"
$pluginInstalled = $false
$userProfileDir = $env:USERPROFILE
$pluginDest = Join-Path $userProfileDir ".config\opencode\plugins\awr-bridge.js"
if ($NoPlugin) {
    Write-Note "skipped (-NoPlugin); add it later with install-opencode-plugin.cmd"
} elseif ($Plugin) {
    $rc = Invoke-Helper "install"
    if ($rc -ne 0) { Stop-Setup "OpenCode plugin helper failed with code $rc." "Run `"$InstallDir\install-opencode-plugin.cmd`" to see the error." }
    $pluginInstalled = $true
} elseif ($Interactive) {
    if ($oc.Config -or $oc.Command) {
        $answer = Read-Host "Install the OpenCode bridge plugin to $pluginDest? [Y/n]"
        $yes = -not ($answer -match "^[nN]")
    } else {
        $answer = Read-Host "OpenCode was not detected. Copy the bridge plugin to $pluginDest anyway? [y/N]"
        $yes = ($answer -match "^[yY]")
    }
    if ($yes) {
        $rc = Invoke-Helper "install"
        if ($rc -ne 0) { Stop-Setup "OpenCode plugin helper failed with code $rc." "Run `"$InstallDir\install-opencode-plugin.cmd`" to see the error." }
        $pluginInstalled = $true
    } else {
        Write-Note "plugin skipped; add it later with `"$InstallDir\install-opencode-plugin.cmd`""
    }
} else {
    Write-Note "skipped in -Silent mode; pass -Plugin to install it"
}

Write-Step 7 "Finishing up"
if ($pluginInstalled) {
    Write-Ok "OpenCode plugin installed at $pluginDest"
    Write-Info "Restart OpenCode, then start a session."
} else {
    Write-Info "OpenCode plugin not installed"
}

$shouldLaunch = (-not $NoLaunch) -and ($Interactive -or $Launch)
if ($shouldLaunch) {
    Start-Process -FilePath (Join-Path $InstallDir "awr-notch.exe")
    Start-Sleep -Milliseconds 1500
    $proc = Get-Process -Name "awr-notch" -ErrorAction SilentlyContinue
    if ($proc) { Write-Ok "notch launched (pid=$($proc[0].Id))" }
    else { Write-Warn "notch did not stay running; start it from the Start Menu." }
} else {
    Write-Note "not launched; start Agent Work Receipt from the Start Menu"
}

$receiptPath = if ($env:AWR_RUST_JOURNAL) {
    $env:AWR_RUST_JOURNAL
} elseif ($env:LOCALAPPDATA) {
    Join-Path $env:LOCALAPPDATA "AgentWorkReceipt\journal.sqlite"
} else {
    Join-Path $InstallDir "journal.sqlite"
}
Write-Host ""
Write-Host "  Installed:  $InstallDir" -ForegroundColor Green
Write-Host "  Receipts:   $receiptPath"
Write-Host "  Uninstall:  .\setup.cmd -Uninstall"
Write-Host "  Check:      .\setup.cmd -Check"
Write-Host "  Next:       click the notch at the top of the screen; restart OpenCode if you installed the plugin."
Write-Host ""
Write-Host "SETUP_RESULT=ok" -ForegroundColor Green
exit 0
