# ADR 0021: Assistente de IA dentro do MyChess: o app como cliente de LLM, provedores Anthropic e compatíveis com OpenAI, ferramentas compartilhadas com o `mychess-mcp`

- **Status:** proposta pelo orquestrador (2026-10-30); aguarda o dono.
  Especificação: [`docs/specs/m10-3-assistente.md`](../specs/m10-3-assistente.md)
  (D4900-D4999). Complementa a [ADR 0020](0020-servidor-mcp.md), que deixou o
  "chat de IA dentro da GUI" fora do seu escopo (item 8).

## Contexto

Pedido do usuário em 2026-10-30: "dentro do MyChess, abrir um painel e nesse
painel configurar um modelo via API ou usar algum modelo local como o Ollama".
O servidor MCP da ADR 0020 resolve o caso inverso: um agente **externo**
(Claude Code, Claude Desktop) usa o MyChess como ferramenta. Aqui o MyChess
**é o agente**: manda a conversa ao modelo, executa as ferramentas que o
modelo pede e devolve os resultados até sair a resposta.

Fatos que pesam na decisão:

- **Dois protocolos cobrem quase todos os provedores.** A API Messages da
  Anthropic (`POST /v1/messages`, versão `2026-10-21`) e a API de *chat
  completions* no formato da OpenAI, que é o formato comum dos servidores
  locais (Ollama em `http://localhost:11434/v1`, LM Studio, llama.cpp, vLLM) e
  de agregadores (OpenRouter). Os dois têm chamada de ferramentas com esquema
  JSON.
- **As ferramentas já existem.** A fatia M10-1a escreveu `position_describe` e
  `moves_validate` em `mychess-mcp/src/tools/` sem tipos do `rmcp` (só
  `serde` + `schemars`). As fatias seguintes do M10-1 (estudos, engine, bancos,
  revisão) vão escrever muito mais. Duplicar essa lógica no app seria o pior
  caminho.
- **A janela aberta é a grande vantagem.** Dentro do app o assistente pode ler
  a partida e a posição atuais e inserir variantes e comentários na partida que
  o usuário está vendo, sem servidor HTTP nem autenticação (o "modo ao vivo"
  da pergunta P1 da spec M10-1).
- **O histórico precisa ser só acrescentado.** Nos modelos atuais da Anthropic
  os blocos de raciocínio (*thinking*) ficam ligados à conversa que os produziu,
  e editar mensagens anteriores dá erro 400 nas contas novas. O app guarda a
  mensagem do assistente **como o provedor a devolveu** e a reenvia sem
  alteração.
- Restrições do projeto: camadas e MVU (ADR 0001), `update` puro e sem I/O;
  rede só com `reqwest` + `rustls`/`ring` (ADR 0010, sem a cadeia
  `aws-lc-sys`); bloqueio de assistência durante partida online (M8-3,
  D1330-D1332); segredos no chaveiro do sistema (M8-3d).

## Decisão

1. **O app é o cliente.** Um painel "Assistente" na GUI conversa com o modelo;
   o laço do agente roda no `mychess-app` (módulo `assistant`) como fatia MVU
   comum: a chamada ao modelo e as ferramentas de domínio são `Effect`; as
   ferramentas que leem ou alteram a partida aberta rodam no `update`, porque
   são rápidas e mexem no `AppState`.
2. **Crate novo `mychess-llm`** (camada Model, sem dependência interna): dois
   adaptadores, **Anthropic** (API Messages nativa, cabeçalho
   `anthropic-version: 2026-10-21`) e **compatível com OpenAI**
   (`/chat/completions`, com predefinições para Ollama, LM Studio, OpenAI e
   OpenRouter). Tipos neutros de conversa e de ferramenta; a mensagem do
   assistente leva o JSON nativo do provedor, reenviado sem alteração. Erros
   com `thiserror`, novas tentativas limitadas em 408/409/429/5xx/529, sem
   *streaming* na v1. Usa o `reqwest` e o `rustls` que o workspace já fixou.
3. **Camada de ferramentas compartilhada** em `mychess_app::llm_tools`
   (módulo puro, sem MVU): catálogo, esquemas, erros de ferramenta e as
   funções de `position_describe` e `moves_validate`, movidas do
   `mychess-mcp`. O servidor MCP passa a ser um adaptador fino do `rmcp` sobre
   essa camada, com a superfície pública **idêntica** (os *snapshots* de
   `tools/list` não mudam). Toda ferramenta nova das fatias M10-1b a e nasce
   nessa camada e serve aos dois usos.
4. **Conversa só acrescentada e em memória.** Trocar de provedor ou de modelo
   começa uma conversa nova. Não há edição de mensagens anteriores. A v1 não
   grava conversas em disco.
5. **Segurança e privacidade.** A chave de API fica no chaveiro do sistema
   (com a mesma alternativa de arquivo 0600 do token do Lichess) e nunca vai
   para preferências, log ou mensagem de erro. Uma chave nunca é enviada por
   HTTP sem TLS, exceto para o próprio computador (*loopback*). O painel mostra
   sempre para onde a conversa vai (servidor e modelo). Durante uma partida
   online o assistente fica bloqueado. Texto de partidas e bancos é dado não
   confiável e vai para o modelo só como resultado de ferramenta.

## Alternativas consideradas

- **A GUI como cliente MCP do `mychess-mcp` (subprocesso).** Reaproveitaria o
  protocolo, mas o app ainda precisaria de um cliente de LLM, ganharia um
  processo e uma serialização a mais, e as ferramentas que agem na janela
  aberta não caberiam no servidor sem o modo ao vivo (M10-2). Rejeitada.
- **Crate genérico de LLM** (`genai`, `async-openai`, `rig`). Cobririam mais
  provedores, mas trazem dependências pesadas, mudam de API com frequência e
  não garantem o reenvio literal dos blocos nativos que o raciocínio
  preservado exige. Os dois protocolos são pequenos o bastante para um
  adaptador próprio. Rejeitada.
- **Só o formato OpenAI** (inclusive para o Claude, por um endpoint
  compatível). Perderia o raciocínio preservado, o cache de *prompt*, a recusa
  com categoria e o *fallback* do servidor. Rejeitada.
- **Ferramentas num crate abaixo do `mychess-app`.** As ferramentas das
  fatias seguintes usam módulos puros do app (`engines`, `report`, `annotate`,
  `online`), o que criaria ciclo. Rejeitada; a camada fica dentro do app, como
  módulo puro que o `mychess-mcp` já pode usar (D4701).
- ***Streaming* já na v1.** Melhora a espera com modelos locais lentos, mas
  dobra o trabalho dos adaptadores (eventos SSE, JSON parcial de ferramentas).
  Fica para uma fatia seguinte; a v1 mostra "pensando" e permite cancelar.

## Consequências

- Um crate novo (`mychess-llm`) e uma regra nova de camadas: `mychess-app`
  pode depender dele; a GUI continua conhecendo só `mychess-app` e
  `mychess-core`.
- O `mychess-mcp` encolhe: `tools/`, `error.rs` e a tabela de famílias do
  bloqueio online vão para `mychess_app::llm_tools`. A regra
  `.claude/rules/mcp.md` passa a apontar para lá.
- O `mychess-app` ganha `schemars` e `serde_json` como dependências normais.
- A rede passa a ter um segundo uso, além do Lichess: chamadas ao provedor
  configurado, só quando o usuário manda uma mensagem.
- Custos de API são do usuário. O painel mostra os *tokens* gastos na
  conversa.
