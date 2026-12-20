# Code signing (optional)

Release builds are **unsigned by default**. The release workflow
(`.github/workflows/release.yml`) supports optional Authenticode signing with a
PFX code-signing certificate. When the signing secrets are absent the workflow
logs an explicit "unsigned" notice, publishes the artifacts, and says so in the
release notes. Nothing in CI or PR workflows signs or needs a certificate.

Signing reduces SmartScreen friction; it does not guarantee that SmartScreen
will never warn on a new certificate or a low-volume release.

## Required repository secrets

Set both in the GitHub repository settings (Settings -> Secrets and variables ->
Actions -> New repository secret):

| Secret | Value |
| --- | --- |
| `WINDOWS_CERT_PFX_BASE64` | Base64 of a password-protected `.pfx` code-signing certificate with its private key. |
| `WINDOWS_CERT_PFX_PASSWORD` | Password for that `.pfx`. |

Generate the base64 value on a trusted Windows machine:

```powershell
[Convert]::ToBase64String([IO.File]::ReadAllBytes("C:\secure\codesign.pfx"))
```

Keep the `.pfx` and password out of the repository. If only
`WINDOWS_CERT_PFX_BASE64` is set, signing is attempted with an empty password;
set both secrets for a password-protected certificate.

## What the release workflow does when secrets are present

1. Decodes the PFX to `%RUNNER_TEMP%\awr-signing.pfx` (runner-local, never
   committed or uploaded).
2. Signs `apps\notch\target\release\awr-notch.exe` and
   `apps\daemon\target\release\awr-daemon.exe` with `signtool.exe` before the
   installer is built, so the installer embeds the signed copies.
3. Builds the installer with `AWR_SIGN_UNINSTALLER=1`. NSIS then runs the
   `!uninstfinalize` hook in `installer\installer.nsi`, which calls
   `packaging\signing\sign-artifact.ps1` on the generated uninstaller before it
   is embedded into `AgentWorkReceipt-Setup.exe`. Because NSIS only logs a
   non-zero `!uninstfinalize` exit code, `installer\build.mjs` passes a unique
   `AWR_SIGN_STATUS_FILE` and fails the build (removing the unsigned output) if
   the script did not write `ok`.
4. Signs `installer\AgentWorkReceipt-Setup.exe`.
5. Runs `node installer/smoke-installer.mjs` against the signed installer.
6. Generates `installer\SHA256SUMS.txt` **after** signing, so the checksums
   match the signed artifacts.
7. Publishes the release. Release notes start with a direct download link and
   state whether the artifacts are signed.
8. Deletes the temporary PFX from the runner in an `always()` cleanup step.

Signing uses:

- SHA-256 file digest (`/fd SHA256`).
- SHA-256 RFC 3161 timestamp (`/td SHA256 /tr http://timestamp.digicert.com`).
  Set the optional repository variable `AWR_SIGN_TIMESTAMP_URL` (or the
  environment variable of the same name for local runs) to override it.
- Strict verification: after `signtool` runs, `Get-AuthenticodeSignature` must
  report status exactly `Valid` and include a signer certificate. Untrusted,
  unknown, expired, revoked, mismatched, unsupported, or unsigned files fail
  the run. The release workflow never passes `-AllowUntrusted`.

`signtool.exe` is located from `SIGNTOOL_PATH`, the installed Windows Kits 10
`bin\<version>\x64` folders, or `PATH`. The Windows SDK is present on GitHub's
`windows-latest` runner.

## Files

- `sign-artifact.ps1` signs one or more PE files using the
  `AWR_SIGN_PFX_PATH` and `AWR_SIGN_PFX_PASSWORD` environment variables. It
  prints the signer and verification status for each file and fails the run if
  `signtool` fails, the signer certificate is missing, or the status is not
  exactly `Valid`. The opt-in `-AllowUntrusted` switch is only for local
  self-signed test certificates: it allows `NotTrusted`/`UnknownError` but still
  rejects `NotSigned`, `HashMismatch`, `NotSupportedFileFormat`, missing signers,
  and any other status. Never pass it in release workflows.
- `installer/installer.nsi` defines the optional `!uninstfinalize` hook guarded
  by `AWR_SIGN_UNINSTALLER`.
- `installer/build.mjs` passes `/DAWR_SIGN_UNINSTALLER=1` only when
  `AWR_SIGN_UNINSTALLER=1` is set in the environment.

## Local check (optional)

With a PFX in a local secure path, without committing anything:

```powershell
$env:AWR_SIGN_PFX_PATH = "C:\secure\codesign.pfx"
$env:AWR_SIGN_PFX_PASSWORD = "your-password"
powershell.exe -NoProfile -ExecutionPolicy Bypass -File packaging\signing\sign-artifact.ps1 -Path apps\notch\target\release\awr-notch.exe
```

For a local self-signed test certificate that is not trusted by Windows, add
`-AllowUntrusted`. This is only for local testing; release signing requires a
trusted `Valid` signature:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File packaging\signing\sign-artifact.ps1 -Path apps\notch\target\release\awr-notch.exe -AllowUntrusted
```

To exercise the uninstaller hook:

```powershell
$env:AWR_SIGN_UNINSTALLER = "1"
node installer/build.mjs --skip-build
```

Signing is optional and local builds without `AWR_SIGN_UNINSTALLER=1` never
call `signtool`. A certificate that is not trusted on the runner still signs,
but `Get-AuthenticodeSignature` reports `NotTrusted` (or another non-`Valid`
status) and the script fails unless `-AllowUntrusted` was explicitly passed for
a local test cert. Use a publicly trusted code-signing certificate for releases;
the release workflow does not pass `-AllowUntrusted`.

## Unsigned releases

When secrets are absent, the workflow logs

```text
WINDOWS_CERT_PFX_BASE64 is not configured; release artifacts will be unsigned.
```

and release notes state that SmartScreen may warn and point to
`SHA256SUMS.txt`. Do not describe unsigned artifacts as signed.
