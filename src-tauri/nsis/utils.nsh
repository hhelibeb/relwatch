; Change shell and registry context based on running
; architecture and chosen install mode.
!macro SetContext
  !if "${INSTALLMODE}" == "currentUser"
    SetShellVarContext current
  !else if "${INSTALLMODE}" == "perMachine"
    SetShellVarContext all
  !endif

  ${If} ${RunningX64}
    !if "${ARCH}" == "x64"
      SetRegView 64
    !else if "${ARCH}" == "arm64"
      SetRegView 64
    !else
      SetRegView 32
    !endif
  ${EndIf}
!macroend

; Checks whether app is running or not and prompts to kill it.
!macro CheckIfAppIsRunning executableName productName
  !define UniqueID ${__LINE__}

  ; Replace {{product_name}} placeholder in the messages with the passed product name
  nsis_tauri_utils::StrReplace "$(appRunning)" "{{product_name}}" "${productName}"
  Pop $R1
  nsis_tauri_utils::StrReplace "$(appRunningOkKill)" "{{product_name}}" "${productName}"
  Pop $R2
  nsis_tauri_utils::StrReplace "$(failedToKillApp)" "{{product_name}}" "${productName}"
  Pop $R3

  !if "${INSTALLMODE}" == "currentUser"
    nsis_tauri_utils::FindProcessCurrentUser "${executableName}"
  !else
    nsis_tauri_utils::FindProcess "${executableName}"
  !endif
  Pop $R0
  ${If} $R0 = 0
      IfSilent kill_${UniqueID} 0
      ${IfThen} $PassiveMode != 1 ${|} MessageBox MB_OKCANCEL $R2 IDOK kill_${UniqueID} IDCANCEL cancel_${UniqueID} ${|}
      kill_${UniqueID}:
        !if "${INSTALLMODE}" == "currentUser"
          nsis_tauri_utils::KillProcessCurrentUser "${executableName}"
        !else
          nsis_tauri_utils::KillProcess "${executableName}"
        !endif
        Pop $R0
        Sleep 500
        ${If} $R0 = 0
        ${OrIf} $R0 = 2
          Goto app_check_done_${UniqueID}
        ${Else}
          IfSilent silent_${UniqueID} ui_${UniqueID}
          silent_${UniqueID}:
            System::Call 'kernel32::AttachConsole(i -1)i.r0'
            ${If} $0 != 0
              System::Call 'kernel32::GetStdHandle(i -11)i.r0'
              System::call 'kernel32::SetConsoleTextAttribute(i r0, i 0x0004)' ; set red color
              FileWrite $0 "$R1$\n"
            ${EndIf}
            Abort
          ui_${UniqueID}:
            Abort $R3
        ${EndIf}
      cancel_${UniqueID}:
        Abort $R1
  ${EndIf}
  app_check_done_${UniqueID}:
    !undef UniqueID
!macroend

; Sets AppUserModelId on a shortcut
!macro SetLnkAppUserModelId shortcut
  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ShellLink} ${IID_IShellLink} r0 ""
  ${If} $0 P<> 0
    ${IUnknown::QueryInterface} $0 '("${IID_IPersistFile}",.r1)'
    ${If} $1 P<> 0
      ${IPersistFile::Load} $1 '("${shortcut}", ${STGM_READWRITE})'
      ${IUnknown::QueryInterface} $0 '("${IID_IPropertyStore}",.r2)'
      ${If} $2 P<> 0
        System::Call 'Oleaut32::SysAllocString(w "${BUNDLEID}") i.r3'
        System::Call '*${SYSSTRUCT_PROPERTYKEY}(${PKEY_AppUserModel_ID})p.r4'
        System::Call '*${SYSSTRUCT_PROPVARIANT}(${VT_BSTR},,&i4 $3)p.r5'
        ${IPropertyStore::SetValue} $2 '($4,$5)'

        System::Call 'Oleaut32::SysFreeString($3)'
        System::Free $4
        System::Free $5
        ${IPropertyStore::Commit} $2 ""
        ${IUnknown::Release} $2 ""
        ${IPersistFile::Save} $1 '("${shortcut}",1)'
      ${EndIf}
      ${IUnknown::Release} $1 ""
    ${EndIf}
    ${IUnknown::Release} $0 ""
  ${EndIf}
!macroend

; Deletes jump list entries and recent destinations
!macro DeleteAppUserModelId
  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_DestinationList} ${IID_ICustomDestinationList} r1 ""
  ${If} $1 P<> 0
    ${ICustomDestinationList::DeleteList} $1 '("${BUNDLEID}")'
    ${IUnknown::Release} $1 ""
  ${EndIf}
  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ApplicationDestinations} ${IID_IApplicationDestinations} r1 ""
  ${If} $1 P<> 0
    ${IApplicationDestinations::SetAppID} $1 '("${BUNDLEID}")i.r0'
    ${If} $0 >= 0
      ${IApplicationDestinations::RemoveAllDestinations} $1 ''
    ${EndIf}
    ${IUnknown::Release} $1 ""
  ${EndIf}
!macroend

; Unpins a shortcut from Start menu and Taskbar
;
; From https://stackoverflow.com/a/42816728/16993372
!macro UnpinShortcut shortcut
  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_StartMenuPin} ${IID_IStartMenuPinnedList} r0 ""
  ${If} $0 P<> 0
      System::Call 'SHELL32::SHCreateItemFromParsingName(ws, p0, g "${IID_IShellItem}", *p0r1)' "${shortcut}"
      ${If} $1 P<> 0
          ${IStartMenuPinnedList::RemoveFromList} $0 '(r1)'
          ${IUnknown::Release} $1 ""
      ${EndIf}
      ${IUnknown::Release} $0 ""
  ${EndIf}
!macroend

; Set target path for a .lnk shortcut
!macro SetShortcutTarget shortcut target
  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ShellLink} ${IID_IShellLink} r0 ""
  ${If} $0 P<> 0
    ${IUnknown::QueryInterface} $0 '("${IID_IPersistFile}",.r1)'
    ${If} $1 P<> 0
      ${IPersistFile::Load} $1 '("${shortcut}", ${STGM_READWRITE})'
      ${IShellLink::SetPath} $0 '(w "${target}")'
      ${IPersistFile::Save} $1 '("${shortcut}",1)'
      ${IUnknown::Release} $1 ""
    ${EndIf}
    ${IUnknown::Release} $0 ""
  ${EndIf}
!macroend

!define /ifndef MAX_PATH 260
!define /ifndef SLGP_RAWPATH 0x4

; Test if a .lnk shortcut's target is target,
; use Pop to get the result, 1 is yes, 0 is no,
; note that this macro modifies $0, $1, $2, $3
;
; Exmaple usage:
;   !insertmacro "IsShortCutTarget" "C:\Users\Public\Desktop\App.lnk" "C:\Program Files\App\App.exe"
;   Pop $0
;   ${If} $0 = 1
;     MessageBox MB_OK "shortcut target matches"
;   ${EndIf}
!macro IsShortcutTarget shortcut target
  ; $0: IShellLink
  ; $1: IPersistFile
  ; $2: Target path
  ; $3: Return value

  StrCpy $3 0
  !insertmacro ComHlpr_CreateInProcInstance ${CLSID_ShellLink} ${IID_IShellLink} r0 ""
  ${If} $0 P<> 0
    ${IUnknown::QueryInterface} $0 '("${IID_IPersistFile}", .r1)'
    ${If} $1 P<> 0
      ${IPersistFile::Load} $1 '("${shortcut}", ${STGM_READ})'
      System::Alloc MAX_PATH
      Pop $2
      ${IShellLink::GetPath} $0 '(.r2, ${MAX_PATH}, 0, ${SLGP_RAWPATH})'
      ${If} $2 == "${target}"
        StrCpy $3 1
      ${EndIf}
      System::Free $2
      ${IUnknown::Release} $1 ""
    ${EndIf}
    ${IUnknown::Release} $0 ""
  ${EndIf}
  Push $3
!macroend

!define /ifndef HWND_BROADCAST 0xffff
!define /ifndef WM_WININICHANGE 0x001A

; Safely add a directory to HKCU\Environment\Path without duplicating or
!ifndef _RELWATCH_PATH_OP_OK_VAR
  !define _RELWATCH_PATH_OP_OK_VAR
  Var _RelWatchPathOpOk
!endif

; Safely add a directory to HKCU\Environment\Path using exact semicolon-delimited
; segment matching (case-insensitive in NSIS).
; Pre-checks exact registry value type and byte length via advapi32::RegGetValueW
; (RRF_RT_ANY | RRF_NOEXPAND = 0x1000FFFF) so overlong PATH values, unsupported
; types, or registry read errors can never truncate or overwrite the user's PATH.
; Sets ${out_ok} to "1" when the directory is present/registered, or "0" if skipped.
!macro AddDirToUserPath dir out_ok
  Push $0
  Push $1
  Push $2
  Push $3
  Push $4
  Push $5
  Push $6
  Push $7
  Push $8
  Push $R0
  Push $R1
  Push $R2
  Push $R3
  Push $R4

  StrCpy $_RelWatchPathOpOk "0"
  StrCpy $R0 "${dir}"
  StrCpy $R1 $R0 "" -1
  ${If} $R1 == "\"
    StrCpy $R0 $R0 -1
  ${EndIf}
  StrLen $R2 $R0

  ; Query HKCU\Environment\Path type ($1) and raw byte length ($2) without expanding env vars.
  System::Call 'advapi32::RegGetValueW(i 0x80000001, w "Environment", w "Path", i 0x1000FFFF, *i 0 r1, i 0, *i 0 r2) i.r3'

  ${If} $3 = 2
    ; ERROR_FILE_NOT_FOUND: user Path value does not exist yet, safe to initialize.
    WriteRegExpandStr HKCU "Environment" "Path" $R0
    ${IfNot} ${Errors}
      SendMessage ${HWND_BROADCAST} ${WM_WININICHANGE} 0 "STR:Environment" /TIMEOUT=5000
      StrCpy $_RelWatchPathOpOk "1"
    ${EndIf}
  ${ElseIf} $3 <> 0
    DetailPrint "Skipping user PATH registration: RegGetValueW failed with status $3."
  ${ElseIf} $1 <> 1
  ${AndIf} $1 <> 2
    DetailPrint "Skipping user PATH registration: unsupported Path registry value type ($1)."
  ${Else}
    ; Convert UTF-16 byte count to characters and verify safe headroom below NSIS_MAX_STRLEN.
    IntOp $4 $2 / 2
    IntOp $5 $4 + $R2
    IntOp $5 $5 + 8
    ${If} $5 >= ${NSIS_MAX_STRLEN}
      DetailPrint "Skipping user PATH registration: existing PATH ($4 chars) exceeds safe NSIS buffer."
    ${Else}
      ClearErrors
      ReadRegStr $0 HKCU "Environment" "Path"
      ${If} ${Errors}
        DetailPrint "Skipping user PATH registration: ReadRegStr failed."
      ${Else}
        StrLen $3 $0
        StrCpy $1 0
        StrCpy $2 0
        StrCpy $R3 0
        StrCpy $R4 ""
        ${DoWhile} $1 <= $3
          ${If} $1 = $3
            StrCpy $4 ";"
          ${Else}
            StrCpy $4 $0 1 $1
          ${EndIf}
          ${If} $4 == ";"
            IntOp $5 $1 - $2
            StrCpy $6 $0 $5 $2
            StrCpy $7 $6
            StrCpy $8 $7 "" -1
            ${If} $8 == "\"
              StrCpy $7 $7 -1
            ${EndIf}
            ${If} $7 == $R0
              StrCpy $R3 1
            ${ElseIf} $6 != ""
              ${If} $R4 == ""
                StrCpy $R4 $6
              ${Else}
                StrCpy $R4 "$R4;$6"
              ${EndIf}
            ${EndIf}
            IntOp $2 $1 + 1
          ${EndIf}
          IntOp $1 $1 + 1
        ${Loop}

        ${If} $R3 = 1
          StrCpy $_RelWatchPathOpOk "1"
        ${Else}
          ${If} $R4 == ""
            StrCpy $R4 $R0
          ${Else}
            StrCpy $R4 "$R4;$R0"
          ${EndIf}
          ClearErrors
          WriteRegExpandStr HKCU "Environment" "Path" $R4
          ${IfNot} ${Errors}
            SendMessage ${HWND_BROADCAST} ${WM_WININICHANGE} 0 "STR:Environment" /TIMEOUT=5000
            StrCpy $_RelWatchPathOpOk "1"
          ${EndIf}
        ${EndIf}
      ${EndIf}
    ${EndIf}
  ${EndIf}

  Pop $R4
  Pop $R3
  Pop $R2
  Pop $R1
  Pop $R0
  Pop $8
  Pop $7
  Pop $6
  Pop $5
  Pop $4
  Pop $3
  Pop $2
  Pop $1
  Pop $0
  StrCpy ${out_ok} $_RelWatchPathOpOk
!macroend

; Safely remove exact matching directory segments from HKCU\Environment\Path.
; Pre-checks value type and byte length via advapi32::RegGetValueW before reading.
!macro RemoveDirFromUserPath dir
  Push $0
  Push $1
  Push $2
  Push $3
  Push $4
  Push $5
  Push $6
  Push $7
  Push $8
  Push $R0
  Push $R1
  Push $R3
  Push $R4

  StrCpy $R0 "${dir}"
  StrCpy $R1 $R0 "" -1
  ${If} $R1 == "\"
    StrCpy $R0 $R0 -1
  ${EndIf}

  System::Call 'advapi32::RegGetValueW(i 0x80000001, w "Environment", w "Path", i 0x1000FFFF, *i 0 r1, i 0, *i 0 r2) i.r3'
  ${If} $3 = 0
  ${AndIf} $1 >= 1
  ${AndIf} $1 <= 2
    IntOp $4 $2 / 2
    IntOp $5 $4 + 8
    ${If} $5 >= ${NSIS_MAX_STRLEN}
      DetailPrint "Skipping user PATH cleanup: existing PATH ($4 chars) exceeds safe NSIS buffer."
    ${Else}
      ClearErrors
      ReadRegStr $0 HKCU "Environment" "Path"
      ${IfNot} ${Errors}
      ${AndIf} $0 != ""
        StrLen $3 $0
        StrCpy $1 0
        StrCpy $2 0
        StrCpy $R3 0
        StrCpy $R4 ""
        ${DoWhile} $1 <= $3
          ${If} $1 = $3
            StrCpy $4 ";"
          ${Else}
            StrCpy $4 $0 1 $1
          ${EndIf}
          ${If} $4 == ";"
            IntOp $5 $1 - $2
            StrCpy $6 $0 $5 $2
            StrCpy $7 $6
            StrCpy $8 $7 "" -1
            ${If} $8 == "\"
              StrCpy $7 $7 -1
            ${EndIf}
            ${If} $7 == $R0
              StrCpy $R3 1
            ${ElseIf} $6 != ""
              ${If} $R4 == ""
                StrCpy $R4 $6
              ${Else}
                StrCpy $R4 "$R4;$6"
              ${EndIf}
            ${EndIf}
            IntOp $2 $1 + 1
          ${EndIf}
          IntOp $1 $1 + 1
        ${Loop}

        ${If} $R3 = 1
          WriteRegExpandStr HKCU "Environment" "Path" $R4
          SendMessage ${HWND_BROADCAST} ${WM_WININICHANGE} 0 "STR:Environment" /TIMEOUT=5000
        ${EndIf}
      ${EndIf}
    ${EndIf}
  ${EndIf}

  Pop $R4
  Pop $R3
  Pop $R1
  Pop $R0
  Pop $8
  Pop $7
  Pop $6
  Pop $5
  Pop $4
  Pop $3
  Pop $2
  Pop $1
  Pop $0
!macroend
