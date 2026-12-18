; NiuDrop 安装脚本（Inno Setup 7）

#define MyAppName "NiuDrop"
#define MyAppVersion "0.2.4"
#define MyAppExeName "NiuDrop.exe"

[Setup]
AppId={{A7C2E6B1-3F4D-4C8A-9E21-6D5B0F7A9C31}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher=NiuDrop
DefaultDirName=D:\Program Files\NiuDrop
DefaultGroupName=NiuDrop
DisableDirPage=no
DisableProgramGroupPage=yes
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=NiuDrop-Setup-{#MyAppVersion}
SetupIconFile=..\assets\niu.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
AppMutex=Local\NiuDropSingleInstance
LicenseFile=..\LICENSE

[Languages]
Name: "chinesesimplified"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"

[Tasks]
Name: "desktopicon"; Description: "创建桌面快捷方式"; GroupDescription: "附加任务："; Flags: checkedonce

[Files]
Source: "D:\Backup\Downloads\temp\niudrop-target\release\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "D:\Backup\Downloads\temp\niudrop-target\release\HuaweiShare.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "D:\Backup\Downloads\temp\niudrop-target\release\XiaoMiShare.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; DestName: "README.md"; Flags: ignoreversion

; 升级安装时清掉旧命名的 worker，避免目录里留下两个同名功能的 exe
[InstallDelete]
Type: files; Name: "{app}\nekodrop-huaweishare.exe"
Type: files; Name: "{app}\nekodrop-xiaomi.exe"

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{group}\卸载 {#MyAppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "启动 {#MyAppName}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM {#MyAppExeName}"; Flags: runhidden; RunOnceId: "KillNiuDrop"
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM HuaweiShare.exe"; Flags: runhidden; RunOnceId: "KillHuaweiWorker"
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM XiaoMiShare.exe"; Flags: runhidden; RunOnceId: "KillXiaomiWorker"
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM nekodrop-huaweishare.exe"; Flags: runhidden; RunOnceId: "KillOldHuaweiWorker"
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM nekodrop-xiaomi.exe"; Flags: runhidden; RunOnceId: "KillOldXiaomiWorker"

[UninstallDelete]
Type: filesandordirs; Name: "{app}"

[Code]
procedure AddFwRule(RuleName, ExePath: string);
var
  ResultCode: Integer;
begin
  Exec(ExpandConstant('{sys}\netsh.exe'), 'advfirewall firewall delete rule name="' + RuleName + '"', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec(ExpandConstant('{sys}\netsh.exe'), 'advfirewall firewall add rule name="' + RuleName + '" dir=in action=allow program="' + ExePath + '" enable=yes profile=any', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

procedure DeleteFwRule(RuleName: string);
var
  ResultCode: Integer;
begin
  Exec(ExpandConstant('{sys}\netsh.exe'), 'advfirewall firewall delete rule name="' + RuleName + '"', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
  begin
    AddFwRule('NiuDrop Xiaomi receiver', ExpandConstant('{app}\XiaoMiShare.exe'));
    AddFwRule('NiuDrop Huawei share', ExpandConstant('{app}\HuaweiShare.exe'));
    AddFwRule('NiuDrop App', ExpandConstant('{app}\NiuDrop.exe'));
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
  begin
    DeleteFwRule('NiuDrop Xiaomi receiver');
    DeleteFwRule('NiuDrop Huawei share');
    DeleteFwRule('NiuDrop App');
  end;
end;
