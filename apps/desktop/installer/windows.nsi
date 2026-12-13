Unicode true
!ifndef APP_VERSION
  !error "Pass /DAPP_VERSION from the workspace version"
!endif
Name "ChampTKD ${APP_VERSION}"
OutFile "${OUTPUT}"
RequestExecutionLevel user
SetCompressor zlib

!include "MUI2.nsh"

InstallDir "$LOCALAPPDATA\ChampTKD"
InstallDirRegKey HKCU "Software\ChampTKD" "InstallLocation"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\ChampTKD"

!define MUI_FINISHPAGE_NOAUTOCLOSE
!define MUI_FINISHPAGE_RUN "$INSTDIR\champtkd.exe"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
Page custom ShortcutPage
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Russian"
!insertmacro MUI_LANGUAGE "English"

!include "nsDialogs.nsh"
!include "LogicLib.nsh"
Var DesktopShortcut
Var DesktopCheckbox
LangString ShortcutLabel ${LANG_RUSSIAN} "Добавить ярлык на рабочий стол"
LangString ShortcutLabel ${LANG_ENGLISH} "Create desktop shortcut"
LangString InstallFailure ${LANG_RUSSIAN} "Не удалось записать файлы ChampTKD или создать ярлык. Закройте ChampTKD и повторите установку."
LangString InstallFailure ${LANG_ENGLISH} "Could not write ChampTKD files or create its shortcut. Close ChampTKD and retry."

Function .onInit
  StrCpy $DesktopShortcut ${BST_CHECKED}
FunctionEnd

Function ShortcutPage
  nsDialogs::Create 1018
  Pop $0
  ${If} $0 == error
    Abort
  ${EndIf}
  ${NSD_CreateCheckbox} 0 12u 100% 18u "$(ShortcutLabel)"
  Pop $DesktopCheckbox
  ${NSD_SetState} $DesktopCheckbox $DesktopShortcut
  ${NSD_OnClick} $DesktopCheckbox ShortcutChanged
  nsDialogs::Show
FunctionEnd

Function ShortcutChanged
  Pop $0
  ${NSD_GetState} $DesktopCheckbox $DesktopShortcut
FunctionEnd

Section Install
  SetShellVarContext current
  ClearErrors
  SetOutPath "$INSTDIR"
  IfErrors Failed
  SetOverwrite on
  File /oname=champtkd.exe "${APP_EXE}"
  IfErrors Failed
  File "${REPO_ROOT}\LICENSE"
  File "${REPO_ROOT}\NOTICE"
  File "${REPO_ROOT}\THIRD-PARTY-NOTICES.txt"
  File "${REPO_ROOT}\scripts\allow-firewall.bat"
  IfErrors Failed
  WriteUninstaller "$INSTDIR\uninstall.exe"
  IfErrors Failed
  CreateShortcut "$SMPROGRAMS\ChampTKD.lnk" "$INSTDIR\champtkd.exe"
  IfErrors Failed
  ${If} $DesktopShortcut == ${BST_CHECKED}
    CreateShortcut "$DESKTOP\ChampTKD.lnk" "$INSTDIR\champtkd.exe"
    IfErrors Failed
  ${EndIf}
  WriteRegStr HKCU "Software\ChampTKD" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "ChampTKD"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" 'Sergej "JellyfishKa" Maklakov'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "URLInfoAbout" "https://github.com/JellyfishKa/ChampTKD"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\champtkd.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  IfErrors Failed
  Goto Done
  Failed:
    SetErrorLevel 1
    MessageBox MB_OK|MB_ICONSTOP "$(InstallFailure)" /SD IDOK
    Abort
  Done:
SectionEnd

Section Uninstall
  SetShellVarContext current
  Delete "$DESKTOP\ChampTKD.lnk"
  Delete "$SMPROGRAMS\ChampTKD.lnk"
  Delete "$INSTDIR\champtkd.exe"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\NOTICE"
  Delete "$INSTDIR\THIRD-PARTY-NOTICES.txt"
  Delete "$INSTDIR\allow-firewall.bat"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegValue HKCU "Software\ChampTKD" "InstallLocation"
SectionEnd
