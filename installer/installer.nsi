Unicode True

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"
!include "Sections.nsh"

!define APP_NAME "Agent Work Receipt"
!define APP_PUBLISHER "Agent Work Receipt"
!define APP_VERSION "0.1.2"
!define APP_EXE "awr-notch.exe"
!define APP_REG_KEY "Software\AgentWorkReceipt"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\AgentWorkReceipt"

Name "${APP_NAME}"
OutFile "AgentWorkReceipt-Setup.exe"
InstallDir "$LOCALAPPDATA\AgentWorkReceipt"
InstallDirRegKey HKCU "${APP_REG_KEY}" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
SetCompressorDictSize 64
SilentInstall normal
BrandingText "${APP_NAME} ${APP_VERSION}"
ShowInstDetails show
ShowUninstDetails show

VIProductVersion "0.1.2.0"
VIAddVersionKey /LANG=1033 "ProductName" "${APP_NAME}"
VIAddVersionKey /LANG=1033 "CompanyName" "${APP_PUBLISHER}"
VIAddVersionKey /LANG=1033 "FileDescription" "${APP_NAME} Setup"
VIAddVersionKey /LANG=1033 "FileVersion" "${APP_VERSION}"
VIAddVersionKey /LANG=1033 "ProductVersion" "${APP_VERSION}"
VIAddVersionKey /LANG=1033 "LegalCopyright" "MIT License"

!define MUI_ABORTWARNING

; Two-step express flow: choose components, then install. There is no Welcome,
; Directory, or Finish page. On a successful interactive install the installer
; closes itself and launches the notch from .onInstSuccess below. Silent
; installs (setup.ps1, winget, smoke tests) stay quiet and never launch.
!define MUI_PAGE_HEADER_TEXT "Install Agent Work Receipt"
!define MUI_PAGE_HEADER_SUBTEXT "One click for this Windows user. No administrator rights."
!define MUI_COMPONENTSPAGE_TEXT_TOP "Installs for this user only - no admin rights. The notch and local daemon are required; Desktop, Start with Windows, and the OpenCode plugin are optional. Everything stays on this PC. The expanded card needs WebView2 Runtime; the native notch works without it."
!insertmacro MUI_PAGE_COMPONENTS
!define MUI_INSTFILESPAGE_FINISHHEADER_TEXT "Agent Work Receipt is installed"
!define MUI_INSTFILESPAGE_FINISHHEADER_SUBTEXT "Starting the notch at the top of your screen."
!insertmacro MUI_PAGE_INSTFILES

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

; Optional release-workflow hook: when build.mjs is told the signing
; certificate is configured it passes /DAWR_SIGN_UNINSTALLER=1, and this runs
; packaging/signing/sign-artifact.ps1 on the generated uninstaller before it is
; embedded into AgentWorkReceipt-Setup.exe. Local/CI builds never define it.
!ifdef AWR_SIGN_UNINSTALLER
  !uninstfinalize 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File "..\packaging\signing\sign-artifact.ps1" -Path "%1"'
!endif

Function StopInstalledProcesses
  ; Close running notch windows gracefully first (WM_CLOSE).
  StrCpy $R0 0
  System::Call 'user32::FindWindowW(w "AwrNativeNotch", p 0) p .r1'
  ${If} $1 <> 0
    StrCpy $R0 1
    System::Call 'user32::PostMessageW(p $1, i 0x0010, p 0, p 0)'
  ${EndIf}
  System::Call 'user32::FindWindowW(w "AwrWebViewShellNotch", p 0) p .r1'
  ${If} $1 <> 0
    StrCpy $R0 1
    System::Call 'user32::PostMessageW(p $1, i 0x0010, p 0, p 0)'
  ${EndIf}
  ${If} $R0 == 1
    Sleep 1200
  ${EndIf}
  ; Force-stop anything left whose executable lives under $INSTDIR (hung shells
  ; and their auto-spawned daemon). Never targets processes outside $INSTDIR.
  System::Call 'Kernel32::SetEnvironmentVariableW(w "AWR_INSTALL_DIR", w "$INSTDIR")'
  nsExec::ExecToStack 'powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$d = $$env:AWR_INSTALL_DIR.TrimEnd([char]92); $$all = Get-CimInstance Win32_Process; $$ppid = ($$all | Where-Object { $$_.ProcessId -eq $$PID }).ParentProcessId; $$all | Where-Object { $$_.ProcessId -ne $$PID -and $$_.ProcessId -ne $$ppid -and $$_.ExecutablePath -and $$_.ExecutablePath.StartsWith($$d + [char]92, [StringComparison]::OrdinalIgnoreCase) } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force -ErrorAction SilentlyContinue }"'
  Pop $0
  Pop $1
  Sleep 500
FunctionEnd

Function un.StopInstalledProcesses
  StrCpy $R0 0
  System::Call 'user32::FindWindowW(w "AwrNativeNotch", p 0) p .r1'
  ${If} $1 <> 0
    StrCpy $R0 1
    System::Call 'user32::PostMessageW(p $1, i 0x0010, p 0, p 0)'
  ${EndIf}
  System::Call 'user32::FindWindowW(w "AwrWebViewShellNotch", p 0) p .r1'
  ${If} $1 <> 0
    StrCpy $R0 1
    System::Call 'user32::PostMessageW(p $1, i 0x0010, p 0, p 0)'
  ${EndIf}
  ${If} $R0 == 1
    Sleep 1200
  ${EndIf}
  System::Call 'Kernel32::SetEnvironmentVariableW(w "AWR_INSTALL_DIR", w "$INSTDIR")'
  nsExec::ExecToStack 'powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command "$$d = $$env:AWR_INSTALL_DIR.TrimEnd([char]92); $$all = Get-CimInstance Win32_Process; $$ppid = ($$all | Where-Object { $$_.ProcessId -eq $$PID }).ParentProcessId; $$all | Where-Object { $$_.ProcessId -ne $$PID -and $$_.ProcessId -ne $$ppid -and $$_.ExecutablePath -and $$_.ExecutablePath.StartsWith($$d + [char]92, [StringComparison]::OrdinalIgnoreCase) } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force -ErrorAction SilentlyContinue }"'
  Pop $0
  Pop $1
  Sleep 500
FunctionEnd

Section "Agent Work Receipt core" SecMain
  SectionIn RO

  Call StopInstalledProcesses

  SetOutPath "$INSTDIR"
  File "..\apps\notch\target\release\awr-notch.exe"
  File "..\apps\notch\target\release\WebView2Loader.dll"
  File "..\apps\daemon\target\release\awr-daemon.exe"
  File "..\LICENSE"
  File "..\THIRD_PARTY_NOTICES.md"

  SetOutPath "$INSTDIR\plugins\opencode"
  File "..\plugins\opencode\awr-bridge.js"
  SetOutPath "$INSTDIR\tools"
  File "..\tools\awr-opencode.ps1"
  SetOutPath "$INSTDIR"

  ; Helper for adding, checking, or removing the OpenCode bridge plugin after
  ; install (or without the optional component below).
  FileOpen $0 "$INSTDIR\install-opencode-plugin.cmd" w
  FileWrite $0 "@echo off$\r$\n"
  FileWrite $0 "setlocal$\r$\n"
  FileWrite $0 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0tools\awr-opencode.ps1" %*$\r$\n'
  FileWrite $0 'set "RC=%ERRORLEVEL%"$\r$\n'
  FileWrite $0 'if not "%RC%"=="0" (echo.& echo OpenCode bridge plugin setup failed.)$\r$\n'
  FileWrite $0 'if "%~1"=="" pause$\r$\n'
  FileWrite $0 'exit /b %RC%$\r$\n'
  FileClose $0

  WriteUninstaller "$INSTDIR\uninstall.exe"

  ${GetSize} "$INSTDIR" "/S=0K" $R2 $R3 $R4
  WriteRegStr HKCU "${APP_REG_KEY}" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "${APP_PUBLISHER}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\${APP_EXE},0"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "EstimatedSize" $R2
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1

  CreateDirectory "$SMPROGRAMS\AgentWorkReceipt"
  CreateShortcut "$SMPROGRAMS\AgentWorkReceipt\Agent Work Receipt.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0
  CreateShortcut "$SMPROGRAMS\AgentWorkReceipt\Install OpenCode Plugin.lnk" "$INSTDIR\install-opencode-plugin.cmd"
  CreateShortcut "$SMPROGRAMS\AgentWorkReceipt\Uninstall Agent Work Receipt.lnk" "$INSTDIR\uninstall.exe"

  DetailPrint "Installed ${APP_NAME} ${APP_VERSION} to $INSTDIR"
SectionEnd

Section /o "Desktop shortcut" SecDesktop
  SetShellVarContext current
  CreateShortCut "$DESKTOP\Agent Work Receipt.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0
SectionEnd

Section /o "OpenCode bridge plugin" SecOpenCode
  ; Copies the plugin into the user's OpenCode config and records that path for
  ; the uninstaller. The helper backs up any differing existing file.
  nsExec::ExecToStack 'powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\tools\awr-opencode.ps1" install -Quiet'
  Pop $0
  Pop $1
  ${If} $0 != 0
    DetailPrint "OpenCode bridge plugin was not installed: $1"
  ${Else}
    DetailPrint "Installed OpenCode bridge plugin to $PROFILE\.config\opencode\plugins\awr-bridge.js"
  ${EndIf}
SectionEnd

Section /o "Start with Windows" SecStartup
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "AgentWorkReceipt" '"$INSTDIR\${APP_EXE}"'
  DetailPrint "Agent Work Receipt will start when you sign in."
SectionEnd

Function .onInit
  SetShellVarContext current

  ; Optional components are selected for interactive users (with the plugin
  ; only pre-ticked when an OpenCode config already exists). Unattended
  ; installs start with the core only; scripts opt in with /AWR_DESKTOP,
  ; /AWR_PLUGIN, and /AWR_STARTUP before the final /D= argument.
  ${GetParameters} $R0
  StrCpy $R2 "0"
  StrCpy $R3 "0"
  StrCpy $R4 "0"
  ClearErrors
  ${GetOptions} $R0 "/AWR_PLUGIN" $R1
  ${IfNot} ${Errors}
    StrCpy $R2 "1"
  ${EndIf}
  ClearErrors
  ${GetOptions} $R0 "/AWR_DESKTOP" $R1
  ${IfNot} ${Errors}
    StrCpy $R3 "1"
  ${EndIf}
  ClearErrors
  ${GetOptions} $R0 "/AWR_STARTUP" $R1
  ${IfNot} ${Errors}
    StrCpy $R4 "1"
  ${EndIf}

  ${IfNot} ${Silent}
    ; Interactive express flow: close the installer automatically once the
    ; installation succeeds (see .onInstSuccess for the launch).
    SetAutoClose true
    !insertmacro SelectSection ${SecDesktop}
    !insertmacro SelectSection ${SecStartup}
  ${EndIf}
  ${If} $R3 == "1"
    !insertmacro SelectSection ${SecDesktop}
  ${EndIf}
  ${If} $R4 == "1"
    !insertmacro SelectSection ${SecStartup}
  ${EndIf}
  ${If} $R2 == "1"
    !insertmacro SelectSection ${SecOpenCode}
  ${Else}
    ${IfNot} ${Silent}
      IfFileExists "$PROFILE\.config\opencode\*.*" opencode_found 0
      IfFileExists "$PROFILE\.local\share\opencode\*.*" opencode_found opencode_config_not_found
      opencode_found:
        !insertmacro SelectSection ${SecOpenCode}
      opencode_config_not_found:
    ${EndIf}
  ${EndIf}

  ; WebView2 Runtime detection is informational only: the native notch pill
  ; runs without WebView2, while the expanded receipt card needs the runtime.
  ; Never block the express install with a modal dialog for this.
  StrCpy $R0 ""
  ReadRegStr $R0 HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
  ${If} $R0 == "0.0.0.0"
    StrCpy $R0 ""
  ${EndIf}
  ${If} $R0 == ""
    ReadRegStr $R0 HKLM "SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
    ${If} $R0 == "0.0.0.0"
      StrCpy $R0 ""
    ${EndIf}
  ${EndIf}
  ${If} $R0 == ""
    ReadRegStr $R0 HKCU "Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
    ${If} $R0 == "0.0.0.0"
      StrCpy $R0 ""
    ${EndIf}
  ${EndIf}
  ${If} $R0 == ""
    DetailPrint "WebView2 Runtime not detected (detect-only): expanded receipt card needs Microsoft Edge WebView2 Evergreen Runtime; native notch pill still works."
  ${Else}
    DetailPrint "WebView2 Runtime detected (pv=$R0)."
  ${EndIf}
FunctionEnd

Function .onInstSuccess
  ; Called only after every install section completed successfully; aborted or
  ; failed installs never reach this. Silent installs (setup.ps1, winget, smoke
  ; tests) and the uninstaller must never launch the notch.
  ${IfNot} ${Silent}
    Exec '"$INSTDIR\${APP_EXE}"'
  ${EndIf}
FunctionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecMain} "Installs the Agent Work Receipt notch, local daemon, WebView2 loader, and the bundled OpenCode plugin helper."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop} "Create a shortcut to Agent Work Receipt on your Desktop."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecOpenCode} "Optional (opt-in): copies awr-bridge.js into %USERPROFILE%\.config\opencode\plugins so the notch can show session activity. Pre-ticked only when an OpenCode config or data folder is detected. Restart OpenCode afterwards; remove it any time with the Start Menu helper."
  !insertmacro MUI_DESCRIPTION_TEXT ${SecStartup} "Start the notch automatically when you sign in to Windows. Recommended so the notch is there after a reboot; untick to skip."
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  SetShellVarContext current

  Call un.StopInstalledProcesses

  Delete "$SMPROGRAMS\AgentWorkReceipt\Agent Work Receipt.lnk"
  Delete "$SMPROGRAMS\AgentWorkReceipt\Install OpenCode Plugin.lnk"
  Delete "$SMPROGRAMS\AgentWorkReceipt\Uninstall Agent Work Receipt.lnk"
  RMDir "$SMPROGRAMS\AgentWorkReceipt"
  Delete "$DESKTOP\Agent Work Receipt.lnk"
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "AgentWorkReceipt"

  DeleteRegKey HKCU "${UNINSTALL_KEY}"

  ; Remove the OpenCode plugin only when this installer (or its helper script)
  ; recorded installing it AND the file is still byte-identical to the bundled
  ; copy, so user-managed or user-modified plugins are never discarded.
  ReadRegStr $R1 HKCU "${APP_REG_KEY}" "InstalledOpenCodePlugin"
  StrCmp $R1 "$PROFILE\.config\opencode\plugins\awr-bridge.js" 0 un_plugin_done
  IfFileExists "$PROFILE\.config\opencode\plugins\awr-bridge.js" 0 un_plugin_done
  IfFileExists "$INSTDIR\plugins\opencode\awr-bridge.js" 0 un_plugin_done
    nsExec::ExecToStack '"$SYSDIR\fc.exe" /b "$INSTDIR\plugins\opencode\awr-bridge.js" "$PROFILE\.config\opencode\plugins\awr-bridge.js"'
    Pop $0
    Pop $1
    StrCmp $0 "0" 0 un_plugin_done
      Delete "$PROFILE\.config\opencode\plugins\awr-bridge.js"
      DetailPrint "Removed installed OpenCode bridge plugin copy. Restart OpenCode if it is currently running."
  un_plugin_done:
  DeleteRegKey HKCU "${APP_REG_KEY}"

  ; Persistent WebView2 profile + browser cache/cookies/history (may be locked
  ; briefly while child browser processes exit).
  StrCpy $R0 0
  un_profile_retry:
    ClearErrors
    RMDir /r "$INSTDIR\webview2-profile"
    IfFileExists "$INSTDIR\webview2-profile\*.*" 0 un_profile_done
    IntOp $R0 $R0 + 1
    IntCmp $R0 4 un_profile_done un_profile_sleep un_profile_done
  un_profile_sleep:
    Sleep 750
    Goto un_profile_retry
  un_profile_done:

  Delete "$INSTDIR\plugins\opencode\awr-bridge.js"
  RMDir "$INSTDIR\plugins\opencode"
  RMDir "$INSTDIR\plugins"
  Delete "$INSTDIR\tools\awr-opencode.ps1"
  RMDir "$INSTDIR\tools"
  Delete "$INSTDIR\install-opencode-plugin.cmd"
  Delete "$INSTDIR\awr-notch.exe"
  Delete "$INSTDIR\WebView2Loader.dll"
  Delete "$INSTDIR\awr-daemon.exe"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\THIRD_PARTY_NOTICES.md"

  ; Only remove known receipt data files when uninstalling from the default
  ; per-user location (%LOCALAPPDATA%\AgentWorkReceipt). Custom install
  ; directories may contain unrelated files with the same names.
  StrCmp $INSTDIR "" un_data_done
  StrCmp $LOCALAPPDATA "" un_data_done
  ClearErrors
  GetFullPathName $R1 "$INSTDIR"
  IfErrors un_data_done
  GetFullPathName $R2 "$LOCALAPPDATA\AgentWorkReceipt"
  IfErrors un_data_done
  StrCmp $R1 "" un_data_done
  StrCmp $R2 "" un_data_done
  StrCpy $R3 $R1 1 -1
  ${While} $R3 == "\"
    StrCpy $R1 $R1 -1
    StrCmp $R1 "" un_data_done
    StrCpy $R3 $R1 1 -1
  ${EndWhile}
  StrCpy $R3 $R2 1 -1
  ${While} $R3 == "\"
    StrCpy $R2 $R2 -1
    StrCmp $R2 "" un_data_done
    StrCpy $R3 $R2 1 -1
  ${EndWhile}
  StrCmp $R1 $R2 0 un_data_done
  Delete "$INSTDIR\journal.sqlite"
  Delete "$INSTDIR\journal.sqlite-wal"
  Delete "$INSTDIR\journal.sqlite-shm"
  Delete "$INSTDIR\opencode-spool.jsonl"
  Delete "$INSTDIR\opencode-spool.jsonl.1"
  Delete "$INSTDIR\notch-prefs.json"
  un_data_done:

  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
