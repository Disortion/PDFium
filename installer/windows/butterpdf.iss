; ButterPDF — Inno Setup script (per-user setup EXE).
;
; PrivilegesRequired=lowest  -> never asks for admin: installs into the
; current user's %LOCALAPPDATA%\Programs, Start-menu shortcut under the
; user profile. Perfect for classroom/StarBoard accounts without admin.
;
; The MuPDF engine is compiled into butterpdf.exe — the installer ships one
; executable and licenses, nothing else.
;
; Build (see .github/workflows/release.yml), from installer/windows:
;   ISCC.exe /DBUTTERPDF_VERSION=1.0.0 /DBUTTERPDF_VERSION_TAG=v1.0.0 butterpdf.iss
;
; AppId is carried over from the pre-rename product's installers so an
; upgrade-in-place works for existing machines.

#ifndef BUTTERPDF_VERSION
  #define BUTTERPDF_VERSION "1.0.0"
#endif
#ifndef BUTTERPDF_VERSION_TAG
  #define BUTTERPDF_VERSION_TAG "v" + BUTTERPDF_VERSION
#endif

#define public AppName "ButterPDF"
#define public AppUrl "https://github.com/Disortion/butterpdf"

[Setup]
AppId={{B9C64C2D-3E21-4F7A-8D11-6E0A4C2F5B77}
AppName={#AppName}
AppVersion={#BUTTERPDF_VERSION}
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
OutputBaseFilename=ButterPDF-Setup-{#BUTTERPDF_VERSION_TAG}
SetupIconFile=..\..\assets\icons\icon.ico
UninstallDisplayIcon={app}\butterpdf.exe

WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
LicenseFile=..\..\LICENSE
MinVersion=10.0
; Register for "Open with" without taking over the user's default PDF app.
ChangesAssociations=yes

[Files]
Source: "..\..\dist\bin\butterpdf.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\dist\bin\butterpdf-glass.exe"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\..\LICENSE.mupdf.txt"; DestDir: "{app}"; Flags: ignoreversion

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Additional shortcuts:"

[Icons]
Name: "{autoprograms}\{#AppName}\{#AppName}"; Filename: "{app}\butterpdf.exe"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\butterpdf.exe"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Classes\.pdf\OpenWithProgids"; ValueType: string; ValueName: "ButterPDF.Document"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\Applications\butterpdf.exe\SupportedTypes"; ValueType: string; ValueName: ".pdf"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\ButterPDF.Document"; ValueType: string; ValueName: ""; ValueData: "ButterPDF PDF document"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\ButterPDF.Document\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: """{app}\butterpdf.exe"",0"
Root: HKCU; Subkey: "Software\Classes\ButterPDF.Document\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\butterpdf.exe"" ""%1"""

[Run]
Filename: "{app}\butterpdf.exe"; Description: "Launch {#AppName}"; Flags: nowait postinstall skipifsilent

; Per-user settings (window size, theme) live in %LOCALAPPDATA%\ButterPDF and
; are deliberately NOT removed on uninstall — they are tiny and removing
; them would surprise users on reinstall.
