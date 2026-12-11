; Ask the running app to quit, then force only that process tree if it
; is still open. Do not kill every ffmpeg sidecar on the machine.
!macro NSIS_HOOK_PREINSTALL
  nsExec::ExecToLog 'taskkill /IM ai-workflow-recorder.exe'
  Pop $0
  Sleep 5000
  nsExec::ExecToLog 'taskkill /F /T /IM ai-workflow-recorder.exe'
  Pop $0
  ReadRegStr $0 HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Berry Workflow Recorder" "QuietUninstallString"
  StrCmp $0 "" bwr_preinstall_done
  nsExec::ExecToLog '$0'
  Pop $0
  bwr_preinstall_done:
!macroend
