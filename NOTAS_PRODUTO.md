# Notas de produto (para não perder o rumo)

## Objetivo principal
- Mandar o arquivo MP4 (ou WAV, MP3, M4A, FLAC, OGG) do celular para o plugin.
- O plugin converte o áudio, detecta o BPM e pica a sample em partes (pads).
- Nome do produto: será trocado depois (o nome atual é provisório).

## Smart BPM
- Detectar o BPM da sample geral (a música inteira que veio do celular).
- Usar o BPM do projeto do FL Studio como referência, e ajustar a sample para casar com ele.
- Cada pad herda o mesmo ajuste de BPM da sample geral.

## Pads e mixer
- Cada pad tem a sua própria sample (o trecho picotado), o seu canal de saída e a sua cor.
- Pads podem ser individuais ou agrupados (vários pads no mesmo canal ou grupo).
- O objetivo é cada pad ir para o seu canal na mix do FL Studio (ou de qualquer DAW), com corte por grupo (cut 1 a 6).

## Fluxo de corte
- Picotar por transiente, por grade de BPM, em partes iguais, ou manualmente (Alt + clique).
- Stretch geral (na waveform grande) e stretch por pad (no editor pequeno, abaixo dos pads).

## Pendências ligadas ao objetivo
- Confirmar que o plugin recebe o MP4 do celular e converte bem (já existe via Wi-Fi e USB).
- Rotear os pads para as saídas da mix (multi-saída, ainda não testada no FL Studio).

## Papéis de parede, tema e internet (decidido)
- Engrenagem abre uma janela de configurações com abas: Tema, Papel de parede, Cor da waveform (HUE).
- Tema claro (padrão) e escuro. No claro, fontes pretas.
- Papéis de parede (PNG/JPG, depois GIF) são baixados do GitHub quando há internet, e ficam em cache.
- Também é possível adicionar uma imagem do Windows, e a escolha fica salva.
- Atualizações do plugin também são baixadas do GitHub, só com internet.
- Sem internet: o plugin funciona normalmente com o que já está em cache. Nada é baixado.
- Configurações ficam salvas no computador (globais), não por projeto.

- Aba Papel de parede tem controle de opacidade/escurecimento (0% a 100%): uma camada da cor do tema cobre a imagem de fundo, para destacar os blocos do plugin. Custo de CPU desprezível.
