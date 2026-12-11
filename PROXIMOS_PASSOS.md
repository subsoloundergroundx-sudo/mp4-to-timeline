# MP4 to Timeline: próximos passos

Estado verificado em 11/12/2026 (último commit de código: `7e8192a`).
Testes: `cargo test -p mp4_to_timeline_core` passam (59). `cargo check --workspace` passa.

## O que já existe (commitado)
- Sampler/slicer VST3 (CLAP foi removido). Grade de pads 4x4, waveform com marcadores, teclas do teclado mapeadas.
- Núcleo DSP (`core/src/dsp.rs`, `core/src/stretch.rs`): time-stretch Modern/Retro/Beat/Pitch/Cyclic, EQ de 3 bandas, attack/release/pan/pitch por pad, cortes manuais.
- Loader e estado compartilhado (`plugin/src/loader.rs`, `plugin/src/shared.rs`): stretch em segundo plano, repaint quando o áudio carrega.
- Atualizador com escolha de formato (clap / vst3 / ambos) em `plugin/src/updater.rs`.
- Instalador só VST3, com ffmpeg ao lado da DLL.
- Recepção de MP4 pelo celular (`core/src/phone_link.rs`).

## O que falta (verificado no código)
1. **Stretch na GUI**: não existe controle de stretch na waveform geral nem nos pads (0 ocorrências em `plugin/src/gui.rs`).
2. **Popup de algoritmo e duração**: Modern, Retro, Beat, Pitch, Cyclic e as durações (1, 2 beats; 1, 2, 4, 8, 16 bars; Custom) não aparecem na GUI.
3. **Mini-editor por pad**: attack e pan por pad não têm controle na GUI. Release aparece, mas verificar se é o do pad ou outro. EQ de 3 bandas aparece em 3 pontos, verificar se é o mini-editor.
4. **Corte com Alt+clique**: há 2 ocorrências de "alt" em `gui.rs`. Verificar se faz o corte manual enviado para os pads em sequência.
5. **Android (`android/`)**: nenhuma referência a WAV, MP3 ou M4A. Hoje só envia MP4.
6. **Assinatura do APK**: `android/app/build.gradle.kts` tem a configuração de assinatura, mas ainda NÃO está commitada. O job `android-apk` do GitHub precisa dos segredos `ANDROID_KEYSTORE_B64` e `ANDROID_KEYSTORE_PASSWORD`. Confirmar que existem antes de subir.

## Limites conhecidos
- O atualizador troca arquivos em `C:\Program Files\...`, que exige permissão de administrador. Sem ela, a barra mostra a mensagem de erro.
- Chave de assinatura do Android: `Documents\mp4tt-keystore\` no PC do usuário. Não é para o repositório.

## Como trabalhar
- Uma mudança por commit, cada uma compilada antes (`cargo check --workspace`) e testada no core.
- Push para `main` dispara o GitHub Actions. O `vst-windows` gera o VST3 e o instalador; o `android-apk` depende dos segredos.
- O plugin só se atualiza sozinho depois que o build publica no release `latest`.
- Antes de afirmar que algo funciona na DAW, o usuário precisa testar. Não é possível testar a interface daqui.
