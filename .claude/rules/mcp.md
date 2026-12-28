---
paths:
  - "crates/mychess-mcp/**"
---

# Servidor MCP (`mychess-mcp`)

Especificação: `docs/specs/m10-1-servidor-mcp.md` (D4700-D4799). ADR 0020.
Formato do estudo: `docs/formatos/estudo-mychess.md`.

## `stdout` é do protocolo
- No transporte stdio, **toda** linha de `stdout` é uma mensagem JSON-RPC.
  Nada de `println!`, `print!`, `dbg!` ou `eprintln!` fora do `main`; log só
  com `tracing` (para `stderr` ou arquivo). A única exceção é `--check`, que não
  abre o servidor.
- Processos filhos (engines) nunca herdam `stdout`: use só o `mychess-engine`,
  que já captura `stdin`/`stdout`/`stderr`.

## Camadas
- `mychess-mcp` é casca e adaptador. A lógica das ferramentas (catálogo,
  `ToolError`, parâmetros e resultados, tabela de famílias do bloqueio online,
  `specs` e `call`) mora em `mychess_app::llm_tools` (M10-3a, D4905),
  compartilhada com o assistente do app (ADR 0021); o crate não tem mais
  `tools/` nem `error.rs`, e o que fica aqui é a adaptação (`protocol/`), o
  `runtime::guard` (lê o marcador), a caixa de areia e a CLI. Ferramenta nova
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
- Tipos do `rmcp` só em `src/protocol/`. As ferramentas recebem e devolvem
  tipos próprios (`serde` + `schemars::JsonSchema`).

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
