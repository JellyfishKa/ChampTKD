Unicode true
!ifndef APP_VERSION
  !error "Pass /DAPP_VERSION from the workspace version"
!endif
!ifndef OUTPUT
  !error "Pass /DOUTPUT for the installer executable path"
!endif
!ifndef REPO_ROOT
  !error "Pass /DREPO_ROOT for the repository root"
!endif
!ifndef APP_EXE
  !error "Pass /DAPP_EXE for the application executable path"
!endif
Name "ChampTKD ${APP_VERSION}"
OutFile "${OUTPUT}"
RequestExecutionLevel user
SetCompressor zlib

!include "MUI2.nsh"

InstallDir "$LOCALAPPDATA\ChampTKD"
InstallDirRegKey HKCU "Software\ChampTKD" "InstallLocation"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\ChampTKD"
!define WEBVIEW2_CLIENT "Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"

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
LangString ShortcutTitle ${LANG_RUSSIAN} "Ярлык на рабочем столе"
LangString ShortcutTitle ${LANG_ENGLISH} "Desktop Shortcut"
LangString ShortcutSubtitle ${LANG_RUSSIAN} "Выберите, нужно ли создать ярлык ChampTKD на рабочем столе."
LangString ShortcutSubtitle ${LANG_ENGLISH} "Choose whether to create a ChampTKD shortcut on the desktop."
LangString ShortcutLabel ${LANG_RUSSIAN} "Добавить ярлык на рабочий стол"
LangString ShortcutLabel ${LANG_ENGLISH} "Create desktop shortcut"
LangString InstallFailure ${LANG_RUSSIAN} "Не удалось записать файлы ChampTKD или создать ярлык. Закройте ChampTKD и повторите установку."
LangString InstallFailure ${LANG_ENGLISH} "Could not write ChampTKD files or create its shortcut. Close ChampTKD and retry."
LangString UninstallFailure ${LANG_RUSSIAN} "Не удалось удалить champtkd.exe. Закройте ChampTKD и повторите удаление."
LangString UninstallFailure ${LANG_ENGLISH} "Could not delete champtkd.exe. Close ChampTKD and retry uninstall."
LangString WebView2Missing ${LANG_RUSSIAN} "Не обнаружен Microsoft Edge WebView2 Runtime. Установка продолжится, но для запуска ChampTKD потребуется установить WebView2 Runtime."
LangString WebView2Missing ${LANG_ENGLISH} "Microsoft Edge WebView2 Runtime was not found. Installation will continue, but ChampTKD requires WebView2 Runtime to run."

Function .onInit
  StrCpy $DesktopShortcut ${BST_CHECKED}
  SetRegView 64
  ReadRegStr $0 HKLM "${WEBVIEW2_CLIENT}" "pv"
  ${If} $0 == ""
  ${OrIf} $0 == "0.0.0.0"
    ReadRegStr $0 HKCU "${WEBVIEW2_CLIENT}" "pv"
  ${EndIf}
  SetRegView 32
  ${If} $0 == ""
  ${OrIf} $0 == "0.0.0.0"
    ReadRegStr $0 HKLM "${WEBVIEW2_CLIENT}" "pv"
  ${EndIf}
  ${If} $0 == ""
  ${OrIf} $0 == "0.0.0.0"
    ReadRegStr $0 HKCU "${WEBVIEW2_CLIENT}" "pv"
  ${EndIf}
  ${If} $0 == ""
  ${OrIf} $0 == "0.0.0.0"
    MessageBox MB_OK|MB_ICONEXCLAMATION "$(WebView2Missing)" /SD IDOK
  ${EndIf}
FunctionEnd

Function ShortcutPage
  !insertmacro MUI_HEADER_TEXT "$(ShortcutTitle)" "$(ShortcutSubtitle)"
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
  ClearErrors
  Delete "$INSTDIR\champtkd.exe"
  IfErrors UninstallFailed UninstallContinue
  UninstallFailed:
    SetErrorLevel 1
    MessageBox MB_OK|MB_ICONSTOP "$(UninstallFailure)" /SD IDOK
    Abort
  UninstallContinue:
  Delete "$DESKTOP\ChampTKD.lnk"
  Delete "$SMPROGRAMS\ChampTKD.lnk"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\NOTICE"
  Delete "$INSTDIR\THIRD-PARTY-NOTICES.txt"
  Delete "$INSTDIR\allow-firewall.bat"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegValue HKCU "Software\ChampTKD" "InstallLocation"
  DeleteRegKey /ifempty HKCU "Software\ChampTKD"
SectionEnd
