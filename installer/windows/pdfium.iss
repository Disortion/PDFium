; PDFium — Inno Setup script (per-user setup EXE).
;
; PrivilegesRequired=lowest  -> never asks for admin: installs into the
; current user's %LOCALAPPDATA%\Programs, Start-menu shortcut under the
; user profile. Perfect for classroom/StarBoard accounts without admin.
;
; Build (see .github/workflows/release.yml), from installer/windows:
;   ISCC.exe /DPDFIUM_VERSION=1.0.0 /DPDFIUM_VERSION_TAG=v1.0.0 pdfium.iss

#ifndef PDFIUM_VERSION
  #define PDFIUM_VERSION "1.0.0"
#endif
#ifndef PDFIUM_VERSION_TAG
  #define PDFIUM_VERSION_TAG "v" + PDFIUM_VERSION
#endif

#define public AppName "PDFium"
#define public AppUrl "https://github.com/Disortion/PDFium"

[Setup]
AppId={{B9C64C2D-3E21-4F7A-8D11-6E0A4C2F5B77}
AppName={#AppName}
AppVersion={#PDFIUM_VERSION}
AppPublisher=Disortion
AppPublisherURL={#AppUrl}
AppSupportURL={#AppUrl}/issues
AppUpdatesURL={#AppUrl}/releases

; Never request elevation; offer the choice only if the user is an admin.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog

DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes

; 64-bit program files under {autopf} when running elevated (chosen install).
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible

OutputDir=..\..\dist
OutputBaseFilename=PDFium-Setup-{#PDFIUM_VERSION_TAG}
SetupIconFile=..\..\assets\icons\icon.ico
UninstallDisplayIcon={app}\pdfium-viewer.exe

WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
LicenseFile=..\..\LICENSE
MinVersion=10.0
; Register for "Open with" without taking over the user's default PDF app.
ChangesAssociations=yes

[Files]
Source: "..\..\dist\bin\pdfium-viewer.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\dist\bin\pdfium.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Additional shortcuts:"

[Icons]
Name: "{autoprograms}\{#AppName}\{#AppName}"; Filename: "{app}\pdfium-viewer.exe"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\pdfium-viewer.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Classes\.pdf\OpenWithProgids"; ValueType: string; ValueName: "PDFium.Document"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\Applications\pdfium-viewer.exe\SupportedTypes"; ValueType: string; ValueName: ".pdf"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\PDFium.Document"; ValueType: string; ValueName: ""; ValueData: "PDFium PDF document"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\PDFium.Document\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\pdfium-viewer.exe"",0"
Root: HKCU; Subkey: "Software\Classes\PDFium.Document\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\pdfium-viewer.exe"" ""%1"""

[Run]
Filename: "{app}\pdfium-viewer.exe"; Description: "Launch {#AppName}"; Flags: nowait postinstall skipifsilent

; Per-user settings (window size, theme) live in %LOCALAPPDATA%\PDFium and
; are deliberately NOT removed on uninstall — they are tiny and removing
; them would surprise users on reinstall.
