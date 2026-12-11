; Stop a running copy before the files are replaced, and remove a
; per-machine install if an older build left one under HKLM.
!macro NSIS_HOOK_PREINSTALL
  nsExec::ExecToLog 'taskkill /F /IM ai-workflow-recorder.exe'
  Pop $0
  nsExec::ExecToLog 'taskkill /F /IM ffmpeg-x86_64-pc-windows-msvc.exe'
  Pop $0
  ReadRegStr $0 HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Berry Workflow Recorder" "QuietUninstallString"
  StrCmp $0 "" bwr_preinstall_done
  nsExec::ExecToLog '$0'
  Pop $0
  bwr_preinstall_done:
!macroend
