; AI Rewriter installer (NSIS 3, Modern UI 2). Per-user: no admin rights, nothing outside your profile.
; Build:  cargo build --release && makensis -DVERSION=0.5.0 installer/ai-rewriter.nsi
; Paths are relative to this folder. Pass -DEXE=... for another build of the program.

Unicode true
!ifndef VERSION
  !define VERSION "0.5.0"
!endif
!ifndef EXE
  !define EXE "..\target\release\ai-rewriter.exe"
!endif
!ifndef OUT
  !define OUT "..\AI-Rewriter-Setup-${VERSION}.exe"
!endif

!define APPNAME   "AI Rewriter"
!define EXENAME   "AI-Rewriter.exe"
!define UNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\AIRewriter"
!define RUNKEY    "Software\Microsoft\Windows\CurrentVersion\Run"

Name "${APPNAME}"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\${APPNAME}"
InstallDirRegKey HKCU "Software\AIRewriter" "InstallDir"
RequestExecutionLevel user
SetCompressor /SOLID lzma
BrandingText "${APPNAME} ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APPNAME}"
VIAddVersionKey "LegalCopyright" "${APPNAME}"
VIAddVersionKey "FileDescription" "${APPNAME} installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

!include "MUI2.nsh"
!include "FileFunc.nsh"

!define MUI_ICON   "..\assets\icon.ico"
!define MUI_UNICON "..\assets\icon.ico"
!define MUI_ABORTWARNING
!define MUI_HEADERIMAGE
!define MUI_HEADERIMAGE_BITMAP "header.bmp"
!define MUI_WELCOMEFINISHPAGE_BITMAP "welcome.bmp"
!define MUI_UNWELCOMEFINISHPAGE_BITMAP "welcome.bmp"
!define MUI_WELCOMEPAGE_TEXT "This will install ${APPNAME} on your computer.$\r$\n$\r$\nIt lives as a tiny bar just above your taskbar. Hover it, pick a style, and the text you were typing is rewritten in place.$\r$\n$\r$\nNo administrator rights are needed."
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "Start ${APPNAME} now"
!define MUI_FINISHPAGE_RUN_FUNCTION LaunchApp

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_WELCOME
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH

!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Danish"

; ---------------------------------------------------------------- helpers

Function LaunchApp
  Exec '"$INSTDIR\${EXENAME}"'
FunctionEnd

; Stop a running copy so its exe can be replaced / removed.
!macro StopApp
  nsExec::Exec 'taskkill /F /IM "${EXENAME}"'
  Pop $0
  Sleep 400
!macroend

; ---------------------------------------------------------------- install

Section "${APPNAME}" SecMain
  SectionIn RO
  !insertmacro StopApp
  SetOutPath "$INSTDIR"
  File "/oname=${EXENAME}" "${EXE}"
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  CreateDirectory "$SMPROGRAMS\${APPNAME}"
  CreateShortcut "$SMPROGRAMS\${APPNAME}\${APPNAME}.lnk" "$INSTDIR\${EXENAME}" "" "$INSTDIR\${EXENAME}" 0
  CreateShortcut "$SMPROGRAMS\${APPNAME}\Uninstall ${APPNAME}.lnk" "$INSTDIR\Uninstall.exe"

  WriteRegStr HKCU "Software\AIRewriter" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayName" "${APPNAME}"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTKEY}" "Publisher" "${APPNAME}"
  WriteRegStr HKCU "${UNINSTKEY}" "DisplayIcon" "$INSTDIR\${EXENAME}"
  WriteRegStr HKCU "${UNINSTKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTKEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNINSTKEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTKEY}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINSTKEY}" "EstimatedSize" "$0"
SectionEnd

Section "Start with Windows" SecStartup
  ; same registry value the app's own Settings checkbox manages
  WriteRegStr HKCU "${RUNKEY}" "AIRewriter" '"$INSTDIR\${EXENAME}"'
SectionEnd

Section /o "Desktop shortcut" SecDesktop
  CreateShortcut "$DESKTOP\${APPNAME}.lnk" "$INSTDIR\${EXENAME}" "" "$INSTDIR\${EXENAME}" 0
SectionEnd

LangString DESC_Main    ${LANG_ENGLISH} "The program itself (required)."
LangString DESC_Startup ${LANG_ENGLISH} "Start ${APPNAME} automatically when you sign in to Windows. You can change this later in Settings."
LangString DESC_Desktop ${LANG_ENGLISH} "Add a shortcut on the desktop."
LangString DESC_Main    ${LANG_DANISH}  "Selve programmet (påkrævet)."
LangString DESC_Startup ${LANG_DANISH}  "Start ${APPNAME} automatisk, når du logger ind på Windows. Kan ændres senere under Indstillinger."
LangString DESC_Desktop ${LANG_DANISH}  "Opret en genvej på skrivebordet."
!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecMain}    $(DESC_Main)
  !insertmacro MUI_DESCRIPTION_TEXT ${SecStartup} $(DESC_Startup)
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop} $(DESC_Desktop)
!insertmacro MUI_FUNCTION_DESCRIPTION_END

; Updating must not switch "Start with Windows" back on for someone who turned it off.
Function .onInit
  ReadRegStr $0 HKCU "Software\AIRewriter" "InstallDir"
  StrCmp $0 "" done
  ReadRegStr $1 HKCU "${RUNKEY}" "AIRewriter"
  StrCmp $1 "" 0 done
  SectionGetFlags ${SecStartup} $2
  IntOp $2 $2 & 0xFFFFFFFE
  SectionSetFlags ${SecStartup} $2
  done:
FunctionEnd

; ---------------------------------------------------------------- uninstall

Section "Uninstall"
  !insertmacro StopApp
  Delete "$INSTDIR\${EXENAME}"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"

  Delete "$SMPROGRAMS\${APPNAME}\${APPNAME}.lnk"
  Delete "$SMPROGRAMS\${APPNAME}\Uninstall ${APPNAME}.lnk"
  RMDir "$SMPROGRAMS\${APPNAME}"
  Delete "$DESKTOP\${APPNAME}.lnk"

  DeleteRegValue HKCU "${RUNKEY}" "AIRewriter"
  DeleteRegKey HKCU "${UNINSTKEY}"
  DeleteRegKey HKCU "Software\AIRewriter"

  ; Settings hold the API keys: keep them unless asked (and never prompt in a silent uninstall).
  IfSilent keep
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Also delete your settings and saved API keys?$\r$\n($APPDATA\AIRewriter)" IDNO keep
  RMDir /r "$APPDATA\AIRewriter"
  keep:
SectionEnd
