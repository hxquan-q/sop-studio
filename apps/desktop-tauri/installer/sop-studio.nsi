; SOP Studio 安装程序：当前用户安装，装完即可用；静默安装支持 /S 与 /D=目录。
Unicode true
!include "MUI2.nsh"
!include "LogicLib.nsh"

!ifndef STAGE
    !define STAGE "."
!endif
!ifndef OUTFILE
    !define OUTFILE "SOP-Studio-setup.exe"
!endif
!ifndef VERSION
    !define VERSION "0.1.0"
!endif
!ifndef COMMIT
    !define COMMIT "unknown"
!endif

!define PRODUCT "SOP Studio"
!define PUBLISHER "SOP Studio"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\SOPStudio"
!define APP_KEY "Software\SOP Studio"
; Edge WebView2 Runtime 的固定产品标识，与 Microsoft 的安装器一致。

Name "${PRODUCT} ${VERSION}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\SOP Studio"
InstallDirRegKey HKCU "${APP_KEY}" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
SetCompressorDictSize 64
XPStyle on
BrandingText "${PRODUCT}"

!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\sop-studio-desktop.exe"
!define MUI_FINISHPAGE_RUN_TEXT "$(FINISH_RUN)"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH

!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "English"
!define MUI_LANGDLL_REGISTRY_ROOT "HKCU"
!define MUI_LANGDLL_REGISTRY_KEY "${APP_KEY}"
!define MUI_LANGDLL_REGISTRY_VALUENAME "Language"

LangString WV2_MISSING ${LANG_SIMPCHINESE} "未检测到 Microsoft Edge WebView2 Runtime。SOP Studio 需要它来显示界面。$\r$\n$\r$\n现在打开下载页面吗？安装后重新运行本安装程序即可。"
LangString WV2_MISSING ${LANG_ENGLISH} "Microsoft Edge WebView2 Runtime was not found. SOP Studio needs it to show its interface.$\r$\n$\r$\nOpen the download page now? Run this installer again after installing it."
LangString SEC_PROGRAM ${LANG_SIMPCHINESE} "程序（必需）"
LangString SEC_PROGRAM ${LANG_ENGLISH} "Program (required)"
LangString SEC_STARTMENU ${LANG_SIMPCHINESE} "开始菜单快捷方式"
LangString SEC_STARTMENU ${LANG_ENGLISH} "Start menu shortcut"
LangString SEC_DESKTOP ${LANG_SIMPCHINESE} "桌面快捷方式"
LangString SEC_DESKTOP ${LANG_ENGLISH} "Desktop shortcut"
LangString DESC_PROGRAM ${LANG_SIMPCHINESE} "主程序、命令行、随附引擎、许可与技能文件。"
LangString DESC_PROGRAM ${LANG_ENGLISH} "Desktop app, command line, bundled engines, licences and skills."
LangString DESC_STARTMENU ${LANG_SIMPCHINESE} "在开始菜单创建 SOP Studio 快捷方式。"
LangString DESC_STARTMENU ${LANG_ENGLISH} "Create a SOP Studio shortcut in the Start menu."
LangString DESC_DESKTOP ${LANG_SIMPCHINESE} "在桌面创建 SOP Studio 快捷方式。"
LangString DESC_DESKTOP ${LANG_ENGLISH} "Create a SOP Studio shortcut on the Desktop."
LangString FINISH_RUN ${LANG_SIMPCHINESE} "启动 SOP Studio"
LangString FINISH_RUN ${LANG_ENGLISH} "Launch SOP Studio"

Function .onInit
    ${IfNot} ${Silent}
        !insertmacro MUI_LANGDLL_DISPLAY
    ${EndIf}
    SetRegView 64
    ReadRegStr $0 HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
    ${If} $0 == ""
        ReadRegStr $0 HKLM "SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
    ${EndIf}
    SetRegView 32
    ${If} $0 == ""
        ReadRegStr $0 HKCU "Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
    ${EndIf}
    ${If} $0 == ""
        ${If} ${Silent}
            DetailPrint "未检测到 WebView2 Runtime，界面可能无法显示"
        ${Else}
            MessageBox MB_YESNO|MB_ICONEXCLAMATION "$(WV2_MISSING)" IDNO +2
            ExecShell "open" "https://go.microsoft.com/fwlink/p/?LinkId=2124703"
        ${EndIf}
    ${EndIf}
FunctionEnd

Section "$(SEC_PROGRAM)" SEC_PROGRAM
    SectionIn RO
    SetOutPath "$INSTDIR"
    File "/oname=sop-studio-desktop.exe" "${STAGE}\sop-studio-desktop.exe"
    File "/oname=WebView2Loader.dll" "${STAGE}\WebView2Loader.dll"
    File "/oname=sop.exe" "${STAGE}\sop.exe"
    File "/oname=rebon.exe" "${STAGE}\rebon.exe"
    File "/oname=solidcraft-cli.exe" "${STAGE}\solidcraft-cli.exe"
    File "/oname=BUILD-COMMIT.txt" "${STAGE}\BUILD-COMMIT.txt"

    SetOutPath "$INSTDIR\licenses"
    File /r "${STAGE}\licenses\*.*"
    SetOutPath "$INSTDIR\skills"
    File /r "${STAGE}\skills\*.*"
    SetOutPath "$INSTDIR"

    WriteUninstaller "$INSTDIR\Uninstall.exe"

    WriteRegStr HKCU "${APP_KEY}" "InstallDir" "$INSTDIR"
    WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "${PRODUCT}"
    WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\sop-studio-desktop.exe"
    WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "${PUBLISHER}"
    WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    WriteRegStr HKCU "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
    WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
    WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1
SectionEnd

Section "$(SEC_STARTMENU)" SEC_STARTMENU
    SectionIn RO
    CreateDirectory "$SMPROGRAMS"
    CreateShortcut "$SMPROGRAMS\SOP Studio.lnk" "$INSTDIR\sop-studio-desktop.exe"
SectionEnd

Section "$(SEC_DESKTOP)" SEC_DESKTOP
    CreateShortcut "$DESKTOP\SOP Studio.lnk" "$INSTDIR\sop-studio-desktop.exe"
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
!insertmacro MUI_DESCRIPTION_TEXT ${SEC_PROGRAM} $(DESC_PROGRAM)
!insertmacro MUI_DESCRIPTION_TEXT ${SEC_STARTMENU} $(DESC_STARTMENU)
!insertmacro MUI_DESCRIPTION_TEXT ${SEC_DESKTOP} $(DESC_DESKTOP)
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
    ; 只删程序目录与快捷方式；%APPDATA%\io.sopstudio.desktop 下的项目与设置保留。
    Delete "$INSTDIR\sop-studio-desktop.exe"
    Delete "$INSTDIR\WebView2Loader.dll"
    Delete "$INSTDIR\sop.exe"
    Delete "$INSTDIR\rebon.exe"
    Delete "$INSTDIR\solidcraft-cli.exe"
    Delete "$INSTDIR\BUILD-COMMIT.txt"
    Delete "$INSTDIR\Uninstall.exe"
    RMDir /r "$INSTDIR\licenses"
    RMDir /r "$INSTDIR\skills"
    Delete "$SMPROGRAMS\SOP Studio.lnk"
    Delete "$DESKTOP\SOP Studio.lnk"
    RMDir "$INSTDIR"
    DeleteRegKey HKCU "${UNINST_KEY}"
    DeleteRegKey HKCU "${APP_KEY}"
SectionEnd
