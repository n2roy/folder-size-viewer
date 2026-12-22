; Inno Setup 6 script for Show Folder Size (per-user, no administrator rights required)
; Build with: ISCC.exe installer\show_folder_size.iss

#define MyAppName "Show Folder Size"
#define MyAppVersion "0.1.0"
#define MyAppPublisher "Show Folder Size"
#define MyAppExeName "show_folder_size.exe"

[Setup]
AppId={{8F9E4A2C-6B7D-4C1E-9A3B-5D2E7F8C1A09}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
DefaultDirName={localappdata}\Programs\Show Folder Size
DefaultGroupName={#MyAppName}
AllowNoIcons=yes
PrivilegesRequired=lowest
OutputDir=..\dist
OutputBaseFilename=ShowFolderSize-Setup-{#MyAppVersion}
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
DisableProgramGroupPage=yes
ArchitecturesInstallIn64BitMode=x64compatible

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Additional shortcuts:"; Flags: unchecked
Name: "contextmenu"; Description: "Add ""Show Folder Size"" to Windows Explorer right-click menu"; GroupDescription: "Integration:"

[Files]
Source: "..\target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\icon.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\icon.ico"
Name: "{group}\Uninstall {#MyAppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\icon.ico"; Tasks: desktopicon

[Registry]
; Folder right-click menu (per-user HKCU)
Root: HKCU; Subkey: "Software\Classes\Directory\shell\ShowFolderSize"; ValueType: string; ValueName: ""; ValueData: "Show Folder Size"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\Directory\shell\ShowFolderSize"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\{#MyAppExeName}"; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\Directory\shell\ShowFolderSize\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"" ""%1"""; Tasks: contextmenu

; Folder background right-click menu (per-user HKCU)
Root: HKCU; Subkey: "Software\Classes\Directory\Background\shell\ShowFolderSize"; ValueType: string; ValueName: ""; ValueData: "Show Folder Size"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\Directory\Background\shell\ShowFolderSize\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"" ""%V"""; Tasks: contextmenu

; Remove saved settings key on uninstall
Root: HKCU; Subkey: "Software\ShowFolderSize"; Flags: uninsdeletekey

[UninstallDelete]
Type: filesandordirs; Name: "{localappdata}\ShowFolderSize"

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "Launch {#MyAppName} Setup"; Flags: nowait postinstall skipifsilent
