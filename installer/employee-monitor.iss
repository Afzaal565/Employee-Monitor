#define MyAppName "Employee Monitor Demo"
#define MyAppVersion "0.1.0"
#define MyAppExeName "employee-monitor.exe"
[Setup]
AppId={{D54A822A-B0C6-47F1-AFB6-B5996316B33C}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
DefaultDirName={localappdata}\Programs\EmployeeMonitor
DefaultGroupName=Employee Monitor Demo
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=Employee-Monitor-Setup-x64
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\{#MyAppExeName}
[Files]
Source: "..\target\release\employee-monitor.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\config.example.toml"; DestDir: "{localappdata}\EmployeeMonitor"; DestName: "config.toml"; Flags: onlyifdoesntexist uninsneveruninstall
Source: "..\.env.example"; DestDir: "{localappdata}\EmployeeMonitor"; Flags: onlyifdoesntexist uninsneveruninstall
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
[Icons]
Name: "{group}\Start monitored session"; Filename: "{app}\{#MyAppExeName}"; Parameters: "start"; WorkingDir: "{app}"
Name: "{group}\Start synthetic demo"; Filename: "{app}\{#MyAppExeName}"; Parameters: "start --demo"; WorkingDir: "{app}"
Name: "{group}\Uninstall"; Filename: "{uninstallexe}"
