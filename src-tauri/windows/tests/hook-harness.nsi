; SCL-S0.7 / S1.6a: a minimal installer that compiles src-tauri/windows/installer-hooks.nsh and
; runs its PREINSTALL and POSTINSTALL hooks against the folder given with /D=, in Tauri lifecycle
; order (PREINSTALL before the main-app check, POSTINSTALL after installation). Used by
; test-stop-own-sidecars.ps1 on a hosted Windows runner; never shipped.
;
; makensis /DHOOKS=<path to installer-hooks.nsh> /DOUTFILE=<harness.exe> hook-harness.nsi
;   optional (#305 test builds): /DCITRATE_HOOK_TEST_RESULT_FILE=<file> records the stop step's
;   result; /DCITRATE_STOP_SCRIPT_SRC=<ps1> and /DCITRATE_STOP_TIMEOUT_MS=<ms> swap in a script
;   that never returns and a shorter bound.
; <harness.exe> /S /D=<install dir>        (/D= must be last and unquoted)

Unicode true
!ifndef HOOKS
  !error "pass /DHOOKS=<path to installer-hooks.nsh>"
!endif
!ifndef OUTFILE
  !define OUTFILE "hook-harness.exe"
!endif

!define PRODUCTNAME "Citrate Core hook harness"
!define MAINBINARYNAME "citrate-core-hook-harness-main"

!include LogicLib.nsh

; Compile-shape stand-in for Tauri's CheckIfAppIsRunning (utils.nsh): same signature and the same
; ${__LINE__}-based labels, so the harness proves the hook compiles where Tauri expands it twice in
; one section. It looks for no process: the main-app check is Tauri's, not under test here.
!macro CheckIfAppIsRunning executableName productName
  !define UniqueID ${__LINE__}
  DetailPrint "main-app check (stand-in) for ${executableName}"
  Goto app_check_done_${UniqueID}
  app_check_done_${UniqueID}:
  !undef UniqueID
!macroend

!include "${HOOKS}"

Name "${PRODUCTNAME}"
OutFile "${OUTFILE}"
RequestExecutionLevel user
SilentInstall silent
InstallDir "$TEMP\citrate-hook-harness"

Section Install
  SetOutPath $INSTDIR
  !ifmacrodef NSIS_HOOK_PREINSTALL
    !insertmacro NSIS_HOOK_PREINSTALL
  !else
    !error "installer-hooks.nsh defines no NSIS_HOOK_PREINSTALL"
  !endif
  !insertmacro CheckIfAppIsRunning "${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  !ifmacrodef NSIS_HOOK_POSTINSTALL
    !insertmacro NSIS_HOOK_POSTINSTALL
  !else
    !error "installer-hooks.nsh defines no NSIS_HOOK_POSTINSTALL"
  !endif
SectionEnd
