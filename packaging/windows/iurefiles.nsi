; Instalador de Windows, para el usuario y sin permisos de administrador. Lo arma empaquetar.sh.
; iureapps lo corre con /S y encuentra la app por su clave de Uninstall.
Unicode true
ManifestDPIAware true
SetCompressor /SOLID lzma
RequestExecutionLevel user

!include MUI2.nsh
!include LogicLib.nsh
!include x64.nsh
!include WinVer.nsh

!define CLAVE "Software\Microsoft\Windows\CurrentVersion\Uninstall\IureFiles"
!define ICONO "${RAIZ}\apps\iurefiles\assets\iurefiles.ico"

Name "IureFiles"
OutFile "${SALIDA}"
InstallDir "$LOCALAPPDATA\Programs\IureFiles"
InstallDirRegKey HKCU "${CLAVE}" "InstallLocation"
BrandingText "IureFiles ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "IureFiles"
VIAddVersionKey "FileDescription" "IureFiles"
VIAddVersionKey "CompanyName" "Iurefficient"
VIAddVersionKey "LegalCopyright" "Apache-2.0"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

!define MUI_ICON "${ICONO}"
!define MUI_UNICON "${ICONO}"
!define MUI_FINISHPAGE_RUN "$INSTDIR\iurefiles.exe"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
; Windows elige el idioma; si no es ninguno, el primero.
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Spanish"
!insertmacro MUI_LANGUAGE "SpanishInternational"

LangString VIEJO ${LANG_ENGLISH} "IureFiles needs 64-bit Windows 10 or later."
LangString VIEJO ${LANG_SPANISH} "IureFiles necesita Windows 10 o posterior, de 64 bits."
LangString VIEJO ${LANG_SPANISHINTERNATIONAL} "IureFiles necesita Windows 10 o posterior, de 64 bits."

Function .onInit
  ${IfNot} ${RunningX64}
  ${OrIfNot} ${AtLeastWin10}
    MessageBox MB_OK|MB_ICONSTOP "$(VIEJO)" /SD IDOK
    Abort
  ${EndIf}
FunctionEnd

; Un programa abierto no se puede borrar, pero sí cambiar de nombre: la ventana, o un asistente que lo usa
; por MCP, siguen con el anterior hasta que se cierran. El que quede se borra la próxima vez.
!macro Apartar
  Delete "$INSTDIR\iurefiles-anterior-*.exe"
  ClearErrors
  Delete "$INSTDIR\iurefiles.exe"
  ${If} ${Errors}
    System::Call "kernel32::GetTickCount() i .r0"
    Rename "$INSTDIR\iurefiles.exe" "$INSTDIR\iurefiles-anterior-$0.exe"
  ${EndIf}
!macroend

Section
  SetOutPath "$INSTDIR"
  !insertmacro Apartar
  ClearErrors
  File "${RAIZ}\target\release\iurefiles.exe"
  ${If} ${Errors}
    SetErrorLevel 2
    Abort
  ${EndIf}
  File "${RAIZ}\LICENSE"
  File "${RAIZ}\NOTICE"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\IureFiles.lnk" "$INSTDIR\iurefiles.exe"

  WriteRegStr HKCU "${CLAVE}" "DisplayName" "IureFiles"
  WriteRegStr HKCU "${CLAVE}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${CLAVE}" "DisplayIcon" "$INSTDIR\iurefiles.exe"
  WriteRegStr HKCU "${CLAVE}" "Publisher" "Iurefficient"
  WriteRegStr HKCU "${CLAVE}" "URLInfoAbout" "https://github.com/ellaguno/iurefiles"
  WriteRegStr HKCU "${CLAVE}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${CLAVE}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${CLAVE}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${CLAVE}" "NoModify" 1
  WriteRegDWORD HKCU "${CLAVE}" "NoRepair" 1
  SectionGetSize 0 $0
  WriteRegDWORD HKCU "${CLAVE}" "EstimatedSize" $0
SectionEnd

; El índice se queda: se borra desde la app (Ajustes, «Borrar todo el índice»).
Section Uninstall
  !insertmacro Apartar
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\NOTICE"
  Delete "$INSTDIR\uninstall.exe"
  Delete "$SMPROGRAMS\IureFiles.lnk"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${CLAVE}"
SectionEnd
