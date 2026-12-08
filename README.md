# MP4 to Timeline

Plugin CLAP (Windows) que abre um arquivo de vídeo **MP4 local** (nunca da internet),
extrai o áudio, mostra um editor estilo Edison (preview do vídeo + waveform
com alças de corte) e permite arrastar o trecho cortado direto para a
timeline do FL Studio como um arquivo de áudio nativo.

## Stack

- Rust + [nice-plug](https://github.com/nice-plug/nice-plug) (CLAP) + egui, mesmo padrão do Comp Dynamics EQ.
- Extração de áudio via **FFmpeg 9.1 "Gauss"** (build estático oficial do Windows), baixado no CI e empacotado junto do `.clap` — nada precisa ser instalado na máquina do usuário final.
- Drag-and-drop nativo via OLE (`IDropSource`/`IDataObject`, `CF_HDROP`) — o arquivo cortado sai do plugin como um drag de arquivo de verdade, não uma gambiarra interna.

## Estrutura

- `src/trim.rs` — matemática pura de corte (testada de verdade, 8/8 passando).
- `src/audio_extract.rs` — chama o `ffmpeg.exe` empacotado, lê/escreve WAV (testado, 3/3 passando).
- `src/gui.rs` — desenho egui: tira de vídeo + waveform + alças de corte.
- `src/drag_export.rs` / `src/win_drag_source.rs` — drag nativo Windows (só compila/roda no Windows; revisado linha a linha contra a API da crate `windows` 0.58, mas não compilado de verdade aqui — mesma ressalva que valeu para o Multi Code Compress).
- `src/lib.rs` — ponto de entrada do plugin CLAP (`nice_plug::clap_export!`).

## Build

O GitHub Actions (`.github/workflows/build.yml`) tem dois jobs:

1. **logic-tests** (Ubuntu): compila e roda os testes de `trim` e `audio_extract` — não depende de Windows nem de CLAP host.
2. **vst-windows**: baixa o FFmpeg 9.1 estático, compila o `.clap` em release e empacota tudo (`MP4ToTimeline.clap` + `ffmpeg.exe`) como artifact do workflow.

Instale o `.clap` resultante em `C:\Program Files\Common Files\CLAP\`.

## Status / riscos conhecidos

- A extração de áudio e o corte são testados de verdade (compilação + testes unitários rodados).
- A integração com o host CLAP (`lib.rs`) e o drag nativo do Windows (`win_drag_source.rs`) foram revisados contra a documentação/API real, mas só serão validados de fato quando o Actions compilar no Windows — mande o log se der erro, que corrijo o trecho pontual.
