# HANDOFF: continuar o projeto (para outra conversa)

Leia isto primeiro. Atualizado em 12/12/2026.

## 1. Estado do repositório
- Repo: subsoloundergroundx-sudo/mp4-to-timeline (público). Pasta: C:\Users\Administrator\Documents\mp4-to-timeline. Branch main.
- main == origin/main em 007530a (tudo publicado até aqui).
- Branch integra-multisaida (commit 556e5f5): merge da multi-saida (8 saídas por pad) com o main, testes passando (63 core, 6 plugin). NÃO publicada. Está num worktree em %TEMP%\mp4tt-integra. Decisão pendente: fazer merge no main e publicar.
- Último CI verde para o APK: runs #70 a #74. Run #75 (007530a) estava em andamento na última checagem; confirmar.
- NOTAS_PRODUTO.md: objetivo, Smart BPM, pads/mixer, papel de parede, tema, internet, opacidade.
- PENDENCIAS.md: lista antiga (item 10 = USB).

## 2. Objetivo do produto
- Principal: mandar o MP4 (ou WAV/MP3/M4A/FLAC/OGG) do celular para o plugin. O plugin converte, detecta BPM e pica em pads.
- Nome do produto vai mudar depois (é provisório).
- Cada pad: sample própria, cor, cut (grupo), e saída para um canal da Mixer do FL (ou outra DAW).

## 3. O que já funciona (publicado)
- Plugin VST3 (só VST3; CLAP removido do release).
- Instalador Setup.exe e release "latest" pelo GitHub Actions.
- Auto-update do plugin e do APK via release latest (só com internet).
- App Android: Wi-Fi, descoberta, pareamento, envio, alça de tamanho dos pads, painel de pads (envia toques UDP 47655).
- Waveform: zoom no cursor, arraste com botão esquerdo para deslocar quando há zoom.
- Pad: trim do sample, pop-up no botão direito (Inserir tecla, Cor, Cut 1-6).
- Editor de pad: grupo de corte, envelope (ataque/release), "Ouvir sample".

## 4. O que NÃO funciona / pendente
- Saída do pad para canal da Mixer: a multi-saída existe só na branch integra-multisaida. No main, "Insert channel mix" é só placeholder (desabilitado).
- Diagnóstico do usuário: ao escolher Saída 1-8, o som cai no Master (fallback no código quando a porta extra não está conectada no host). Pad em Geral: ainda não confirmado que toca.
- Pendências de produto (ver NOTAS_PRODUTO.md): 
  1. Integrar multi-saída no main + publicar.
  2. IP USB do PC no app (cabo USB mede ~2 ms; Wi-Fi ~18 ms). Plano: campo "IP USB do PC" no app, enviar toques para o IP USB e Wi-Fi.
  3. Mixer de 3 bandas por pad.
  4. Stretch geral e por pad (modos moderne/retro/beat/pitch/cyclic; duração 1/16 a 16 barras; custom).
  5. Corte manual com Alt (cada corte para um número 1-6).
  6. Mapeamento de teclas do teclado por pad.
  7. Waveform de cada pad no app do celular.
  8. Editor de layout em módulos + escala de DPI.
  9. Tema claro/escuro, janela de configurações (engrenagem), papel de parede (PNG/JPG), opacidade, cor da waveform (HUE), download de papéis de parede e atualizações do GitHub só com internet, GIF por último.
  10. Smart BPM: verificar detecção e ajuste ao BPM do projeto FL.
  11. Crash ao arrastar para a timeline e ao clicar com botão direito: causa não investigada (o drag para a timeline foi descartado; plugin não é drag source).
- Não verificado no FL/Lemon: se o pad toca, e roteamento. Teste visual pendente.

## 5. Ambiente e ferramentas
- Desktop Commander: shell e arquivos. Cargo em C:\Users\Administrator\.cargo\bin. Usar cargo check e cargo test ANTES de dizer que compilou. Build longo: rodar em background (Start-Process) para não estourar o tempo.
- Compilar APK: não há SDK Android local; o APK só é verificado pelo CI (job android-apk).
- MCP Control (computer-use): janela do FL = window id (ver na sessão). OCR só en-US (usar languages=["en-US"]). Tela preta = janela errada; usar target_app FL64.
- Disco C: ~1,8 GB livres (alerta). Liberar espaço antes de salvar projeto grande.

## 6. MCP do FL Studio (fruityloops-mcp)
- Instalado via pip (fruityloops-mcp 1.1.0, flapi 1.0.1) no Python 3.12.
- Executável: C:\Users\Administrator\AppData\Local\Programs\Python\Python312\Scripts\fruityloops-mcp.exe
- Script no FL: Documents\Image-Line\FL Studio\Settings\Hardware\FLStudioMCP\device_FLStudioMCP.py
- Cadastrado em %APPDATA%\Claude\claude_desktop_config.json como "fruityloops" (backup feito).
- loopMIDI rodando com portas "FLStudioMCP RX" e "FLStudioMCP TX".
- Limitação: NÃO lê/controla roteamento de saída do plugin, inserts, medidores ou parâmetros de plugin. Serve para: nome/volume/pan/mute/solo de faixas, BPM, play/stop, salvar, desfazer.
- PARA ATIVAR (falta):
  1. Reiniciar o Claude Desktop (carrega o MCP "fruityloops").
  2. Reiniciar o FL Studio (ele só lê portas MIDI e scripts na inicialização). Salvar o projeto antes; checar espaço em disco.
  3. No FL: Options > MIDI Settings > Controller type: escolher "FLStudioMCP (user)". Input/Output: FLStudioMCP RX/TX (conferir).
- Teste de validação: pedir "nome da faixa 1 da Mixer" e ver se responde.

## 7. Regras de trabalho com este usuário
- Escrever em português. Respostas curtas e diretas.
- Não publicar (push) sem aprovação explícita; o push dispara release público.
- Commits locais: ok, mas descrever o que mudou e o que não foi testado.
- Não dizer que compilou/testou sem rodar. Não inventar estado do FL/Lemon.
- Ações destrutivas na DAW do usuário (adicionar canais, apertar espaço, mexer em projeto): só com pedido direto. Já aconteceu de criar canal Sampler por engano.
- Usuário prefere ação a perguntas, mas em operações de risco confirmar antes.

## 8. Próximos passos (ordem sugerida)
1. Confirmar CI #75 (007530a) verde e VST3 no release.
2. Validar MCP fruityloops (passos da seção 6).
3. Testar pad no FL/Lemon: pad em Geral toca? Ouvir sample toca? Saída 1 roteia? Usar o MCP ou MCP Control.
4. Decidir: publicar integra-multisaida no main (merge + push).
5. Campo IP USB no app (APK).
6. Depois, itens de produto da seção 4 um por vez, com cargo check/test e commit local.
