; Inno Setup script for rf. Build: ISCC.exe /DAppVersion=0.1.0 installer\rf.iss
; (build-release.cmd and the GitHub release workflow do this). Output: ..\dist\
; Per-user install: no administrator prompt, files go to %LOCALAPPDATA%\Programs\rf.

#ifndef AppVersion
  #define AppVersion "0.0.0-dev"
#endif
; Release exe from `cargo build -p rf-app --release` (path relative to this script).
#ifndef ExePath
  #define ExePath "..\target\release\rf.exe"
#endif

[Setup]
AppId={{3E3FE1EA-FFC9-4DED-8316-9027550E45E9}
AppName=rf
AppVersion={#AppVersion}
AppPublisher=AdityaManojA
AppPublisherURL=https://github.com/AdityaManojA/REA
AppSupportURL=https://github.com/AdityaManojA/REA/issues
DefaultDirName={autopf}\rf
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ChangesAssociations=yes
LicenseFile=..\LICENSE
SetupIconFile=..\assets\icon\rf.ico
UninstallDisplayIcon={app}\rf.exe
OutputDir=..\dist
OutputBaseFilename=rf-{#AppVersion}-setup-windows-x64
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "fileassoc"; Description: "Open .rf files with rf"; GroupDescription: "File association:"

[Files]
Source: "{#ExePath}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD-PARTY-LICENSES*"; DestDir: "{app}"; Flags: ignoreversion
; Licence texts of the embedded fonts: everything under assets\fonts except the font files.
Source: "..\assets\fonts\*"; DestDir: "{app}\licenses\fonts"; Excludes: "*.ttf,*.otf,*.woff,*.woff2"; Flags: ignoreversion recursesubdirs createallsubdirs skipifsourcedoesntexist
; The bundled icon set's licence (Lucide, ISC; icons from Feather, MIT).
Source: "..\assets\icons\LUCIDE-LICENSE.txt"; DestDir: "{app}\licenses\icons"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\rf"; Filename: "{app}\rf.exe"
Name: "{autodesktop}\rf"; Filename: "{app}\rf.exe"; Tasks: desktopicon

[Registry]
; .rf files for the current user (HKCU, which is what this per-user install writes to).
Root: HKCU; Subkey: "Software\Classes\.rf"; ValueType: string; ValueName: ""; ValueData: "rf.Document"; Flags: uninsdeletevalue uninsdeletekeyifempty; Tasks: fileassoc
Root: HKCU; Subkey: "Software\Classes\rf.Document"; ValueType: string; ValueName: ""; ValueData: "rf document"; Flags: uninsdeletekey; Tasks: fileassoc
Root: HKCU; Subkey: "Software\Classes\rf.Document\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\rf.exe,0"; Tasks: fileassoc
Root: HKCU; Subkey: "Software\Classes\rf.Document\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\rf.exe"" ""%1"""; Tasks: fileassoc

[Run]
Filename: "{app}\rf.exe"; Description: "{cm:LaunchProgram,rf}"; Flags: nowait postinstall skipifsilent
