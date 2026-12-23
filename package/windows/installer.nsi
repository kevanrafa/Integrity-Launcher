; Integrity Launcher Installer (per-user)
; Visual flow inspired by installer-preview/index.html

!include "MUI2.nsh"
!include "nsDialogs.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"

!ifndef APP_VERSION
  !define APP_VERSION "0.1.0-dev"
!endif

!ifndef UPDATE_TAG
  !define UPDATE_TAG ""
!endif

!ifndef BASELINE_TAG
  !define BASELINE_TAG ""
!endif

!ifndef SOURCE_BOOTSTRAPPER_EXE
  !define SOURCE_BOOTSTRAPPER_EXE "..\..\target\x86_64-pc-windows-msvc\release\IntegrityLauncher.exe"
!endif

!ifndef SOURCE_APP_EXE
  !define SOURCE_APP_EXE "..\..\target\x86_64-pc-windows-msvc\release\integrity_launcher.exe"
!endif

!define APP_NAME "Integrity Launcher"
!define APP_PUBLISHER "kevanrafa10"
!define BOOTSTRAPPER_EXE "Integrity Launcher.exe"
!define APP_EXE "integrity_launcher.exe"
!define APP_INSTALL_DIR "$LOCALAPPDATA\IntegrityLauncher"
!define APP_DATA_DIR "$APPDATA\IntegrityLauncher"
!define UNINSTALL_REG "Software\Microsoft\Windows\CurrentVersion\Uninstall\IntegrityLauncher"

Name "${APP_NAME}"
OutFile "Integrity-Setup.exe"
InstallDir "${APP_INSTALL_DIR}"
InstallDirRegKey HKCU "${UNINSTALL_REG}" "InstallLocation"
RequestExecutionLevel user
ShowInstDetails show
SetCompressor /SOLID lzma
Unicode True

!define MUI_ABORTWARNING
!define MUI_ICON "..\windows.ico"
!define MUI_UNICON "..\windows.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\${BOOTSTRAPPER_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Launch Integrity Launcher now"

Var CreateDesktopShortcut
Var KeepExistingData
Var DoDesktopShortcut
Var DoStartMenuShortcut
Var DoKeepExistingData
Var ImportSourceA
Var ImportSourceB
Var MergeSrcA
Var MergeSrcB

; --------------------
; Process check helper
; --------------------
!macro DEFINE_ENSURE_APP_CLOSED un
Function ${un}EnsureAppClosed
  retry_check:
  nsExec::ExecToStack '"$SYSDIR\cmd.exe" /C "tasklist /FO CSV /NH /FI "IMAGENAME eq ${APP_EXE}" 2>nul | findstr /I /C:"${APP_EXE}" >nul"'
  Pop $0
  Pop $1
  ${If} $0 == 0
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "${APP_NAME} is currently running.$\r$\n$\r$\nPlease close ${APP_NAME} and click Retry to continue, or Cancel to abort." /SD IDCANCEL IDRETRY retry_check
    Abort
  ${EndIf}

  nsExec::ExecToStack '"$SYSDIR\cmd.exe" /C "tasklist /FO CSV /NH /FI "IMAGENAME eq ${BOOTSTRAPPER_EXE}" 2>nul | findstr /I /C:"${BOOTSTRAPPER_EXE}" >nul"'
  Pop $0
  Pop $1
  ${If} $0 == 0
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "${APP_NAME} updater is currently running.$\r$\n$\r$\nPlease wait for it to finish and click Retry to continue, or Cancel to abort." /SD IDCANCEL IDRETRY retry_check
    Abort
  ${EndIf}
FunctionEnd
!macroend

!insertmacro DEFINE_ENSURE_APP_CLOSED ""
!insertmacro DEFINE_ENSURE_APP_CLOSED "un."

; --------------------
; Boot check page (visual)
; --------------------
Function BootCheckPage
  !insertmacro MUI_HEADER_TEXT "Boot check" "Checking Integrity setup before install..."
  nsDialogs::Create 1018
  Pop $0
  ${If} $0 == error
    Abort
  ${EndIf}

  ${NSD_CreateLabel} 0 0 100% 24u "integrity-setup --boot-check --secure"
  Pop $0

  ${NSD_CreateLabel} 0 28u 100% 90u "> initializing integrity setup...$\r$\n> trying to connect to KrissReison Core System...$\r$\n> package version: ${APP_VERSION}$\r$\n> launcher will check GitHub (kevanrafa/Integrity-Launcher) for updates on startup.$\r$\n> status: ready to install."
  Pop $0

  nsDialogs::Show
FunctionEnd

Function BootCheckPageLeave
FunctionEnd

; --------------------
; Options page
; --------------------
Function OptionsPage
  !insertmacro MUI_HEADER_TEXT "Setup options" "Choose install options."
  nsDialogs::Create 1018
  Pop $0
  ${If} $0 == error
    Abort
  ${EndIf}

  ${NSD_CreateCheckbox} 0 0 100% 12u "Create Start Menu shortcut"
  Pop $0
  ${If} $DoStartMenuShortcut == ${BST_CHECKED}
    ${NSD_Check} $0
  ${EndIf}
  ${NSD_OnClick} $0 OnStartMenuToggle

  ${NSD_CreateCheckbox} 0 20u 100% 12u "Create Desktop shortcut"
  Pop $CreateDesktopShortcut
  ${If} $DoDesktopShortcut == ${BST_CHECKED}
    ${NSD_Check} $CreateDesktopShortcut
  ${EndIf}
  ${NSD_OnClick} $CreateDesktopShortcut OnDesktopToggle

  ${NSD_CreateCheckbox} 0 40u 100% 12u "Keep existing instances && data (recommended)"
  Pop $KeepExistingData
  ${If} $DoKeepExistingData == ${BST_CHECKED}
    ${NSD_Check} $KeepExistingData
  ${EndIf}
  ${NSD_OnClick} $KeepExistingData OnKeepDataToggle

  ${NSD_CreateLabel} 0 64u 100% 56u "Install location:$\r$\n$INSTDIR$\r$\n$\r$\nIntegrity Launcher data is stored separately in:$\r$\n${APP_DATA_DIR}$\r$\n(existing data is not removed by this installer)"
  Pop $0

  nsDialogs::Show
FunctionEnd

Function OnStartMenuToggle
  Pop $0
  ${NSD_GetState} $0 $DoStartMenuShortcut
FunctionEnd

Function OnDesktopToggle
  Pop $0
  ${NSD_GetState} $0 $DoDesktopShortcut
FunctionEnd

Function OnKeepDataToggle
  Pop $0
  ${NSD_GetState} $0 $DoKeepExistingData
FunctionEnd

Function OptionsPageLeave
FunctionEnd

; --------------------
; Pages
; --------------------
!insertmacro MUI_PAGE_WELCOME
Page custom BootCheckPage BootCheckPageLeave
Page custom OptionsPage OptionsPageLeave
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

Function .onInit
  StrCpy $DoStartMenuShortcut ${BST_CHECKED}
  StrCpy $DoDesktopShortcut ${BST_CHECKED}
  StrCpy $DoKeepExistingData ${BST_CHECKED}
FunctionEnd

; --------------------
; Install
; --------------------
Section "Integrity Launcher" SEC_MAIN
  SectionIn RO

  Call EnsureAppClosed

  SetOutPath "$INSTDIR"
  File "/oname=${BOOTSTRAPPER_EXE}" "${SOURCE_BOOTSTRAPPER_EXE}"

  SetOutPath "$INSTDIR\app"
  File "/oname=${APP_EXE}" "${SOURCE_APP_EXE}"

  ; Seed updater state so first launch does not re-download the same release
  ; or downgrade a newer CI branch build to an older GitHub release.
  ${If} "${UPDATE_TAG}" != ""
    ClearErrors
    FileOpen $1 "$INSTDIR\app\update-state.json" w
    ${IfNot} ${Errors}
      ${If} "${BASELINE_TAG}" != ""
        FileWrite $1 '{$\r$\n  "tag": "${UPDATE_TAG}",$\r$\n  "skip_tag": "${BASELINE_TAG}"$\r$\n}$\r$\n'
      ${Else}
        FileWrite $1 '{$\r$\n  "tag": "${UPDATE_TAG}"$\r$\n}$\r$\n'
      ${EndIf}
      FileClose $1
    ${EndIf}
  ${EndIf}

  ; Keep existing instances/data: scan Downloads/Desktop for IntegrityLauncher folders.
  ${If} $DoKeepExistingData == ${BST_CHECKED}
    StrCpy $ImportSourceA ""
    StrCpy $ImportSourceB ""
    StrCpy $MergeSrcA ""
    StrCpy $MergeSrcB ""

    ${If} ${FileExists} "$PROFILE\Downloads\IntegrityLauncher\*.*"
      StrCpy $ImportSourceA "$PROFILE\Downloads\IntegrityLauncher"
    ${EndIf}
    ${If} ${FileExists} "$DESKTOP\IntegrityLauncher\*.*"
      StrCpy $ImportSourceB "$DESKTOP\IntegrityLauncher"
    ${EndIf}

    ${If} $ImportSourceA != ""
    ${AndIf} $ImportSourceB != ""
      MessageBox MB_YESNOCANCEL|MB_ICONQUESTION "Found IntegrityLauncher folders in both Downloads and Desktop.$\r$\n$\r$\nYes = Merge both (newest file wins)$\r$\nNo = Use Desktop only$\r$\nCancel = Use Downloads only" /SD IDYES IDYES choose_both IDNO choose_desktop
        StrCpy $MergeSrcA "$ImportSourceA"
        Goto run_import
      choose_desktop:
        StrCpy $MergeSrcA "$ImportSourceB"
        Goto run_import
      choose_both:
        StrCpy $MergeSrcA "$ImportSourceA"
        StrCpy $MergeSrcB "$ImportSourceB"
        Goto run_import
    ${ElseIf} $ImportSourceA != ""
      StrCpy $MergeSrcA "$ImportSourceA"
      Goto run_import
    ${ElseIf} $ImportSourceB != ""
      StrCpy $MergeSrcA "$ImportSourceB"
      Goto run_import
    ${Else}
      ${If} ${FileExists} "${APP_DATA_DIR}\*.*"
        DetailPrint "Keeping existing data in ${APP_DATA_DIR}."
      ${Else}
        MessageBox MB_OK|MB_ICONINFORMATION "No existing IntegrityLauncher folder was found in Downloads or Desktop.$\r$\n$\r$\nSetup will continue without importing old data." /SD IDOK
      ${EndIf}
      Goto import_done
    ${EndIf}

    run_import:
    ${If} $MergeSrcB != ""
      DetailPrint "Merging existing data from Downloads and Desktop (newest file wins)..."
    ${Else}
      DetailPrint "Importing existing data from $MergeSrcA..."
    ${EndIf}

    StrCpy $0 "$TEMP\il_merge.ps1"
    ClearErrors
    FileOpen $1 $0 w
    ${If} ${Errors}
      MessageBox MB_OK|MB_ICONEXCLAMATION "Failed to prepare data import script.$\r$\nSource folders were NOT modified." /SD IDOK
      Goto import_done
    ${EndIf}
    FileWrite $1 "param([Parameter(Mandatory=$$true)][string]$$Dst, [string]$$SrcA = '', [string]$$SrcB = '')$\r$\n"
    FileWrite $1 "$$ErrorActionPreference = 'Stop'$\r$\n"
    FileWrite $1 "try {$\r$\n"
    FileWrite $1 "  New-Item -ItemType Directory -Force -Path $$Dst | Out-Null$\r$\n"
    FileWrite $1 "  $$dstRoot = (Get-Item -LiteralPath $$Dst -Force).FullName.TrimEnd('\','/')$\r$\n"
    FileWrite $1 "  $$sources = @($$SrcA, $$SrcB) | Where-Object { -not [string]::IsNullOrWhiteSpace($$_) }$\r$\n"
    FileWrite $1 "  foreach ($$src in $$sources) {$\r$\n"
    FileWrite $1 "    if (-not (Test-Path -LiteralPath $$src -PathType Container)) { continue }$\r$\n"
    FileWrite $1 "    $$srcRoot = (Get-Item -LiteralPath $$src -Force).FullName.TrimEnd('\','/')$\r$\n"
    FileWrite $1 "    if ($$srcRoot.Equals($$dstRoot, [System.StringComparison]::OrdinalIgnoreCase)) { continue }$\r$\n"
    FileWrite $1 "    Get-ChildItem -LiteralPath $$srcRoot -Recurse -File -Force | ForEach-Object {$\r$\n"
    FileWrite $1 "      $$rel = $$_.FullName.Substring($$srcRoot.Length).TrimStart('\','/')$\r$\n"
    FileWrite $1 "      $$target = Join-Path $$dstRoot $$rel$\r$\n"
    FileWrite $1 "      $$td = Split-Path -Path $$target -Parent$\r$\n"
    FileWrite $1 "      if (-not (Test-Path -LiteralPath $$td)) { New-Item -ItemType Directory -Force -Path $$td | Out-Null }$\r$\n"
    FileWrite $1 "      if (Test-Path -LiteralPath $$target -PathType Leaf) {$\r$\n"
    FileWrite $1 "        if ($$_.LastWriteTimeUtc -gt (Get-Item -LiteralPath $$target -Force).LastWriteTimeUtc) { Copy-Item -LiteralPath $$_.FullName -Destination $$target -Force }$\r$\n"
    FileWrite $1 "      } else {$\r$\n"
    FileWrite $1 "        Copy-Item -LiteralPath $$_.FullName -Destination $$target -Force$\r$\n"
    FileWrite $1 "      }$\r$\n"
    FileWrite $1 "    }$\r$\n"
    FileWrite $1 "  }$\r$\n"
    FileWrite $1 "  exit 0$\r$\n"
    FileWrite $1 "} catch {$\r$\n"
    FileWrite $1 "  Write-Output $$_.Exception.Message$\r$\n"
    FileWrite $1 "  exit 1$\r$\n"
    FileWrite $1 "}$\r$\n"
    FileClose $1

    ${If} $MergeSrcB != ""
      nsExec::ExecToStack '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$TEMP\il_merge.ps1" -Dst "${APP_DATA_DIR}" -SrcA "$MergeSrcA" -SrcB "$MergeSrcB"'
    ${Else}
      nsExec::ExecToStack '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$TEMP\il_merge.ps1" -Dst "${APP_DATA_DIR}" -SrcA "$MergeSrcA"'
    ${EndIf}
    Pop $0
    Pop $1
    Delete "$TEMP\il_merge.ps1"

    ${If} $0 != 0
      DetailPrint "Data import failed (exit code $0): $1"
      MessageBox MB_OK|MB_ICONEXCLAMATION "Failed to import existing data into:$\r$\n${APP_DATA_DIR}$\r$\n$\r$\nDetails: $1$\r$\n$\r$\nYour source folders were NOT deleted." /SD IDOK
      Goto import_done
    ${EndIf}

    ${If} $MergeSrcB != ""
      MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Merged existing data into:$\r$\n${APP_DATA_DIR}$\r$\n$\r$\nDelete the source folders from Downloads and Desktop?" /SD IDNO IDNO import_done
        RMDir /r "$MergeSrcA"
        RMDir /r "$MergeSrcB"
    ${Else}
      MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Imported existing data into:$\r$\n${APP_DATA_DIR}$\r$\n$\r$\nDelete the source folder?$\r$\n$MergeSrcA" /SD IDNO IDNO import_done
        RMDir /r "$MergeSrcA"
    ${EndIf}

    import_done:
  ${EndIf}

  ; Reset working directory so shortcuts and Finish page run with $INSTDIR as cwd.
  SetOutPath "$INSTDIR"

  ${If} $DoStartMenuShortcut == ${BST_CHECKED}
    CreateDirectory "$SMPROGRAMS\${APP_NAME}"
    CreateShortcut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${BOOTSTRAPPER_EXE}"
    CreateShortcut "$SMPROGRAMS\${APP_NAME}\Uninstall.lnk" "$INSTDIR\Uninstall.exe"
  ${EndIf}

  ${If} $DoDesktopShortcut == ${BST_CHECKED}
    CreateShortcut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${BOOTSTRAPPER_EXE}"
  ${EndIf}

  WriteUninstaller "$INSTDIR\Uninstall.exe"

  WriteRegStr HKCU "${UNINSTALL_REG}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINSTALL_REG}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "${UNINSTALL_REG}" "Publisher" "${APP_PUBLISHER}"
  WriteRegStr HKCU "${UNINSTALL_REG}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_REG}" "DisplayIcon" "$INSTDIR\${BOOTSTRAPPER_EXE},0"
  WriteRegStr HKCU "${UNINSTALL_REG}" "UninstallString" "$\"$INSTDIR\Uninstall.exe$\""
  WriteRegStr HKCU "${UNINSTALL_REG}" "QuietUninstallString" "$\"$INSTDIR\Uninstall.exe$\" /S"
  WriteRegDWORD HKCU "${UNINSTALL_REG}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_REG}" "NoRepair" 1

  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINSTALL_REG}" "EstimatedSize" "$0"
SectionEnd

; --------------------
; Uninstall
; --------------------
Section "Uninstall"
  Call un.EnsureAppClosed

  Delete "$INSTDIR\${BOOTSTRAPPER_EXE}"
  Delete "$INSTDIR\app\${APP_EXE}"
  Delete "$INSTDIR\app\${APP_EXE}.download"
  Delete "$INSTDIR\app\${APP_EXE}.old"
  Delete "$INSTDIR\app\update-state.json"
  Delete "$INSTDIR\app\update-state.json.tmp"
  Delete "$INSTDIR\app\update.lock"
  RMDir "$INSTDIR\app"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"

  Delete "$DESKTOP\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\Uninstall.lnk"
  RMDir "$SMPROGRAMS\${APP_NAME}"

  DeleteRegKey HKCU "${UNINSTALL_REG}"

  ; Data in ${APP_DATA_DIR} is intentionally kept (instances/config).
SectionEnd
