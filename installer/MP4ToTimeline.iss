; Instalador do MP4 to Timeline (Inno Setup 6).
; Gerado pelo GitHub Actions (job vst-windows). Os arquivos vêm de dist\MP4ToTimeline.
; Instala só o VST3. O ffmpeg.exe fica dentro do bundle, ao lado da DLL
; (o plugin procura o ffmpeg na pasta da própria DLL).

#ifndef MyAppVersion
  #define MyAppVersion "0.2.0"
#endif

[Setup]
AppId={{6F2B8C1E-4A7D-4E55-9B1A-0C1E7A3D5B20}
AppName=MP4 to Timeline
AppVersion={#MyAppVersion}
AppPublisher=subsolo
AppPublisherURL=https://github.com/subsoloundergroundx-sudo/mp4-to-timeline
DefaultDirName={commoncf64}\VST3\MP4ToTimeline.vst3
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

[InstallDelete]
; Versões antigas instalavam o CLAP; remove para não ficar plugin quebrado no FL.
Type: files; Name: "{commoncf64}\CLAP\MP4ToTimeline.clap"
Type: files; Name: "{commoncf64}\CLAP\MP4ToTimeline.clap.old"
Type: files; Name: "{commoncf64}\CLAP\ffmpeg.exe"
Type: files; Name: "{commoncf64}\CLAP\README.md"
Type: files; Name: "{app}\Contents\x86_64-win\MP4ToTimeline.vst3.old"

[Dirs]
; Permite que o atualizador (roda sem administrador) troque a DLL depois de instalar.
Name: "{commoncf64}\VST3\MP4ToTimeline.vst3"; Permissions: users-modify

[Files]
; Bundle VST3 completo: Contents\x86_64-win\MP4ToTimeline.vst3 + ffmpeg.exe
Source: "..\dist\MP4ToTimeline\MP4ToTimeline.vst3\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\dist\MP4ToTimeline\README.md"; DestDir: "{app}"; Flags: ignoreversion
