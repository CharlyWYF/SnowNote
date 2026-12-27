Unicode true
Name "SnowNote"
VIProductVersion "1.0.0.0"
VIAddVersionKey "ProductName" "SnowNote"
VIAddVersionKey "FileDescription" "SnowNote Setup"
VIAddVersionKey "FileVersion" "1.0.0"
VIAddVersionKey "ProductVersion" "1.0.0"
RequestExecutionLevel user
SetCompressor /SOLID lzma
SetCompressorDictSize 8
SetDatablockOptimize on

!include "LogicLib.nsh"
!ifndef SNOWNOTE_EXE
  !define SNOWNOTE_EXE "${__FILEDIR__}\..\dist\SnowNote.exe"
!endif
!ifndef SNOWNOTE_SETUP
  !define SNOWNOTE_SETUP "${__FILEDIR__}\..\dist\SnowNoteSetup.exe"
!endif
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\SnowNote"
OutFile "${SNOWNOTE_SETUP}"
Icon "${__FILEDIR__}\..\assets\snownote.ico"
UninstallIcon "${__FILEDIR__}\..\assets\snownote.ico"
InstallDir "$LOCALAPPDATA\Programs\SnowNote"
InstallDirRegKey HKCU "${UNINSTALL_KEY}" "InstallLocation"

Page instfiles
UninstPage uninstConfirm
UninstPage instfiles

Function .onInit
  SetRegView 64
  System::Call 'kernel32::CreateMutexW(p 0, i 0, w "Local\SnowNote.Setup") p.r0 ?e'
  Pop $1
  ${If} $0 == 0
  ${OrIf} $1 == 183
    MessageBox MB_ICONEXCLAMATION "已有 SnowNote 安装程序正在运行。" /SD IDOK
    SetErrorLevel 1
    Quit
  ${EndIf}
FunctionEnd

Section "Install SnowNote"
  InitPluginsDir
  SetOutPath "$PLUGINSDIR"
  File /oname=SnowNote.exe "${SNOWNOTE_EXE}"
  ClearErrors
  ExecWait '"$PLUGINSDIR\SnowNote.exe" --close-for-upgrade "$INSTDIR\SnowNote.exe"' $0
  ${If} ${Errors}
  ${OrIf} $0 != 0
    MessageBox MB_ICONEXCLAMATION "SnowNote 未能保存并退出。请确认便签已保存，再重新运行安装程序。" /SD IDOK
    SetErrorLevel 1
    Quit
  ${EndIf}

  SetOutPath "$INSTDIR"
  ; Stage on the same volume so a failed replace leaves the old executable intact.
  System::Call 'kernel32::CopyFileW(w "$PLUGINSDIR\SnowNote.exe", w "$INSTDIR\SnowNote.exe.new", i 0) i.r0'
  ${If} $0 != 0
    System::Call 'kernel32::MoveFileExW(w "$INSTDIR\SnowNote.exe.new", w "$INSTDIR\SnowNote.exe", i 9) i.r0'
  ${EndIf}
  ${If} $0 == 0
    Delete "$INSTDIR\SnowNote.exe.new"
    MessageBox MB_ICONSTOP "无法写入 SnowNote。请关闭正在运行的程序并检查安装目录的写入权限。" /SD IDOK
    SetErrorLevel 1
    Quit
  ${EndIf}

  File /oname=Kubai-Icons-LICENSE.txt "${__FILEDIR__}\..\assets\kubai\LICENSE"
  File /oname=image-LICENSE-MIT.txt "${__FILEDIR__}\..\vendor\image\LICENSE-MIT"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortCut "$SMPROGRAMS\SnowNote.lnk" "$INSTDIR\SnowNote.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "SnowNote"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "1.0.0"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\SnowNote.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  ExecWait '"$INSTDIR\SnowNote.exe" --register-txt' $0
  ${If} $0 != 0
    DetailPrint "TXT 打开方式将在下次启动 SnowNote 时重新注册。"
  ${EndIf}
SectionEnd

Section "Uninstall"
  SetRegView 64
  IfFileExists "$INSTDIR\SnowNote.exe" 0 removeFiles
  ClearErrors
  ExecWait '"$INSTDIR\SnowNote.exe" --close-for-upgrade "$INSTDIR\SnowNote.exe"' $0
  ${If} ${Errors}
  ${OrIf} $0 != 0
    MessageBox MB_ICONEXCLAMATION "SnowNote 尚未保存并退出，卸载已停止。" /SD IDOK
    SetErrorLevel 1
    Quit
  ${EndIf}
  removeFiles:
  ClearErrors
  Delete "$INSTDIR\SnowNote.exe"
  ${If} ${Errors}
    MessageBox MB_ICONSTOP "无法删除 SnowNote。请退出程序后重试。" /SD IDOK
    SetErrorLevel 1
    Quit
  ${EndIf}
  Delete "$INSTDIR\Kubai-Icons-LICENSE.txt"
  Delete "$INSTDIR\image-LICENSE-MIT.txt"
  Delete "$SMPROGRAMS\SnowNote.lnk"
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  ReadRegStr $0 HKCU "Software\Classes\SnowNote.Text\shell\open\command" ""
  ${If} $0 == '"$INSTDIR\SnowNote.exe" "%1"'
    DeleteRegValue HKCU "Software\Classes\.txt\OpenWithProgids" "SnowNote.Text"
    DeleteRegKey HKCU "Software\Classes\SnowNote.Text"
  ${EndIf}
  ReadRegStr $0 HKCU "Software\Classes\Applications\SnowNote.exe\shell\open\command" ""
  ${If} $0 == '"$INSTDIR\SnowNote.exe" "%1"'
    DeleteRegKey HKCU "Software\Classes\Applications\SnowNote.exe"
  ${EndIf}
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
SectionEnd
