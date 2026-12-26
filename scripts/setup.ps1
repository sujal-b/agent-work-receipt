# Agent Work Receipt - one-command prebuilt or source setup, check, and uninstall.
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
    [switch]$FromRelease,
    [string]$ReleaseRepo = "sujal-b/agent-work-receipt",
    [switch]$Force,
    [switch]$Help,
    [string]$InstallDir = ""
)

$ErrorActionPreference = "Stop"
$AppName = "Agent Work Receipt"
$Version = "0.1.1"
$Root = Split-Path -Parent $PSScriptRoot
# Prompts only appear on a real console. Piped/redirected sessions (AI agents,
# CI) fall back to safe unattended defaults instead of hanging on Read-Host.
$Interactive = (-not $Silent) -and (-not [Console]::IsInputRedirected)
if ($FromRelease -or $SkipBuild) {
    $TotalSteps = 4
    $PluginStep = 3
    $FinishStep = 4
} else {
    $TotalSteps = 6
    $PluginStep = 5
    $FinishStep = 6
}

if ($Help) {
    Write-Host ""
    Write-Host "  Agent Work Receipt $Version - local setup" -ForegroundColor Cyan
    Write-Host "  Installs per-user to %LOCALAPPDATA%\AgentWorkReceipt." -ForegroundColor DarkGray
    Write-Host ""
    Write-Host "  Usage:"
    Write-Host "    .\setup.cmd -FromRelease                    Download, verify, install, launch"
    Write-Host "    .\setup.cmd                                 Build from source, install, launch"
    Write-Host "    .\setup.cmd -Silent -FromRelease            Unattended prebuilt install"
    Write-Host "    .\setup.cmd -Silent -FromRelease -Plugin -Startup -Launch"
    Write-Host "                                                Prebuilt install with plugin, startup, launch"
    Write-Host "    .\setup.cmd -NoPlugin -NoLaunch -NoStartup  Install without plugin, startup, or launching"
    Write-Host "    .\setup.cmd -Check                           Verify the install and print status"
    Write-Host "    .\setup.cmd -Uninstall                       Remove the app"
    Write-Host "    .\setup.cmd -NoShortcut                      Skip the Desktop shortcut"
    Write-Host "    .\setup.cmd -InstallDir <path>               Install somewhere other than the default"
    Write-Host "    .\setup.cmd -FromRelease -ReleaseRepo <o/r>  Use another repository's latest release"
    Write-Host "    .\setup.cmd -SkipBuild                       Reuse a locally built installer"
    Write-Host "    .\setup.cmd -Force                           Do not ask before repairing/overwriting"
    Write-Host ""
    Write-Host "  Prebuilt installs (-FromRelease) need no Node.js, Rust, MSVC, or NSIS."
    Write-Host "  Source builds need Node.js 24+, Rust stable, MSVC C++ build tools,"
    Write-Host "  the Windows 10/11 SDK, and NSIS 3.x."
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
if ($FromRelease -and $SkipBuild -and -not $Check -and -not $Uninstall) {
    Write-Host "Cannot use -FromRelease and -SkipBuild together." -ForegroundColor Red
    Write-Host "  -FromRelease downloads the latest release; -SkipBuild reuses a local build." -ForegroundColor DarkGray
    exit 1
}
if ($FromRelease -and $ReleaseRepo -notmatch "^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$") {
    Write-Host "SETUP_FAILED -ReleaseRepo must look like owner/repo (got '$ReleaseRepo')." -ForegroundColor Red
    Write-Host "SETUP_RESULT=failed" -ForegroundColor Red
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
function Get-Sha256Hex([string]$Path) {
    # Use .NET directly so this works in Windows PowerShell 5.1 even when
    # Get-FileHash is unavailable because PSModulePath was stripped.
    $sha = [System.Security.Cryptography.SHA256]::Create()
    $stream = $null
    try {
        $stream = [System.IO.File]::OpenRead($Path)
        $bytes = $sha.ComputeHash($stream)
    } finally {
        if ($stream) { $stream.Dispose() }
        $sha.Dispose()
    }
    return ([System.BitConverter]::ToString($bytes) -replace "-", "").ToLowerInvariant()
}
function Get-ExpectedSha256([string]$SumsPath, [string]$AssetName) {
    foreach ($line in (Get-Content -LiteralPath $SumsPath -ErrorAction Stop)) {
        if ($line -match '^\s*([0-9A-Fa-f]{64})\s+\*?(.+?)\s*$') {
            $hash = $Matches[1].ToLowerInvariant()
            $name = $Matches[2].Trim()
            if ($name -eq $AssetName) { return $hash }
        }
    }
    return ""
}
function Find-VsWhere {
    $candidates = @()
    $pf86 = ${env:ProgramFiles(x86)}
    if ($pf86) { $candidates += (Join-Path $pf86 "Microsoft Visual Studio\Installer\vswhere.exe") }
    if ($env:ProgramFiles) { $candidates += (Join-Path $env:ProgramFiles "Microsoft Visual Studio\Installer\vswhere.exe") }
    foreach ($candidate in $candidates) {
        if (Test-Path -LiteralPath $candidate) { return $candidate }
    }
    $cmd = Get-Command vswhere -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    return ""
}
function Test-MsvcToolchain {
    $vcTools = $false
    if (Get-Command cl.exe -ErrorAction SilentlyContinue) { $vcTools = $true }
    if (-not $vcTools -and (Get-Command link.exe -ErrorAction SilentlyContinue)) { $vcTools = $true }
    if (-not $vcTools) {
        $vswhere = Find-VsWhere
        if ($vswhere) {
            try {
                $vsPath = (& $vswhere -latest -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath 2>$null | Out-String).Trim()
                if ($vsPath -and (Test-Path -LiteralPath $vsPath)) { $vcTools = $true }
            } catch {}
        }
    }
    $sdk = $false
    $roots = @()
    if ($env:WindowsSdkDir) { $roots += $env:WindowsSdkDir }
    try {
        $kits = [string](Get-ItemProperty -Path "HKLM:\SOFTWARE\Microsoft\Windows Kits\Installed Roots" -Name "KitsRoot10" -ErrorAction Stop).KitsRoot10
        if ($kits) { $roots += $kits }
    } catch {}
    $pf86 = ${env:ProgramFiles(x86)}
    if ($pf86) { $roots += (Join-Path $pf86 "Windows Kits\10") }
    foreach ($root in $roots) {
        if (-not $root) { continue }
        if ((Test-Path -LiteralPath (Join-Path $root "Include")) -and (Test-Path -LiteralPath (Join-Path $root "Lib"))) {
            $sdk = $true
            break
        }
    }
    return @{ VcTools = $vcTools; WindowsSdk = $sdk }
}
function Confirm-Reinstall {
    if (-not ($Interactive -and -not $Force)) { return }
    $existing = Join-Path $InstallDir "awr-notch.exe"
    if (-not (Test-Path -LiteralPath $existing)) { return }
    Write-Host ""
    $answer = Read-Host "Agent Work Receipt is already installed at $InstallDir. Reinstall/repair? [Y/n]"
    if ($answer -match "^[nN]") {
        Write-Host "SETUP_RESULT=cancelled"
        exit 0
    }
}
function Invoke-AppInstaller([string]$Path, [string]$Hint, [bool]$EnableStartup) {
    $installerArgs = @()
    if (-not $NoShortcut) { $installerArgs += "/AWR_DESKTOP" }
    if ($EnableStartup) { $installerArgs += "/AWR_STARTUP" }
    # NSIS does not honour section names via /COMPONENTS; the installer reads
    # these explicit switches in .onInit. /D must stay last.
    $argLine = "/S"
    if ($installerArgs.Count -gt 0) { $argLine += " " + ($installerArgs -join " ") }
    $argLine += " /D=$InstallDir"
    $p = Start-Process -FilePath $Path -ArgumentList $argLine -Wait -PassThru
    if ($p.ExitCode -ne 0) {
        Stop-Setup "Installer exited with code $($p.ExitCode)." $Hint
    }
}
function Test-InstalledFiles([string]$Hint) {
    foreach ($rel in @("awr-notch.exe", "awr-daemon.exe", "WebView2Loader.dll")) {
        if (-not (Test-Path -LiteralPath (Join-Path $InstallDir $rel))) {
            Stop-Setup "Installed file is missing: $rel" $Hint
        }
    }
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
$installerHint = "Try running $installerExe interactively to see the error."
$wantStartup = $Startup -or ($Interactive -and -not $NoStartup)

if ($FromRelease) {
    Confirm-Reinstall
    Write-Step 1 "Downloading the latest release"
    $tempRoot = $env:TEMP
    if (-not $tempRoot) { $tempRoot = [System.IO.Path]::GetTempPath() }
    $tempDir = Join-Path $tempRoot ("awr-setup-" + [guid]::NewGuid().ToString("N"))
    try {
        try {
            New-Item -ItemType Directory -Path $tempDir -Force | Out-Null
        } catch {
            Stop-Setup "Could not create a temporary directory under $tempRoot." "Check that %TEMP% is writable and try again."
        }
        $installerExe = Join-Path $tempDir "AgentWorkReceipt-Setup.exe"
        $sumsFile = Join-Path $tempDir "SHA256SUMS.txt"
        $baseUrl = "https://github.com/$ReleaseRepo/releases/latest/download"
        # GitHub requires TLS 1.2; Windows PowerShell 5.1 can default to older protocols.
        try {
            [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12 -bor [Net.ServicePointManager]::SecurityProtocol
        } catch {}
        $prevProgress = $ProgressPreference
        try {
            $ProgressPreference = "SilentlyContinue"
            Invoke-WebRequest -UseBasicParsing -Uri "$baseUrl/AgentWorkReceipt-Setup.exe" -OutFile $installerExe
            Invoke-WebRequest -UseBasicParsing -Uri "$baseUrl/SHA256SUMS.txt" -OutFile $sumsFile
        } catch {
            Stop-Setup "Could not download the release assets from $baseUrl." "A release may not be published yet, or this PC is offline. Check https://github.com/$ReleaseRepo/releases/latest, download AgentWorkReceipt-Setup.exe manually, or build from source without -FromRelease."
        } finally {
            $ProgressPreference = $prevProgress
        }
        if (-not (Test-Path -LiteralPath $installerExe) -or -not (Test-Path -LiteralPath $sumsFile)) {
            Stop-Setup "The release download is incomplete." "Download AgentWorkReceipt-Setup.exe and SHA256SUMS.txt from https://github.com/$ReleaseRepo/releases/latest and run the installer manually."
        }
        $expectedHash = Get-ExpectedSha256 $sumsFile "AgentWorkReceipt-Setup.exe"
        if (-not $expectedHash) {
            Stop-Setup "SHA256SUMS.txt does not list AgentWorkReceipt-Setup.exe." "Download the installer and checksum from https://github.com/$ReleaseRepo/releases/latest and verify them manually."
        }
        $actualHash = Get-Sha256Hex $installerExe
        if ($actualHash -ne $expectedHash) {
            Stop-Setup "SHA-256 mismatch for AgentWorkReceipt-Setup.exe (expected $expectedHash, got $actualHash)." "Do not run the download. Try again, or verify the release assets at https://github.com/$ReleaseRepo/releases/latest."
        }
        Write-Ok "downloaded and verified AgentWorkReceipt-Setup.exe"
        $wv = Test-WebView2
        if ($wv) { Write-Ok "WebView2 Runtime $wv" } else { Write-Warn "WebView2 Runtime not detected; the native notch still works, the expanded card needs it." }
        $oc = Test-OpenCode
        if ($oc.Config -or $oc.Command) { Write-Ok "OpenCode detected" } else { Write-Info "OpenCode not detected; you can still install the plugin now or later." }

        Write-Step 2 "Installing to $InstallDir"
        $installerHint = "Re-download AgentWorkReceipt-Setup.exe from https://github.com/$ReleaseRepo/releases/latest and run it interactively to see the error."
        Invoke-AppInstaller $installerExe $installerHint $wantStartup
        Test-InstalledFiles $installerHint
    } finally {
        if ($tempDir -and (Test-Path -LiteralPath $tempDir)) {
            Remove-Item -LiteralPath $tempDir -Recurse -Force -ErrorAction SilentlyContinue
        }
    }
    Write-Ok "installed to $InstallDir"
} else {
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
        $msvc = Test-MsvcToolchain
        $missingPrereqs = @()
        if ($nodeMajor -lt 24) { $missingPrereqs += "Node.js 24+" }
        if (-not $cargoCmd) { $missingPrereqs += "Rust (cargo)" }
        if (-not $rustcCmd) { $missingPrereqs += "Rust (rustc)" }
        if (-not $msvc.VcTools) { $missingPrereqs += "MSVC C++ build tools" }
        if (-not $msvc.WindowsSdk) { $missingPrereqs += "Windows 10/11 SDK" }
        if (-not $makensisPath) { $missingPrereqs += "NSIS 3.x (makensis)" }

        if ($missingPrereqs.Count -gt 0) {
            if ($Silent) {
                Stop-Setup "Missing prerequisites: $($missingPrereqs -join ', ')" "For a prebuilt install without build tools, run .\setup.cmd -Silent -FromRelease. Otherwise install the missing tools and rerun."
            }
            Write-Warn "Missing: $($missingPrereqs -join ', ')"
            Write-Host ""
            Write-Host "Install the missing tools (winget, in a new terminal afterwards):" -ForegroundColor Yellow
            if ($nodeMajor -lt 24) { Write-Host "  winget install OpenJS.NodeJS.LTS" }
            if (-not $cargoCmd -or -not $rustcCmd) { Write-Host "  winget install Rustlang.Rustup" }
            if (-not $msvc.VcTools -or -not $msvc.WindowsSdk) {
                Write-Host '  winget install Microsoft.VisualStudio.2022.BuildTools --override "--quiet --wait --norestart --add Microsoft.VisualStudio.Component.VC.Tools.x86.x64 --add Microsoft.VisualStudio.Component.Windows11SDK.22621"'
            }
            if (-not $makensisPath) { Write-Host "  winget install NSIS.NSIS" }
            Write-Host ""
            Write-Host "Then run .\setup.cmd again. For a prebuilt install without build tools, use .\setup.cmd -FromRelease." -ForegroundColor DarkGray
            Write-Host ""
            Write-Host "SETUP_RESULT=missing-prerequisites" -ForegroundColor Red
            exit 1
        }
        Write-Ok "Node.js v$nodeMajor"
        Write-Ok "Rust toolchain"
        Write-Ok "MSVC C++ build tools and Windows SDK"
        Write-Ok "NSIS at $makensisPath"
    }
    $wv = Test-WebView2
    if ($wv) { Write-Ok "WebView2 Runtime $wv" } else { Write-Warn "WebView2 Runtime not detected; the native notch still works, the expanded card needs it." }
    $oc = Test-OpenCode
    if ($oc.Config -or $oc.Command) { Write-Ok "OpenCode detected" } else { Write-Info "OpenCode not detected; you can still install the plugin now or later." }

    if ($SkipBuild) {
        Confirm-Reinstall
        Write-Step 2 "Installing to $InstallDir"
    } else {
        Write-Step 2 "Building release binaries"
        & node (Join-Path $Root "scripts\build.mjs")
        if ($LASTEXITCODE -ne 0) { Stop-Setup "Release build failed." "Run node scripts\build.mjs to see the full output." }
        Write-Ok "awr-notch.exe and awr-daemon.exe built"

        Write-Step 3 "Building the installer"
        & node (Join-Path $Root "installer\build.mjs") "--skip-build"
        if ($LASTEXITCODE -ne 0) { Stop-Setup "Installer build failed." "Check makensis is working: `"$makensisPath`"" }
        Write-Ok "installer/AgentWorkReceipt-Setup.exe built"

        Confirm-Reinstall
        Write-Step 4 "Installing to $InstallDir"
    }
    Invoke-AppInstaller $installerExe $installerHint $wantStartup
    Test-InstalledFiles $installerHint
    Write-Ok "installed to $InstallDir"
}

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

Write-Step $PluginStep "OpenCode bridge plugin"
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

Write-Step $FinishStep "Finishing up"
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
