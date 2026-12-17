# Agent Work Receipt - OpenCode bridge plugin helper.
# ASCII-only on purpose: Windows PowerShell 5.1 reads BOM-less UTF-8 as ANSI.
[CmdletBinding()]
param(
    [Parameter(Position = 0)]
    [ValidateSet("install", "remove", "status", "help")]
    [string]$Action = "install",
    [switch]$Quiet,
    [switch]$Force
)

$ErrorActionPreference = "Stop"
$AppName = "Agent Work Receipt"
$PluginName = "awr-bridge.js"
$RegKey = "HKCU:\Software\AgentWorkReceipt"
$RegValue = "InstalledOpenCodePlugin"

function Say([string]$Text, [string]$Color = "") {
    if ($Quiet) { return }
    if ($Color) { Write-Host $Text -ForegroundColor $Color }
    else { Write-Host $Text }
}

function Fail([string]$Text) {
    Write-Host "AWR_PLUGIN_ERROR $Text" -ForegroundColor Red
    exit 1
}

function Get-Sha256([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path)) { return "" }
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $stream = [System.IO.File]::OpenRead($Path)
        try {
            $bytes = $sha.ComputeHash($stream)
        } finally {
            $stream.Dispose()
        }
        return ([System.BitConverter]::ToString($bytes) -replace "-", "").ToLowerInvariant()
    } finally {
        $sha.Dispose()
    }
}

function Get-RecordedPath {
    try {
        $item = Get-ItemProperty -Path $RegKey -Name $RegValue -ErrorAction Stop
        return [string]$item.$RegValue
    } catch {
        return ""
    }
}

function Set-RecordedPath([string]$Path) {
    if (-not (Test-Path -LiteralPath $RegKey)) {
        New-Item -Path $RegKey -Force | Out-Null
    }
    New-ItemProperty -Path $RegKey -Name $RegValue -Value $Path -PropertyType String -Force | Out-Null
}

function Clear-RecordedPath {
    if (Test-Path -LiteralPath $RegKey) {
        Remove-ItemProperty -Path $RegKey -Name $RegValue -ErrorAction SilentlyContinue
    }
}

function Show-Help {
    Say ""
    Say "Agent Work Receipt - OpenCode bridge plugin"
    Say ""
    Say "Usage:"
    Say "  install-opencode-plugin.cmd              Install or update the plugin"
    Say "  install-opencode-plugin.cmd status       Show plugin and OpenCode status"
    Say "  install-opencode-plugin.cmd remove       Remove the plugin if this app installed it"
    Say "  install-opencode-plugin.cmd remove -Force  Remove even if modified (backs it up)"
    Say ""
    Say "The plugin only appends redacted, bounded events to the local spool."
    Say "It never approves permissions, submits forms, or edits OpenCode data."
    Say ""
}

$profileRoot = $env:USERPROFILE
if (-not $profileRoot) { $profileRoot = $HOME }
if (-not $profileRoot) { Fail "USERPROFILE is not set." }

$root = Split-Path -Parent $PSScriptRoot
$source = Join-Path $root "plugins\opencode\$PluginName"
$configDir = Join-Path $profileRoot ".config\opencode"
$destDir = Join-Path $configDir "plugins"
$dest = Join-Path $destDir $PluginName
$spool = $env:AWR_OPENCODE_SPOOL
if (-not $spool) {
    $localApp = if ($env:LOCALAPPDATA) { $env:LOCALAPPDATA } else { Join-Path $profileRoot "AppData\Local" }
    $spool = Join-Path $localApp "AgentWorkReceipt\opencode-spool.jsonl"
}

if ($Action -eq "help") {
    Show-Help
    exit 0
}

$sourceHash = Get-Sha256 $source
$destHash = Get-Sha256 $dest
$recorded = Get-RecordedPath
$opencodeCmd = Get-Command opencode -ErrorAction SilentlyContinue
$opencodeConfig = Test-Path -LiteralPath $configDir

if ($Action -eq "status") {
    Say ""
    Say "$AppName - OpenCode plugin status" "Cyan"
    Say "  Bundled plugin:  $source"
    Say "  Installed copy:  $dest"
    if (-not (Test-Path -LiteralPath $source)) {
        Say "  Bundled copy:    MISSING" "Red"
    } elseif (-not (Test-Path -LiteralPath $dest)) {
        Say "  State:           not installed" "Yellow"
    } elseif ($sourceHash -and $sourceHash -eq $destHash) {
        Say "  State:           installed, matches bundled copy" "Green"
    } else {
        Say "  State:           installed, differs from bundled copy" "Yellow"
    }
    if ($opencodeConfig) { Say "  OpenCode config: found ($configDir)" "Green" }
    else { Say "  OpenCode config: not found ($configDir)" "Yellow" }
    if ($opencodeCmd) { Say "  OpenCode CLI:    $($opencodeCmd.Source)" }
    else { Say "  OpenCode CLI:    not found on PATH" "Yellow" }
    if (Test-Path -LiteralPath $spool) { Say "  Spool:           $spool" }
    else { Say "  Spool:           not created yet ($spool)" }
    if ($recorded) { Say "  Recorded by app: $recorded" }
    else { Say "  Recorded by app: no" }
    Say ""
    if (Test-Path -LiteralPath $dest) { Write-Output "AWR_OPENCODE_PLUGIN=present" }
    else { Write-Output "AWR_OPENCODE_PLUGIN=missing" }
    exit 0
}

if (-not (Test-Path -LiteralPath $source)) {
    Fail "Bundled plugin not found at $source"
}

if ($Action -eq "install") {
    if ($destHash -and $destHash -eq $sourceHash) {
        Set-RecordedPath $dest
        Say "OpenCode bridge plugin is already installed and up to date." "Green"
        Say "Restart OpenCode if it was running before the plugin was installed."
        Write-Output "AWR_OPENCODE_PLUGIN=installed"
        exit 0
    }

    if (Test-Path -LiteralPath $dest) {
        $stamp = Get-Date -Format "yyyyMMdd-HHmmss"
        $backup = "$dest.bak-$stamp"
        Copy-Item -LiteralPath $dest -Destination $backup -Force
        Say "Backed up the existing plugin to $backup" "Yellow"
    }

    if (-not (Test-Path -LiteralPath $destDir)) {
        New-Item -ItemType Directory -Path $destDir -Force | Out-Null
    }
    Copy-Item -LiteralPath $source -Destination $dest -Force
    Set-RecordedPath $dest
    Say "Installed the OpenCode bridge plugin." "Green"
    Say "  $dest"
    Say ""
    Say "Restart OpenCode, then start a session. The notch will pick it up." "Cyan"
    Write-Output "AWR_OPENCODE_PLUGIN=installed"
    exit 0
}

if ($Action -eq "remove") {
    if (-not (Test-Path -LiteralPath $dest)) {
        Clear-RecordedPath
        Say "OpenCode bridge plugin is not installed at $dest" "Yellow"
        Write-Output "AWR_OPENCODE_PLUGIN=missing"
        exit 0
    }

    if (-not $Force) {
        $samePath = $false
        try { $samePath = [string]::Equals([System.IO.Path]::GetFullPath($recorded), [System.IO.Path]::GetFullPath($dest), [StringComparison]::OrdinalIgnoreCase) } catch { $samePath = $false }
        if (-not $recorded -or -not $samePath) {
            Fail "Not removing a plugin this app did not record installing. Use 'remove -Force' to remove it anyway."
        }
        if ($sourceHash -and $destHash -and $destHash -ne $sourceHash) {
            Fail "The installed plugin differs from the bundled copy. Use 'remove -Force' to back it up and remove it."
        }
    } else {
        $stamp = Get-Date -Format "yyyyMMdd-HHmmss"
        $backup = "$dest.removed-$stamp"
        Copy-Item -LiteralPath $dest -Destination $backup -Force
        Say "Backed up the removed plugin to $backup" "Yellow"
    }

    Remove-Item -LiteralPath $dest -Force
    Clear-RecordedPath
    Say "Removed the OpenCode bridge plugin." "Green"
    Say "Restart OpenCode to unload it."
    Write-Output "AWR_OPENCODE_PLUGIN=removed"
    exit 0
}
