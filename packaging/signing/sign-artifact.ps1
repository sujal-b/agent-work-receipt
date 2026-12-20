param(
  [Parameter(Mandatory = $true, Position = 0)]
  [string[]] $Path,
  [string] $StatusFile = $env:AWR_SIGN_STATUS_FILE,
  [switch] $AllowUntrusted
)

# Signs one or more PE files with Authenticode (SHA-256 + RFC 3161 timestamp)
# using a PFX supplied through environment variables. Called by release.yml
# and by the NSIS !uninstfinalize hook. The caller sets AWR_SIGN_PFX_PATH and
# AWR_SIGN_PFX_PASSWORD; signtool receives the password on its own command line,
# so only run this on a trusted, ephemeral build machine.
#
# Verification is strict: every signed file must have a signer certificate and
# Get-AuthenticodeSignature status exactly "Valid" (trusted chain, valid
# signature, not expired or revoked). -AllowUntrusted is only for local
# self-signed test certificates; it accepts NotTrusted/UnknownError but still
# rejects NotSigned, HashMismatch, NotSupportedFileFormat, missing signers, and
# any other status. Release workflows must not pass -AllowUntrusted.
#
# NSIS does not fail the build when an !uninstfinalize command exits non-zero,
# so build.mjs passes AWR_SIGN_STATUS_FILE and verifies that this script wrote
# "ok" after signing the uninstaller.

$ErrorActionPreference = "Stop"

function Write-SignStatus {
  param([string] $Text)
  if (-not [string]::IsNullOrWhiteSpace($StatusFile)) {
    [System.IO.File]::WriteAllText(
      $StatusFile,
      $Text,
      (New-Object System.Text.UTF8Encoding($false))
    )
  }
}

function Find-SignTool {
  $candidates = @()
  if (-not [string]::IsNullOrWhiteSpace($env:SIGNTOOL_PATH)) {
    $candidates += $env:SIGNTOOL_PATH
  }
  foreach ($base in @(${env:ProgramFiles(x86)}, $env:ProgramFiles)) {
    $root = if ($base) { Join-Path $base "Windows Kits\10\bin" } else { $null }
    if ($root -and (Test-Path -LiteralPath $root)) {
      $candidates += Get-ChildItem -LiteralPath $root -Directory -ErrorAction SilentlyContinue |
        Sort-Object Name -Descending |
        ForEach-Object { Join-Path $_.FullName "x64\signtool.exe" }
    }
  }
  $command = Get-Command "signtool.exe" -ErrorAction SilentlyContinue
  if ($command) {
    $candidates += $command.Source
  }
  foreach ($candidate in $candidates) {
    if ($candidate -and (Test-Path -LiteralPath $candidate)) {
      return $candidate
    }
  }
  throw "signtool.exe not found. Install the Windows SDK (Windows Kits 10) or set SIGNTOOL_PATH."
}

try {
  $pfx = $env:AWR_SIGN_PFX_PATH
  if ([string]::IsNullOrWhiteSpace($pfx) -or -not (Test-Path -LiteralPath $pfx)) {
    throw "AWR_SIGN_PFX_PATH is not set or the PFX file does not exist."
  }
  $pfx = (Resolve-Path -LiteralPath $pfx).Path
  $password = $env:AWR_SIGN_PFX_PASSWORD
  $timestamp = if ([string]::IsNullOrWhiteSpace($env:AWR_SIGN_TIMESTAMP_URL)) {
    "http://timestamp.digicert.com"
  } else {
    $env:AWR_SIGN_TIMESTAMP_URL
  }

  $signtool = Find-SignTool
  Write-Host "SIGNTOOL $signtool"
  Write-Host "TIMESTAMP $timestamp"

  foreach ($file in $Path) {
    if ([string]::IsNullOrWhiteSpace($file) -or -not (Test-Path -LiteralPath $file)) {
      throw "File to sign not found: $file"
    }
    $fullPath = (Resolve-Path -LiteralPath $file).Path
    $signArgs = @(
      "sign",
      "/fd", "SHA256",
      "/td", "SHA256",
      "/tr", $timestamp,
      "/f", $pfx,
      "/d", "Agent Work Receipt"
    )
    if (-not [string]::IsNullOrEmpty($password)) {
      $signArgs += @("/p", $password)
    }
    $signArgs += $fullPath

    & $signtool @signArgs
    if ($LASTEXITCODE -ne 0) {
      throw "signtool failed for $fullPath (exit $LASTEXITCODE)."
    }

    $signature = Get-AuthenticodeSignature -LiteralPath $fullPath
    if ($null -eq $signature) {
      throw "Signature verification failed for $fullPath (no signature result)."
    }
    $status = [string]$signature.Status
    $signer = $signature.SignerCertificate
    if ($null -eq $signer) {
      throw "Signature verification failed for $fullPath (status $status, missing signer certificate)."
    }
    $allowedStatuses = if ($AllowUntrusted) {
      @("Valid", "NotTrusted", "UnknownError")
    } else {
      @("Valid")
    }
    if ($allowedStatuses -notcontains $status) {
      $expected = if ($AllowUntrusted) {
        "Valid, NotTrusted, or UnknownError"
      } else {
        "Valid"
      }
      throw "Signature verification failed for $fullPath (status $status; expected $expected)."
    }
    Write-Host "SIGNED $fullPath status=$status signer=$($signer.Subject)"
  }
  Write-SignStatus "ok"
} catch {
  Write-SignStatus ("failed: " + $_.Exception.Message)
  throw
}
