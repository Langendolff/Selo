<div align="center">

<img src="web/marca.svg" width="112" alt="Ícone do Selo">

# Selo

**O correio que chega já separado.**

Triagem, resumo diário e correio do Gmail com IA local (Ollama). Aprende com as suas correções, nada some sem volta.

![Rust](https://img.shields.io/badge/Rust-2024-B7410E?style=flat-square&logo=rust&logoColor=white)
![Ollama](https://img.shields.io/badge/IA-Ollama%20local-17263A?style=flat-square&logo=ollama&logoColor=white)
![Gmail](https://img.shields.io/badge/Gmail-IMAP%20%2B%20SMTP-1F4E79?style=flat-square&logo=gmail&logoColor=white)
![Linux](https://img.shields.io/badge/Linux-WebKitGTK-7A5A2E?style=flat-square&logo=linux&logoColor=white)
![Nuvem](https://img.shields.io/badge/nuvem-nenhuma-D2462F?style=flat-square)

[Instalar](#instalação) · [Comandos](#comandos) · [Arquitetura](#arquitetura)

</div>

## Por que o Selo

A caixa de entrada mistura o que importa com promoção, aviso de entrega, código de login vencido e
newsletter. O Selo põe cada email no seu lugar com um modelo que roda na sua máquina, sem mandar
o seu correio para nenhum serviço de IA. Quando ele erra, você corrige no próprio email e a correção
vira regra para aquele remetente.

Uma tela só junta o correio e a triagem: você lê, responde (com sugestão da IA no seu estilo) e corrige
a IA sem trocar de ferramenta. Roda como app desktop ou no navegador. Um binário só, em Rust.

## Funcionalidades

- **Triagem com IA local:** cada email ganha categoria e ação (manter, arquivar, lixeira), aplicadas
  como marcadores do Gmail.
- **Categorias do seu correio:** nada vem pronto. Na primeira triagem, os marcadores que você já tinha
  no Gmail viram categorias e a IA lê remetentes e assuntos recentes para criar as outras. Na tela
  Marcadores você renomeia, descreve, protege ou apaga cada uma, e o marcador do Gmail acompanha.
- **No seu idioma:** resumos, explicações e categorias novas saem no idioma que você escolhe na
  primeira abertura (português, inglês, espanhol, francês, alemão ou italiano).
- **Aprende com você:** lê as mudanças que você fez no Gmail e cada correção vira regra por remetente
  ou `@domínio`.
- **Travas de segurança:** categorias protegidas nunca vão para a lixeira pela IA; lixeira duvidosa vira
  arquivar, com o motivo.
- **Modo simulação:** mostra o que faria sem tocar no Gmail. Executar pede confirmação.
- **Limpeza automática:** pedidos entregues há dois dias, ofertas da Steam vencidas e códigos de uso
  único com validade vencida vão para a lixeira (recuperável).
- **Resumo diário** em Markdown: o que chegou e o que pede ação.
- **Correio completo:** pastas, busca, conversas, responder, encaminhar, estrela, envio por SMTP e
  sugestão de texto pela IA. Atalhos `c`, `r`, `e`, `#`.
- **Anexos:** clique para baixar (no app desktop vão para Downloads); anexe com o botão ou arrastando
  arquivos, até 18 MB por email. Encaminhar leva os anexos originais, e dá para tirar algum.

## Instalação

No Linux (x86_64 ou ARM), uma linha no terminal:

```sh
curl -fsSL https://raw.githubusercontent.com/Langendolff/Selo/main/install.sh | sh
```

O instalador baixa o Selo pronto, cria o atalho no menu de apps, instala o [Ollama](https://ollama.com/)
se faltar e baixa o modelo de IA que cabe na sua memória. Ele pergunta antes de cada passo que usa `sudo`.
Depois é só abrir o Selo pelo menu: na primeira vez ele pede o seu Gmail e uma
[senha de app](https://myaccount.google.com/apppasswords), que precisa da verificação em duas etapas ligada.
Quem prefere o terminal pode rodar `selo configurar`.

| Memória do computador | Modelo escolhido | Observação |
|---|---|---|
| 16 GB ou mais | `qwen3:8b` | o mais certeiro |
| 8 GB | `qwen3:4b-instruct` | bom na triagem, cabe com folga |
| menos de 8 GB | `qwen3:1.7b` | mais emails caem em Outros |

Placa de vídeo ajuda mas não é obrigatória: sem ela o Ollama roda na CPU, mais devagar. Para trocar o
modelo, mude `modelo_triagem` e `modelo_resumo` em `~/.local/share/selo/config.json`.

Para tirar o Selo: `sh install.sh --remover` (seus dados ficam). Para compilar em vez de baixar, clone o
repositório e rode `sh install.sh --compilar` (precisa de [Rust](https://rustup.rs/) e do WebKitGTK 4.1 de
desenvolvimento). Sem o WebKitGTK, `cargo install --path . --no-default-features` faz uma versão que abre
no navegador (`selo painel`).

### Ajustes no `config.json`

- `perfil`: uma ou duas frases sobre você. A IA usa para separar trabalho, estudos e pessoal.
- `dominios`: domínios que você já sabe onde vão, como `{"Trabalho": "minhaempresa.com.br"}`.
- `protegidas`: categorias que a IA nunca manda para a lixeira sozinha.
- `idioma`: em que idioma a IA escreve (ex.: `"English"`); vazio segue o do sistema.

A senha fica em `~/.config/selo/credentials` (email na 1ª linha, senha de app na 2ª), legível só pelo
seu usuário.

## Comandos

```sh
selo configurar                    # conta do Gmail, nome e perfil
selo app                           # janela própria
selo painel                        # mesmo painel no navegador (127.0.0.1:8765)
selo diario                        # aprender + triar + pedidos + ofertas + códigos + resumo
selo triar --dias 3 --limite 150
selo triar --tudo                  # a caixa de entrada inteira (retoma de onde parou)
selo triar --outros                # tenta de novo o que a IA pôs em Outros (caixa e arquivo)
selo triar --categoria Compras     # reavalia emails de Compras e pode movê-los para outra categoria
selo categoria                     # lista categorias; use Pai/Filha para subcategorias
selo categoria --importar          # traz os seus marcadores do Gmail como categorias
selo categoria --descobrir         # marcadores + categorias que a IA propõe a partir dos emails recentes
selo categoria Compras/Notas fiscais "documentos fiscais"
selo categoria Jogos "Steam, Epic, lojas de jogos"
selo empresa dominio.com           # o que a pesquisa na web diz do remetente
selo marcadores [--limpar-antigos]
selo marcadores --migrar-ia        # troca IA/… por marcadores diretos, sem apagar emails
selo ofertas --simular             # Steam: oferta vencida vai para a lixeira
selo pedidos --simular             # pedido entregue há 2 dias vai para a lixeira
selo codigos --simular             # códigos com validade vencida vão para a lixeira
selo modo simulacao|executar       # simulação não altera nada no Gmail
selo corrigir ID lixeira Promoções
selo regra @loja.com.br lixeira Promoções
selo regras | status | remetentes [PASTA]
```

## Dados

Tudo fica em `~/.local/share/selo/` (ou `$SELO_DIR`): `memoria.db`, `config.json`,
`resumos/` e `avatares/`. O painel só escuta em `127.0.0.1` e toda escrita exige o cabeçalho `X-Painel`.

O projeto se chamava **Escaninho**. Na primeira vez que roda, o Selo renomeia `~/.local/share/escaninho/`
para `~/.local/share/selo/`; `$ESCANINHO_DIR` continua aceito.

## Arquitetura

| Módulo | O que faz |
|---|---|
| `src/main.rs` | linha de comando |
| `src/imap.rs` | cliente IMAP do Gmail (X-GM-RAW, X-GM-LABELS, X-GM-THRID) |
| `src/mime.rs` | cabeçalhos, texto e anexos dos emails |
| `src/triagem.rs` | categorias, regras, travas de segurança, aplicar no Gmail |
| `src/descoberta.rs` | categorias que nascem do seu correio; renomear e apagar com o marcador do Gmail |
| `src/aprendizado.rs` | lê suas mudanças no Gmail e gera regras |
| `src/codigos.rs` | move códigos de uso único vencidos para a lixeira |
| `src/resumo.rs` | resumo diário em Markdown |
| `src/correio.rs` | ler, agir, enviar (SMTP) e escrever com IA |
| `src/painel.rs` | servidor do painel (só 127.0.0.1, escrita exige `X-Painel`) |
| `src/desktop.rs` | app desktop (WebKitGTK) |
| `src/remetentes.rs` | diagnóstico só leitura por remetente |
| `src/pedidos.rs` | limpa o pedido inteiro dois dias depois do aviso de entrega |
| `src/ofertas.rs` | ofertas da Steam: lê o prazo no email (ou pergunta à loja) e limpa as vencidas |
| `src/avatar.rs` | foto do remetente: Gravatar ou ícone do site, com cache em `avatares/` |
| `src/primeiro_uso.rs` | boas-vindas: conta do Gmail, perfil e se o Ollama tem o modelo |
| `web/` | `app.html` (a interface toda), fontes DM Sans e DM Serif Display e símbolo, embutidos no binário |

`cargo test` roda os testes (UTF-7, parser IMAP, MIME, travas). Marca e sistema visual em
[`MARCA.md`](MARCA.md) e [`DESIGN.md`](DESIGN.md).

## Status

Versão 0.2.0, em uso diário. Feito para uma conta Gmail; outros provedores IMAP não
foram testados.
