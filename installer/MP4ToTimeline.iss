; Instalador do MP4 to Timeline (Inno Setup 6).
; Gerado pelo GitHub Actions (job vst-windows). Os arquivos vêm de dist\MP4ToTimeline.
; O ffmpeg.exe precisa ficar na mesma pasta do .clap (o plugin o procura ali).

#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif

[Setup]
AppId={{6F2B8C1E-4A7D-4E55-9B1A-0C1E7A3D5B20}
AppName=MP4 to Timeline
AppVersion={#MyAppVersion}
AppPublisher=subsolo
AppPublisherURL=https://github.com/subsoloundergroundx-sudo/mp4-to-timeline
DefaultDirName={commoncf64}\CLAP
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=MP4ToTimeline-Setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
UninstallDisplayName=MP4 to Timeline

[Languages]
Name: "brazilianportuguese"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Files]
Source: "..\dist\MP4ToTimeline\MP4ToTimeline.clap"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\MP4ToTimeline\ffmpeg.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\MP4ToTimeline\README.md"; DestDir: "{app}"; Flags: ignoreversion
; Plugin VST3 (o FL Studio e outras DAWs que não leem CLAP)
Source: "..\dist\MP4ToTimeline\MP4ToTimeline.vst3\*"; DestDir: "{commoncf64}\VST3\MP4ToTimeline.vst3"; Flags: ignoreversion recursesubdirs createallsubdirs
