; ZeroVC GPUI Windows Installer (NSIS)
; Compatible with Tauri v1.x silent auto-updater (/S) and GPUI native updater.
; Replaces any previous Tauri installation in $LOCALAPPDATA\ZeroVC while preserving
; user data and Windows Credential Manager (Keyring) session.

Unicode true
!include "MUI2.nsh"
!include "FileFunc.nsh"

!ifndef VERSION
  !define VERSION "2.0.0"
!endif
!ifndef BINARY_PATH
  !define BINARY_PATH "..\..\..\desktop\target\release\zerovc.exe"
!endif
!ifndef ICONS_DIR
  !define ICONS_DIR "..\..\..\client\src-tauri\icons"
!endif
!ifndef OUT_FILE
  !define OUT_FILE "ZeroVC-Setup.exe"
!endif

!define APP_NAME "ZeroVC"
!define APP_EXE "zerovc.exe"
!define UNINSTALL_REG_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\ZeroVC"

Name "${APP_NAME} ${VERSION}"
OutFile "${OUT_FILE}"
InstallDir "$LOCALAPPDATA\${APP_NAME}"
InstallDirRegKey HKCU "${UNINSTALL_REG_KEY}" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma

; MUI2 settings
!define MUI_ICON "${ICONS_DIR}\icon.ico"
!define MUI_UNICON "${ICONS_DIR}\icon.ico"
!define MUI_HEADERIMAGE
!define MUI_HEADERIMAGE_BITMAP "${ICONS_DIR}\nsis-header.bmp"
!define MUI_WELCOMEFINISHPAGE_BITMAP "${ICONS_DIR}\nsis-sidebar.bmp"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Iniciar ${APP_NAME}"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "PortugueseBR"
!insertmacro MUI_LANGUAGE "English"

Var ShouldRelaunch

Function .onInit
  StrCpy $ShouldRelaunch "0"
  IfSilent 0 +2
    StrCpy $ShouldRelaunch "1"

  ${GetParameters} $R0

  ; Support Tauri v2 updater flags (/P passive, /UPDATE, /R restart)
  ClearErrors
  ${GetOptions} $R0 "/P" $R1
  IfErrors +3
    SetSilent silent
    StrCpy $ShouldRelaunch "1"

  ClearErrors
  ${GetOptions} $R0 "/UPDATE" $R1
  IfErrors +3
    SetSilent silent
    StrCpy $ShouldRelaunch "1"

  ClearErrors
  ${GetOptions} $R0 "/R" $R1
  IfErrors +2
    StrCpy $ShouldRelaunch "1"
FunctionEnd

Function CloseRunningApp
  ; Wait briefly for Tauri's exit(0) to settle, then terminate any remaining ZeroVC processes
  ; without /T so this installer is never killed if spawned as a child of ZeroVC.exe.
  Sleep 400
  nsExec::ExecToLog 'taskkill /F /IM zerovc.exe'
  Pop $0
  nsExec::ExecToLog 'taskkill /F /IM ZeroVC.exe'
  Pop $0
  Sleep 600
FunctionEnd

Section "Install"
  SetOutPath "$INSTDIR"

  Call CloseRunningApp

  ; Clean up previous Tauri installation files without touching user data or Keyring credentials.
  Delete "$INSTDIR\ZeroVC.exe"
  Delete "$INSTDIR\zerovc.exe"
  Delete "$INSTDIR\WebView2Loader.dll"
  Delete "$INSTDIR\*.dll"
  Delete "$INSTDIR\uninstall.exe"
  RMDir /r "$INSTDIR\resources"

  ; Remove legacy Tauri WebView2 browser cache to reclaim disk space while keeping SQLite/settings.
  RMDir /r "$LOCALAPPDATA\xyz.safiroko.zerovc\EBWebView"

  ; Remove legacy Tauri uninstall registry entry if stored under identifier
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\xyz.safiroko.zerovc"

  ; Install native GPUI executable and icon
  File "/oname=${APP_EXE}" "${BINARY_PATH}"
  File "/oname=icon.ico" "${ICONS_DIR}\icon.ico"

  ; Create uninstaller
  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; Start Menu & Desktop shortcuts
  CreateDirectory "$SMPROGRAMS\${APP_NAME}"
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\icon.ico" 0
  CreateShortCut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\icon.ico" 0

  ; Register zerovc:// deep-link protocol
  WriteRegStr HKCU "Software\Classes\zerovc" "" "URL:ZeroVC Protocol"
  WriteRegStr HKCU "Software\Classes\zerovc" "URL Protocol" ""
  WriteRegStr HKCU "Software\Classes\zerovc\DefaultIcon" "" "$INSTDIR\icon.ico,0"
  WriteRegStr HKCU "Software\Classes\zerovc\shell\open\command" "" '"$INSTDIR\${APP_EXE}" "%1"'

  ; Register Add/Remove Programs metadata
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegStr HKCU "${UNINSTALL_REG_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINSTALL_REG_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_REG_KEY}" "Publisher" "ZeroVC"
  WriteRegStr HKCU "${UNINSTALL_REG_KEY}" "DisplayIcon" "$INSTDIR\icon.ico"
  WriteRegStr HKCU "${UNINSTALL_REG_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_REG_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_REG_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL_REG_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_REG_KEY}" "NoRepair" 1
  WriteRegDWORD HKCU "${UNINSTALL_REG_KEY}" "EstimatedSize" "$0"

  ; Auto-launch after silent/passive auto-update (/S from GPUI updater or /P /UPDATE /R from Tauri)
  StrCmp $ShouldRelaunch "1" 0 +2
    Exec '"$INSTDIR\${APP_EXE}"'
SectionEnd

Section "Uninstall"
  nsExec::ExecToLog 'taskkill /F /IM zerovc.exe /T'
  Pop $0
  nsExec::ExecToLog 'taskkill /F /IM ZeroVC.exe /T'
  Pop $0
  Sleep 500

  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\icon.ico"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  Delete "$DESKTOP\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
  RMDir "$SMPROGRAMS\${APP_NAME}"

  DeleteRegKey HKCU "Software\Classes\zerovc"
  DeleteRegKey HKCU "${UNINSTALL_REG_KEY}"
SectionEnd
