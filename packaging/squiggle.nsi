; The installer: for one person, without administrator rights. Notes are in %APPDATA% and are never touched,
; neither when a newer version goes over an older one nor when Squiggle is removed.
; makensis -DVERSION=1.2.3 -DFROM=<folder with Squiggle.exe and the licences> -DOUT=<file>
Unicode true
!include MUI2.nsh
!include FileFunc.nsh
!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Squiggle"
Name "Squiggle"
OutFile "${OUT}"
RequestExecutionLevel user
InstallDir "$LOCALAPPDATA\Programs\Squiggle"
InstallDirRegKey HKCU "${KEY}" "InstallLocation"
SetCompressor /SOLID lzma
VIProductVersion "${VERSION}.0"
VIAddVersionKey ProductName "Squiggle"
VIAddVersionKey FileDescription "Squiggle setup"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey ProductVersion "${VERSION}"
VIAddVersionKey LegalCopyright ""
!define MUI_ICON "${FROM}/icon.ico"
!define MUI_UNICON "${FROM}/icon.ico"
!define MUI_ABORTWARNING
!define MUI_COMPONENTSPAGE_NODESC
!define MUI_FINISHPAGE_RUN "$INSTDIR\Squiggle.exe"
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; A program that is open cannot be written to.
!macro WAIT_UNTIL_CLOSED UN
Function ${UN}WaitUntilClosed
  again:
    IfFileExists "$INSTDIR\Squiggle.exe" 0 closed
    ClearErrors
    FileOpen $0 "$INSTDIR\Squiggle.exe" a
    IfErrors open
    FileClose $0
    Goto closed
  open:
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Squiggle is open. Please close it, then choose Retry." /SD IDCANCEL IDRETRY again
    SetErrorLevel 2
    Quit
  closed:
FunctionEnd
!macroend
!insertmacro WAIT_UNTIL_CLOSED ""
!insertmacro WAIT_UNTIL_CLOSED "un."

Section "Squiggle" Main
  SectionIn RO
  Call WaitUntilClosed
  SetOutPath "$INSTDIR"
  File "${FROM}/Squiggle.exe"
  File "${FROM}/NOTICE.txt"
  File /r "${FROM}/licenses"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Squiggle.lnk" "$INSTDIR\Squiggle.exe"
  WriteRegStr HKCU "${KEY}" "DisplayName" "Squiggle"
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\Squiggle.exe"
  WriteRegStr HKCU "${KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${KEY}" "EstimatedSize" $0
SectionEnd

Section "Shortcut on the desktop" Desktop
  CreateShortcut "$DESKTOP\Squiggle.lnk" "$INSTDIR\Squiggle.exe"
SectionEnd

; Only what the installer put there.
Section "Uninstall"
  Call un.WaitUntilClosed
  Delete "$INSTDIR\Squiggle.exe"
  Delete "$INSTDIR\NOTICE.txt"
  RMDir /r "$INSTDIR\licenses"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Squiggle.lnk"
  Delete "$DESKTOP\Squiggle.lnk"
  DeleteRegKey HKCU "${KEY}"
SectionEnd
