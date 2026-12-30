---
paths:
  - "crates/mychess-mcp/**"
  - "crates/mychess-mcp-server/**"
---

# Servidor MCP (`mychess-mcp-server` + `mychess-mcp`)

Especificações: `docs/specs/m10-1-servidor-mcp.md` (D4700-D4809) e
`docs/specs/m10-2-modo-ao-vivo.md` (D5100-D5199). ADRs 0020 e 0022.
Formato do estudo: `docs/formatos/estudo-mychess.md`.

## Dois crates, dois hospedeiros (M10-2a, ADR 0022)
- `mychess-mcp-server` é a **biblioteca**: `protocol/` (adaptador do `rmcp`),
  `sandbox`, `runtime/guard`, `config` (`Options` e `Config`), `text` e
  `check`. Não conhece `clap` nem transporte.
- `mychess-mcp` é a **casca** do stdio: `cli.rs` (o `clap` para aqui; `Cli`
  vira `Options`), `logging.rs` e `serve.rs`. Reexporta a superfície da
  biblioteca para o binário e para os testes de contrato.
- `mychess-gui` depende do `mychess-mcp-server` (feature `http`) para o modo ao
  vivo: é a **exceção única** à regra de camadas da GUI, registrada no
  `ALLOWED_DEPS`, no `docs/arquitetura.md` e na ADR 0022.
- Transporte novo é do hospedeiro, nunca da biblioteca. `rmcp/transport-io`
  fica no `mychess-mcp`; `rmcp/transport-streamable-http-server` vem da feature
  `http` da biblioteca, que só a GUI liga.
- O modo ao vivo mora em `mychess-mcp-server/src/live/` (M10-2b), inteiro atrás
  da feature `http`: `serve` (socket em *loopback*, `hyper`, sinal de parada),
  `screen` (defesas de borda, funções puras), `token` (o segredo da sessão) e
  `presentation` (`mcp-live.toml`). Defesa de borda nova entra em `screen`, com
  teste sem socket; a preferência `[live]` é do `mychess_app::live`.
- As 5 ferramentas do grupo `window` (M10-2c) moram no
  `mychess_app::llm_tools::window`: só nomes, parâmetros, resultados e
  descrições. Quem as executa é o `mychess_app::state::live_flow`, com
  `AppState`; o caminho entre os dois é a *trait* `WindowBridge`, que o
  `LiveHub` implementa e que entra no `ToolContext`
  (`MyChessServer::with_window`). O servidor **não** conhece `Message`,
  `Effect` nem `AppState`: ele só chama `call_async`, que sem ponte responde
  `window_unavailable`. `Group::Window` fica fora de um `toolsets` vazio e
  nenhuma linha de comando o nomeia (D5171).
- Ferramenta de janela nova: entrada no `CATALOG` com `Group::Window`, um braço
  no `spec_of`, a família em `families.rs`, a rota `#[tool]` no
  `protocol/server.rs` (resposta por `respond_output`) e o braço no `live_run`.
  Nada no `update` pode esperar: resposta imediata vira
  `Effect::Live(LiveEffect::Answer)`, resposta que depende de I/O vira um efeito
  próprio ou um pedido estacionado no `LiveState`, resolvido pelo `live_settle`.
  Toda chamada terminada precisa virar uma linha do registro da sessão
  (`live_record`), com o alvo em poucas palavras — inclusive quando é recusada
  (D5184).
- O socket e o token são do **hospedeiro** (M10-2d): quem abre e fecha é o
  `mychess-gui` (`shell::live_glue`), por `Effect::StartLiveServer` e
  `Effect::StopLiveServer`. O `LiveToken` **nunca** entra no `AppState`, numa
  `Message`, num `Effect` ou na `view`: o diálogo mostra uma máscara e os botões
  "copiar" mandam uma `UiMessage` sem carga, que a casca responde lendo o
  `LiveServer` que guarda (D5180, D5183). O `LiveHub` é a identidade da sessão:
  desligar o cancela para sempre, então ligar de novo cria outro (D5187).
- O que é só do modo ao vivo (o *prompt* `live_session`, o recurso
  `live://state` e o parágrafo das instruções) é **removido** no stdio, pela
  bandeira `live` do `Shared`, nunca acrescentado no modo ao vivo (D5192). As
  instruções do modo ao vivo são as do stdio concatenadas com
  `text/live-instructions.md`: o *snapshot* do stdio não pode mudar (D5121).
  Recurso que repete uma ferramenta chama a ferramenta pelo `call_async`, para
  não duplicar limites, bloqueio online nem `window_unavailable` (D5197).
- Ferramenta que grava estudo avisa a janela: quem dispara é o
  `dispatch::call_async`, pelo `WindowBridge::study_written`, olhando o
  `CATALOG` e o `study_id` dos argumentos (D5193). É um `try_send` que descarta
  o sinal quando a fila está cheia, porque roda dentro da chamada (D5196). Na
  janela, a releitura preserva a posição pelo caminho de lances em SAN, cai no
  nó mais fundo que ainda exista e **nunca** substitui uma partida com
  alterações não salvas (D5194, D5195).

## `stdout` é do protocolo
- No transporte stdio, **toda** linha de `stdout` é uma mensagem JSON-RPC.
  Nada de `println!`, `print!`, `dbg!` ou `eprintln!` fora do `main`; log só
  com `tracing` (para `stderr` ou arquivo). A única exceção é `--check`, que não
  abre o servidor.
- Processos filhos (engines) nunca herdam `stdout`: use só o `mychess-engine`,
  que já captura `stdin`/`stdout`/`stderr`.

## Camadas
- `mychess-mcp-server` é adaptador. A lógica das ferramentas (catálogo,
  `ToolError`, parâmetros e resultados, tabela de famílias do bloqueio online,
  `specs` e `call`) mora em `mychess_app::llm_tools` (M10-3a, D4905),
  compartilhada com o assistente do app (ADR 0021); o crate não tem mais
  `tools/` nem `error.rs`, e o que fica aqui é a adaptação (`protocol/`), o
  `runtime::guard` (lê o marcador) e a caixa de areia; a CLI saiu para a casca
  (ver acima). Ferramenta nova
  entra em `llm_tools`, com a ligação em `protocol/server.rs`. Ferramenta que
  precisa de estado ou é assíncrona (engine) usa `ToolContext` e `call_async`
  (M10-3e, D5000); o servidor monta o contexto em `Config::tool_context`, e o
  assistente em `EngineSetup::context`. Lógica de xadrez, de busca ou de formato com
  mais de umas poucas linhas vai para `mychess-core`, `mychess-db`,
  `mychess-pgn` ou `mychess-app`, com testes lá.
- Do `mychess-app`, só os módulos da D4701 e `llm_tools`: `engines` (arquivo e
  `to_config`), `start` (pasta e diretórios), `prefs` (leitura), `report`,
  `annotate` (`decide`, `apply_actions`, `PositionEval`, `format_score_text`),
  `analysis` (formatação) e `online::read_marker`. **Proibidos:** `AppState`,
  `update`, `Message`, `Effect`, `perform` e qualquer tipo de interface.
- Tipos do `rmcp` só em `mychess-mcp-server/src/protocol/` e no transporte do
  hospedeiro (`mychess-mcp/src/serve.rs` e, na M10-2, o servidor HTTP da GUI).
  As ferramentas recebem e devolvem tipos próprios (`serde` +
  `schemars::JsonSchema`).

## Confira a API do `rmcp` fixado
O `rmcp` lança versões a cada poucas semanas e o protocolo mudou na revisão
2026-07-28 (sem `initialize`, sem sessões, `server/discover`). Exemplos da
internet para `rmcp` 0.x e para o protocolo 2025 **podem estar obsoletos**.
Antes de usar uma macro ou um tipo, confira na versão do `Cargo.lock`:
`cargo doc -p rmcp --open` ou o código em `~/.cargo/registry/src/*/rmcp-*/`.

## Ferramentas
- Uma struct de parâmetros e uma de resultado por ferramenta, com rustdoc em
  inglês em cada campo: o rustdoc vira a descrição do esquema que o LLM lê.
  Unidades e limites no texto (`seconds`, `1-50`, `default 20`).
- Todo limite da spec (tempo, quantidade, tamanho) é validado **antes** do
  trabalho e devolve `limit_exceeded` com o limite na mensagem.
- Erro de ferramenta é `ToolError { code, message, hint }`
  (`isError: true`); erro de protocolo só para requisição malformada.
  Mensagens e dicas em inglês, acionáveis ("Legal moves here: ..."). Nada de
  `unwrap`/`expect` sobre entrada externa.
- Todo resultado tem resumo em texto (até 2 KiB) além do `structuredContent`.
- Toda ferramenta declara a família do bloqueio online na tabela de famílias
  (`llm_tools/families.rs`; o `Guard` de `runtime/guard.rs` só lê o marcador), e o teste de varredura cobre a tabela inteira. Uma
  ferramenta nova sem família não compila ou falha o teste.
- Nome, esquema ou anotação de ferramenta **mudou → decisão na spec** e
  atualização do *snapshot* de `tools/list` (`cargo insta review`).

## Arquivos e segurança
- Todo caminho vindo do cliente passa por `sandbox::resolve_read` ou
  `sandbox::resolve_write`. Nunca use `Path::new(&param)` direto.
- Saídas mostram caminhos com alias de raiz (`home:Databases/twic`), nunca
  absolutos.
- Engine só por **nome** da lista configurada. Nenhum parâmetro aceita caminho
  de executável, argumento de linha de comando ou opção UCI livre.
- Bancos SI4 só com `Si4Database` (leitura). `Si4Writer` é proibido na v1
  (D4710).
- Estudos: gravação atômica (temporário no mesmo diretório + `rename`), `.bak`
  antes, revisão conferida com `expected_revision`, *mutex* por estudo.
- Texto de bancos e PGNs (comentários, tags, nomes) é dado não confiável: sai
  em campos de dados, com tamanho limitado, nunca em instruções, prompts ou
  mensagens de erro.
- Nenhuma rede sem `--allow-network`. Nunca leia o token do Lichess, o
  chaveiro ou a seção `[online]` das preferências.
- O token do modo ao vivo (`LiveToken`) nunca sai em log, erro, `Debug` ou
  *snapshot*: só no cabeçalho `Authorization` do cliente e no `mcp-live.toml`
  (`0600`). Comparação em tempo constante (`subtle`), nunca `==`.

## Assincronia
- Trabalho bloqueante (bancos, PGN, arquivos de estudo, tablebase local) em
  `tokio::task::spawn_blocking`. Nada de `std::thread::sleep` nem de I/O
  síncrono numa tarefa assíncrona.
- O `CancellationToken` da requisição vira `mychess_db::CancelToken` nas
  buscas e `stop` na engine. Jobs têm o próprio token (`job_cancel`).
- Ferramenta que **varre** banco roda por `llm_tools::db::scanning`, que cria o
  token e o cancela quando a chamada é descartada (um `spawn_blocking` não para
  sozinho), e o `tools/call` dela passa pelo `until_cancelled` do servidor.
  Relatório de varredura interrompida vira `cancelled` (`not_interrupted`):
  nunca responda o filtro pela metade como resultado (D4809).
- Arquivo de banco é aberto na primeira leitura, relido quando o tamanho ou a
  data muda, e fechado depois de 60 s ocioso, com no máximo quatro abertos
  (`BaseCache`, D4709). Nada de guardar a fonte por conta própria.

## Testes
- Cliente `rmcp` em processo por `tokio::io::duplex`; engine falsa do
  `mychess-engine` (feature `testing`); bancos gerados em `tempfile`. Nada de
  engine real (só `#[ignore]` com `MYCHESS_TEST_ENGINE`), tabelas Syzygy reais
  (só com `MYCHESS_TEST_SYZYGY`) ou rede no CI.
- Teste de ponta a ponta do binário confere que `stdout` só tem JSON-RPC.
- *Snapshots* (`insta`) de `tools/list`, `prompts/list`, recursos e
  instruções.
