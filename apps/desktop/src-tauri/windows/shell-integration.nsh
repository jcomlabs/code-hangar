; Optional, per-user Windows shell integration for Code Hangar.
; This never writes Windows' protected UserChoice keys. The installer only
; registers Code Hangar as an available handler and the app guides the user to
; Default Apps when they explicitly opt in.

!ifndef CODEHANGAR_PINNED_WEBVIEW2_READY
  !error "Code Hangar installers require the canonical pinned-WebView2 packaging hook."
!endif

Var CodeHangarMarkdownChoice
Var CodeHangarContextChoice
Var CodeHangarMarkdownWasEnabled
Var CodeHangarContextWasEnabled
Var CodeHangarShellExecutable
Var CodeHangarViewerFilesMoved

!ifdef CODEHANGAR_CONNECTOR_EDITION
Var CodeHangarCommandPathOriginal
Var CodeHangarCommandPathResult
Var CodeHangarCommandPathCursor
Var CodeHangarCommandPathSegment
Var CodeHangarCommandPathMatches
Var CodeHangarCommandPathFirst
Var CodeHangarCommandPathValuePresent
Var CodeHangarCommandPathValueType
Var CodeHangarCommandPathObservedType
Var CodeHangarCommandPathStatus
Var CodeHangarCommandPathPriorValue
Var CodeHangarCommandPathOwnedValue
Var CodeHangarCommandPathPriorType
Var CodeHangarCommandPathOwnedType
Var CodeHangarCommandPathReceiptValid
!endif

; The desktop uses this same per-session mutex. Registry has no atomic
; compare-and-delete, so every cooperating Code Hangar edition and installer
; holds it across owner checks, shell mutations and Connector PATH mutations.
!macro CODEHANGAR_LOCK_SHELL
  StrCpy $8 0
  StrCpy $9 0
  System::Call 'kernel32::CreateMutexW(p 0, i 0, w "Local\JCOMLabs.CodeHangar.ShellIntegration.v1") p .r8'
  ${If} $8 != 0
    System::Call 'kernel32::WaitForSingleObject(p r8, i 30000) i .r9'
    ${If} $9 = 0
      StrCpy $9 1
    ${ElseIf} $9 = 0x80
      StrCpy $9 1
    ${Else}
      System::Call 'kernel32::CloseHandle(p r8)'
      StrCpy $8 0
      StrCpy $9 0
    ${EndIf}
  ${EndIf}
!macroend

!macro CODEHANGAR_UNLOCK_SHELL
  ${If} $8 != 0
    System::Call 'kernel32::ReleaseMutex(p r8)'
    System::Call 'kernel32::CloseHandle(p r8)'
    StrCpy $8 0
  ${EndIf}
  StrCpy $9 0
!macroend

!macro CODEHANGAR_NOTIFY_SHELL
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0x0000, p 0, p 0)'
!macroend

!ifdef CODEHANGAR_CONNECTOR_EDITION
!macro CODEHANGAR_NOTIFY_ENVIRONMENT
  ; Tell future shells to reload HKCU\Environment. Never touch the machine PATH.
  System::Call 'user32::SendMessageTimeoutW(p 0xffff, i 0x001A, p 0, w "Environment", i 0x0002, i 5000, *p .r0)'
!macroend

; Query the exact registry type without reading or expanding the value. Type 0
; means absent; only REG_SZ (1) and REG_EXPAND_SZ (2) are representable by this
; hook. The System plug-in runs inside NSIS' 32-bit process, where the predefined
; HKEY_CURRENT_USER handle is 0x80000001.
!macro CODEHANGAR_QUERY_USER_PATH_TYPE
  Push $0
  Push $1
  Push $2
  StrCpy $CodeHangarCommandPathValueType -1
  System::Call 'advapi32::RegOpenKeyExW(p 0x80000001, w "Environment", i 0, i 0x0001, *p .r0) i .r1'
  ${If} $1 != 0
    StrCpy $CodeHangarCommandPathStatus 0
  ${Else}
    StrCpy $2 0
    System::Call 'advapi32::RegQueryValueExW(p r0, w "Path", p 0, *i .r2, p 0, p 0) i .r1'
    System::Call 'advapi32::RegCloseKey(p r0)'
    ${If} $1 = 2
      StrCpy $CodeHangarCommandPathValueType 0
    ${ElseIf} $1 != 0
      StrCpy $CodeHangarCommandPathStatus 0
    ${ElseIf} $2 = 1
      StrCpy $CodeHangarCommandPathValueType 1
    ${ElseIf} $2 = 2
      StrCpy $CodeHangarCommandPathValueType 2
    ${Else}
      StrCpy $CodeHangarCommandPathStatus 0
    ${EndIf}
  ${EndIf}
  Pop $2
  Pop $1
  Pop $0
!macroend

; Read HKCU\Environment\Path without treating an absent value as corrupt. A
; present value of another type, a value ReadRegStr cannot represent, or a type
; change during the read is left untouched.
!macro CODEHANGAR_READ_USER_PATH
  StrCpy $CodeHangarCommandPathValuePresent 0
  StrCpy $CodeHangarCommandPathOriginal ""
  !insertmacro CODEHANGAR_QUERY_USER_PATH_TYPE
  ${If} $CodeHangarCommandPathStatus = 1
  ${AndIf} $CodeHangarCommandPathValueType != 0
    StrCpy $CodeHangarCommandPathValuePresent 1
    StrCpy $CodeHangarCommandPathObservedType $CodeHangarCommandPathValueType
    ClearErrors
    ReadRegStr $CodeHangarCommandPathOriginal HKCU "Environment" "Path"
    ${If} ${Errors}
      StrCpy $CodeHangarCommandPathStatus 0
    ${Else}
      !insertmacro CODEHANGAR_QUERY_USER_PATH_TYPE
      ${If} $CodeHangarCommandPathStatus = 1
      ${AndIf} $CodeHangarCommandPathValueType != $CodeHangarCommandPathObservedType
        StrCpy $CodeHangarCommandPathStatus 0
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend

!macro CODEHANGAR_WRITE_USER_PATH Value ValueType
  ClearErrors
  ${If} ${ValueType} = 1
    WriteRegStr HKCU "Environment" "Path" "${Value}"
  ${ElseIf} ${ValueType} = 2
    WriteRegExpandStr HKCU "Environment" "Path" "${Value}"
  ${Else}
    SetErrors
  ${EndIf}
!macroend

; Read the complete ownership receipt. A receipt from the old text-only format
; deliberately remains in place: without both types the hook cannot know how to
; restore PATH exactly and therefore must not guess.
!macro CODEHANGAR_READ_COMMAND_PATH_RECEIPT
  StrCpy $CodeHangarCommandPathReceiptValid 1
  ClearErrors
  ReadRegDWORD $7 HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "PriorPathValuePresent"
  ${If} ${Errors}
    StrCpy $CodeHangarCommandPathReceiptValid 0
  ${EndIf}
  ClearErrors
  ReadRegStr $CodeHangarCommandPathPriorValue HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "PriorPathValue"
  ${If} ${Errors}
    StrCpy $CodeHangarCommandPathReceiptValid 0
  ${EndIf}
  ClearErrors
  ReadRegStr $CodeHangarCommandPathOwnedValue HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "OwnedPathValue"
  ${If} ${Errors}
    StrCpy $CodeHangarCommandPathReceiptValid 0
  ${EndIf}
  ClearErrors
  ReadRegDWORD $CodeHangarCommandPathPriorType HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "PriorPathValueType"
  ${If} ${Errors}
    StrCpy $CodeHangarCommandPathReceiptValid 0
  ${EndIf}
  ClearErrors
  ReadRegDWORD $CodeHangarCommandPathOwnedType HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "OwnedPathValueType"
  ${If} ${Errors}
    StrCpy $CodeHangarCommandPathReceiptValid 0
  ${EndIf}
  ${If} $7 != 0
  ${AndIf} $7 != 1
    StrCpy $CodeHangarCommandPathReceiptValid 0
  ${EndIf}
  ${If} $7 = 0
    ${If} $CodeHangarCommandPathPriorType != 0
      StrCpy $CodeHangarCommandPathReceiptValid 0
    ${ElseIf} $CodeHangarCommandPathPriorValue != ""
      StrCpy $CodeHangarCommandPathReceiptValid 0
    ${EndIf}
  ${Else}
    ${If} $CodeHangarCommandPathPriorType != 1
    ${AndIf} $CodeHangarCommandPathPriorType != 2
      StrCpy $CodeHangarCommandPathReceiptValid 0
    ${EndIf}
  ${EndIf}
  ${If} $CodeHangarCommandPathOwnedType != 1
  ${AndIf} $CodeHangarCommandPathOwnedType != 2
    StrCpy $CodeHangarCommandPathReceiptValid 0
  ${EndIf}
  ${If} $CodeHangarCommandPathOwnedValue == ""
    StrCpy $CodeHangarCommandPathReceiptValid 0
  ${EndIf}
!macroend

; Count case-insensitive, whole PATH components. Empty components and every
; unknown component remain byte-for-byte present when the owned entry is later
; removed.
!macro CODEHANGAR_COUNT_COMMAND_PATH_ENTRY Entry
  StrCpy $CodeHangarCommandPathMatches 0
  StrCpy $CodeHangarCommandPathCursor "$CodeHangarCommandPathOriginal;"
  StrCpy $CodeHangarCommandPathSegment ""
  ${Do}
    StrCpy $0 $CodeHangarCommandPathCursor 1
    ${If} $0 == ""
      ${ExitDo}
    ${EndIf}
    StrCpy $CodeHangarCommandPathCursor $CodeHangarCommandPathCursor "" 1
    ${If} $0 == ";"
      ${If} $CodeHangarCommandPathSegment == "${Entry}"
        IntOp $CodeHangarCommandPathMatches $CodeHangarCommandPathMatches + 1
      ${EndIf}
      StrCpy $CodeHangarCommandPathSegment ""
    ${Else}
      StrCpy $CodeHangarCommandPathSegment "$CodeHangarCommandPathSegment$0"
    ${EndIf}
  ${Loop}
!macroend

!macro CODEHANGAR_BUILD_PATH_WITHOUT_ENTRY Entry
  StrCpy $CodeHangarCommandPathResult ""
  StrCpy $CodeHangarCommandPathFirst 1
  StrCpy $CodeHangarCommandPathCursor "$CodeHangarCommandPathOriginal;"
  StrCpy $CodeHangarCommandPathSegment ""
  ${Do}
    StrCpy $0 $CodeHangarCommandPathCursor 1
    ${If} $0 == ""
      ${ExitDo}
    ${EndIf}
    StrCpy $CodeHangarCommandPathCursor $CodeHangarCommandPathCursor "" 1
    ${If} $0 == ";"
      ${If} $CodeHangarCommandPathSegment != "${Entry}"
        ${If} $CodeHangarCommandPathFirst = 1
          StrCpy $CodeHangarCommandPathResult "$CodeHangarCommandPathSegment"
          StrCpy $CodeHangarCommandPathFirst 0
        ${Else}
          StrCpy $CodeHangarCommandPathResult "$CodeHangarCommandPathResult;$CodeHangarCommandPathSegment"
        ${EndIf}
      ${EndIf}
      StrCpy $CodeHangarCommandPathSegment ""
    ${Else}
      StrCpy $CodeHangarCommandPathSegment "$CodeHangarCommandPathSegment$0"
    ${EndIf}
  ${Loop}
!macroend

!macro CODEHANGAR_DELETE_EXACT_COMMAND_PATH_OWNER
  ReadRegStr $0 HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "OwnerInstallDirectory"
  ReadRegStr $1 HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "Entry"
  ReadRegStr $2 HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "OwnerProduct"
  ${If} $0 == "$INSTDIR"
  ${AndIf} $1 == "$INSTDIR"
  ${AndIf} $2 == "${PRODUCTNAME}"
    DeleteRegValue HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "OwnerInstallDirectory"
    DeleteRegValue HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "Entry"
    DeleteRegValue HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "OwnerProduct"
    DeleteRegValue HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "State"
    DeleteRegValue HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "PriorPathValuePresent"
    DeleteRegValue HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "PriorPathValue"
    DeleteRegValue HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "PriorPathValueType"
    DeleteRegValue HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "OwnedPathValue"
    DeleteRegValue HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "OwnedPathValueType"
    DeleteRegKey /ifempty HKCU "Software\JCOM Labs\Code Hangar\CommandPath"
  ${EndIf}
!macroend

!macro CODEHANGAR_INSTALL_COMMAND_PATH
  StrCpy $CodeHangarCommandPathStatus 1
  ${IfNot} ${FileExists} "$INSTDIR\code-hangar.exe"
    StrCpy $CodeHangarCommandPathStatus 0
    DetailPrint "The AI Connector's command is missing; refusing PATH registration."
  ${EndIf}

  ; A semicolon would turn one owned directory into multiple PATH components.
  StrCpy $CodeHangarCommandPathCursor "$INSTDIR"
  ${DoWhile} $CodeHangarCommandPathStatus = 1
    StrCpy $0 $CodeHangarCommandPathCursor 1
    ${If} $0 == ""
      ${ExitDo}
    ${EndIf}
    ${If} $0 == ";"
      StrCpy $CodeHangarCommandPathStatus 0
      DetailPrint "The AI Connector's install directory contains a PATH separator; refusing PATH registration."
      ${ExitDo}
    ${ElseIf} $0 == "%"
      ; A literal percent marker changes meaning when the user PATH is, or later
      ; becomes, REG_EXPAND_SZ. Refuse it instead of registering text that may
      ; resolve to a directory other than the installed executable.
      StrCpy $CodeHangarCommandPathStatus 0
      DetailPrint "The AI Connector's install directory contains an expandable-variable marker; refusing PATH registration."
      ${ExitDo}
    ${EndIf}
    StrCpy $CodeHangarCommandPathCursor $CodeHangarCommandPathCursor "" 1
  ${Loop}

  ${If} $CodeHangarCommandPathStatus = 1
    ReadRegStr $3 HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "OwnerInstallDirectory"
    ReadRegStr $4 HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "Entry"
    ReadRegStr $5 HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "OwnerProduct"
    ReadRegStr $6 HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "State"
    ${If} $3 != ""
    ${AndIf} $3 != "$INSTDIR"
      StrCpy $CodeHangarCommandPathStatus 0
      DetailPrint "Another AI Connector installation owns the Code Hangar command PATH entry; left untouched."
    ${ElseIf} $3 == "$INSTDIR"
      ${If} $4 != "$INSTDIR"
      ${OrIf} $5 != "${PRODUCTNAME}"
        StrCpy $CodeHangarCommandPathStatus 0
        DetailPrint "The AI Connector's command PATH ownership metadata is inconsistent; left untouched."
      ${ElseIf} $6 != "installed"
      ${AndIf} $6 != "installing"
        StrCpy $CodeHangarCommandPathStatus 0
        DetailPrint "The AI Connector's command PATH ownership state is invalid; left untouched."
      ${Else}
        !insertmacro CODEHANGAR_READ_COMMAND_PATH_RECEIPT
        ${If} $CodeHangarCommandPathReceiptValid != 1
          StrCpy $CodeHangarCommandPathStatus 0
          DetailPrint "The AI Connector's command PATH ownership receipt has no exact registry types; PATH and the legacy receipt were left untouched for manual repair."
        ${EndIf}
      ${EndIf}
    ${ElseIf} $4 != ""
    ${OrIf} $5 != ""
    ${OrIf} $6 != ""
      StrCpy $CodeHangarCommandPathStatus 0
      DetailPrint "The AI Connector's command PATH ownership metadata has no verifiable owner; left untouched."
    ${EndIf}
  ${EndIf}

  ${If} $CodeHangarCommandPathStatus = 1
    !insertmacro CODEHANGAR_READ_USER_PATH
  ${EndIf}
  ${If} $CodeHangarCommandPathStatus = 1
    !insertmacro CODEHANGAR_COUNT_COMMAND_PATH_ENTRY "$INSTDIR"
    ${If} $CodeHangarCommandPathMatches > 1
      StrCpy $CodeHangarCommandPathStatus 0
      DetailPrint "The AI Connector's install directory occurs more than once in the user PATH; left untouched."
    ${ElseIf} $CodeHangarCommandPathMatches = 1
      ${If} $3 == "$INSTDIR"
        ClearErrors
        WriteRegStr HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "State" "installed"
        ${If} ${Errors}
          StrCpy $CodeHangarCommandPathStatus 0
        ${Else}
          ClearErrors
          ReadRegStr $0 HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "State"
          ${If} ${Errors}
            StrCpy $CodeHangarCommandPathStatus 0
          ${ElseIf} $0 != "installed"
            StrCpy $CodeHangarCommandPathStatus 0
          ${EndIf}
        ${EndIf}
      ${Else}
        ; The person or another tool already owns this exact entry. It is
        ; callable, and this installation deliberately does not claim it.
        DetailPrint "The AI Connector's install directory is already present in the user PATH; ownership left unchanged."
      ${EndIf}
    ${Else}
      ${If} $CodeHangarCommandPathOriginal == ""
        StrCpy $CodeHangarCommandPathResult "$INSTDIR"
      ${Else}
        StrCpy $0 $CodeHangarCommandPathOriginal 1 -1
        ${If} $0 == ";"
          StrCpy $CodeHangarCommandPathResult "$CodeHangarCommandPathOriginal$INSTDIR"
        ${Else}
          StrCpy $CodeHangarCommandPathResult "$CodeHangarCommandPathOriginal;$INSTDIR"
        ${EndIf}
      ${EndIf}
      StrLen $0 $CodeHangarCommandPathOriginal
      StrLen $1 $INSTDIR
      StrLen $2 $CodeHangarCommandPathResult
      IntOp $1 $1 + $0
      ${If} $CodeHangarCommandPathOriginal != ""
      ${AndIf} $CodeHangarCommandPathOriginal != ";"
        StrCpy $0 $CodeHangarCommandPathOriginal 1 -1
        ${If} $0 != ";"
          IntOp $1 $1 + 1
        ${EndIf}
      ${EndIf}
      ${If} $2 != $1
        StrCpy $CodeHangarCommandPathStatus 0
        DetailPrint "User PATH exceeds the installer's safe string bound; left untouched."
      ${Else}
        StrCpy $CodeHangarCommandPathPriorType $CodeHangarCommandPathValueType
        StrCpy $CodeHangarCommandPathOwnedType $CodeHangarCommandPathValueType
        ${If} $CodeHangarCommandPathValuePresent = 0
          ; A newly created PATH value uses the Windows-standard expandable
          ; string type. Existing REG_SZ and REG_EXPAND_SZ values keep their
          ; exact original type.
          StrCpy $CodeHangarCommandPathOwnedType 2
        ${EndIf}
        ClearErrors
        WriteRegStr HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "OwnerInstallDirectory" "$INSTDIR"
        WriteRegStr HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "Entry" "$INSTDIR"
        WriteRegStr HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "OwnerProduct" "${PRODUCTNAME}"
        WriteRegStr HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "State" "installing"
        WriteRegDWORD HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "PriorPathValuePresent" $CodeHangarCommandPathValuePresent
        WriteRegStr HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "PriorPathValue" "$CodeHangarCommandPathOriginal"
        WriteRegDWORD HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "PriorPathValueType" $CodeHangarCommandPathPriorType
        WriteRegStr HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "OwnedPathValue" "$CodeHangarCommandPathResult"
        WriteRegDWORD HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "OwnedPathValueType" $CodeHangarCommandPathOwnedType
        ${If} ${Errors}
          StrCpy $CodeHangarCommandPathStatus 0
          !insertmacro CODEHANGAR_DELETE_EXACT_COMMAND_PATH_OWNER
        ${Else}
          !insertmacro CODEHANGAR_WRITE_USER_PATH "$CodeHangarCommandPathResult" $CodeHangarCommandPathOwnedType
          ${If} ${Errors}
            StrCpy $CodeHangarCommandPathStatus 0
          ${Else}
            !insertmacro CODEHANGAR_READ_USER_PATH
            ${If} $CodeHangarCommandPathStatus != 1
              StrCpy $CodeHangarCommandPathStatus 0
            ${ElseIf} $CodeHangarCommandPathValuePresent != 1
              StrCpy $CodeHangarCommandPathStatus 0
            ${ElseIf} $CodeHangarCommandPathOriginal != $CodeHangarCommandPathResult
              StrCpy $CodeHangarCommandPathStatus 0
            ${ElseIf} $CodeHangarCommandPathValueType != $CodeHangarCommandPathOwnedType
              StrCpy $CodeHangarCommandPathStatus 0
            ${Else}
              ClearErrors
              WriteRegStr HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "State" "installed"
              ${If} ${Errors}
                StrCpy $CodeHangarCommandPathStatus 0
              ${Else}
                ClearErrors
                ReadRegStr $0 HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "State"
                ${If} ${Errors}
                  StrCpy $CodeHangarCommandPathStatus 0
                ${ElseIf} $0 != "installed"
                  StrCpy $CodeHangarCommandPathStatus 0
                ${Else}
                  !insertmacro CODEHANGAR_NOTIFY_ENVIRONMENT
                ${EndIf}
              ${EndIf}
            ${EndIf}
          ${EndIf}
        ${EndIf}
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend

!macro CODEHANGAR_UNINSTALL_COMMAND_PATH
  StrCpy $CodeHangarCommandPathStatus 1
  ReadRegStr $3 HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "OwnerInstallDirectory"
  ReadRegStr $4 HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "Entry"
  ReadRegStr $5 HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "OwnerProduct"
  ReadRegStr $6 HKCU "Software\JCOM Labs\Code Hangar\CommandPath" "State"
  ${If} $3 != "$INSTDIR"
  ${OrIf} $4 != "$INSTDIR"
  ${OrIf} $5 != "${PRODUCTNAME}"
  ${OrIf} $6 != "installed"
    ; Unknown, incomplete or another installation's ownership survives.
    StrCpy $CodeHangarCommandPathStatus 0
  ${Else}
    !insertmacro CODEHANGAR_READ_COMMAND_PATH_RECEIPT
    ${If} $CodeHangarCommandPathReceiptValid != 1
      ; A text-only legacy or corrupt receipt cannot prove which registry type
      ; to restore. Preserve it and PATH for explicit manual repair.
      StrCpy $CodeHangarCommandPathStatus 0
      DetailPrint "The AI Connector's command PATH ownership receipt has no exact registry types; PATH and the receipt were preserved for manual repair."
    ${EndIf}
  ${EndIf}
  ${If} $CodeHangarCommandPathStatus = 1
    !insertmacro CODEHANGAR_READ_USER_PATH
  ${EndIf}
  ${If} $CodeHangarCommandPathStatus = 1
    ${If} $CodeHangarCommandPathValuePresent = 1
    ${AndIf} $CodeHangarCommandPathOriginal == $CodeHangarCommandPathOwnedValue
    ${AndIf} $CodeHangarCommandPathValueType = $CodeHangarCommandPathOwnedType
      ; No outside edit occurred: restore the exact text, registry type and
      ; presence, including empty components and trailing separators.
      ${If} $7 = 0
        ClearErrors
        DeleteRegValue HKCU "Environment" "Path"
      ${Else}
        !insertmacro CODEHANGAR_WRITE_USER_PATH "$CodeHangarCommandPathPriorValue" $CodeHangarCommandPathPriorType
      ${EndIf}
      ${IfNot} ${Errors}
        !insertmacro CODEHANGAR_READ_USER_PATH
        ${If} $CodeHangarCommandPathStatus = 1
          ${If} $7 = 0
            ${If} $CodeHangarCommandPathValuePresent = 0
            ${AndIf} $CodeHangarCommandPathValueType = 0
              !insertmacro CODEHANGAR_DELETE_EXACT_COMMAND_PATH_OWNER
              !insertmacro CODEHANGAR_NOTIFY_ENVIRONMENT
            ${EndIf}
          ${ElseIf} $CodeHangarCommandPathValuePresent != 1
            DetailPrint "Could not verify the exact restored user PATH; ownership receipt preserved."
          ${ElseIf} $CodeHangarCommandPathOriginal != $CodeHangarCommandPathPriorValue
            DetailPrint "Could not verify the exact restored user PATH; ownership receipt preserved."
          ${ElseIf} $CodeHangarCommandPathValueType != $CodeHangarCommandPathPriorType
            DetailPrint "Could not verify the exact restored user PATH type; ownership receipt preserved."
          ${Else}
            !insertmacro CODEHANGAR_DELETE_EXACT_COMMAND_PATH_OWNER
            !insertmacro CODEHANGAR_NOTIFY_ENVIRONMENT
          ${EndIf}
        ${EndIf}
      ${EndIf}
    ${Else}
      !insertmacro CODEHANGAR_COUNT_COMMAND_PATH_ENTRY "$INSTDIR"
      ${If} $CodeHangarCommandPathMatches = 0
        !insertmacro CODEHANGAR_DELETE_EXACT_COMMAND_PATH_OWNER
      ${ElseIf} $CodeHangarCommandPathMatches > 1
        ; Identical entries are indistinguishable after outside edits. Preserve
        ; all of them and the owner receipt rather than delete a person's entry.
        DetailPrint "Ambiguous duplicate AI Connector PATH entries were preserved for manual review."
      ${Else}
        ; An outside editor changed the text or registry type. Remove only the
        ; one owned component and preserve the current value's type and
        ; presence, even when the remaining text is empty.
        StrCpy $CodeHangarCommandPathObservedType $CodeHangarCommandPathValueType
        !insertmacro CODEHANGAR_BUILD_PATH_WITHOUT_ENTRY "$INSTDIR"
        !insertmacro CODEHANGAR_WRITE_USER_PATH "$CodeHangarCommandPathResult" $CodeHangarCommandPathObservedType
        ${IfNot} ${Errors}
          !insertmacro CODEHANGAR_READ_USER_PATH
          ${If} $CodeHangarCommandPathStatus != 1
            DetailPrint "Could not verify the user PATH after removing the AI Connector; ownership receipt preserved."
          ${ElseIf} $CodeHangarCommandPathValuePresent != 1
            DetailPrint "Could not verify the user PATH presence after removing the AI Connector; ownership receipt preserved."
          ${ElseIf} $CodeHangarCommandPathOriginal != $CodeHangarCommandPathResult
            DetailPrint "Could not verify the user PATH after removing the AI Connector; ownership receipt preserved."
          ${ElseIf} $CodeHangarCommandPathValueType != $CodeHangarCommandPathObservedType
            DetailPrint "Could not verify the user PATH type after removing the AI Connector; ownership receipt preserved."
          ${Else}
            !insertmacro CODEHANGAR_DELETE_EXACT_COMMAND_PATH_OWNER
            !insertmacro CODEHANGAR_NOTIFY_ENVIRONMENT
          ${EndIf}
        ${EndIf}
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend
!endif

; Tauri gives newly created Start menu/Desktop shortcuts ${BUNDLEID}, but an
; existing pinned shortcut can survive an edition/path upgrade without that
; property. Repair metadata only when the shortcut still targets this exact
; installed executable; never create, pin, unpin or retarget anything here.
!macro CODEHANGAR_REPAIR_OWNED_SHORTCUT_APP_ID ShortcutPath
  !insertmacro IsShortcutTarget "${ShortcutPath}" "$CodeHangarShellExecutable"
  Pop $0
  ${If} $0 = 1
    !insertmacro SetLnkAppUserModelId "${ShortcutPath}"
  ${EndIf}
!macroend

!macro CODEHANGAR_REGISTER_MARKDOWN
  WriteRegStr HKCU "Software\RegisteredApplications" "Code Hangar" "Software\JCOM Labs\Code Hangar\Capabilities"
  WriteRegStr HKCU "Software\JCOM Labs\Code Hangar\Capabilities" "ApplicationName" "Code Hangar"
  WriteRegStr HKCU "Software\JCOM Labs\Code Hangar\Capabilities" "ApplicationDescription" "Find, read and safely clean up your AI coding projects"
  WriteRegStr HKCU "Software\JCOM Labs\Code Hangar\Capabilities\FileAssociations" ".md" "CodeHangar.Markdown"
  WriteRegStr HKCU "Software\JCOM Labs\Code Hangar\Capabilities\FileAssociations" ".markdown" "CodeHangar.Markdown"
  WriteRegStr HKCU "Software\JCOM Labs\Code Hangar\Capabilities\FileAssociations" ".mdx" "CodeHangar.Markdown"

  WriteRegStr HKCU "Software\Classes\.md\OpenWithProgids" "CodeHangar.Markdown" ""
  WriteRegStr HKCU "Software\Classes\.markdown\OpenWithProgids" "CodeHangar.Markdown" ""
  WriteRegStr HKCU "Software\Classes\.mdx\OpenWithProgids" "CodeHangar.Markdown" ""
  WriteRegStr HKCU "Software\Classes\CodeHangar.Markdown" "" "Markdown document"
  WriteRegStr HKCU "Software\Classes\CodeHangar.Markdown" "FriendlyTypeName" "Markdown document"
  WriteRegStr HKCU "Software\Classes\CodeHangar.Markdown\DefaultIcon" "" "$\"$CodeHangarShellExecutable$\",0"
  WriteRegStr HKCU "Software\Classes\CodeHangar.Markdown\shell\open\command" "" "$\"$CodeHangarShellExecutable$\" $\"%1$\""
!macroend

!macro CODEHANGAR_UNREGISTER_MARKDOWN
  ; Delete only values whose exact bytes still describe this executable, then
  ; remove empty leaves. Unknown values/subkeys survive for manual review.
  ReadRegStr $5 HKCU "Software\Classes\CodeHangar.Markdown\shell\open\command" ""
  StrCpy $6 "$\"$CodeHangarShellExecutable$\" $\"%1$\""
  ${If} $5 == $6
    DeleteRegValue HKCU "Software\Classes\CodeHangar.Markdown\shell\open\command" ""
  ${EndIf}
  DeleteRegKey /ifempty HKCU "Software\Classes\CodeHangar.Markdown\shell\open\command"
  DeleteRegKey /ifempty HKCU "Software\Classes\CodeHangar.Markdown\shell\open"
  DeleteRegKey /ifempty HKCU "Software\Classes\CodeHangar.Markdown\shell"
  ReadRegStr $5 HKCU "Software\Classes\CodeHangar.Markdown\DefaultIcon" ""
  StrCpy $6 "$\"$CodeHangarShellExecutable$\",0"
  ${If} $5 == $6
    DeleteRegValue HKCU "Software\Classes\CodeHangar.Markdown\DefaultIcon" ""
  ${EndIf}
  DeleteRegKey /ifempty HKCU "Software\Classes\CodeHangar.Markdown\DefaultIcon"
  ReadRegStr $5 HKCU "Software\Classes\CodeHangar.Markdown" ""
  ${If} $5 == "Markdown document"
    DeleteRegValue HKCU "Software\Classes\CodeHangar.Markdown" ""
  ${EndIf}
  ReadRegStr $5 HKCU "Software\Classes\CodeHangar.Markdown" "FriendlyTypeName"
  ${If} $5 == "Markdown document"
    DeleteRegValue HKCU "Software\Classes\CodeHangar.Markdown" "FriendlyTypeName"
  ${EndIf}
  DeleteRegKey /ifempty HKCU "Software\Classes\CodeHangar.Markdown"

  ReadRegStr $5 HKCU "Software\JCOM Labs\Code Hangar\Capabilities\FileAssociations" ".md"
  ${If} $5 == "CodeHangar.Markdown"
    DeleteRegValue HKCU "Software\JCOM Labs\Code Hangar\Capabilities\FileAssociations" ".md"
  ${EndIf}
  ReadRegStr $5 HKCU "Software\JCOM Labs\Code Hangar\Capabilities\FileAssociations" ".markdown"
  ${If} $5 == "CodeHangar.Markdown"
    DeleteRegValue HKCU "Software\JCOM Labs\Code Hangar\Capabilities\FileAssociations" ".markdown"
  ${EndIf}
  ReadRegStr $5 HKCU "Software\JCOM Labs\Code Hangar\Capabilities\FileAssociations" ".mdx"
  ${If} $5 == "CodeHangar.Markdown"
    DeleteRegValue HKCU "Software\JCOM Labs\Code Hangar\Capabilities\FileAssociations" ".mdx"
  ${EndIf}
  DeleteRegKey /ifempty HKCU "Software\JCOM Labs\Code Hangar\Capabilities\FileAssociations"
  ReadRegStr $5 HKCU "Software\JCOM Labs\Code Hangar\Capabilities" "ApplicationName"
  ${If} $5 == "Code Hangar"
    DeleteRegValue HKCU "Software\JCOM Labs\Code Hangar\Capabilities" "ApplicationName"
  ${EndIf}
  ReadRegStr $5 HKCU "Software\JCOM Labs\Code Hangar\Capabilities" "ApplicationDescription"
  ${If} $5 == "Find, read and safely clean up your AI coding projects"
    DeleteRegValue HKCU "Software\JCOM Labs\Code Hangar\Capabilities" "ApplicationDescription"
  ${EndIf}
  DeleteRegKey /ifempty HKCU "Software\JCOM Labs\Code Hangar\Capabilities"
  ReadRegStr $5 HKCU "Software\RegisteredApplications" "Code Hangar"
  ${If} $5 == "Software\JCOM Labs\Code Hangar\Capabilities"
    DeleteRegValue HKCU "Software\RegisteredApplications" "Code Hangar"
  ${EndIf}
  ; These shared-key values have no payload (REG_NONE). The exact fixed name is
  ; the owned datum; sibling values and their parent keys are never removed.
  DeleteRegValue HKCU "Software\Classes\.md\OpenWithProgids" "CodeHangar.Markdown"
  DeleteRegValue HKCU "Software\Classes\.markdown\OpenWithProgids" "CodeHangar.Markdown"
  DeleteRegValue HKCU "Software\Classes\.mdx\OpenWithProgids" "CodeHangar.Markdown"
!macroend

!macro CODEHANGAR_REGISTER_CONTEXT_MENU
  WriteRegStr HKCU "Software\Classes\SystemFileAssociations\text\shell\CodeHangar" "" "Open in Code Hangar"
  WriteRegStr HKCU "Software\Classes\SystemFileAssociations\text\shell\CodeHangar" "Icon" "$\"$CodeHangarShellExecutable$\",0"
  WriteRegStr HKCU "Software\Classes\SystemFileAssociations\text\shell\CodeHangar\command" "" "$\"$CodeHangarShellExecutable$\" $\"%1$\""
  WriteRegStr HKCU "Software\Classes\SystemFileAssociations\.md\shell\CodeHangar" "" "Open in Code Hangar"
  WriteRegStr HKCU "Software\Classes\SystemFileAssociations\.md\shell\CodeHangar" "Icon" "$\"$CodeHangarShellExecutable$\",0"
  WriteRegStr HKCU "Software\Classes\SystemFileAssociations\.md\shell\CodeHangar\command" "" "$\"$CodeHangarShellExecutable$\" $\"%1$\""
  WriteRegStr HKCU "Software\Classes\SystemFileAssociations\.markdown\shell\CodeHangar" "" "Open in Code Hangar"
  WriteRegStr HKCU "Software\Classes\SystemFileAssociations\.markdown\shell\CodeHangar" "Icon" "$\"$CodeHangarShellExecutable$\",0"
  WriteRegStr HKCU "Software\Classes\SystemFileAssociations\.markdown\shell\CodeHangar\command" "" "$\"$CodeHangarShellExecutable$\" $\"%1$\""
  WriteRegStr HKCU "Software\Classes\SystemFileAssociations\.mdx\shell\CodeHangar" "" "Open in Code Hangar"
  WriteRegStr HKCU "Software\Classes\SystemFileAssociations\.mdx\shell\CodeHangar" "Icon" "$\"$CodeHangarShellExecutable$\",0"
  WriteRegStr HKCU "Software\Classes\SystemFileAssociations\.mdx\shell\CodeHangar\command" "" "$\"$CodeHangarShellExecutable$\" $\"%1$\""
  WriteRegStr HKCU "Software\Classes\Directory\shell\CodeHangar" "" "Open folder in Code Hangar"
  WriteRegStr HKCU "Software\Classes\Directory\shell\CodeHangar" "Icon" "$\"$CodeHangarShellExecutable$\",0"
  WriteRegStr HKCU "Software\Classes\Directory\shell\CodeHangar\command" "" "$\"$CodeHangarShellExecutable$\" $\"%1$\""
  WriteRegStr HKCU "Software\Classes\Directory\Background\shell\CodeHangar" "" "Open folder in Code Hangar"
  WriteRegStr HKCU "Software\Classes\Directory\Background\shell\CodeHangar" "Icon" "$\"$CodeHangarShellExecutable$\",0"
  WriteRegStr HKCU "Software\Classes\Directory\Background\shell\CodeHangar\command" "" "$\"$CodeHangarShellExecutable$\" $\"%V$\""
!macroend

!macro CODEHANGAR_UNREGISTER_CONTEXT_KEY KeyPath Label Placeholder
  ReadRegStr $5 HKCU "${KeyPath}\command" ""
  StrCpy $6 "$\"$CodeHangarShellExecutable$\" $\"${Placeholder}$\""
  ${If} $5 == $6
    DeleteRegValue HKCU "${KeyPath}\command" ""
  ${EndIf}
  DeleteRegKey /ifempty HKCU "${KeyPath}\command"
  ReadRegStr $5 HKCU "${KeyPath}" "Icon"
  StrCpy $6 "$\"$CodeHangarShellExecutable$\",0"
  ${If} $5 == $6
    DeleteRegValue HKCU "${KeyPath}" "Icon"
  ${EndIf}
  ReadRegStr $5 HKCU "${KeyPath}" ""
  ${If} $5 == "${Label}"
    DeleteRegValue HKCU "${KeyPath}" ""
  ${EndIf}
  DeleteRegKey /ifempty HKCU "${KeyPath}"
!macroend

!macro CODEHANGAR_UNREGISTER_CONTEXT_MENU
  !insertmacro CODEHANGAR_UNREGISTER_CONTEXT_KEY "Software\Classes\SystemFileAssociations\text\shell\CodeHangar" "Open in Code Hangar" "%1"
  !insertmacro CODEHANGAR_UNREGISTER_CONTEXT_KEY "Software\Classes\SystemFileAssociations\.md\shell\CodeHangar" "Open in Code Hangar" "%1"
  !insertmacro CODEHANGAR_UNREGISTER_CONTEXT_KEY "Software\Classes\SystemFileAssociations\.markdown\shell\CodeHangar" "Open in Code Hangar" "%1"
  !insertmacro CODEHANGAR_UNREGISTER_CONTEXT_KEY "Software\Classes\SystemFileAssociations\.mdx\shell\CodeHangar" "Open in Code Hangar" "%1"
  !insertmacro CODEHANGAR_UNREGISTER_CONTEXT_KEY "Software\Classes\Directory\shell\CodeHangar" "Open folder in Code Hangar" "%1"
  !insertmacro CODEHANGAR_UNREGISTER_CONTEXT_KEY "Software\Classes\Directory\Background\shell\CodeHangar" "Open folder in Code Hangar" "%V"
!macroend

; Viewer's old copies (old-copies) and drafts (viewer-drafts) are the person's
; own text, not Code Hangar's: "Delete the
; application data" never deletes them. They are moved aside before the
; application data folder is removed, and put back after, and the uninstaller
; says where they are. When they can't be moved aside, no application data is
; deleted at all.
!macro CODEHANGAR_MOVE_VIEWER_FILES_ASIDE
  ClearErrors
  ${If} ${FileExists} "$APPDATA\${BUNDLEID}\old-copies\*.*"
  ${OrIf} ${FileExists} "$APPDATA\${BUNDLEID}\viewer-drafts\*.*"
    ${If} ${FileExists} "$APPDATA\${BUNDLEID}.viewer-files\*.*"
      ; A folder left by an earlier uninstall: never mixed or replaced.
      SetErrors
    ${Else}
      CreateDirectory "$APPDATA\${BUNDLEID}.viewer-files"
      StrCpy $CodeHangarViewerFilesMoved 1
      ${If} ${FileExists} "$APPDATA\${BUNDLEID}\old-copies\*.*"
        Rename "$APPDATA\${BUNDLEID}\old-copies" "$APPDATA\${BUNDLEID}.viewer-files\old-copies"
      ${EndIf}
      ${IfNot} ${Errors}
        ${If} ${FileExists} "$APPDATA\${BUNDLEID}\viewer-drafts\*.*"
          Rename "$APPDATA\${BUNDLEID}\viewer-drafts" "$APPDATA\${BUNDLEID}.viewer-files\viewer-drafts"
        ${EndIf}
      ${EndIf}
    ${EndIf}
    ${If} ${Errors}
      StrCpy $DeleteAppDataCheckboxState 0
      MessageBox MB_OK|MB_ICONEXCLAMATION "Code Hangar couldn't set aside the old copies and drafts Viewer keeps for your files, so it won't delete any application data. The app itself is still removed; its data stays in $APPDATA\${BUNDLEID}." /SD IDOK
    ${EndIf}
  ${EndIf}
!macroend

!macro CODEHANGAR_PUT_VIEWER_FILES_BACK
  ${If} $CodeHangarViewerFilesMoved = 1
    ClearErrors
    CreateDirectory "$APPDATA\${BUNDLEID}"
    ${If} ${FileExists} "$APPDATA\${BUNDLEID}.viewer-files\old-copies\*.*"
      Rename "$APPDATA\${BUNDLEID}.viewer-files\old-copies" "$APPDATA\${BUNDLEID}\old-copies"
    ${EndIf}
    ${If} ${FileExists} "$APPDATA\${BUNDLEID}.viewer-files\viewer-drafts\*.*"
      Rename "$APPDATA\${BUNDLEID}.viewer-files\viewer-drafts" "$APPDATA\${BUNDLEID}\viewer-drafts"
    ${EndIf}
    ; Removed only when empty.
    RMDir "$APPDATA\${BUNDLEID}.viewer-files"
    ${If} ${Errors}
      MessageBox MB_OK|MB_ICONINFORMATION "The old copies and drafts Viewer keeps for your files weren't deleted: they're your text. They're in $APPDATA\${BUNDLEID}.viewer-files. Delete that folder yourself if you don't need them." /SD IDOK
    ${ElseIf} $DeleteAppDataCheckboxState = 1
      MessageBox MB_OK|MB_ICONINFORMATION "The old copies and drafts Viewer keeps for your files weren't deleted: they're your text. They're still in $APPDATA\${BUNDLEID}, and Code Hangar finds them again if you install it later. Delete the old-copies and viewer-drafts folders there if you don't need them." /SD IDOK
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro CODEHANGAR_INSTALL_PINNED_WEBVIEW2
  StrCpy $CodeHangarMarkdownChoice 0
  StrCpy $CodeHangarContextChoice 0
  StrCpy $CodeHangarMarkdownWasEnabled 0
  StrCpy $CodeHangarContextWasEnabled 0
  ClearErrors
  ReadRegDWORD $CodeHangarMarkdownWasEnabled HKCU "Software\JCOM Labs\Code Hangar\ShellIntegration" "MarkdownEnabled"
  ClearErrors
  ReadRegDWORD $CodeHangarContextWasEnabled HKCU "Software\JCOM Labs\Code Hangar\ShellIntegration" "ContextMenuEnabled"
  StrCpy $CodeHangarMarkdownChoice $CodeHangarMarkdownWasEnabled
  StrCpy $CodeHangarContextChoice $CodeHangarContextWasEnabled

  ; Silent/passive installs preserve the existing preference and never surprise
  ; the user with a new Explorer integration.
  ${If} ${Silent}
  ${OrIf} $PassiveMode = 1
    Goto codehangar_choices_done
  ${EndIf}

  ${If} $CodeHangarMarkdownWasEnabled = 1
    MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON1 "Add Code Hangar to the Windows 'Open with' list for Markdown files (.md, .markdown and .mdx)?$\r$\n$\r$\nWindows still decides your default app. After installing, Code Hangar shows you where to change it if you want." IDYES codehangar_markdown_yes IDNO codehangar_markdown_no
  ${Else}
    MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Add Code Hangar to the Windows 'Open with' list for Markdown files (.md, .markdown and .mdx)?$\r$\n$\r$\nWindows still decides your default app. After installing, Code Hangar shows you where to change it if you want." IDYES codehangar_markdown_yes IDNO codehangar_markdown_no
  ${EndIf}
  codehangar_markdown_yes:
    StrCpy $CodeHangarMarkdownChoice 1
    Goto codehangar_context_question
  codehangar_markdown_no:
    StrCpy $CodeHangarMarkdownChoice 0

  codehangar_context_question:
  ${If} $CodeHangarContextWasEnabled = 1
    MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON1 "Add 'Open in Code Hangar' to the File Explorer right-click menu for text files and folders?$\r$\n$\r$\nIt's optional and only for your Windows account. You can remove it later in Code Hangar's Settings." IDYES codehangar_context_yes IDNO codehangar_context_no
  ${Else}
    MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "Add 'Open in Code Hangar' to the File Explorer right-click menu for text files and folders?$\r$\n$\r$\nIt's optional and only for your Windows account. You can remove it later in Code Hangar's Settings." IDYES codehangar_context_yes IDNO codehangar_context_no
  ${EndIf}
  codehangar_context_yes:
    StrCpy $CodeHangarContextChoice 1
    Goto codehangar_choices_done
  codehangar_context_no:
    StrCpy $CodeHangarContextChoice 0

  codehangar_choices_done:
!macroend

!macro NSIS_HOOK_POSTINSTALL
  StrCpy $CodeHangarShellExecutable "$INSTDIR\${MAINBINARYNAME}.exe"
  !insertmacro CODEHANGAR_REPAIR_OWNED_SHORTCUT_APP_ID "$SMPROGRAMS\Code Hangar.lnk"
  !insertmacro CODEHANGAR_REPAIR_OWNED_SHORTCUT_APP_ID "$SMPROGRAMS\Code Hangar AI Connector.lnk"
  !insertmacro CODEHANGAR_REPAIR_OWNED_SHORTCUT_APP_ID "$DESKTOP\Code Hangar.lnk"
  !insertmacro CODEHANGAR_REPAIR_OWNED_SHORTCUT_APP_ID "$DESKTOP\Code Hangar AI Connector.lnk"
  !insertmacro CODEHANGAR_REPAIR_OWNED_SHORTCUT_APP_ID "$APPDATA\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar\Code Hangar.lnk"
  !insertmacro CODEHANGAR_REPAIR_OWNED_SHORTCUT_APP_ID "$APPDATA\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar\Code Hangar AI Connector.lnk"
  WriteRegStr HKCU "Software\JCOM Labs\Code Hangar\Installations\${PRODUCTNAME}" "Executable" "$CodeHangarShellExecutable"
  !insertmacro CODEHANGAR_LOCK_SHELL
  ${If} $9 = 1
    !ifdef CODEHANGAR_CONNECTOR_EDITION
      ; The app works without the command, so a PATH that can't be changed safely (a very
      ; long one, for instance) never ends the installation. It is said below.
      !insertmacro CODEHANGAR_INSTALL_COMMAND_PATH
    !endif
    ReadRegStr $7 HKCU "Software\JCOM Labs\Code Hangar\ShellIntegration" "OwnerExecutable"
    ; An absent owner is accepted only when the primary command values are also
    ; absent. Orphaned/unverifiable shell state is preserved for manual repair.
    StrCpy $6 0
    ${If} $7 == ""
      ReadRegStr $5 HKCU "Software\Classes\CodeHangar.Markdown\shell\open\command" ""
      ${If} $5 != ""
        StrCpy $6 1
      ${EndIf}
      ReadRegStr $5 HKCU "Software\Classes\SystemFileAssociations\text\shell\CodeHangar\command" ""
      ${If} $5 != ""
        StrCpy $6 1
      ${EndIf}
      ReadRegStr $5 HKCU "Software\Classes\Directory\shell\CodeHangar\command" ""
      ${If} $5 != ""
        StrCpy $6 1
      ${EndIf}
      ReadRegStr $5 HKCU "Software\RegisteredApplications" "Code Hangar"
      ${If} $5 != ""
        StrCpy $6 1
      ${EndIf}
    ${EndIf}

    ${If} $7 != ""
    ${AndIf} $7 != $CodeHangarShellExecutable
      MessageBox MB_OK|MB_ICONINFORMATION "Another installed Code Hangar owns the current File Explorer integration. This installation left that integration untouched; open the owning edition to change it." /SD IDOK
    ${ElseIf} $6 = 1
      MessageBox MB_OK|MB_ICONEXCLAMATION "Existing Code Hangar File Explorer entries have no verifiable owner. This installation left them untouched; repair or uninstall the edition that created them first." /SD IDOK
    ${Else}
      ; Claim before writing commands so an interrupted install remains owned
      ; and a later repair by this exact executable is safe.
      ${If} $CodeHangarMarkdownChoice = 1
      ${OrIf} $CodeHangarContextChoice = 1
        WriteRegStr HKCU "Software\JCOM Labs\Code Hangar\ShellIntegration" "OwnerExecutable" "$CodeHangarShellExecutable"
      ${EndIf}

      ${If} $CodeHangarMarkdownChoice = 1
        !insertmacro CODEHANGAR_REGISTER_MARKDOWN
        WriteRegDWORD HKCU "Software\JCOM Labs\Code Hangar\ShellIntegration" "MarkdownEnabled" 1
        ${If} $CodeHangarMarkdownWasEnabled <> 1
          WriteRegDWORD HKCU "Software\JCOM Labs\Code Hangar\ShellIntegration" "DefaultGuidePending" 1
        ${EndIf}
      ${Else}
        ; The exact-owner macro preserves every unexpected value/subkey.
        ${If} $7 == $CodeHangarShellExecutable
          !insertmacro CODEHANGAR_UNREGISTER_MARKDOWN
        ${EndIf}
        WriteRegDWORD HKCU "Software\JCOM Labs\Code Hangar\ShellIntegration" "MarkdownEnabled" 0
        WriteRegDWORD HKCU "Software\JCOM Labs\Code Hangar\ShellIntegration" "DefaultGuidePending" 0
      ${EndIf}

      ${If} $CodeHangarContextChoice = 1
        !insertmacro CODEHANGAR_REGISTER_CONTEXT_MENU
        WriteRegDWORD HKCU "Software\JCOM Labs\Code Hangar\ShellIntegration" "ContextMenuEnabled" 1
      ${Else}
        ${If} $7 == $CodeHangarShellExecutable
          !insertmacro CODEHANGAR_UNREGISTER_CONTEXT_MENU
        ${EndIf}
        WriteRegDWORD HKCU "Software\JCOM Labs\Code Hangar\ShellIntegration" "ContextMenuEnabled" 0
      ${EndIf}

      ${If} $CodeHangarMarkdownChoice <> 1
      ${AndIf} $CodeHangarContextChoice <> 1
      ${AndIf} $7 == $CodeHangarShellExecutable
        ReadRegStr $5 HKCU "Software\JCOM Labs\Code Hangar\ShellIntegration" "OwnerExecutable"
        ${If} $5 == $CodeHangarShellExecutable
          DeleteRegValue HKCU "Software\JCOM Labs\Code Hangar\ShellIntegration" "OwnerExecutable"
        ${EndIf}
      ${EndIf}
    ${EndIf}
    !insertmacro CODEHANGAR_UNLOCK_SHELL
    !ifdef CODEHANGAR_CONNECTOR_EDITION
      ; Only now: another installer waits for the lock while the person reads this.
      ${If} $CodeHangarCommandPathStatus != 1
        DetailPrint "The code-hangar command couldn't be added to your PATH safely. Your existing PATH entries were kept."
        ${If} $UpdateMode <> 1
          MessageBox MB_OK|MB_ICONINFORMATION "Code Hangar AI Connector is installed, but its code-hangar command couldn't be added to your PATH safely. Your existing PATH entries were kept.$\r$\n$\r$\nTo use the command by name in a terminal, add this folder to your PATH yourself:$\r$\n$INSTDIR$\r$\n$\r$\nIf you already added it, there's nothing to do." /SD IDOK
        ${EndIf}
      ${EndIf}
    !endif
  ${Else}
    !ifdef CODEHANGAR_CONNECTOR_EDITION
      MessageBox MB_OK|MB_ICONEXCLAMATION "Code Hangar couldn't lock the Windows File Explorer settings safely. The app was installed, but the existing File Explorer integration and your PATH were left untouched, so the code-hangar command may not be found by name." /SD IDOK
    !else
    MessageBox MB_OK|MB_ICONEXCLAMATION "Code Hangar couldn't lock the Windows File Explorer settings safely. The app was installed, but the existing File Explorer integration was left untouched." /SD IDOK
    !endif
  ${EndIf}
  !insertmacro CODEHANGAR_NOTIFY_SHELL
!macroend

; Both editions keep their data in the same folder. Removing one with "delete the application
; data" ticked would take the other's project list, old copies and settings with it.
!macro CODEHANGAR_KEEP_DATA_OF_OTHER_EDITION EDITION
  ${If} $DeleteAppDataCheckboxState = 1
    ReadRegStr $1 HKCU "Software\JCOM Labs\Code Hangar\Installations\${EDITION}" "Executable"
    ${If} $1 != ""
    ${AndIf} $1 != "$INSTDIR\${MAINBINARYNAME}.exe"
    ${AndIf} ${FileExists} "$1"
      StrCpy $DeleteAppDataCheckboxState 0
      MessageBox MB_OK|MB_ICONINFORMATION "${EDITION} is still installed and uses the same application data, so the data stays. To delete it, uninstall ${EDITION} too and tick the box there." /SD IDOK
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  StrCpy $CodeHangarViewerFilesMoved 0
  ${If} $UpdateMode <> 1
    !insertmacro CODEHANGAR_KEEP_DATA_OF_OTHER_EDITION "Code Hangar"
    !insertmacro CODEHANGAR_KEEP_DATA_OF_OTHER_EDITION "Code Hangar AI Connector"
    ${If} $DeleteAppDataCheckboxState = 1
      !insertmacro CODEHANGAR_MOVE_VIEWER_FILES_ASIDE
    ${EndIf}

    !insertmacro CODEHANGAR_LOCK_SHELL
    ${If} $9 = 1
      !ifdef CODEHANGAR_CONNECTOR_EDITION
        !insertmacro CODEHANGAR_UNINSTALL_COMMAND_PATH
      !endif
      ; A user may have enabled resident startup later from Settings. Remove the
      ; Run value only when it still has the exact command being uninstalled.
      ReadRegStr $3 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Code Hangar"
      StrCpy $4 "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" --background"
      ${If} $3 == $4
        ReadRegStr $3 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Code Hangar"
        ${If} $3 == $4
          DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Code Hangar"
        ${EndIf}
      ${EndIf}

      ReadRegStr $5 HKCU "Software\JCOM Labs\Code Hangar\Installations\${PRODUCTNAME}" "Executable"
      ${If} $5 == "$INSTDIR\${MAINBINARYNAME}.exe"
        DeleteRegValue HKCU "Software\JCOM Labs\Code Hangar\Installations\${PRODUCTNAME}" "Executable"
      ${EndIf}
      DeleteRegKey /ifempty HKCU "Software\JCOM Labs\Code Hangar\Installations\${PRODUCTNAME}"
      ReadRegStr $0 HKCU "Software\JCOM Labs\Code Hangar\ShellIntegration" "OwnerExecutable"
      ${If} $0 == "$INSTDIR\${MAINBINARYNAME}.exe"
        StrCpy $CodeHangarShellExecutable ""
        ReadRegStr $1 HKCU "Software\JCOM Labs\Code Hangar\Installations\Code Hangar" "Executable"
        ${If} $1 != ""
        ${AndIf} $1 != "$INSTDIR\${MAINBINARYNAME}.exe"
        ${AndIf} ${FileExists} "$1"
          StrCpy $CodeHangarShellExecutable "$1"
        ${EndIf}
        ${If} $CodeHangarShellExecutable == ""
          ReadRegStr $2 HKCU "Software\JCOM Labs\Code Hangar\Installations\Code Hangar AI Connector" "Executable"
          ${If} $2 != ""
          ${AndIf} $2 != "$INSTDIR\${MAINBINARYNAME}.exe"
          ${AndIf} ${FileExists} "$2"
            StrCpy $CodeHangarShellExecutable "$2"
          ${EndIf}
        ${EndIf}

        ; Clean old exact values first. Empty-leaf deletion preserves extras.
        StrCpy $1 $CodeHangarShellExecutable
        StrCpy $CodeHangarShellExecutable "$INSTDIR\${MAINBINARYNAME}.exe"
        !insertmacro CODEHANGAR_UNREGISTER_MARKDOWN
        !insertmacro CODEHANGAR_UNREGISTER_CONTEXT_MENU
        StrCpy $CodeHangarShellExecutable $1
        ${If} $CodeHangarShellExecutable != ""
          ReadRegDWORD $CodeHangarMarkdownChoice HKCU "Software\JCOM Labs\Code Hangar\ShellIntegration" "MarkdownEnabled"
          ReadRegDWORD $CodeHangarContextChoice HKCU "Software\JCOM Labs\Code Hangar\ShellIntegration" "ContextMenuEnabled"
          ${If} $CodeHangarMarkdownChoice = 1
            !insertmacro CODEHANGAR_REGISTER_MARKDOWN
          ${EndIf}
          ${If} $CodeHangarContextChoice = 1
            !insertmacro CODEHANGAR_REGISTER_CONTEXT_MENU
          ${EndIf}
          ${If} $CodeHangarMarkdownChoice = 1
          ${OrIf} $CodeHangarContextChoice = 1
            WriteRegStr HKCU "Software\JCOM Labs\Code Hangar\ShellIntegration" "OwnerExecutable" "$CodeHangarShellExecutable"
          ${Else}
            DeleteRegValue HKCU "Software\JCOM Labs\Code Hangar\ShellIntegration" "OwnerExecutable"
          ${EndIf}
        ${Else}
          DeleteRegValue HKCU "Software\JCOM Labs\Code Hangar\ShellIntegration" "OwnerExecutable"
          DeleteRegValue HKCU "Software\JCOM Labs\Code Hangar\ShellIntegration" "MarkdownEnabled"
          DeleteRegValue HKCU "Software\JCOM Labs\Code Hangar\ShellIntegration" "ContextMenuEnabled"
          DeleteRegValue HKCU "Software\JCOM Labs\Code Hangar\ShellIntegration" "DefaultGuidePending"
          DeleteRegKey /ifempty HKCU "Software\JCOM Labs\Code Hangar\ShellIntegration"
        ${EndIf}
        !insertmacro CODEHANGAR_NOTIFY_SHELL
      ${EndIf}
      !insertmacro CODEHANGAR_UNLOCK_SHELL
    ${Else}
      MessageBox MB_OK|MB_ICONEXCLAMATION "Code Hangar couldn't lock the Windows File Explorer settings safely. The app was removed, but its registry entries were left for a later repair instead of risking another edition's settings." /SD IDOK
    ${EndIf}
    DeleteRegKey /ifempty HKCU "Software\JCOM Labs\Code Hangar\Installations"
    DeleteRegKey /ifempty HKCU "Software\JCOM Labs\Code Hangar"
    DeleteRegKey /ifempty HKCU "Software\JCOM Labs"
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  !insertmacro CODEHANGAR_PUT_VIEWER_FILES_BACK
!macroend
