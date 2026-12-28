# Formato de estudo do MyChess (`.pgn` + `.study.toml`)

Um **estudo** é um conjunto ordenado de **capítulos**. Cada capítulo é uma
partida (ou análise) com variações, comentários, NAGs e marcações. O formato é
**próprio do MyChess** e não tem equivalente no Scid vs PC, que só tem bancos e
partidas soltas. A ideia vem dos estudos do Lichess, e o arquivo é PGN comum
para que qualquer programa o leia.

- **Quem grava:** a camada compartilhada `mychess_app::study`
  (`crates/mychess-app/src/study/`), usada pelas ferramentas de
  `mychess_app::llm_tools` — hoje pelo servidor MCP e, quando a fatia chegar,
  pelo painel Assistente. O crate `mychess-mcp` é só a casca (regra
  `.claude/rules/mcp.md`: ferramenta nova mora em `llm_tools`). A GUI lê o
  arquivo como PGN comum (Arquivo > Abrir).
- **Especificação:** [`../specs/m10-1-servidor-mcp.md`](../specs/m10-1-servidor-mcp.md),
  seção 5 e decisões D4711-D4718. ADR:
  [`../adr/0020-servidor-mcp.md`](../adr/0020-servidor-mcp.md).

## 1. Arquivos

Na pasta `MyChess/Studies/` (criada pelo servidor na primeira gravação,
D4705):

| Arquivo | Conteúdo | Obrigatório |
|---|---|---|
| `<study_id>.pgn` | Os capítulos, um por partida, na ordem do estudo | sim: é a verdade |
| `<study_id>.study.toml` | Metadados que o PGN não guarda bem (seção 4) | não: recriável |
| `<study_id>.pgn.bak` | A versão anterior do `.pgn` (um nível) | não |

Qualquer `.pgn` que o usuário puser em `Studies/` é um estudo válido: o
`study_id` é o nome do arquivo sem a extensão, os metadados ausentes recebem
padrões (seção 4.2) e o `.study.toml` só é criado na primeira gravação feita
pelo servidor.

## 2. `study_id`

- Gerado a partir do nome do estudo: letras sem acento, minúsculas ASCII;
  qualquer sequência de outros caracteres vira um hífen; sem hífen no início
  nem no fim; até 64 caracteres. `"Najdorf: 6.Bg5!"` → `najdorf-6-bg5`.
  As letras acentuadas são dobradas por uma tabela própria do Latin-1 e do
  Latin Extended-A (`Índia` → `india`, `Grünfeld` → `grunfeld`), e não por
  decomposição NFKD: isso cobre todos os idiomas da interface sem acrescentar
  dependência. Letra fora dessas faixas vira hífen.
- Vazio depois da limpeza → `study`. Nome reservado do Windows (`con`, `prn`,
  `aux`, `nul`, `com1`-`com9`, `lpt1`-`lpt9`) → sufixo `-study`.
- Único **sem diferenciar caixa** (sistemas de arquivos do Windows e do
  macOS): se já existir, acrescenta `-2`, `-3`... O sufixo cabe dentro dos 64
  caracteres: o radical é cortado para dar lugar a ele.
- Um `study_id` recebido numa chamada é validado pela mesma regra antes de
  virar caminho: só `[a-z0-9-]`, 1 a 64 caracteres. Nunca contém separador de
  caminho.

## 3. O arquivo PGN

### 3.1 Codificação e escrita

- UTF-8 **sem BOM**, finais de linha `\n`, escrito com
  `mychess_pgn::write` e `WriteOptions::default()` (PGN estrito: NAG numérico,
  80 colunas).
- Uma linha em branco entre capítulos. Ordem dos capítulos = ordem no arquivo.
- Gravação atômica: temporário no mesmo diretório e `std::fs::rename`; a
  versão anterior é copiada para `.pgn.bak` antes (D4714).
- Leitura pelo leitor tolerante do `mychess-pgn`. Diagnósticos de leitura (de
  um arquivo editado à mão, por exemplo) voltam como avisos, e o servidor só
  regrava o arquivo quando alguém altera o estudo.

### 3.2 Tags de cada capítulo

| Tag | Valor | Notas |
|---|---|---|
| `Event` | `"<nome do estudo>: <nome do capítulo>"` | Como o Lichess exporta estudos **(confirmar)** |
| `Site` | `"MyChess"` | Para capítulo copiado de banco, o `Site` original é mantido |
| `Date` | data de criação do capítulo, `aaaa.mm.dd` | Original, se copiado de banco |
| `Round` | `"?"` | Original, se copiado |
| `White`, `Black` | `"?"` | Jogadores originais, se copiado |
| `Result` | `"*"` | Original, se copiado |
| `StudyName` | nome do estudo | Convenção do Lichess **(confirmar)** |
| `ChapterName` | nome do capítulo | Convenção do Lichess **(confirmar)** |
| `Orientation` | `"white"` ou `"black"` | Lado de baixo do tabuleiro; convenção do Lichess **(confirmar)** |
| `Annotator` | `"MyChess MCP"` ou `"MyChess MCP (<cliente>)"` | `<cliente>` = nome informado pelo cliente MCP em `clientInfo`, se houver |
| `SetUp`, `FEN` | `"1"`, FEN inicial | Só quando o capítulo não começa da posição inicial |
| `Variant` | `"Chess960"` | Só para Chess960 (M1-5) |
| `ECO`, `Opening` | código e nome | Quando `opening_identify` foi usado ou o capítulo veio de banco com ECO |
| `MyChessSource` | `"<base_id>#<número>"` | Só em capítulo copiado de um banco (D4746) |

Outras tags (`WhiteElo`, `TimeControl`...) são preservadas como vieram. Tags
`FEN`, `SetUp` e `Variant` são derivadas da posição inicial e não podem ser
alteradas por `chapter_edit set_tags`.

### 3.3 Conteúdo dos lances

- **Comentário inicial** do capítulo (antes do primeiro lance) = introdução do
  capítulo (`chapter_create.intro` ou `chapter_annotate` com `path: []`).
- **Comentários** em `{...}`, depois do lance; comentário antes do lance
  (`comment_before`) quando o `mychess-core` o guarda.
- **NAGs** numéricos (`$1`, `$14`...), até 8 por lance (limite do
  `mychess-core`).
- **Marcações** como comandos embutidos no comentário, no padrão
  ChessBase/Lichess: `[%cal Ge2e4,Rd8d1]` (setas) e `[%csl Gd4,Ye5]` (casas),
  com as cores `G` (verde), `R` (vermelho), `Y` (amarelo), `B` (azul) (D4717).
- **Avaliação** `[%eval +0.35]` (peões, com sinal, do ponto de vista das
  brancas) ou `[%eval #3]`/`[%eval #-3]`, no mesmo texto que a anotação
  automática grava (`mychess_app::format_score_text`, `ScoreFormat::Eval`) e
  que `mychess_core::eval_of` lê. **Só** o servidor grava, seguida da
  procedência em texto, por exemplo `{[%eval +0.35] Stockfish 18, depth 24.}`
  (D4716, D4723). A profundidade fica no texto, não dentro do comando: o
  sufixo `,24` usado por outros programas não é lido pelo `eval_of`.
- SAN dentro dos comentários usa letras inglesas (`Nf3`, `O-O`), seja qual for
  o idioma do texto (D4740).

Como as ferramentas tratam um comentário que já existe (D4804):

- O texto é lido em três partes — marcações (`[%cal]`, `[%csl]` e o `[%draw]`
  no estilo Scid que a GUI grava), comandos que só o servidor escreve
  (`[%eval]`, `[%clk]`, `[%emt]`) e a prosa. A gravação segue a ordem deste
  documento: comandos primeiro, prosa depois.
- `chapter_annotate` com `mode: "set"` troca **só a prosa**: a avaliação e as
  marcações ficam. `clear_marks` remove só as marcações, nunca a avaliação.
- Uma marcação nova substitui a que estava na mesma casa, ou a mesma seta nos
  dois sentidos, em vez de acumular.
- A avaliação é lida por `mychess_core::comments::embedded_commands`, e não por
  `eval_of`: este devolve só os centipeões, e o mate (`[%eval #3]`) precisa ser
  relido do comando.
- `engine_analyze` com `insert` grava no primeiro lance de cada linha o
  `[%eval]` e a procedência `"<engine>, depth <n>."` (D4723, D4806). Repetir a
  análise no mesmo nó **substitui** as duas, em vez de empilhar: a avaliação
  antiga sai dos comandos e a frase de procedência anterior sai da prosa
  (`<nome>, depth <número>`, com ou sem ponto final). A prosa que o modelo
  escreveu é preservada.

## 4. O arquivo `.study.toml`

### 4.1 Campos

```toml
format = "mychess-study"            # obrigatório, exatamente este texto
version = 1                         # obrigatório
name = "Najdorf: 6.Bg5"             # 1 a 120 caracteres
description = "Linhas principais e ideias para as pretas."   # opcional; até 2 000 caracteres
language = "pt-BR"                  # opcional; etiqueta BCP 47 do idioma do conteúdo
orientation = "black"               # opcional; padrão dos capítulos novos
created = "2026-10-30T14:05:00Z"    # RFC 3339, UTC
updated = "2026-10-30T14:40:12Z"    # RFC 3339, UTC; atualizado a cada gravação
created_by = "mychess-mcp 0.1.0"    # programa e versão
```

### 4.2 Regras

- Leitura **tolerante**: campo desconhecido é ignorado, campo ausente recebe o
  padrão, e arquivo ilegível ou ausente não impede abrir o estudo (o PGN é a
  verdade). Padrões: `name` = `StudyName` do primeiro capítulo ou o
  `study_id`; `language` ausente; `created`/`updated` = data do `.pgn`.
- `version` maior que a conhecida: o servidor abre o estudo só para leitura e
  avisa.
- Até 16 KiB; maior que isso é tratado como ausente, com aviso.
- Gravado com a mesma escrita atômica do PGN, logo depois dele.

## 5. Endereço de nó: o caminho de lances

- O endereço de um nó é a **lista de lances em SAN** desde a posição inicial
  do capítulo até ele, passando por variações quando for o caso. A raiz (a
  posição antes do primeiro lance) é `[]`.
- Como a árvore do `mychess-core` nunca tem dois filhos com o mesmo lance
  (`Game::find_child`), o caminho identifica um único nó. Exemplo:

  ```pgn
  1. e4 c5 2. Nf3 (2. Nc3 Nc6 3. g3) 2... d6
  ```

  | Nó | Caminho |
  |---|---|
  | posição inicial | `[]` |
  | 2. Nf3 | `["e4", "c5", "Nf3"]` |
  | 2... d6 | `["e4", "c5", "Nf3", "d6"]` |
  | 3. g3 (na variação) | `["e4", "c5", "Nc3", "Nc6", "g3"]` |

- **Entrada tolerante, saída canônica:** cada elemento aceita SAN tolerante
  (`0-0`, `Nbd7` com desambiguação desnecessária, `e8Q`) ou UCI (`e2e4`); o
  servidor sempre devolve a SAN canônica do `mychess-core`.
- **Estabilidade:** promover, reordenar ou apagar **outras** variações não
  muda o caminho de um nó; o caminho só deixa de valer se um lance dele for
  apagado (`delete_variation`, `truncate_after`).
- Limite: 1 000 lances por caminho (D4712).

## 6. Revisão

`revision` = FNV-1a de 64 bits (`offset basis 0xcbf29ce484222325`, primo
`0x100000001b3`) sobre os bytes do `.pgn` como gravado, em 16 dígitos
hexadecimais minúsculos. Não depende do `.study.toml`. Duas leituras do mesmo
arquivo dão a mesma revisão em qualquer plataforma (D4713).

## 7. Limites

| Item | Limite | Ao exceder |
|---|---|---|
| Capítulos por estudo | 64 | `limit_exceeded` |
| Nós por capítulo | 20 000 | `limit_exceeded` |
| Tamanho do `.pgn` | 4 MiB | `limit_exceeded` ao gravar; leitura de arquivo maior recusada (`corrupt_file`) |
| Comentário | 4 000 caracteres | `limit_exceeded` |
| Nome do estudo ou do capítulo | 120 caracteres | `limit_exceeded` |
| Marcações por nó | 32 | `limit_exceeded` |
| Caminho | 1 000 lances | `limit_exceeded` |

## 8. Compatibilidade

- **MyChess:** abre como PGN (Arquivo > Abrir, banco somente leitura, M3-3c)
  e importa para SI4 (Arquivo > Importar arquivo PGN, M3-8). Setas, casas e
  avaliações aparecem no tabuleiro e nos gráficos.
- **Scid vs PC, ChessBase e outros:** leem o PGN; tags desconhecidas são
  ignoradas ou preservadas conforme o programa.
- **Lichess:** importar o PGN num estudo cria um capítulo por partida
  **(confirmar o limite de capítulos por importação e o uso de
  `ChapterName`/`Orientation`)**.

## 9. Exemplo

```pgn
[Event "Najdorf: 6.Bg5: Linha principal 6...e6"]
[Site "MyChess"]
[Date "2026.10.30"]
[Round "?"]
[White "?"]
[Black "?"]
[Result "*"]
[StudyName "Najdorf: 6.Bg5"]
[ChapterName "Linha principal 6...e6"]
[Orientation "black"]
[Annotator "MyChess MCP (claude-code)"]
[ECO "B96"]
[Opening "Sicilian: Najdorf, 6.Bg5"]

{Introdução: o ataque 6.Bg5 mira o cavalo de f6 e prepara f4.} 1. e4 c5 2. Nf3
d6 3. d4 cxd4 4. Nxd4 Nf6 5. Nc3 a6 6. Bg5 e6 {[%csl Gf4] As brancas
preparam f4 e o roque grande.} 7. f4 {[%eval +0.32] Stockfish 18, depth 24.}
(7. Qf3 Be7 8. O-O-O) 7... Be7 $5 *
```
