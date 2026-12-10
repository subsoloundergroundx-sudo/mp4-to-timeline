# MP4 to Timeline

Sampler/slicer **VST3** para Windows. Abre um vídeo MP4 local (ou recebe do celular
pelo Wi-Fi), extrai o áudio com FFmpeg, detecta o BPM e fatia em pads. Cada slice
é uma **nota MIDI** (a partir de C3 = 36): desenhe as notas no piano roll do FL
Studio e o áudio sai pela saída do plugin, pelo mixer do FL.

## Como usar

1. Instale com `MP4ToTimeline-Setup.exe` e escaneie os plugins no FL Studio.
2. Adicione **MP4 to Timeline** como gerador (instrumento).
3. **Abrir MP4...** (ou mande pelo app do celular). O plugin já fatia sozinho.
4. Ajuste os cortes: duplo clique na onda cria marcador, arraste para mover, botão
   direito no marcador apaga. Ou refatie por transientes, grade do BPM ou partes iguais.
5. Toque os pads (3x3, com a forma de onda de cada slice) ou as teclas. Botão
   direito num pad + apertar uma tecla associa a tecla. Padrão: Z X C / A S D / Q W E.
6. Piano roll: nota C3 = slice 1, C#3 = slice 2, e assim por diante.

## Recursos

- **Smart BPM**: detecta o BPM da amostra e, ligado, acompanha o BPM do projeto do FL
  (muda velocidade e tom juntos).
- Modos: *Slice inteiro* (one-shot) ou *Segurar nota* (gate, com release).
- Volume e transposição; o áudio e os marcadores ficam salvos dentro do projeto do FL.
- Envio pelo celular (Wi-Fi) com o app Android, como antes.
- Atualização automática pela release `latest` do GitHub.

## Estrutura

- `core/` - lógica pura, testada no CI Linux: `bpm.rs`, `slicer.rs`, `sampler.rs`,
  `trim.rs`, `audio_extract.rs` (FFmpeg), `phone_link.rs` (Wi-Fi com o celular).
- `plugin/` - VST3 (nice-plug + egui): `shared.rs`, `loader.rs`, `gui.rs`, `updater.rs`.
- `installer/` - Inno Setup (instala em `Common Files\VST3\MP4ToTimeline.vst3`).
- `android/` - app que envia o MP4 para o plugin.

## Build

O GitHub Actions roda os testes do core, compila o VST3, empacota o
`ffmpeg.exe` dentro do bundle, gera o instalador e o APK, e publica a release `latest`.

## Limitações conhecidas

- O Smart BPM muda velocidade e tom juntos (sem preservar o tom).
- Volume, Tom e Release ainda não aparecem como parâmetros automatizáveis no FL.
- Teclas dos pads funcionam com a janela do plugin em foco.
