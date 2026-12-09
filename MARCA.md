# Selo

O selo é o que faz uma carta andar: diz que ela foi vista, conferida e pode seguir. O projeto faz isso
com o seu Gmail: separa, guarda, joga fora o que não presta e te entrega só o que importa. Roda tudo
local, com um modelo que aprende com você.

O projeto se chamava Escaninho até dezembro de 2026. O sistema visual completo (cores, tipos, cantos,
componentes, regras) está em `DESIGN.md`. Este arquivo guarda só a marca.

## Símbolo

`web/marca.svg`: um selo azul-correio de borda picotada sobre papel, com um envelope no meio e o aro
vermelho do carimbo no canto de cima. A silhueta picotada é o que faz o ícone ser lido até em 16 px.

## Cores da marca

| Nome | Cor | Uso |
|---|---|---|
| Azul-correio | `#1F4E79` | ação principal (Escrever, Responder, Enviar) e o selo. Só em coisa clicável |
| Azul vivo | `#2F6FAE` | marcas sem texto: não lido, foco, seleção |
| Papel | `#F4EEE2` | fundo do app e do ícone |
| Tinta | `#17263A` | texto |
| Carimbo | `#D2462F` | o carimbo do símbolo; na interface, só o tom escuro no "pede ação" |
| Musgo | `#2F6B3F` | manter |
| Sépia | `#7A5A2E` | arquivar |
| Vinho | `#93323E` | lixeira e o modo Executar |

Regra principal: a cor forte só aparece onde dá para clicar.

## Tipografia

DM Serif Display nos títulos e no nome, DM Sans no resto, as duas embutidas no binário
(`web/fonts/`). A serifa nunca vai em negrito nem abaixo de 24 px.

## Voz

Português direto, sem pressa e sem alarme. A IA fala em frases simples ("A IA guardou em Vagas e
sugere deixar na caixa de entrada"), diz o que chegou e o que pede ação, sem drama.
