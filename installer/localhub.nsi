; LocalHub installer. Installs for the current user only, so it never asks for an administrator.
;   makensis -DEXE=path\to\localhub.exe -DOUT=LocalHub-Setup.exe -DVERSION=1.1.0.5 installer\localhub.nsi
; Unattended: LocalHub-Setup.exe /S /REPOS=D:\Code /D=C:\Apps\LocalHub
Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma
RequestExecutionLevel user

!include MUI2.nsh
!include FileFunc.nsh
!include LogicLib.nsh
!include x64.nsh

!ifndef VERSION
  !define VERSION 0.0.0.0
!endif
!define UNINST "Software\Microsoft\Windows\CurrentVersion\Uninstall\LocalHub"

Name "LocalHub"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\LocalHub"
InstallDirRegKey HKCU "Software\LocalHub" "InstallDir"
BrandingText "LocalHub"
VIProductVersion "${VERSION}"
VIAddVersionKey ProductName "LocalHub"
VIAddVersionKey FileDescription "LocalHub Setup"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey LegalCopyright "MIT License"

Var ReposDir

!define MUI_ICON "..\assets\localhub.ico"
!define MUI_UNICON "..\assets\localhub.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "side.bmp"
!define MUI_ABORTWARNING

!define MUI_PAGE_HEADER_TEXT "Repositories folder"
!define MUI_PAGE_HEADER_SUBTEXT "Choose where LocalHub stores your repositories."
!define MUI_DIRECTORYPAGE_TEXT_TOP "New repositories are created in this folder. You can change it later in Settings.$\r$\n$\r$\nRepositories you already have can stay where they are and be added from inside LocalHub."
!define MUI_DIRECTORYPAGE_TEXT_DESTINATION "Store repositories in"
!define MUI_DIRECTORYPAGE_VARIABLE $ReposDir
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE CheckRepos
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\LocalHub.exe"
!define MUI_FINISHPAGE_SHOWREADME ""
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Create a desktop shortcut"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION DesktopShortcut
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "LocalHub needs a 64-bit version of Windows." /SD IDOK
    Abort
  ${EndIf}
  ReadRegStr $ReposDir HKCU "Software\LocalHub" "ReposDir"
  ${If} $ReposDir == ""
    StrCpy $ReposDir "$DOCUMENTS\LocalHub"
  ${EndIf}
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/REPOS=" $1
  ${IfNot} ${Errors}
    StrCpy $ReposDir $1
  ${EndIf}
FunctionEnd

Function CheckRepos
  ClearErrors
  CreateDirectory "$ReposDir"
  ${If} ${Errors}
    MessageBox MB_ICONEXCLAMATION "Windows can't create that folder. Please choose another."
    Abort
  ${EndIf}
FunctionEnd

Function DesktopShortcut
  CreateShortcut "$DESKTOP\LocalHub.lnk" "$INSTDIR\LocalHub.exe"
FunctionEnd

Section
  SetOutPath "$INSTDIR"
  ; A running copy can't be overwritten, but it can be renamed. It cleans this up on its next start.
  Delete "$INSTDIR\LocalHub.old"
  Delete "$INSTDIR\LocalHub.update"
  ${If} ${FileExists} "$INSTDIR\LocalHub.exe"
    Rename "$INSTDIR\LocalHub.exe" "$INSTDIR\LocalHub.old"
  ${EndIf}
  File "/oname=LocalHub.exe" "${EXE}"
  Delete "$INSTDIR\LocalHub.old"

  ; Before the program first runs: this is how it knows it was installed.
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  StrCpy $1 $ReposDir 1 -1
  ${If} $1 == "\"
    StrCpy $ReposDir "$ReposDir\" ; a trailing backslash would escape the closing quote
  ${EndIf}
  ExecWait '"$INSTDIR\LocalHub.exe" --set-repos-dir "$ReposDir"' $0
  ${If} $0 != 0
    MessageBox MB_ICONEXCLAMATION "The repositories folder couldn't be saved. You can set it in LocalHub under Settings." /SD IDOK
    SetErrorLevel 3
  ${EndIf}

  CreateShortcut "$SMPROGRAMS\LocalHub.lnk" "$INSTDIR\LocalHub.exe"
  WriteRegStr HKCU "Software\LocalHub" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNINST}" "DisplayName" "LocalHub"
  WriteRegStr HKCU "${UNINST}" "DisplayIcon" "$INSTDIR\LocalHub.exe"
  WriteRegStr HKCU "${UNINST}" "Publisher" "LocalHub"
  WriteRegStr HKCU "${UNINST}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNINST}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINST}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINST}" "EstimatedSize" $0
SectionEnd

; Only ever removes files the installer or the app's updater put there. Repositories, issues and
; settings stay.
Section Uninstall
  ; Removes the right-click menu and saved sign-ins. Answers 2 if LocalHub is open.
  ExecWait '"$INSTDIR\LocalHub.exe" --uninstall' $0
  ${If} $0 == 2
    MessageBox MB_ICONEXCLAMATION "LocalHub is still running. Close it, then uninstall again." /SD IDOK
    SetErrorLevel 2
    Quit
  ${EndIf}
  ClearErrors
  Delete "$INSTDIR\LocalHub.exe"
  ${If} ${Errors}
    MessageBox MB_ICONEXCLAMATION "LocalHub is still running. Close it, then uninstall again." /SD IDOK
    SetErrorLevel 2
    Quit
  ${EndIf}
  Delete "$INSTDIR\LocalHub.old"
  Delete "$INSTDIR\LocalHub.update"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\LocalHub.lnk"
  Delete "$DESKTOP\LocalHub.lnk"
  Delete "$LOCALAPPDATA\LocalHub\runtime\WebView2Loader.dll"
  RMDir "$LOCALAPPDATA\LocalHub\runtime"
  RMDir "$LOCALAPPDATA\LocalHub"
  DeleteRegKey HKCU "${UNINST}"
  DeleteRegValue HKCU "Software\LocalHub" "InstallDir"
  DetailPrint "Your repositories, issues and settings were kept."
SectionEnd
