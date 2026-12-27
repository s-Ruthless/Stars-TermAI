; Stars TermAI Windows 安装包脚本（由 Inno Setup 编译）
; 构建命令：ISCC.exe /DAppVersion=1.0.0 scripts\installer.iss

#ifndef AppVersion
  #define AppVersion "1.0.0"
#endif

#define AppName "Stars TermAI"
#define AppExe "stars-termai.exe"

[Setup]
AppId={{6E4B3D4E-0C71-4F28-9A5B-2B6D5E7C9A10}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppName}
AppPublisherURL=https://gitee.com/s-Ruthless/stars-term-ai
AppSupportURL=https://gitee.com/s-Ruthless/stars-term-ai/issues
AppUpdatesURL=https://gitee.com/s-Ruthless/stars-term-ai/releases
DefaultDirName={localappdata}\Programs\Stars Term AI
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
DisableDirPage=no
UsePreviousAppDir=yes
PrivilegesRequired=lowest
AllowNoIcons=yes
OutputDir=..\dist
OutputBaseFilename=Stars-TermAI-Setup-{#AppVersion}
SetupIconFile=..\assets\app.ico
UninstallDisplayName={#AppName}
UninstallDisplayIcon={app}\{#AppExe}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
Uninstallable=yes

[Languages]
Name: "chinesesimplified"; MessagesFile: "ChineseSimplified.isl"

[Tasks]
Name: "desktopicon"; Description: "创建桌面快捷方式"; GroupDescription: "附加任务："; Flags: checkedonce

[Files]
Source: "..\target\release\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Run]
; 交互安装：在「完成」页显示默认勾选的「启动 Stars TermAI」，点击完成后启动。
Filename: "{app}\{#AppExe}"; Description: "启动 {#AppName}"; Flags: nowait postinstall skipifsilent
; 静默更新安装：直接启动新版程序，保证自动更新后能自动恢复。
Filename: "{app}\{#AppExe}"; Flags: nowait; Check: WizardSilent