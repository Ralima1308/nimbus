; Nimbus's installer: per user, without admin rights, into
; %LOCALAPPDATA%\Programs\Nimbus. NSIS 3.11 (Tauri's download, zlib licence),
; called by scripts\release.ps1, or by hand from the repository:
;
;   makensis /DVERSION=<app\Cargo.toml's version> /DRELEASE=<target\release> installer\nimbus.nsi
;
; It writes <target\release>\installer\Nimbus_<version>_x64-setup.exe. It asks
; for the folder (an update offers the one installed in) and two options:
; start with Windows (on for a new install) and a desktop shortcut (off); an
; update offers both as they are. /S installs silently with those defaults, so
; an update keeps them, and does not start Nimbus; /S /RUN starts it once
; installed (Nimbus' own updater, update.rs). The uninstaller keeps the user's
; data: %APPDATA%\Nimbus (settings, note) and %LOCALAPPDATA%\Nimbus (log, the
; relay the agents' hooks run).

!ifndef VERSION | RELEASE
  !error "makensis /DVERSION=<version> /DRELEASE=<target\release> installer\nimbus.nsi"
!endif

Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma
RequestExecutionLevel user

!include MUI2.nsh
!include LogicLib.nsh
!include FileFunc.nsh
!include nsDialogs.nsh

!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Nimbus"
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
; The installer is 32-bit: sysnative gives it the 64-bit PowerShell, not the
; 32-bit one in SysWOW64.
!define POWERSHELL '"$WINDIR\sysnative\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command'

; makensis does not make the output folder itself.
!system 'if not exist "${RELEASE}\installer" mkdir "${RELEASE}\installer"'

Name "Nimbus"
OutFile "${RELEASE}\installer\Nimbus_${VERSION}_x64-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\Nimbus"
; An update offers the folder it is installed in.
InstallDirRegKey HKCU "${UNINSTALL_KEY}" "InstallLocation"

; The folder installed in before (empty for a new install), and the two
; options: 1 on, 0 off.
Var OldDir
Var WantAutostart
Var WantShortcut
Var AutostartBox
Var DesktopBox

!define MUI_ICON "..\app\nimbus.ico"
!define MUI_UNICON "..\app\nimbus.ico"
!define MUI_FINISHPAGE_RUN "$INSTDIR\nimbus.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Nimbus starten"
!insertmacro MUI_PAGE_DIRECTORY
Page custom OptionsPage OptionsLeave
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "German"

; Stops every nimbus.exe of this session and waits until it is gone: the
; island holds its files, and a running one holds the package identity.
!macro StopNimbus
  DetailPrint "Nimbus beenden"
  nsExec::ExecToLog '${POWERSHELL} "Get-Process nimbus -ErrorAction SilentlyContinue | Where-Object SessionId -eq ([Diagnostics.Process]::GetCurrentProcess().SessionId) | Stop-Process -Force -PassThru | Wait-Process -Timeout 10"'
  Pop $0
!macroend

; The program's files in a folder, and the folder if nothing else is left.
!macro RemoveFiles DIR
  Delete "${DIR}\nimbus.exe"
  Delete "${DIR}\nimbus-hook.exe"
  Delete "${DIR}\Inter-LICENSE.txt"
  Delete "${DIR}\Assets\logo*.png"
  RMDir "${DIR}\Assets"
  Delete "${DIR}\resources.pri"
  Delete "${DIR}\uninstall.exe"
  RMDir "${DIR}"
!macroend

; The options as they are: start with Windows on for a new install, else as
; the Run key has it; the desktop shortcut as it is (none for a new install).
Function .onInit
  ReadRegStr $OldDir HKCU "${UNINSTALL_KEY}" "InstallLocation"
  StrCpy $WantAutostart 1
  ${If} $OldDir != ""
    ReadRegStr $0 HKCU "${RUN_KEY}" "Nimbus"
    ${If} $0 == ""
      StrCpy $WantAutostart 0
    ${EndIf}
  ${EndIf}
  StrCpy $WantShortcut 0
  ${If} ${FileExists} "$DESKTOP\Nimbus.lnk"
    StrCpy $WantShortcut 1
  ${EndIf}
FunctionEnd

Function OptionsPage
  !insertmacro MUI_HEADER_TEXT "Optionen" "Wie Nimbus starten soll."
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateCheckbox} 0 0 100% 12u "Mit Windows starten"
  Pop $AutostartBox
  ${If} $WantAutostart == 1
    ${NSD_Check} $AutostartBox
  ${EndIf}
  ${NSD_CreateCheckbox} 0 20u 100% 12u "Verknüpfung auf dem Desktop"
  Pop $DesktopBox
  ${If} $WantShortcut == 1
    ${NSD_Check} $DesktopBox
  ${EndIf}
  nsDialogs::Show
FunctionEnd

Function OptionsLeave
  ${NSD_GetState} $AutostartBox $WantAutostart
  ${NSD_GetState} $DesktopBox $WantShortcut
FunctionEnd

; /RUN: Nimbus starts again once the update is in place (update.rs).
Function .onInstSuccess
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/RUN" $1
  ${IfNot} ${Errors}
    Exec '"$INSTDIR\nimbus.exe"'
  ${EndIf}
FunctionEnd

Section
  !insertmacro StopNimbus
  ; Moved to another folder: the old one goes (its identity goes below).
  ${If} $OldDir != ""
  ${AndIf} $OldDir != $INSTDIR
    DetailPrint "Alten Ordner entfernen: $OldDir"
    !insertmacro RemoveFiles "$OldDir"
  ${EndIf}
  SetOutPath "$INSTDIR"
  File "${RELEASE}\nimbus.exe"
  File "${RELEASE}\nimbus-hook.exe"
  ; Inter is built into nimbus.exe; its licence (SIL OFL 1.1) goes along.
  File "..\app\ui\fonts\Inter-LICENSE.txt"
  ; The sparse package names this logo; Windows reads it from the install
  ; folder, with its forms without the accent plate for the taskbar, which
  ; resources.pri lists (scripts\make-icon.ps1).
  SetOutPath "$INSTDIR\Assets"
  File "..\app\identity\external\Assets\*.png"
  SetOutPath "$INSTDIR"
  File "..\app\identity\external\resources.pri"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Nimbus.lnk" "$INSTDIR\nimbus.exe"
  ${If} $WantShortcut == 1
    CreateShortcut "$DESKTOP\Nimbus.lnk" "$INSTDIR\nimbus.exe"
  ${Else}
    Delete "$DESKTOP\Nimbus.lnk"
  ${EndIf}
  ; The same value as the settings window's "Mit Windows starten" (settings.rs).
  ${If} $WantAutostart == 1
    WriteRegStr HKCU "${RUN_KEY}" "Nimbus" '"$INSTDIR\nimbus.exe"'
  ${Else}
    DeleteRegValue HKCU "${RUN_KEY}" "Nimbus"
  ${EndIf}

  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "Nimbus"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "Nimbus"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\nimbus.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "EstimatedSize" $0

  ; The package identity over the install folder, as scripts\register-identity.ps1
  ; does it over target\release: an older registration goes first. Without the
  ; certificate CN=Nimbus trusted on this PC Windows refuses the package; Nimbus
  ; then runs without identity, and the install still succeeds.
  InitPluginsDir
  File "/oname=$PLUGINSDIR\nimbus-identity.msix" "..\app\identity\nimbus-identity.msix"
  DetailPrint "Paketidentität registrieren"
  nsExec::ExecToLog '${POWERSHELL} "Get-AppxPackage Nimbus.Windows | Remove-AppxPackage; Add-AppxPackage -Path \"$PLUGINSDIR\nimbus-identity.msix\" -ExternalLocation \"$INSTDIR\""'
  Pop $0
  ${If} $0 != 0
    DetailPrint "Paketidentität nicht registriert: Nimbus läuft ohne Identität (Zertifikat CN=Nimbus nicht vertraut?)"
  ${EndIf}
SectionEnd

Section "Uninstall"
  !insertmacro StopNimbus
  ; Only the registration over this folder: one over a development build stays.
  ; Get-AppxPackage's InstallLocation is the package's folder in WindowsApps;
  ; the folder it was registered over is the Package's EffectiveExternalPath.
  DetailPrint "Paketidentität entfernen"
  nsExec::ExecToLog '${POWERSHELL} "[void][Windows.Management.Deployment.PackageManager,Windows.Management.Deployment,ContentType=WindowsRuntime]; $$pm = New-Object Windows.Management.Deployment.PackageManager; Get-AppxPackage Nimbus.Windows | Where-Object { $$pm.FindPackageForUser([string]::Empty, $$_.PackageFullName).EffectiveExternalPath -eq \"$INSTDIR\" } | Remove-AppxPackage"'
  Pop $0
  !insertmacro RemoveFiles "$INSTDIR"
  Delete "$SMPROGRAMS\Nimbus.lnk"
  Delete "$DESKTOP\Nimbus.lnk"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegValue HKCU "${RUN_KEY}" "Nimbus"
SectionEnd
