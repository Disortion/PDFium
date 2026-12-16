; Pdfora — Inno Setup script (per-user setup EXE).
;
; PrivilegesRequired=lowest  -> never asks for admin: installs into the
; current user's %LOCALAPPDATA%\Programs, Start-menu shortcut under the
; user profile. Perfect for classroom/StarBoard accounts without admin.
;
; The MuPDF engine is compiled into pdfora.exe — the installer ships one
; executable and licenses, nothing else.
;
; Build (see .github/workflows/release.yml), from installer/windows:
;   ISCC.exe /DPDFORA_VERSION=1.0.0 /DPDFORA_VERSION_TAG=v1.0.0 pdfora.iss
;
; AppId is carried over from the pre-rename PDFium installers so an
; upgrade-in-place works for existing machines.

#ifndef PDFORA_VERSION
  #define PDFORA_VERSION "1.0.0"
#endif
#ifndef PDFORA_VERSION_TAG
  #define PDFORA_VERSION_TAG "v" + PDFORA_VERSION
#endif

#define public AppName "Pdfora"
#define public AppUrl "https://github.com/Disortion/pdfora"

[Setup]
AppId={{B9C64C2D-3E21-4F7A-8D11-6E0A4C2F5B77}
AppName={#AppName}
AppVersion={#PDFORA_VERSION}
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
OutputBaseFilename=Pdfora-Setup-{#PDFORA_VERSION_TAG}
SetupIconFile=..\..\assets\icons\icon.ico
UninstallDisplayIcon={app}\pdfora.exe

WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
LicenseFile=..\..\LICENSE
MinVersion=10.0
; Register for "Open with" without taking over the user's default PDF app.
ChangesAssociations=yes

[Files]
Source: "..\..\dist\bin\pdfora.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\..\LICENSE.mupdf.txt"; DestDir: "{app}"; Flags: ignoreversion

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Additional shortcuts:"

[Icons]
Name: "{autoprograms}\{#AppName}\{#AppName}"; Filename: "{app}\pdfora.exe"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\pdfora.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Classes\.pdf\OpenWithProgids"; ValueType: string; ValueName: "Pdfora.Document"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\Applications\pdfora.exe\SupportedTypes"; ValueType: string; ValueName: ".pdf"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\Pdfora.Document"; ValueType: string; ValueName: ""; ValueData: "Pdfora PDF document"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\Pdfora.Document\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\pdfora.exe"",0"
Root: HKCU; Subkey: "Software\Classes\Pdfora.Document\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\pdfora.exe"" ""%1"""

[Run]
Filename: "{app}\pdfora.exe"; Description: "Launch {#AppName}"; Flags: nowait postinstall skipifsilent

; Per-user settings (window size, theme) live in %LOCALAPPDATA%\Pdfora and
; are deliberately NOT removed on uninstall — they are tiny and removing
; them would surprise users on reinstall.
