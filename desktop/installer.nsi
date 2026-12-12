; Per-user installer for Bridgely (no admin rights). Built by build-desktop.ps1 -Release.
Unicode true
Target amd64-unicode
RequestExecutionLevel user
SetCompressor /SOLID lzma
!include "MUI2.nsh"

Name "Bridgely"
OutFile "..\target\release\Bridgely-${VERSION}-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\Bridgely"
!define UNINST "Software\Microsoft\Windows\CurrentVersion\Uninstall\Bridgely"
!define MUI_ICON "icons\icon.ico"
!define MUI_UNICON "icons\icon.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\Bridgely.exe"

!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Indonesian"

Section
  ; a running copy would keep the exe locked
  nsExec::Exec 'taskkill /IM Bridgely.exe /F'
  SetOutPath "$INSTDIR"
  File "..\target\release\Bridgely.exe"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Bridgely.lnk" "$INSTDIR\Bridgely.exe"
  WriteRegStr HKCU "${UNINST}" "DisplayName" "Bridgely"
  WriteRegStr HKCU "${UNINST}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST}" "DisplayIcon" "$INSTDIR\Bridgely.exe"
  WriteRegStr HKCU "${UNINST}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${UNINST}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  nsExec::Exec 'taskkill /IM Bridgely.exe /F'
  ; the "start with Windows" entry the app may have written
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Bridgely"
  Delete "$SMPROGRAMS\Bridgely.lnk"
  Delete "$INSTDIR\Bridgely.exe"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${UNINST}"
SectionEnd
