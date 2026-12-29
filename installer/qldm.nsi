; Per-user installer, built by package.ps1.
;   VERSION  application version
;   FROM     source folder
;   TO       output file
;
; Silent installation:    setup.exe /S [/UPDATE] [/D=C:\Folder]
; Silent uninstallation:  Uninstall.exe /S [/PURGE]

Unicode true
!define NAME "QLDM"
!define FULL_NAME "QaisLaib Download Manager"
!define APP_ID "QLDM.Desktop"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\${NAME}"
!define RUN "Software\Microsoft\Windows\CurrentVersion\Run"
!define RUN_APPROVED "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"

Name "${FULL_NAME}"
OutFile "${TO}"
RequestExecutionLevel user
InstallDir "$LOCALAPPDATA\Programs\${NAME}"
InstallDirRegKey HKCU "${UNINSTALL}" "InstallLocation"
SetCompressor /SOLID lzma
ManifestDPIAware true
BrandingText "${FULL_NAME} (${NAME}) ${VERSION}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${FULL_NAME}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "${FULL_NAME} Setup"
VIAddVersionKey "LegalCopyright" "Copyright (c) 2026 Muhammad Qaisar Ali"

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"
!include "WinVer.nsh"
!include "FileFunc.nsh"
!include "Win\COM.nsh"
!include "Win\Propkey.nsh"

!define MUI_ICON "..\crates\desktop\assets\app.ico"
!define MUI_UNICON "..\crates\desktop\assets\app.ico"
!define MUI_ABORTWARNING

!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\qldm-desktop.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Start ${NAME}"
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Create a desktop shortcut"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION DesktopIcon
!define MUI_FINISHPAGE_TEXT "${FULL_NAME} has been installed. To connect your browser, open Settings > Browsers in ${NAME}."
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!macro Stop
  ${If} ${FileExists} "$INSTDIR\qldm-desktop.exe"
    DetailPrint "Pausing downloads"
    nsExec::Exec '"$INSTDIR\qldm-desktop.exe" --quit'
    Pop $0
  ${EndIf}
!macroend
!macro Free FILE
  Delete "$INSTDIR\${FILE}.old"
  ClearErrors
  Delete "$INSTDIR\${FILE}"
  ${If} ${Errors}
    Rename "$INSTDIR\${FILE}" "$INSTDIR\${FILE}.old"
  ${EndIf}
  ClearErrors
!macroend

!macro FreeAll
  !insertmacro Free "qldm-window.exe"
  !insertmacro Free "qldm-desktop.exe"
  !insertmacro Free "qldmd.exe"
  !insertmacro Free "qldm-host.exe"
  !insertmacro Free "qldm.exe"
!macroend
Function Shortcut
  Exch $9
  Push $0
  Push $1
  Push $2
  Push $3
  Push $4
  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ShellLink} ${IID_IShellLink} r0 ""
  ${If} $0 P<> 0
    ${IShellLink::SetPath} $0 '("$INSTDIR\qldm-desktop.exe").r1'
    ${IShellLink::SetDescription} $0 '("${FULL_NAME}").r1'
    ${IUnknown::QueryInterface} $0 '("${IID_IPropertyStore}",.r1)'
    ${If} $1 P<> 0
      System::Call '*(&w64 "${APP_ID}")p.r4'
      System::Call '*${SYSSTRUCT_PROPERTYKEY}(${PKEY_AppUserModel_ID})p.r2'
      System::Call '*${SYSSTRUCT_PROPVARIANT}(${VT_LPWSTR},,r4)p.r3'
      ${IPropertyStore::SetValue} $1 '($2,$3)'
      ${IPropertyStore::Commit} $1 ""
      System::Free $2
      System::Free $3
      System::Free $4
      ${IUnknown::Release} $1 ""
    ${EndIf}
    ${IUnknown::QueryInterface} $0 '("${IID_IPersistFile}",.r1)'
    ${If} $1 P<> 0
      ${IPersistFile::Save} $1 '("$9",1)'
      ${IUnknown::Release} $1 ""
    ${EndIf}
    ${IUnknown::Release} $0 ""
  ${EndIf}
  Pop $4
  Pop $3
  Pop $2
  Pop $1
  Pop $0
  Pop $9
FunctionEnd

Function DesktopIcon
  Push "$DESKTOP\${NAME}.lnk"
  Call Shortcut
FunctionEnd

Var Update
!macro StartAgain
  ${If} $Update = 1
  ${AndIf} ${FileExists} "$INSTDIR\qldm-desktop.exe"
    Exec '"$INSTDIR\qldm-desktop.exe"'
  ${EndIf}
!macroend

Function .onInit
  StrCpy $Update 0
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  ${IfNot} ${Errors}
    StrCpy $Update 1
  ${EndIf}
  ${IfNot} ${RunningX64}
  ${OrIfNot} ${AtLeastWin10}
    MessageBox MB_ICONSTOP "${NAME} needs 64-bit Windows 10 or later." /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
FunctionEnd

Section
  !insertmacro Stop
  !insertmacro FreeAll
  SetOutPath "$INSTDIR"
  RMDir /r "$INSTDIR\extension"
  RMDir /r "$INSTDIR\video"
  File /r "${FROM}\*"
  ${If} ${Errors}
    MessageBox MB_ICONSTOP "The files could not be written to $INSTDIR." /SD IDOK
    !insertmacro StartAgain
    SetErrorLevel 2
    Abort
  ${EndIf}
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  Push "$SMPROGRAMS\${NAME}.lnk"
  Call Shortcut

  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "${FULL_NAME} (${NAME})"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "Publisher" "Muhammad Qaisar Ali"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\qldm-desktop.exe"
  WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${UNINSTALL}" "EstimatedSize" $0
  DetailPrint "Registering browser integration"
  nsExec::Exec '"$INSTDIR\qldm.exe" browser install'
  Pop $0
  nsExec::Exec '"$INSTDIR\qldm.exe" torrent offer'
  Pop $0
  !insertmacro StartAgain
SectionEnd

Var Data
Var Purge

Function un.onInit
  StrCpy $Purge 0
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/PURGE" $1
  ${IfNot} ${Errors}
    StrCpy $Purge 1
  ${EndIf}
FunctionEnd

Section "Uninstall"
  !insertmacro Stop
  nsExec::Exec '"$INSTDIR\qldm.exe" browser uninstall'
  Pop $0
  nsExec::Exec '"$INSTDIR\qldm.exe" torrent withdraw'
  Pop $0
  ReadRegStr $0 HKCU "${RUN}" "${NAME}"
  ${If} $0 == '"$INSTDIR\qldm-desktop.exe" --tray'
    DeleteRegValue HKCU "${RUN}" "${NAME}"
    DeleteRegValue HKCU "${RUN_APPROVED}" "${NAME}"
  ${EndIf}
  DeleteRegKey HKCU "Software\Classes\AppUserModelId\${APP_ID}"
  DeleteRegKey HKCU "${UNINSTALL}"
  Delete "$SMPROGRAMS\${NAME}.lnk"
  Delete "$DESKTOP\${NAME}.lnk"

  !insertmacro FreeAll
  Delete "$INSTDIR\licenses.txt"
  Delete "$INSTDIR\licenses-rust.html"
  Delete "$INSTDIR\THIRD-PARTY-NOTICES.md"
  RMDir /r "$INSTDIR\extension"
  RMDir /r "$INSTDIR\video"
  Delete "$INSTDIR\*.old"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"

  ReadEnvStr $Data "QLDM_DATA"
  ${If} $Data == ""
    StrCpy $Data "$LOCALAPPDATA\${NAME}"
  ${EndIf}
  ${If} ${FileExists} "$Data\qldm.db"
  ${AndIf} $Purge = 0
    MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Also delete the download list, unfinished downloads and settings?$\n$\nCompleted files are not deleted." /SD IDNO IDNO keep
    StrCpy $Purge 1
  keep:
  ${EndIf}
  RMDir /r "$Data\browsers"
  Delete "$Data\icon.png"
  ${If} $Purge = 1
    Delete "$Data\qldm.db"
    Delete "$Data\qldm.db-wal"
    Delete "$Data\qldm.db-shm"
    Delete "$Data\qldm.v*.backup.db"
    Delete "$Data\qldmd.log"
    Delete "$Data\qldmd.old.log"
    Delete "$Data\qldmd.lock"
    Delete "$Data\ended"
    Delete "$Data\windows.log"
    Delete "$Data\windows.old.log"
    Delete "$Data\desktop.json"
    RMDir /r "$Data\work"
    RMDir /r "$Data\video"
    RMDir /r "$Data\update"
    RMDir /r "$Data\torrents"
    RMDir "$Data"
  ${EndIf}
SectionEnd
