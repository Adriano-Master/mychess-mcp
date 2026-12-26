# ADR 0020: Servidor MCP (`mychess-mcp`) para LLMs: binário stdio sobre `rmcp`, estudos em PGN e ferramentas fundamentadas

- **Status:** proposta pelo orquestrador (2026-10-30); aguarda o dono.
  Especificação: [`docs/specs/m10-1-servidor-mcp.md`](../specs/m10-1-servidor-mcp.md)
  (D4700-D4799). Formato do estudo:
  [`docs/formatos/estudo-mychess.md`](../formatos/estudo-mychess.md).

## Contexto

Pedido do usuário em 2026-10-30: permitir que um LLM use os recursos do MyChess
para **criar estudos** (com a engine e com validação de lances, anotando
partidas, aberturas, estratégias e finais) e para **operar sobre os bancos de
dados** (buscas).

Fatos que pesam na decisão:

- **LLMs inventam lances e avaliações.** Um LLM sozinho escreve SAN ilegal,
  confunde a posição depois de alguns lances e dá números de avaliação sem
  base. O MyChess já tem as fontes de verdade: regras e SAN (`mychess-core`),
  engines UCI/XBoard (`mychess-engine`), tablebases (`mychess-tablebase`),
  estatísticas de bancos, árvore, ECO e novidade (`mychess-db`), livros
  (`mychess-book`), detectores táticos e estruturais (`mychess-core::tactics`),
  classificação de lances e precisão (`mychess-app::report`) e regras da
  anotação automática (`mychess-app::annotate`).
- **MCP (Model Context Protocol)** é o protocolo aberto pelo qual clientes de
  LLM (Claude Code, Claude Desktop e outros) chamam ferramentas locais. A
  revisão estável atual é a **2026-07-28** (lida em 2026-10-30 no
  [changelog oficial](https://modelcontextprotocol.io/specification/2026-07-28/changelog)):
  protocolo **sem estado** (sem `initialize` nem sessões; cada requisição leva a
  versão em `_meta`), `server/discover` obrigatório, estado entre chamadas por
  **identificadores emitidos pelo servidor e passados como argumentos**,
  resultados com `resultType`, *Tasks* movidas para uma extensão, e **Roots,
  Sampling e Logging depreciados**.
- **SDK oficial em Rust:** `rmcp` 3.8.0 (crates.io, 2026-10-26), Apache-2.0,
  MSRV 1.88 (o workspace usa 1.99). Implementa a 2026-07-28 de forma sem estado
  e continua compatível com a 2025-11-25. Features relevantes: `server`,
  `macros`, `transport-io` (stdio), `transport-streamable-http-server`. Lança
  versões com frequência (3.3 → 3.8 em sete semanas).
- Restrições do projeto: camadas e MVU (ADR 0001); `update` puro; a CLI não usa
  o `mychess-app` (`m3-5-mychess-cli.md`); um único processo grava num banco
  SI4 por vez (`formatos-binarios.md`); bloqueio de assistência durante partida
  online, com o arquivo marcador `online-active.toml` (ADR 0010, M8-3 D1330,
  D1332); pasta `MyChess/` do usuário (ADR 0018).

## Decisão

1. **Crate novo `mychess-mcp`, binário `mychess-mcp`.** É uma *casca*, par do
   `mychess-gui` e do `mychess-cli`: nada depende dele. Depende de
   `mychess-core`, `mychess-pgn`, `mychess-db`, `mychess-engine`,
   `mychess-book`, `mychess-tablebase` e `mychess-app`. Do `mychess-app` usa
   **só módulos puros ou de configuração**: `engines` (lista `engines.toml` e
   `EngineEntry::to_config`), `start` (pasta do usuário, modo portátil,
   diretórios), `prefs` (leitura de `preferences.toml`), `report`
   (classificação e precisão), `annotate` (regras puras `decide`/`apply_actions`
   e o texto de `[%eval]`), `analysis` (só formatação de pontuação e PV) e
   `online::read_marker`. **Nunca** usa `AppState`, `update`, `Message`,
   `Effect` ou `perform`. A regra entra em `ALLOWED_DEPS` (`xtask`) e em
   `.claude/rules/mcp.md`.
2. **Transporte: só stdio na v1.** O cliente lança o processo; `stdout` é
   exclusivo das mensagens JSON-RPC e todo log vai para `stderr` (e para um
   arquivo opcional). HTTP fica para o "modo ao vivo" com a GUI (M10-2), com
   ADR própria.
3. **SDK `rmcp` 3.x**, com `default-features = false` e as features `server`,
   `macros` e `transport-io`; `schemars` 1.x para os esquemas JSON. O código
   que toca a API do `rmcp` fica isolado num módulo adaptador, para que uma
   versão nova do SDK ou do protocolo mude um lugar só.
4. **Ferramentas fundamentadas.** O servidor nunca gera conteúdo de xadrez por
   conta própria e nunca grava um lance que o `mychess-core` não validou.
   Avaliações (`[%eval]`) e linhas de engine só são gravadas pelo próprio
   servidor, a partir da engine ou da tablebase, com a procedência (engine,
   profundidade). O LLM escreve a prosa; o servidor garante os fatos.
5. **Estudos em PGN** em `MyChess/Studies/` (pasta criada sob demanda pelo
   servidor), um capítulo por partida, com tags compatíveis com os estudos do
   Lichess e um arquivo lateral `.study.toml` com os metadados. Nós da árvore
   são endereçados por **caminho de lances em SAN** desde o início do capítulo,
   estável entre recargas e legível pelo LLM.
6. **Segurança por padrão:** caixa de areia de arquivos (raízes permitidas de
   leitura e de escrita); engines **só** da lista configurada, nunca um
   executável indicado pelo cliente; bancos SI4 **somente leitura** na v1; rede
   desligada por padrão; limites de tempo, tamanho e quantidade em toda
   ferramenta; texto vindo de bancos e PGNs tratado como dado não confiável; o
   marcador de partida online bloqueia as ferramentas de assistência.
7. **Operações longas como *jobs*** com identificador (`job_status`,
   `job_cancel`) e notificações de progresso quando o cliente pede. Não depende
   da extensão de *Tasks*, que ainda não tem suporte uniforme nos clientes.
8. **Sem Sampling** (depreciado): o servidor nunca chama um LLM. Um chat de IA
   dentro da GUI, que chamaria a API de um provedor, está fora desta ADR.

## Alternativas consideradas

- **Servidor dentro da GUI (HTTP local).** O usuário veria o estudo nascer no
  tabuleiro, mas o servidor dependeria da janela aberta, exigiria autenticação
  local e validação de `Origin` e seria testado com a GUI. Fica como M10-2,
  sobre a mesma camada de ferramentas.
- **Dirigir o `AppState` sem janela** (o MCP como mais um *front-end* de
  `update`/`perform`). Reaproveitaria tudo, mas o `AppState` é estado de
  interface (painéis, modais, foco, *slots*). Cada ferramenta viraria uma
  sequência frágil de mensagens de UI. Recusada.
- **Depender só dos crates de domínio, como a CLI.** Obrigaria a duplicar
  `engines.toml`, a leitura de preferências, a pasta do usuário, a
  classificação de lances e as regras da anotação, e as cópias divergiriam.
  Extrair essas partes para um crate novo (`mychess-services`) seria o desenho
  mais limpo, mas é uma refatoração grande sem ganho imediato. Fica registrada
  como saída se o acoplamento crescer.
- **Outro SDK** (`rust-mcp-sdk`, `mcpkit`) **ou JSON-RPC à mão.** O protocolo
  mudou muito na 2026-07-28; manter uma implementação própria custaria caro. O
  `rmcp` é o SDK oficial da organização do MCP.
- **Servidor em Python ou TypeScript chamando o `mychess-cli`.** Traria outro
  *runtime* para distribuir e perderia a integração direta com engine, árvore e
  estudos. Recusada.
- **Estudo como banco SI4.** O SI4 guarda comentários, variações e NAGs, mas a
  escrita concorrente com a GUI viola a regra de um gravador por banco, e o PGN
  é texto legível, comparável e importável pelo Lichess e por qualquer
  programa. Escolhido o PGN; o usuário pode importar para SI4 pela GUI (M3-8).
- **Endereçar nós por `NodeId` ou por índice.** O `NodeId` não sobrevive a uma
  recarga do arquivo (arquitetura, 2.2.1), e índices mudam ao promover uma
  variação. O caminho de lances só muda se um lance do caminho for apagado.

## Consequências

- Dependências novas: `rmcp`, `rmcp-macros`, `schemars` e transitivas
  (`chrono`, `indexmap`, `tokio-util`, `pastey`, `uuid`, `futures`, `libc`...).
  Todas com licenças já em `deny.toml` (Apache-2.0, MIT), a confirmar com
  `cargo deny check licenses` na fatia a; medir o tempo de compilação.
- A superfície de ferramentas vira **API pública**: nomes e esquemas estáveis,
  mudança só com decisão na spec e teste de *snapshot* de `tools/list`.
- O `mychess-mcp` fica acoplado às APIs puras do `mychess-app`; uma mudança
  nelas quebra a compilação do MCP, e o CI pega.
- O bloqueio de assistência passa a valer entre processos, pelo mesmo marcador.
- No Windows, um banco aberto pelo MCP bloqueia renomear, compactar ou apagar
  na GUI. O servidor fecha bancos ociosos (D4709).
- Um binário a mais na distribuição (M9-4), documentado no `README.md` e no
  manual.
- A pasta `MyChess/` ganha `Studies/`, criada pelo servidor. Incluí-la na
  primeira execução do app (ADR 0018) é pergunta em aberto da spec.
