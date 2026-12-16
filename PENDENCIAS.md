# Pendências (mp4-to-timeline)

Atualizado: 11/12/2026. Ordem: primeiro as features abaixo (1 a 7), depois o bug 8.

## Features pendentes (em ordem)
1. Waveform de cada pad: plugin envia picos (protocolo PEAKS via TCP 47653) e Android desenha dentro do pad. Já existe pad_peaks no gui.rs.
2. Android: grid com thumbnails grandes e nome embaixo, orientação fixa em retrato, pareamento rápido sem travar.
3. EQ de 3 bandas editável na curva (hoje só sliders).
4. Ações de Insert (canal do mixer) e Color no pad (não existem no código).
5. Editor de layout modular (grid/livre) + Ctrl+S (não existe).
6. Crashes no clique direito e no drag-and-drop para a timeline (precisa do passo exato que trava).
7. Feito localmente, NÃO commitado: mini editor sempre visível com dica (gui.rs); updater não roda em build local sem BUILD_ID (updater.rs).

## Bug 8 (depois de tudo acima): gravação no FL Studio descarta notas e automações do celular
Sintoma: tocando os pads pelo celular (LAN, UDP 47655) com o FL gravando o Pattern/piano roll, nada é gravado.
Causa (lib.rs, process()):
- Os toques do celular entram por shared.drain_pads e vão direto para sampler.note_on. O som sai, mas nenhum NoteEvent é enviado ao host. O plugin não declara MIDI_OUTPUT e não chama context.send_event.
- Os parâmetros do plugin não são nih_plug Params (ajustes ficam em Shared). Então o FL não tem nada automatizável para gravar.
Caminhos possíveis:
- (a) MIDI_OUTPUT = Basic + context.send_event(NoteOn/NoteOff) para cada toque do celular. NÃO tenho certeza se o FL grava notas vindas da saída MIDI do plugin no piano roll: testar.
- (b) Expor parâmetros automatizáveis (ex.: volume, pan, tom, attack e release) e, quando o celular mexer neles, mandar o gesto pelo ParamSetter na thread da GUI (begin/set/end). Exige o editor do plugin aberto.
- (c) Se o FL não gravar a saída MIDI do plugin: porta MIDI virtual (ex.: loopMIDI) como ponte para o FL receber as notas como um teclado.
Testar (a) primeiro, porque é o menor.

## Item 9 (depois do bug 8): loop por pad no mini editor (estilo Koala)
- O mini editor já tem o stretch: botão "Esticar este pad" (gui.rs, apply_slice_stretch), que usa o algoritmo e a duração do painel geral.
- Falta o loop: o pad repete o próprio slice dentro do mini editor, sem depender de apertar várias vezes.
- Em aberto (confirmar com o usuário antes de implementar): o loop repete enquanto o pad está apertado, ou é um modo liga/desliga que fica tocando até apertar de novo? E os pontos de início e fim do loop são fixos no slice ou ajustáveis na waveform?
- Ordem: depois do bug 8.

## Item 10 (depois do item 9): modo USB-C para latência mínima dos pads
- Hoje os toques vão por Wi-Fi (UDP 47655) e têm alguma latência.
- Objetivo: quando o celular estiver ligado por cabo USB-C, os pads tocarem com latência praticamente zero, com o Wi-Fi continuando como alternativa.
- Caminhos a avaliar (nenhum testado):
  - Tethering USB (RNDIS/ECM) do Android: o PC vê uma rede por cabo e o protocolo atual funciona sem mudar. Latência menor que Wi-Fi, mas ainda é rede.
  - ADB reverse/forward por TCP: exige depuração USB e encaminha só TCP (o canal atual é UDP).
  - USB MIDI: o celular se apresenta como dispositivo MIDI. É o caminho mais rápido, mas exige driver ou porta MIDI no PC e o FL recebe como teclado. Liga com o item 8.
- Para decidir: medir a latência de cada caminho antes de escolher.
- Ordem: depois do item 9.
- Decisão do usuário (preferência): depuração USB (ADB) em vez de tethering. Motivo citado: evitar o uso da internet do celular.
- Esclarecimento: o tethering USB cria uma rede local só entre PC e celular; o tráfego dos pads não sai para a internet. Vale medir os dois antes de descartar o tethering.
- Ponto de atenção do ADB: db reverse/orward só encaminha TCP. O canal de pads é UDP (47655), então o caminho ADB exige um canal TCP para os pads quando o cabo estiver conectado.
- Dúvida do usuário: no tethering, o tráfego dos pads sai do Wi-Fi? Resposta a verificar: em teoria não, o tráfego PC-celular vai pelo cabo (rede USB). Riscos: (1) rota padrão do PC passar a usar o celular (internet do PC pelos dados móveis), a controlar com métrica; (2) descoberta por broadcast não acha o IP da rede USB, o app precisa apontar para esse IP; (3) confirmar com oute print e medição de latência com o cabo ligado.
- Preferência atualizada (para fazer DEPOIS, sem data): tentar primeiro o tethering USB, por ser mais simples (UDP atual funciona sem mudanças) e, em teoria, mais rápido que ADB (ADB só transporta TCP e tem camada extra). Medir os dois antes de decidir; ADB fica como plano B.
- Decisão do usuário: usar TETHERING USB (não ADB). Requisito no Android: ativar 'Tethering USB' (Configurações > Conexão > Hotspot e tethering). O PC cria um adaptador de rede (Remote NDIS / Ethernet via USB) e o celular recebe um IP nessa rede. O app precisa mandar os pads para o IP do PC nessa rede USB (a descoberta por broadcast só funciona no Wi-Fi). Ainda a implementar e medir.

## Status (ultima atualizacao)
- 1 a 5: feitos e no GitHub (commits dffccb8 a 1ebd378).
- 6 (crash): registro de crash.log em 71ebccf; aguarda passo exato do usuario.
- Reordenar pads por arrastar: e3aa673.
- Bug 8 (MIDI out): bloqueado - falta a definicao de VoiceID no nih_plug da versao usada.
- Item 9 (loop): aguarda resposta do usuario sobre as duas perguntas acima.
- Item 10 (USB): cabo medido (USB ~1 ms, Wi-Fi ~4 ms). Falta o app mandar pads pelo IP USB e a rota padrao do PC.

## Item novo (pedido pelo usuario)
- Sample proprio por pad (kick, hi-hat, caixa) arrastado do browser do FL, editavel no pad, como no Koala. Um pad = um timbre (confirmar camadas). Precisa: soltar arquivo no pad, copiar o arquivo para %LOCALAPPDATA%\MP4ToTimeline, voz propria no motor (buffer, volume, attack, release, loop), interface no editor, e roteamento para as saidas do mixer.

## Estado atualizado (ver commits)
- Feito e no main: bug 8 (toques dos pads vao ao host), item 9 (loop liga/desliga por pad), item 3 (EQ editavel com tipo, Q e frequencia + FFT), item 5 (blocos flutuantes com X, reabrir, salvo no projeto; Ctrl+S confirma), item 4 parcial (Cor feita; Insert so guarda o numero, sem roteamento), sample proprio por pad (fase 1 e 2, so WAV), knobs de attack/release, corte manual com encaixe no cruzamento de zero.
- Aberto: item 1 (waveform por pad no Android: verificar), item 6 (crash: falta o passo exato), item 10 (USB: a app Android precisa mandar os pads pelo IP da rede USB; cabo ja medido: USB ~1 ms, Wi-Fi ~4 ms).
- Multi-saida (Insert roteado para o mixer): branch multi-saida, nao iniciada no codigo; so depois de confirmar no Lemon Studio que o host mostra saidas extras.
- ATENCAO: main local tem 1 commit nao publicado (c165235, botao Tema claro/escuro), que nao foi feito nesta sessao. Nao dar push sem confirmar.

## Concluido (confirmado pelo usuario)
- Item 1: waveform de cada pad no Android (picos via PEAKS, desenhados dentro do pad).

## Sample proprio por pad: estado
- Feito (fases 1 e 2): arrastar um WAV de uma pasta do Windows para cima do pad copia o arquivo, guarda no projeto e o pad toca esse arquivo, com attack, release, EQ, volume e loop proprios.
- Pendente de teste: arrastar do browser do FL Studio. Nao sei se o FL manda o arquivo como arquivo do Windows. Se nao mandar, a alternativa e o usuario arrastar do Explorer.
- Pendente: aceitar outros formatos alem de WAV (MP3 etc.), corte dentro do sample e botao para remover o sample.

## Layout em blocos (estado atual)
- Blocos ficam em 4 vagas fixas: Waveform (cima-esq, 565x305), Ajustes (cima-dir, 390x305), Pads (baixo-esq, 228x364), Editor de pad (baixo-dir, resto). Medidas em pontos do tamanho padrao (100%); o DPI escala tudo junto.
- Arrastar: segure pela barra do titulo. Ao soltar, o bloco vai para a vaga mais proxima; se ela estava ocupada, os dois trocam.
- Redimensionar pelo canto tambem volta para a vaga ao soltar.
- Blocos fora das vagas (tamanho antigo salvo no projeto) voltam para a sua vaga ao abrir.
- Menu Layout: Layout padrao (aplica as vagas), Organizar blocos, Encaixe magnetico, mostrar/esconder blocos.
- Validado pelo print (Lemon Studio, 100%): alinhado, sem sobreposicao significativa.
- Pendente: testar em 70% e 150% (trocar escala pelo combo "Escala" no topo do plugin); se nao encaixar, ajustar as medidas em slot_rects (gui.rs).

## Pendencias de sessao (resumo)
- Testar no Lemon Studio: knobs de attack/release, sample por pad (arrastar WAV), remover sample, FFT, EQ.
- Saidas do mixer por pad: codigo ja esta no main (8 saidas extras, seletor Geral/Saida 1-8). Falta confirmar no host.
- USB: app varre a rede do cabo e troca automaticamente (commits 242212f, 610bc8b). Falta testar com o cabo real.
- Crash (item 6): aguardando passo exato ou crash.log.
- Formatos alem de WAV para sample por pad; corte dentro do sample; escala 70%/150% do layout.

## Atualizacao (fim da sessao)
- Concluido no main: formatos alem de WAV para sample por pad (244a4ba, via ffmpeg); corte dentro do sample por pad (61c9b85); botao Remover sample (ja existia); layout calibravel por escala (Salvar layout desta escala, 2d0cd9e).
- Pendente de TESTE do usuario no Lemon Studio: layout por escala (calibrar 70/100/150 com Salvar layout); arrastar WAV/MP3 do browser; saidas do mixer; USB com cabo real; crash (enviar crash.log se travar).
