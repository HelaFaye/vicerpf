; packaging/vicerpf.nsi: makensis -DVERSION=<version> -DBIN=<vicerpf.exe> packaging\vicerpf.nsi
; Installs vicerpf for the current user (no admin): %LOCALAPPDATA%\Programs\vicerpf, on the user's PATH, in
; Apps & features; the uninstaller takes all of it back out.
Unicode true
Name "vicerpf ${VERSION}"
OutFile "vicerpf-${VERSION}-windows-x64-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\vicerpf"
RequestExecutionLevel user
; the setup and its uninstaller carry vicerpf's icon (assets/src/icon.py makes it; paths are from this folder)
Icon "..\assets\icon.ico"
UninstallIcon "..\assets\icon.ico"
!include "WinMessages.nsh"
!include "LogicLib.nsh"
!include "StrFunc.nsh"
${StrStr}
${UnStrRep}
Page directory
Page instfiles
UninstPage uninstConfirm
UninstPage instfiles
!define UNINST "Software\Microsoft\Windows\CurrentVersion\Uninstall\vicerpf"

Section
  SetOutPath "$INSTDIR"
  File "/oname=vicerpf.exe" "${BIN}"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  WriteRegStr HKCU "${UNINST}" "DisplayName" "vicerpf"
  WriteRegStr HKCU "${UNINST}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST}" "Publisher" "vicerpf"
  WriteRegStr HKCU "${UNINST}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINST}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINST}" "NoModify" 1
  ; on the user's PATH, once
  ReadRegStr $0 HKCU "Environment" "Path"
  ${StrStr} $1 "$0" "$INSTDIR"
  ${If} $1 == ""
    ${If} $0 == ""
      StrCpy $0 "$INSTDIR"
    ${Else}
      StrCpy $0 "$0;$INSTDIR"
    ${EndIf}
    WriteRegExpandStr HKCU "Environment" "Path" "$0"
  ${EndIf}
  SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=500
SectionEnd

Section "Uninstall"
  Delete "$INSTDIR\vicerpf.exe"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${UNINST}"
  ReadRegStr $0 HKCU "Environment" "Path"
  ${UnStrRep} $0 "$0" ";$INSTDIR" ""
  ${UnStrRep} $0 "$0" "$INSTDIR;" ""
  ${UnStrRep} $0 "$0" "$INSTDIR" ""
  WriteRegExpandStr HKCU "Environment" "Path" "$0"
  SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=500
SectionEnd
