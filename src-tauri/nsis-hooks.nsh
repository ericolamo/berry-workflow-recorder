; Ask the running app to quit by dropping quit.request in its data folder,
; wait for it to exit, then force only that process tree.
!macro NSIS_HOOK_PREINSTALL
  ReadEnvStr $0 LOCALAPPDATA
  StrCmp $0 "" bwr_skip_request
  CreateDirectory "$0\Berry Workflow Recorder"
  FileOpen $1 "$0\Berry Workflow Recorder\quit.request" w
  FileWrite $1 "1"
  FileClose $1
  bwr_skip_request:
  StrCpy $R1 0
  bwr_wait:
    nsExec::ExecToStack 'cmd /C tasklist /NH /FI "IMAGENAME eq ai-workflow-recorder.exe" | find /I "ai-workflow-recorder.exe"'
    Pop $R2
    Pop $R3
    IntCmp $R2 0 bwr_still 0 bwr_still
    Goto bwr_gone
  bwr_still:
    IntCmp $R1 20 bwr_force 0 0
    IntOp $R1 $R1 + 1
    Sleep 1000
    Goto bwr_wait
  bwr_force:
    nsExec::ExecToLog 'taskkill /F /T /IM ai-workflow-recorder.exe'
    Pop $R2
  bwr_gone:
  ReadRegStr $0 HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Berry Workflow Recorder" "QuietUninstallString"
  StrCmp $0 "" bwr_preinstall_done
  nsExec::ExecToLog '$0'
  Pop $0
  bwr_preinstall_done:
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Berry Workflow Recorder"
!macroend
