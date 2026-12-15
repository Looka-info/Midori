; Midori installer (Inno Setup 6).
; Per-user install, no admin. Preserves .env and data on upgrade.
; Build: ISCC.exe /DMyAppVersion=0.2.0 /DStageDir=<staging folder> installer\midori.iss
; scripts\package.ps1 passes both defines for you.

#ifndef MyAppVersion
  #define MyAppVersion "0.2.0"
#endif
#ifndef StageDir
  #define StageDir "..\dist\Midori-" + MyAppVersion + "-windows-x64"
#endif

#define MyAppName "Midori"
#define MyAppExeName "midori.exe"
#define MyAppPublisher "Umer"
#define MyAppURL "https://github.com/Looka-info/Midori"

[Setup]
; Stable AppId: keep this GUID forever so upgrades replace in place.
AppId={{02FAC8A5-437E-466F-AC0C-8060934E0679}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppUpdatesURL={#MyAppURL}/releases
DefaultDirName={localappdata}\Midori
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputBaseFilename=Midori-Setup-{#MyAppVersion}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
UninstallDisplayName={#MyAppName} {#MyAppVersion}

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: unchecked
Name: "startwithwindows"; Description: "Start Midori with Windows"; GroupDescription: "Startup:"; Flags: unchecked
Name: "setupollama"; Description: "Install Ollama and pull her models (setup_ollama.ps1)"; GroupDescription: "Models:"

[Files]
Source: "{#StageDir}\midori.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\.env.example"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\setup_ollama.ps1"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\install.ps1"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\README.md"; DestDir: "{app}"; Flags: ignoreversion
; NOTE: .env and data\ are deliberately not listed here. An upgrade
; never overwrites the owner's PIN, settings, chats or memories.

[Icons]
Name: "{autoprograms}\Midori"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"
Name: "{autodesktop}\Midori"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"; Tasks: desktopicon

[Registry]
; Same HKCU Run value the tray icon toggle manages.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Midori"; ValueData: """{app}\{#MyAppExeName}"""; Tasks: startwithwindows; Flags: uninsdeletevalue

[Run]
Filename: "powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -File ""{app}\setup_ollama.ps1"""; WorkingDir: "{app}"; Description: "Install Ollama and pull her models"; Flags: postinstall skipifsilent; Tasks: setupollama
Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"; Description: "Launch Midori"; Flags: postinstall nowait skipifsilent

[Code]
procedure CurStepChanged(CurStep: TSetupStep);
var
  EnvPath: String;
  ExamplePath: String;
begin
  if CurStep = ssPostInstall then
  begin
    { First install only: create .env from the example so the owner
      can set a PIN. An existing .env is never touched. }
    EnvPath := ExpandConstant('{app}\.env');
    ExamplePath := ExpandConstant('{app}\.env.example');
    if (not FileExists(EnvPath)) and FileExists(ExamplePath) then
      FileCopy(ExamplePath, EnvPath, False);
    ForceDirectories(ExpandConstant('{app}\data'));
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  DataDir: String;
  EnvPath: String;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    DataDir := ExpandConstant('{app}\data');
    EnvPath := ExpandConstant('{app}\.env');
    if DirExists(DataDir) or FileExists(EnvPath) then
    begin
      if MsgBox('Remove your Midori settings (.env) and data (chats, memories, reminders) too?' + #13#10 +
                'Choose No to keep them for a future reinstall.',
                mbConfirmation, MB_YESNO) = IDYES then
      begin
        DelTree(DataDir, True, True, True);
        DeleteFile(EnvPath);
        RemoveDir(ExpandConstant('{app}'));
      end;
    end;
  end;
end;
