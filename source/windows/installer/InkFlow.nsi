Unicode true
RequestExecutionLevel user
!include "MUI2.nsh"
!include "x64.nsh"
!include "FileFunc.nsh"
Name "InkFlow"
OutFile "${OUTPUT}"
VIProductVersion "${FILEVERSION}"
VIAddVersionKey "ProductName" "InkFlow"
VIAddVersionKey "CompanyName" "InkFlow"
VIAddVersionKey "FileDescription" "InkFlow Windows x64 Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "InkFlow contributors"
!ifdef SIGN_UNINSTALL
    !uninstfinalize '${SIGN_UNINSTALL} "%1"' = 0
!endif
SetCompressor /SOLID lzma
!define MUI_ICON "..\tray\inkflow.ico"
!define MUI_UNICON "..\tray\inkflow.ico"
!define MUI_WELCOMEPAGE_TEXT "InkFlow ${VERSION}$\r$\nWindows 11 x64. Close applications using InkFlow. Updates download automatically by default and require confirmation before installation. Personal data is preserved."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TEXT "Open InkFlow from Start and select it with Win + Space. Check updates with InkFlow-CLI.exe updates status."
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "TradChinese"
!define PS '"$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy Bypass'
!macro checked cmd
    ClearErrors
    ExecWait '${cmd}' $0
    ${If} ${Errors}
        StrCpy $0 15
    ${EndIf}
    ${If} $0 != 0
        SetErrorLevel $0
        MessageBox MB_ICONSTOP "InkFlow operation incomplete ($0). Close apps, check permissions, voice dependencies and the installation. Retry with the complete installer." /SD IDOK
        Abort
    ${EndIf}
!macroend
Function .onInit
    ${IfNot} ${IsNativeAMD64}
        SetErrorLevel 10
        Abort
    ${EndIf}
    StrCpy $INSTDIR "$PROGRAMFILES64\InkFlow"
FunctionEnd

Section
    ${GetParameters} $R0
    ${GetOptions} "$R0" "/MACHINE" $R1
    ${IfNot} ${Errors}
        UserInfo::GetAccountType
        Pop $0
        ${If} $0 != "Admin"
            SetErrorLevel 12
            Abort
        ${EndIf}
        System::Call 'ole32::CoCreateGuid(g .r1)'
        StrCpy $2 "$PROGRAMFILES64\InkFlow.Stage-$1"
        IfFileExists "$2" failed
        CreateDirectory "$2"
        IfErrors failed
        SetOutPath "$2"
        File /r "${STAGE}\*.*"
        IfErrors failed
        WriteUninstaller "$2\Uninstall.exe"
        IfErrors failed
        SetOutPath "$PROGRAMFILES64"
        StrCpy $R2 ""
        ${GetOptions} "$R0" "/OWNER=" $R2
        ClearErrors
        ExecWait '${PS} -File "$2\Machine.ps1" Install "$R2"' $0
        IfErrors failed
        IfFileExists "$2\*.*" 0 +2
        RMDir /r "$2"
        SetErrorLevel $0
        Goto done
    ${EndIf}
    ClearErrors
    InitPluginsDir
    SetOutPath "$PLUGINSDIR\candidate"
    File /r "${STAGE}\*.*"
    IfErrors failed
    System::Call 'kernel32::SetEnvironmentVariable(t "INKFLOW_RETAINED_ROOT",t "$INSTDIR")'
    !insertmacro checked '"$PLUGINSDIR\candidate\InkFlow-CLI.exe" --preflight'
    !insertmacro checked '${PS} -File "$PLUGINSDIR\candidate\Update.ps1" setup "$EXEPATH"'
    !insertmacro checked '"$INSTDIR\InkFlow-CLI.exe" --initialize'
    Goto done
failed:
    SetErrorLevel 13
    Abort
done:
SectionEnd

Section "Uninstall"
    StrCpy $INSTDIR "$PROGRAMFILES64\InkFlow"
    !insertmacro checked '${PS} -File "$INSTDIR\Update.ps1" uninstall'
SectionEnd
