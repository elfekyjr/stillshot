Unicode true
Name "Stillshot"
RequestExecutionLevel user
InstallDir "$LOCALAPPDATA\Programs\Stillshot"
!include "MUI2.nsh"
!define MUI_ABORTWARNING
!define MUI_ICON "Stillshot.ico"
!define MUI_UNICON "Stillshot.ico"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

!ifndef STILLSHOT_BINARY
!error "Pass the path to the built app with -DSTILLSHOT_BINARY."
!endif
!ifndef STILLSHOT_OUTPUT
!define STILLSHOT_OUTPUT "Stillshot-Setup.exe"
!endif
OutFile "${STILLSHOT_OUTPUT}"

Section
    SetShellVarContext current
    SetOutPath "$INSTDIR"
    IfFileExists "$INSTDIR\Stillshot.exe" 0 copy
    ExecWait '"$INSTDIR\Stillshot.exe" --check-not-running' $0
    StrCmp $0 0 copy
    MessageBox MB_ICONEXCLAMATION "Quit Stillshot before upgrading."
    Abort
    copy:
    ClearErrors
    File /oname=Stillshot.exe "${STILLSHOT_BINARY}"
    IfErrors failure
    WriteUninstaller "$INSTDIR\Uninstall Stillshot.exe"
    IfErrors failure
    CreateShortcut "$SMPROGRAMS\Stillshot.lnk" "$INSTDIR\Stillshot.exe"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Stillshot" "DisplayName" "Stillshot"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Stillshot" "DisplayVersion" "2.1.0"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Stillshot" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Stillshot" "DisplayIcon" "$INSTDIR\Stillshot.exe"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Stillshot" "UninstallString" '"$INSTDIR\Uninstall Stillshot.exe"'
    WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Stillshot" "NoModify" 1
    WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Stillshot" "NoRepair" 1
    Goto done
    failure:
    MessageBox MB_ICONSTOP "Could not finish installing Stillshot."
    SetErrorLevel 1
    Abort
    done:
SectionEnd

Section "Uninstall"
    SetShellVarContext current
    MessageBox MB_YESNO|MB_DEFBUTTON2|MB_ICONEXCLAMATION "Permanently delete Stillshot and the local screenshot library? Exported files will stay on disk." IDYES confirmed
    Abort
    confirmed:
    IfFileExists "$INSTDIR\Stillshot.exe" 0 failed
    ExecWait '"$INSTDIR\Stillshot.exe" --remove-local-data' $0
    StrCmp $0 0 remove
    failed:
    MessageBox MB_ICONSTOP "Could not remove the library. Quit Stillshot and retry."
    SetErrorLevel 1
    Abort
    remove:
    ClearErrors
    Delete "$INSTDIR\Stillshot.exe"
    IfErrors failed
    Delete "$SMPROGRAMS\Stillshot.lnk"
    DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Stillshot"
    Delete "$INSTDIR\Uninstall Stillshot.exe"
    RMDir "$INSTDIR"
SectionEnd
