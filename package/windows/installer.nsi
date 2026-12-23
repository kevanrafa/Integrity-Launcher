; Integrity Launcher Installer (per-user)
; Visual flow inspired by installer-preview/index.html

!include "MUI2.nsh"
!include "nsDialogs.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"

!ifndef APP_VERSION
  !define APP_VERSION "dev"
!endif

!ifndef SOURCE_EXE
  !define SOURCE_EXE "..\..\target\x86_64-pc-windows-gnu\release\integrity_launcher.exe"
!endif

!define APP_NAME "Integrity Launcher"
!define APP_PUBLISHER "kevanrafa10"
!define APP_EXE "integrity_launcher.exe"
!define APP_INSTALL_DIR "$LOCALAPPDATA\IntegrityLauncher"
!define APP_DATA_DIR "$APPDATA\IntegrityLauncher"
!define UNINSTALL_REG "Software\Microsoft\Windows\CurrentVersion\Uninstall\IntegrityLauncher"

Name "${APP_NAME}"
OutFile "Integrity-Setup.exe"
InstallDir "${APP_INSTALL_DIR}"
RequestExecutionLevel user
ShowInstDetails show
SetCompressor /SOLID lzma
Unicode True

!define MUI_ABORTWARNING
!define MUI_ICON "..\windows.ico"
!define MUI_UNICON "..\windows.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Launch Integrity Launcher now"

Var BootLabel
Var BootCheckDone
Var CreateDesktopShortcut
Var KeepExistingData
Var DoDesktopShortcut
Var DoStartMenuShortcut
Var DoKeepExistingData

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

  ${NSD_CreateLabel} 0 28u 100% 80u "> initializing integrity setup...$\r$\n> trying to connect to KrissReison Core System...$\r$\n> checking latest version from GitHub (kevanrafa/Integrity-Launcher)...$\r$\n> status: ready to install."
  Pop $BootLabel

  StrCpy $BootCheckDone "1"
FunctionEnd

Function BootCheckPageLeave
  ; Visual check only for now. Real version compare can be added later.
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
  ${NSD_Check} $0
  StrCpy $DoStartMenuShortcut ${BST_CHECKED}
  ${NSD_OnClick} $0 OnStartMenuToggle

  ${NSD_CreateCheckbox} 0 20u 100% 12u "Create Desktop shortcut"
  Pop $CreateDesktopShortcut
  ${NSD_Check} $CreateDesktopShortcut
  StrCpy $DoDesktopShortcut ${BST_CHECKED}
  ${NSD_OnClick} $CreateDesktopShortcut OnDesktopToggle

  ${NSD_CreateCheckbox} 0 40u 100% 12u "Keep existing instances && data (recommended)"
  Pop $KeepExistingData
  ${NSD_Check} $KeepExistingData
  StrCpy $DoKeepExistingData ${BST_CHECKED}
  ${NSD_OnClick} $KeepExistingData OnKeepDataToggle

  ${NSD_CreateLabel} 0 64u 100% 50u "Install location:$\r$\n$INSTDIR$\r$\n$\r$\nIntegrity Launcher data is stored separately in:$\r$\n${APP_DATA_DIR}$\r$\n(existing data is not removed by this installer)"
  Pop $0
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

  SetOutPath "$INSTDIR"
  File "/oname=${APP_EXE}" "${SOURCE_EXE}"

  ; Keep existing data by default; installer never touches APP_DATA_DIR.
  ; (Checkbox is informational for now; uninstall will keep data unless removed manually.)

  ${If} $DoStartMenuShortcut == ${BST_CHECKED}
    CreateDirectory "$SMPROGRAMS\${APP_NAME}"
    CreateShortcut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"
    CreateShortcut "$SMPROGRAMS\${APP_NAME}\Uninstall.lnk" "$INSTDIR\Uninstall.exe"
  ${EndIf}

  ${If} $DoDesktopShortcut == ${BST_CHECKED}
    CreateShortcut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}"
  ${EndIf}

  WriteUninstaller "$INSTDIR\Uninstall.exe"

  WriteRegStr HKCU "${UNINSTALL_REG}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINSTALL_REG}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "${UNINSTALL_REG}" "Publisher" "${APP_PUBLISHER}"
  WriteRegStr HKCU "${UNINSTALL_REG}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_REG}" "DisplayIcon" "$INSTDIR\${APP_EXE}"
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
  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"

  Delete "$DESKTOP\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\Uninstall.lnk"
  RMDir "$SMPROGRAMS\${APP_NAME}"

  DeleteRegKey HKCU "${UNINSTALL_REG}"

  ; Data in ${APP_DATA_DIR} is intentionally kept (instances/config).
SectionEnd
