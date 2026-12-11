# MP4 to Timeline: próximos passos

Estado verificado (último commit de código no momento da escrita: ver `git log`).
Testes: `cargo test -p mp4_to_timeline_core` passam (59). `cargo check --workspace` passa.

## O que já existe (commitado)
- Sampler/slicer VST3 (CLAP foi removido). Grade de pads 4x4, waveform com marcadores, teclas do teclado mapeadas.
- Núcleo DSP (`core/src/dsp.rs`, `core/src/stretch.rs`): time-stretch Modern/Retro/Beat/Pitch/Cyclic, EQ de 3 bandas, attack/release/pan/pitch por pad, cortes manuais.
- Painel "Esticar ao tempo" em `plugin/src/gui.rs` (`draw_stretch`, `apply_stretch`): combo de algoritmo, 7 presets + Custom (bars/beats), botões Esticar e Desfazer. Roda em thread própria.
- Loader e estado compartilhado (`plugin/src/loader.rs`, `plugin/src/shared.rs`).
- Atualizador com escolha de formato (clap / vst3 / ambos) em `plugin/src/updater.rs`.
- Instalador só VST3, com ffmpeg ao lado da DLL.
- Recepção de MP4 pelo celular (`core/src/phone_link.rs`).
- Android: applicationId `com.suwaveloop.xyz`, assinatura de release via segredos `ANDROID_KEYSTORE_B64` e `ANDROID_KEYSTORE_PASSWORD` (já cadastrados no GitHub).

## O que falta (verificado no código)
1. **Popup de algoritmo e duração** (opcional): hoje é combo e botões, não um popup. Só mudar se o usuário pedir esse formato.
2. **Mini-editor por pad**: attack e pan por pad ainda não têm controle na tela. Release aparece em `gui.rs`, mas confirmar se é do mini-editor. EQ de 3 bandas aparece em 3 pontos, confirmar.
3. **Stretch por pad**: o stretch atual é do áudio inteiro. O pedido inclui stretch no mini-editor de cada pad (`stretch_slice` existe no núcleo, falta a tela).
4. **Corte com Alt+clique**: há 2 ocorrências de "alt" em `gui.rs`. Verificar se faz o corte enviado para os pads em sequência.
5. **Android (`android/`)**: nenhuma referência a WAV, MP3 ou M4A. Hoje só envia MP4.
6. **Confirmar o APK assinado** no release `latest` após o build de `5074a3c`.

## Limites conhecidos
- O atualizador troca arquivos em `C:\Program Files\...`, que exige permissão de administrador. Sem ela, a barra mostra a mensagem de erro.
- Chave de assinatura do Android: `Documents\mp4tt-keystore\` no PC do usuário. Não é para o repositório.

## Como trabalhar
- Uma mudança por commit, cada uma compilada antes (`cargo check --workspace`) e testada no core quando mexer em DSP.
- Push para `main` dispara o GitHub Actions. O `vst-windows` gera o VST3 e o instalador; o `android-apk` assina com os segredos.
- O plugin só se atualiza sozinho depois que o build publica no release `latest`.
- Antes de afirmar que algo funciona na DAW, o usuário precisa testar. A interface não pode ser testada daqui.
