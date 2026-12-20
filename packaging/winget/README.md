# Winget manifest scaffold (not yet published)

This folder contains a winget-pkgs style manifest set for Agent Work Receipt
0.1.0. It is a **scaffold only**: no package has been submitted to or published
in `microsoft/winget-pkgs`. Do not tell users to run `winget install` for this
package until a PR has been merged there.

## Files

```text
packaging/winget/manifests/s/SujalB/AgentWorkReceipt/0.1.0/
  SujalB.AgentWorkReceipt.yaml
  SujalB.AgentWorkReceipt.installer.yaml
  SujalB.AgentWorkReceipt.locale.en-US.yaml
```

The folder layout mirrors the destination in `microsoft/winget-pkgs`:

```text
manifests/s/SujalB/AgentWorkReceipt/0.1.0/
```

## Before submitting

1. Publish the `v0.1.0` GitHub release with `AgentWorkReceipt-Setup.exe` and
   `SHA256SUMS.txt`. If signing is configured, generate the checksums after
   signing (the release workflow already does this).
2. Replace the placeholder `InstallerSha256` value in
   `SujalB.AgentWorkReceipt.installer.yaml` with the hash of the final
   `AgentWorkReceipt-Setup.exe` from `SHA256SUMS.txt`:

   ```powershell
   $line = Select-String -Path installer\SHA256SUMS.txt -Pattern 'AgentWorkReceipt-Setup\.exe$'
   $hash = ($line.Line -split '\s+')[0]
   $manifest = "packaging\winget\manifests\s\SujalB\AgentWorkReceipt\0.1.0\SujalB.AgentWorkReceipt.installer.yaml"
   $text = Get-Content -Raw $manifest
   $text = $text -replace 'InstallerSha256:\s*[0-9A-Fa-f]{64}', "InstallerSha256: $hash"
   [System.IO.File]::WriteAllText((Resolve-Path $manifest).Path, $text, (New-Object System.Text.UTF8Encoding($false)))
   ```

   The current value
   `0000000000000000000000000000000000000000000000000000000000000000` is an
   intentional placeholder; it does not match any published installer and must
   be replaced before submitting.
3. Confirm the release URL, tag, and version are still correct. They assume
   `https://github.com/sujal-b/agent-work-receipt/releases/download/v0.1.0/AgentWorkReceipt-Setup.exe`.
4. Validate the manifest with the winget tooling or the `winget-pkgs` validation
   pipeline. For example, with a current winget CLI:

   ```powershell
   winget validate --manifest packaging\winget\manifests\s\SujalB\AgentWorkReceipt\0.1.0
   ```

   If your winget version does not support `--manifest`, use `winget validate`
   with the manifest folder or rely on the `microsoft/winget-pkgs` PR checks.
5. Copy the version folder to `manifests/s/SujalB/AgentWorkReceipt/0.1.0/` in a
   fork of `microsoft/winget-pkgs` and open a PR.

## Manifest choices

- **Identifier / publisher:** `SujalB.AgentWorkReceipt` and `Publisher: SujalB`
  follow the repository owner (`sujal-b`). They can be adjusted to a different
  publisher-qualified identifier before submission; update all three manifest
  files and the folder path together. The installer manifest includes
  `AppsAndFeaturesEntries` with `DisplayName: Agent Work Receipt`,
  `Publisher: Agent Work Receipt`, and `DisplayVersion: 0.1.0` to match the
  uninstall registry entries. Keep those values in sync if the installer
  registry values change.
- **Installer:** `InstallerType: nullsoft`, `Scope: user`, `Architecture: x64`,
  `UpgradeBehavior: install`.
- **Silent install:** `/S` (and `/S` for `SilentWithProgress`). The custom
  switches `/AWR_DESKTOP /AWR_STARTUP` match the interactive default choices.
  The OpenCode bridge plugin is deliberately not included: it stays opt-in and
  is never copied silently. `/D=<dir>` must be the last installer argument if a
  custom directory is ever added.
- **Signing:** code signing is optional and configured through release secrets;
  see `packaging/signing/README.md`. A signed installer is recommended before
  submitting to winget-pkgs, but do not claim the current manifest is signed or
  published. Unsigned releases may trigger a Windows SmartScreen warning.
- **Schema:** manifests use `ManifestVersion: 1.10.0`. Adjust if winget-pkgs
  requires a newer schema at submission time.
