# MP4 to Timeline: próximos passos

Estado verificado: `cargo check --workspace` passa; `cargo test -p mp4_to_timeline_core` passa (59).

## O que já existe (commitado)
- Sampler/slicer VST3 (CLAP removido). Grade de pads 4x4, waveform com marcadores, teclas mapeadas.
- Núcleo DSP (`core/src/dsp.rs`, `core/src/stretch.rs`): time-stretch Modern/Retro/Beat/Pitch/Cyclic, EQ de 3 bandas, attack/release/pan/pitch por pad, cortes manuais.
- Painel "Esticar ao tempo" (`draw_stretch`): algoritmo, 7 presets + Custom, Esticar e Desfazer.
- Mini-editor do pad selecionado (`draw_pad_editor`): attack, release, pan, tom, EQ de 3 bandas e "Esticar este pad".
- Corte com Alt+clique (e duplo clique) na waveform: cria marcador com ajuste ao cruzamento por zero. Alt não toca o slice ao cortar.
- Loader e estado compartilhado, atualizador com escolha de formato, instalador só VST3, recepção de MP4 pelo celular.
- Android: applicationId `com.suwaveloop.xyz`, assinatura via segredos `ANDROID_KEYSTORE_B64` e `ANDROID_KEYSTORE_PASSWORD` (cadastrados).

## O que falta
1. **Android com WAV, MP3 e M4A**: nenhuma referência no app. Hoje só envia MP4. Precisa de filtro de tipos no seletor, envio com o tipo certo e, no plugin, carregamento desses formatos (o FFmpeg já lê todos).
2. **Abrir WAV/MP3/M4A localmente no plugin**: hoje o diálogo filtra vídeo. Confirmar e ampliar o filtro em `gui.rs` (`draw_top_bar`) e em `loader.rs`.
3. **Popup de algoritmo e duração** (opcional): hoje é combo e botões. Só mudar se pedido.
4. **Confirmar o APK assinado** no release `latest` após o build de `5074a3c`.

## Limites conhecidos
- O atualizador troca arquivos em `C:\Program Files\...`, que exige permissão de administrador.
- Chave de assinatura do Android: `Documents\mp4tt-keystore\` no PC do usuário. Não vai para o repositório.

## Como trabalhar
- Uma mudança por commit, compilada antes (`cargo check --workspace`); testes do core quando mexer em DSP.
- Push para `main` dispara o GitHub Actions. `vst-windows` gera o VST3 e o instalador; `android-apk` assina com os segredos.
- O plugin se atualiza sozinho depois que o build publica no release `latest`.
- A interface não pode ser testada daqui: o usuário confirma na DAW.
