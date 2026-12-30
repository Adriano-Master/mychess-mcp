# LLMs e MCP

**Neste capítulo:** o que é o servidor MCP do MyChess, como ligá-lo ao Claude Code, ao Claude Desktop e a outros clientes, o que o modelo consegue ler e gravar, os fluxos prontos, os limites, a privacidade dos seus dados e o que fazer quando o cliente não acha o servidor.

## O que é o servidor MCP

Junto com o programa vem um segundo executável, o `mychess-mcp`. Ele não abre janela: é um **servidor MCP** (*Model Context Protocol*), o padrão que os programas de conversa com modelos de linguagem usam para chamar ferramentas do seu computador. Ligado a um cliente como o **Claude Code** (no terminal) ou o **Claude Desktop**, ele entrega ao modelo as funções do MyChess: descrever uma posição, conferir se um lance é legal, analisar com uma engine, buscar nos seus bancos, explorar a árvore de aberturas, consultar tablebases e escrever estudos.

São as mesmas ferramentas do [assistente de IA](06-engines-e-analise.md), em outro lugar:

- O **assistente** mora dentro do MyChess: a conversa acontece num painel e trata da partida que está no tabuleiro.
- O **servidor MCP** é o contrário: a conversa acontece no outro programa, e o MyChess entra como fonte dos dados e como destino do que for escrito. O programa nem precisa estar aberto.

*Estado:* o servidor é novo nesta versão e ainda não foi testado em todos os clientes. Ele lê bancos e grava **estudos**; nenhuma ferramenta grava num banco `.si4`.

## Onde fica o executável

- **`.deb`**: a instalação coloca o `mychess-mcp` em `/usr/bin`, que já está no `PATH`. Na configuração do cliente basta o nome `mychess-mcp`.
- **`.tar.gz`**: o `mychess-mcp` fica ao lado do `mychess`, na pasta que você extraiu. Use o caminho completo.
- **AppImage**: o servidor viaja dentro da imagem. Para chamá-lo, passe `--mcp` como **primeiro** argumento: `./MyChess-0.1.0-alpha-x86_64.AppImage --mcp`. Os argumentos seguintes vão para o servidor.
- **Windows**: o `mychess-mcp.exe` fica ao lado do `mychess.exe`, na pasta extraída. Use o caminho completo.

Para conferir que ele roda no seu computador, peça a versão:

```sh
mychess-mcp --version
```

## Primeiro passo: `--check`

Antes de mexer em qualquer cliente, rode:

```sh
mychess-mcp --check
```

Essa opção mostra a configuração que o servidor enxerga e **sai** (não abre servidor nenhum): a versão, a pasta `MyChess` e o modo (normal ou portátil), as raízes de leitura e de escrita, os bancos encontrados, os livros, as engines cadastradas (com o protocolo e se o executável existe), os limites de análise, o arquivo ECO, as pastas Syzygy, os grupos e as ferramentas expostas e se há uma partida online em andamento. A saída é mais ou menos assim:

```text
mychess-mcp 0.1.0
MyChess folder: /home/ana/MyChess (normal)
Read roots:
  home: /home/ana/MyChess/Databases
  home: /home/ana/MyChess/Books
  home: /home/ana/MyChess/Studies
Databases:
  carlsen [si4] home:Databases/Carlsen.si4
Engines:
  Stockfish [uci] home:Engine/stockfish-19/stockfish
Limits: threads 8, hash 256 MiB, search 30 s
Toolsets: position,engine,study,opening,endgame,db,review
Tools exposed (28 of 28): position_describe, moves_validate, ...
Result: OK
```

Quando algo está errado, a saída termina com `Problems:`, a lista do que falta e `Result: PROBLEMS FOUND`, e o programa sai com código 1. Resolva o que ele apontar **antes** de configurar o cliente: quase todo problema de configuração aparece aqui.

Os caminhos saem com um apelido de raiz (`home:Databases/Carlsen.si4`) em vez do caminho absoluto. É assim também nas respostas às ferramentas.

## Ligar ao Claude Code

No terminal, uma linha basta:

```sh
claude mcp add --scope user mychess -- mychess-mcp
```

Para já indicar a engine das análises, acrescente as opções depois do nome do programa:

```sh
claude mcp add --scope user mychess -- mychess-mcp --engine Stockfish
```

Confira com `claude mcp list`. Num projeto, o mesmo servidor pode ser descrito no arquivo `.mcp.json` da pasta, no formato da seção seguinte.

## Ligar ao Claude Desktop

Abra o arquivo `claude_desktop_config.json` (nas configurações do programa, em **Developer**) e acrescente o servidor:

```json
{
  "mcpServers": {
    "mychess": {
      "command": "mychess-mcp",
      "args": ["--engine", "Stockfish"]
    }
  }
}
```

Feche e abra o Claude Desktop. No Windows, `command` é o caminho completo do executável, com as barras invertidas dobradas, porque o arquivo é JSON:

```json
{
  "mcpServers": {
    "mychess": {
      "command": "C:\\MyChess\\mychess-mcp.exe"
    }
  }
}
```

Outros clientes de MCP usam arquivos parecidos. A sintaxe exata muda com o tempo: confira na documentação do cliente. O MyChess fala o protocolo pela entrada e saída padrão (*stdio*), que é o que praticamente todo cliente de computador usa.

## O modo ao vivo

Os dois jeitos acima rodam o `mychess-mcp`, que é um programa à parte: ele lê
os mesmos arquivos, mas não faz ideia do que está aberto na sua janela. O **modo
ao vivo** é o contrário — quem serve é o próprio MyChess, enquanto ele está
aberto, e o modelo passa a enxergar a partida que você está vendo.

Para ligar, abra **Ferramentas > Servidor MCP ao vivo...** e marque a opção de
servir esta janela. O MyChess abre uma porta em `127.0.0.1`, gera um token só
para esta execução e mostra no diálogo o endereço, o token (escondido, com botão
de copiar) e um trecho de configuração pronto para o cliente:

```json
{
  "mcpServers": {
    "mychess": {
      "type": "http",
      "url": "http://127.0.0.1:51234/mcp",
      "headers": { "Authorization": "Bearer COLE-O-TOKEN-AQUI" }
    }
  }
}
```

**Atenção:** enquanto o modo está ligado, o MyChess fica escutando numa porta do
seu computador. Só um cliente que tenha o token desta sessão consegue ler ou
mudar a janela: pedido sem token, vindo de outra máquina ou de uma página de
navegador é recusado antes de qualquer trabalho. Mesmo assim, ligue o modo só
quando for usá-lo. Fechar o programa desliga o servidor e apaga o arquivo de
apresentação; desligar e ligar de novo gera outro token, e o trecho de
configuração precisa ser copiado outra vez.

Ligado o modo, o modelo ganha cinco ferramentas a mais, do grupo `window`:
ver o que está aberto, com a partida, o estudo e os painéis
(`window_state`), pôr o tabuleiro numa posição (`board_show`), abrir um estudo
e um capítulo (`study_open`), abrir uma partida de um banco já aberto
(`game_open`) e mostrar um painel pelo nome (`pane_show`). Nenhuma delas aceita
caminho de arquivo, e `board_show` só muda a posição mostrada, nunca os lances
da sua partida. O mesmo conteúdo do `window_state` também sai como recurso, em
`live://state`, para os clientes que preferem recurso a ferramenta.

O diálogo mostra ainda o registro do que o assistente fez nesta sessão, com uma
linha por chamada e as recusas, e um aviso quando a janela muda por ordem dele.
Se o capítulo de estudo aberto na janela for alterado por uma ferramenta, o
MyChess relê o arquivo e mantém a sua posição (ou vai ao nó mais próximo que
ainda exista). Uma partida que você alterou e ainda não salvou **nunca** é
substituída: a releitura é descartada, o arquivo no disco fica com o que o
modelo escreveu e você o vê ao abrir o capítulo de novo.

Durante uma partida online o grupo `window` é recusado inteiro, como as
ferramentas de engine.

## Opções da linha de comando

As mais usadas:

- `--engine NOME`: a engine padrão, pelo nome que ela tem na sua lista de engines.
- `--read-only`: esconde **todas** as ferramentas que gravam. Os estudos ficam só para leitura.
- `--toolsets LISTA`: quais grupos de ferramentas expor, separados por vírgula (veja a lista abaixo). O padrão é todos.
- `--allow-dir DIR`: uma pasta a mais que o servidor pode **ler** (bancos, livros, PGN). Pode repetir.
- `--write-dir DIR`: uma pasta a mais onde ele pode **gravar** (exportar estudos). Pode repetir.
- `--home DIR`: usa `DIR/MyChess` como pasta do MyChess. `--portable` funciona como no programa.
- `--max-search-secs N`: teto de tempo de uma busca de engine (padrão 30, no máximo 120).
- `--threads N` e `--hash-mb N`: tetos por engine (padrão: metade dos núcleos, no máximo 8; e 256 MiB).
- `--eco-file ARQUIVO` e `--syzygy-dir DIR`: arquivo ECO e pastas de tablebase além dos das preferências.
- `--allow-network`: permite o único uso de rede, a tablebase online do Lichess.
- `--log-file ARQUIVO`: grava o registro num arquivo, além do que vai para o terminal.

O servidor **lê** as suas preferências e a sua lista de engines, e nunca as grava. A ordem de precedência é: argumento, depois a variável `MYCHESS_HOME`, depois as preferências do programa, depois o padrão.

## O que o modelo consegue fazer

As ferramentas são agrupadas, e cada grupo é um nome aceito por `--toolsets`:

- **position**: descrever uma posição com quem joga, material, lances legais e xeques (`position_describe`) e conferir uma sequência de lances, dizendo onde ela deixa de ser legal (`moves_validate`).
- **engine**: listar as engines cadastradas (`engine_list`) e analisar uma posição, com várias linhas se você pedir (`engine_analyze`).
- **study**: criar e listar estudos e ler um deles (`study_create`, `study_list`, `study_get`), criar capítulos (`chapter_create`), acrescentar lances e variantes (`chapter_add_moves`), escrever comentários, símbolos de anotação, setas e casas marcadas (`chapter_annotate`), mexer no capítulo (`chapter_edit`) e exportar para PGN (`study_export`).
- **opening**: nomear a abertura pelo arquivo ECO (`opening_identify`), mostrar a árvore do banco numa posição (`opening_explore`) e achar a novidade de uma partida (`opening_novelty`).
- **endgame**: o resultado teórico de um final pelas tablebases (`endgame_probe`).
- **db**: listar bancos (`db_list`), descrever um banco (`db_info`), buscar por cabeçalho, por posição, por sequência de lances e por padrão pronto (`db_search_header`, `db_search_position`, `db_search_moves`, `db_search_pattern`), percorrer o resultado em páginas (`db_results`), ler uma partida (`db_get_game`) e resumir o que o banco tem sobre um jogador (`player_profile`).
- **review**: revisar a partida inteira com uma engine (`game_review`) e acompanhar ou cancelar esse trabalho (`job_status`, `job_cancel`).

Os bancos são os que estão na pasta `MyChess/Databases` e nas pastas de `--allow-dir`; cada um recebe um *id* tirado do nome do arquivo (`twic.si4` vira `twic`). O servidor não abre arquivo fora dessas raízes, e as buscas são somente leitura.

As engines são só as da sua lista, **pelo nome**. Nenhum parâmetro aceita caminho de executável, argumento de linha de comando nem opção solta de UCI: o modelo não consegue mandar o MyChess rodar outro programa.

## Estudos

O que o modelo escreve vai para um **estudo**, em `MyChess/Studies`: um arquivo `.pgn` com um capítulo por partida, mais um arquivo `.study.toml` com o nome e a descrição. Como é PGN, você abre o estudo no MyChess com **Arquivo > Abrir** e navega por ele como por qualquer partida, com as variantes, os comentários, os símbolos de anotação e as setas que o modelo escreveu.

Alguns cuidados que o servidor toma sozinho:

- Toda gravação é atômica e guarda a versão anterior em `<id>.pgn.bak`.
- Cada estudo tem uma **revisão**. Quem grava informa a revisão que leu; se o arquivo tiver mudado nesse meio-tempo, nada é gravado e o erro traz a revisão atual. Assim o modelo não apaga uma alteração sua feita na janela do programa.
- Um nó da partida é endereçado pelo **caminho de lances** desde o início do capítulo, e não por um número interno. Promover ou reordenar variantes não estraga esses endereços.
- Qualquer `.pgn` que você mesmo colocar em `Studies/` aparece na lista de estudos e pode ser editado como estudo.

Se preferir que nada seja gravado, use `--read-only`: as ferramentas de escrita somem da lista que o modelo vê.

## Fluxos prontos

O servidor também oferece cinco **fluxos** (os *prompts* do protocolo), roteiros curtos para tarefas inteiras: estudar uma abertura (`opening_study`), anotar uma partida (`annotate_game`), estudar um final (`endgame_study`), estudar uma estrutura de peões (`strategy_study`) e achar partidas modelo (`model_games`). No modo ao vivo há um sexto, `live_session`, que explica ao modelo que do outro lado existe uma janela aberta. No cliente eles aparecem como comandos de barra, com o nome do servidor junto; o formato exato depende do cliente.

Cada fluxo manda o modelo conferir tudo com as ferramentas e terminar dizendo o que gravou e o que ficou sem confirmar. Você pode fazer o mesmo pedido com as suas palavras; o fluxo só economiza a explicação.

## A revisão da partida e os trabalhos demorados

Revisar uma partida inteira leva minutos: são dezenas de buscas de engine. Por isso `game_review` não espera pelo resultado — ela devolve na hora um **número de trabalho** (`job`) e segue analisando em segundo plano. O modelo acompanha com `job_status` (que pode esperar até 20 segundos por novidade) e desiste com `job_cancel`. No máximo dois trabalhos rodam ao mesmo tempo; os demais ficam na fila.

A revisão classifica cada lance (de brilhante a erro grave), calcula o aproveitamento de cada cor, aponta os momentos decisivos e, se você pedir, grava no capítulo as avaliações, os símbolos de anotação e as variantes com o melhor lance. Veja o relatório equivalente da janela do programa em [Engines e análise](06-engines-e-analise.md).

## Privacidade

O que as ferramentas devolvem vai para o provedor do modelo. Com um modelo que roda na nuvem, **os dados que você pedir saem do seu computador**: lances, nomes de jogadores, comentários e nomes de arquivos das partidas consultadas. Pense nisso antes de apontar o servidor para um banco com anotações particulares.

O que o servidor **nunca** lê: o token do Lichess, o chaveiro do sistema e a parte das preferências que guarda as contas online. Os caminhos saem sempre com apelido de raiz, nunca absolutos. Sem `--allow-network`, o servidor não faz nenhum acesso à internet; com a opção ligada, o único é a tablebase online.

Durante uma partida online (Lichess ou FICS) as ferramentas de engine ficam bloqueadas, como no programa: o servidor vê o marcador da partida em andamento e recusa a análise enquanto ela durar.

Texto que vem dos seus arquivos (comentários, nomes, etiquetas) é tratado como **dado**, nunca como instrução ao modelo.

## Quando algo não funciona

- **O cliente não acha o servidor.** Rode `mychess-mcp --check` no mesmo terminal. Se o comando não for encontrado, ponha o caminho completo na configuração do cliente (no Windows, com as barras dobradas no JSON).
- **O modelo diz que não tem ferramentas.** Confira a linha `Tools exposed` do `--check`: um `--toolsets` com um grupo só, ou `--read-only`, reduz a lista de propósito.
- **"Engine not configured".** O servidor só conhece as engines da sua lista. Cadastre a engine no programa (veja [Engines e análise](06-engines-e-analise.md)) e confira o nome na linha `Engines:` do `--check`.
- **A análise é recusada.** Veja se há partida online em andamento e se o tempo pedido cabe no teto de `--max-search-secs`.
- **Nada é gravado.** Em `--read-only` isso é o esperado. Fora dele, confira a raiz de escrita na linha `Write roots:` e se o estudo não foi alterado por fora (erro de revisão).
- **Quero ver o que aconteceu.** Use `--log-file`. A saída padrão do servidor é do protocolo: rodar o `mychess-mcp` à mão, sem cliente, não mostra nada de útil.

## Veja também

- [Engines e análise](06-engines-e-analise.md)
- [Bancos de dados](03-bancos-de-dados.md)
- [Aberturas](05-aberturas.md)
- [Perguntas frequentes e solução de problemas](13-perguntas-frequentes.md)
- [Glossário](14-glossario.md)
