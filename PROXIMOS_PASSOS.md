# MP4 to Timeline: próximos passos

Estado verificado: `cargo check --workspace` passa; `cargo test -p mp4_to_timeline_core` passa (59).

## O que já existe (commitado)
- Sampler/slicer VST3 (CLAP removido). Grade de pads 4x4, waveform com marcadores, teclas mapeadas.
- Núcleo DSP: time-stretch Modern/Retro/Beat/Pitch/Cyclic, EQ de 3 bandas, attack/release/pan/pitch por pad, cortes manuais.
- Painel "Esticar ao tempo" (`draw_stretch`): algoritmo, 7 presets + Custom, Esticar e Desfazer.
- Mini-editor do pad selecionado (`draw_pad_editor`): attack, release, pan, tom, EQ de 3 bandas e "Esticar este pad".
- Corte com Alt+clique (e duplo clique) na waveform.
- Abrir arquivo local: MP4, MOV, MKV, WEBM, WAV, MP3, M4A, AAC, FLAC, OGG (diálogo e FFmpeg).
- Recepção pelo celular de MP4 e áudio (`MEDIA_EXTS` em `core/src/phone_link.rs`).
- Android: aba Áudio na biblioteca (WAV, MP3, M4A), compartilhamento de áudio (`audio/*`), permissão READ_MEDIA_AUDIO. Applicationid `com.suwaveloop.xyz`.
- Atualizador com escolha de formato (clap / vst3 / ambos), instalador só VST3.

## O que falta
1. **Confirmar no celular** a aba Áudio e o envio de WAV/MP3/M4A (depende do build do APK).
2. **Confirmar o APK assinado** no release `latest` após o build do commit de Android desta etapa.
3. ~~Popup de algoritmo e duração~~: feito. Botão "Stretch..." abre uma janela com algoritmos, 7 presets + Custom, Esticar e Desfazer.

## Limites conhecidos
- O atualizador troca arquivos em `C:\Program Files\...`, que exige permissão de administrador.
- Chave de assinatura do Android: `Documents\mp4tt-keystore\` no PC do usuário. Não vai para o repositório.
- A aba Áudio mostra o nome do álbum como pasta e não tem miniatura (usa placeholder).

## Como trabalhar
- Uma mudança por commit, compilada antes (`cargo check --workspace`); testes do core quando mexer em DSP.
- Push para `main` dispara o GitHub Actions. `vst-windows` gera o VST3 e o instalador; `android-apk` assina com os segredos.
- O plugin se atualiza sozinho depois que o build publica no release `latest`.
- A interface não pode ser testada daqui: o usuário confirma na DAW e no celular.
