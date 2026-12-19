[Setup]
AppId={{8E7B4D9C-3F21-4A6B-9C1E-5D2F8A0B4E11}
AppName=snagit
AppVersion=0.2.2
DefaultDirName={autopf}\snagit
DefaultGroupName=snagit
DisableProgramGroupPage=yes
OutputDir=..\dist
OutputBaseFilename=snagit-setup-win64
Compression=lzma
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\snagit.exe

[Files]
Source: "..\target\release\snagit.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\*"; DestDir: "{app}\assets"; Flags: ignoreversion recursesubdirs skipifsourcedoesntexist

[Icons]
Name: "{autoprograms}\snagit"; Filename: "{app}\snagit.exe"; WorkingDir: "{app}"; IconFilename: "{app}\assets\icon.ico"

[Run]
Filename: "{app}\snagit.exe"; Description: "Launch snagit"; Flags: nowait postinstall skipifsilent
