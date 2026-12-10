#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef StageDir
  #define StageDir "..\dist\stage"
#endif
#ifndef OutputDir
  #define OutputDir "..\dist"
#endif

[Setup]
AppId={{8F3C2A1E-6B7D-4C9A-9E21-5D4B7A0C3F62}
AppName=Spectate
AppVerName=Spectate {#AppVersion}
AppVersion={#AppVersion}
VersionInfoVersion={#AppVersion}
AppPublisher=Ayinaki
AppPublisherURL=https://github.com/Ayinaki/Spectate
AppSupportURL=https://github.com/Ayinaki/Spectate/issues
AppUpdatesURL=https://github.com/Ayinaki/Spectate/releases
DefaultDirName={localappdata}\Programs\Spectate
DefaultGroupName=Spectate
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir={#OutputDir}
OutputBaseFilename=Spectate-Setup-{#AppVersion}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
UninstallDisplayIcon={app}\spectate.exe
UninstallDisplayName=Spectate

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional icons:"; Flags: unchecked

[Files]
Source: "{#StageDir}\spectate.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\tools\mpv\*"; DestDir: "{app}\tools\mpv"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\Spectate"; Filename: "{app}\spectate.exe"; WorkingDir: "{app}"; AppUserModelID: "Ayinaki.Spectate"
Name: "{autodesktop}\Spectate"; Filename: "{app}\spectate.exe"; WorkingDir: "{app}"; AppUserModelID: "Ayinaki.Spectate"; Tasks: desktopicon

[Run]
Filename: "{app}\spectate.exe"; Description: "Launch Spectate"; WorkingDir: "{app}"; Flags: nowait

[UninstallDelete]
Type: dirifempty; Name: "{app}\tools\mpv"
Type: dirifempty; Name: "{app}\tools"
Type: dirifempty; Name: "{app}"
