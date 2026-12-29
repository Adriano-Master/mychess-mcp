# ADR 0022: Modo ao vivo: a janela aberta do MyChess como servidor MCP por HTTP local

- **Status:** proposta pelo orquestrador (2026-12-28); aguarda o dono.
  Especificação: [`docs/specs/m10-2-modo-ao-vivo.md`](../specs/m10-2-modo-ao-vivo.md)
  (D5100-D5199). Complementa a [ADR 0020](0020-servidor-mcp.md) (servidor MCP
  por stdio) e a [ADR 0021](0021-assistente-llm-no-app.md) (assistente dentro
  do app).

## Contexto

A M10-1 entregou o `mychess-mcp`: um binário **sem estado visível**, lançado
pelo cliente de LLM, que fala MCP por stdio e opera sobre arquivos (bancos,
estudos em PGN, engines). O LLM cria e anota estudos, mas **o usuário não vê
nada acontecer**: abre o arquivo depois, na janela, e confere o resultado.

A pergunta P1 da spec da M10-1 (seção 16) é exatamente esta:

> **P1 (dono): modo ao vivo (M10-2).** Quer que o LLM opere sobre a janela
> aberta do MyChess (mostrar posição, abrir o estudo, mover o tabuleiro)? É o
> próximo passo natural, mas exige HTTP local, autenticação e mudanças na GUI.

A ADR 0020 já previu a resposta duas vezes. Na decisão 2: *"HTTP fica para o
'modo ao vivo' com a GUI (M10-2), com ADR própria."* E nas alternativas:

> **Servidor dentro da GUI (HTTP local).** O usuário veria o estudo nascer no
> tabuleiro, mas o servidor dependeria da janela aberta, exigiria autenticação
> local e validação de `Origin` e seria testado com a GUI. Fica como M10-2,
> sobre a mesma camada de ferramentas.

Fatos que pesam na decisão:

- **Um servidor MCP por HTTP não é lançado pelo cliente.** No stdio, o cliente
  cria o processo e o encerra; na *streamable HTTP*, o servidor já tem de estar
  no ar e o cliente só conhece uma URL. Logo o modo ao vivo **só existe
  enquanto a janela está aberta**, e o cliente precisa descobrir a URL e a
  credencial de alguma forma fora do protocolo.
- **Ataques a servidores MCP locais são conhecidos.** Qualquer página aberta no
  navegador pode mandar requisição para `127.0.0.1`; e um nome de domínio
  pode resolver para `127.0.0.1` (*DNS rebinding*). A própria especificação do
  MCP manda, para servidores locais, **ligar só em `127.0.0.1`**, **validar o
  cabeçalho `Origin`** e **autenticar**, mesmo local.
- **O `rmcp` já traz o transporte.** A feature
  `transport-streamable-http-server` existe na versão fixada (3.9) e arrasta
  `tower`, `http`, `http-body`, `bytes`, `sse-stream`, `uuid`, `rand` e
  `base64`. Não precisamos escrever HTTP.
- **A camada de ferramentas já é compartilhada.** Desde a M10-3a toda a lógica
  mora em `mychess_app::llm_tools`, usada pelo `mychess-mcp` e pelo painel
  Assistente. O modo ao vivo não inventa ferramentas de xadrez: reaproveita as
  28 e acrescenta as que **olham ou mexem na janela**.
- **O MVU proíbe bloquear.** `update` e `view` são puros e nunca esperam
  resposta (ADR 0001). `Message` e `Effect` derivam `Clone` e `PartialEq`, de
  modo que **não cabe um `oneshot::Sender` dentro de uma `Message`**: a resposta
  de uma ferramenta que mexe na janela tem de voltar por outro caminho.
- **A GUI já tem o padrão para isso**: *hub* + `Subscription`
  (`EngineHub`, `OnlineHub`, `FicsHub`, `EboardHub`), em que um componente de
  fundo é dono de um canal e a `Subscription` transforma eventos em `Message`.
- **A GUI só conhece `mychess-app` e `mychess-core`** (ADR 0001, tabela
  `ALLOWED_DEPS` do `xtask`), e a ADR 0020 diz que **nada depende do
  `mychess-mcp`**. O adaptador de protocolo precisa de um lugar novo.
- **Bloqueio de assistência** (ADR 0010): durante partida online valendo
  rating, as famílias de ferramentas que ajudam a jogar são recusadas. Isso vale
  para o modo ao vivo tanto quanto para o stdio — e, no ao vivo, **a própria
  janela é a partida**.

## Decisão

1. **O modo ao vivo é opcional e vem desligado.** Preferência
   `[live] enabled = false` em `preferences.toml`. Ligar é ação explícita do
   usuário, num diálogo que mostra o que fica exposto. Nenhuma atualização liga
   sozinha, e fechar a janela derruba o servidor.
2. **Só `127.0.0.1` (e `::1`), porta efêmera por padrão.** Nunca `0.0.0.0`,
   nunca uma interface de rede, nunca TLS (não há par de chaves confiável para
   `localhost`). Quem quiser acesso remoto que use um túnel SSH por conta
   própria; não damos a opção na interface.
3. **Token por execução, obrigatório em toda requisição.** 32 bytes aleatórios
   do sistema, em base64url, gerados quando o servidor sobe e **nunca gravados
   em preferência nem em log**. Vão em `Authorization: Bearer <token>`,
   comparados em tempo constante. Sem token ou com token errado: `401`, sem
   corpo que diferencie os dois casos.
4. **Defesa contra o navegador.** Requisição com `Origin` presente é recusada,
   salvo numa lista de origens permitidas (vazia por padrão); `Host` precisa ser
   `127.0.0.1`, `[::1]` ou `localhost` com a porta certa; `MCP-Protocol-Version`
   é exigido. Recusa é `403`, antes de qualquer trabalho.
5. **Arquivo de apresentação (*handshake*).** Enquanto o servidor está no ar,
   a pasta de configuração tem `mcp-live.toml` com URL, token e PID, criado com
   permissão `0600` no Unix e numa pasta só do usuário no Windows, apagado ao
   fechar. É daí que um cliente local descobre como se conectar; o diálogo
   também mostra o trecho de configuração pronto para copiar.
6. **O adaptador de protocolo sai do `mychess-mcp` para um crate de
   biblioteca novo, `mychess-mcp-server`.** Ele leva `protocol/`, a caixa de
   areia, o `runtime::guard` e a configuração; o `mychess-mcp` fica como casca
   fina (CLI `clap` + stdio + `--check`), e o `mychess-gui` passa a depender do
   crate novo para servir por HTTP. `ALLOWED_DEPS` ganha
   `mychess-mcp-server` → (domínio + `mychess-app`),
   `mychess-gui` → (`mychess-app`, `mychess-core`, `mychess-mcp-server`) e
   `mychess-mcp` → `mychess-mcp-server`. A regra "a GUI só conhece `mychess-app`
   e `mychess-core`" passa a ter esta exceção única, escrita aqui e no
   `.claude/rules/mcp.md`; segue valendo que **nada depende do `mychess-gui`**
   e que **nada abaixo da GUI depende de iced**.
7. **As ferramentas da janela são um grupo novo, `window`**, e só elas são
   novas: `window_state` (o que está aberto: partida, posição, estudo, painéis),
   `board_show` (põe o tabuleiro numa posição ou num nó), `study_open`,
   `game_open` e `pane_show`. Todas as demais continuam as da M10-1, servidas
   pelo mesmo `llm_tools` — no modo ao vivo elas usam o `ToolContext` do app,
   de modo que um estudo aberto na janela e o estudo que o LLM grava são o
   mesmo arquivo, com a mesma revisão.
8. **A resposta atravessa o MVU por registro de pedidos, nunca por bloqueio.**
   Um `LiveHub` recebe a chamada HTTP, guarda um `RequestId` e manda
   `Message::Live(LiveMessage::Call { id, call })`. O `update` muda o
   `AppState` e devolve `Effect::LiveAnswer { id, answer }`; o `perform`
   entrega a resposta ao hub, que a devolve à tarefa HTTP que espera. `update`
   e `view` seguem puros e sem relógio. Se a resposta não voltar dentro do
   limite, a tarefa HTTP responde `timeout` e o id é descartado.
9. **O que o LLM muda na janela fica visível.** Toda ferramenta do grupo
   `window` que altera o que o usuário vê acende um aviso no app ("o assistente
   mudou o tabuleiro") e entra no registro da sessão, que o diálogo mostra.
   `window_state` é só leitura (`readOnlyHint: true`); as outras não.
10. **O bloqueio de assistência vale igual, e aperta.** Durante partida online
    valendo rating, as famílias já bloqueadas continuam bloqueadas, e **todas as
    ferramentas do grupo `window` são recusadas** enquanto a partida corre: ler
    o estado da janela é ler a posição da partida em curso.
11. **Fora do escopo da v1:** acesso remoto, TLS, OAuth, mais de um cliente ao
    mesmo tempo, gravação em SI4 (continua proibida pela D4710), `sampling` e
    deixar o LLM **jogar** a partida do usuário (mover peça em partida valendo
    rating). Mexer no tabuleiro de análise é permitido; jogar por ele, não.

## Alternativas consideradas

- **A GUI depender do `mychess-mcp` como biblioteca.** O crate já tem alvo de
  biblioteca e exporta `Cli`, `Config` e `MyChessServer`; bastaria liberar a
  dependência em `ALLOWED_DEPS`. É o caminho mais curto, mas faz uma casca
  depender de outra, contrariando a ADR 0020 ("nada depende dele"), e arrasta a
  CLI (`clap`) para dentro da GUI. Recusada em favor do crate de biblioteca,
  que custa um movimento de arquivos e deixa a camada honesta.
- **Ponte: a GUI abre um endpoint próprio e o `mychess-mcp` continua sendo o
  servidor MCP.** O cliente seguiria falando stdio com o binário, que repassaria
  só as ferramentas de janela para o app. Evita `rmcp` na GUI, mas inventa um
  segundo protocolo nosso entre dois processos, obriga a manter os dois no ar e
  faz todo resultado de janela atravessar a ponte duas vezes. Recusada.
- **A GUI lança o `mychess-mcp` como processo filho.** É o stdio de novo, com o
  servidor sem acesso ao `AppState`: não resolve nada do que a M10-2 pede.
  Recusada.
- **Socket Unix / *named pipe* em vez de HTTP.** Dá autenticação pela permissão
  do arquivo e é imune ao navegador, mas o transporte do MCP que os clientes
  falam é HTTP, e um *named pipe* no Windows pede código de plataforma nosso.
  Recusada; o par `127.0.0.1` + token + `Origin` cobre a mesma ameaça com
  código que já existe.
- **Sem token, confiando no `127.0.0.1`.** Qualquer processo do usuário — e
  qualquer página aberta no navegador — alcança a porta. Recusada.
- **Token fixo gravado nas preferências.** Sobrevive a reinícios e vaza em
  backup, em sincronização de pasta e em captura de tela do arquivo. Recusada
  em favor do token por execução.
- **Modo ao vivo ligado por padrão.** Uma porta no ar sem o usuário saber é
  exatamente o que a M10-1 evitou. Recusada.

## Consequências

- **Dependências novas no `mychess-gui`** (pela `transport-streamable-http-server`
  do `rmcp`): `tower`, `http`, `http-body`, `bytes`, `sse-stream`, `uuid`,
  `rand`, `base64` e o `rmcp` em si. Todas com licença já aceita no
  `deny.toml`, a confirmar com `cargo deny check licenses` na fatia a; medir o
  tempo de compilação e o tamanho do binário antes e depois.
- **A GUI ganha um runtime tokio de verdade.** Hoje o `tokio` do `mychess-gui`
  é só de desenvolvimento, com `rt` e `time`; o servidor exige `rt-multi-thread`
  e `net` em produção. É a primeira vez que a GUI abre um socket.
- **Movimento grande de arquivos** na fatia a (criação do `mychess-mcp-server`),
  com os testes do `mychess-mcp` seguindo junto. O teste de ponta a ponta do
  binário continua onde está, porque continua havendo binário.
- **`ALLOWED_DEPS`, `docs/arquitetura.md`, `.claude/CLAUDE.md` e
  `.claude/rules/mcp.md` mudam** para registrar o crate novo e a exceção da
  camada.
- **Dois gravadores possíveis para o mesmo estudo**: a janela em modo ao vivo e
  um `mychess-mcp` por stdio aberto ao mesmo tempo. A revisão
  (`expected_revision`) e o *mutex* por estudo já cobrem o caso, e agora valem
  entre processos; a spec descreve o conflito esperado.
- **Superfície de ataque nova e permanente enquanto a janela está aberta.**
  Exige teste de segurança próprio (sem token, token errado, `Origin` de
  página, `Host` estranho, porta ligada só em *loopback*) e revisão a cada
  ferramenta nova do grupo `window`.
- **O arquivo de apresentação precisa sumir.** Queda do app, `kill -9` ou
  desligamento abrupto deixam `mcp-live.toml` para trás com um token já morto;
  quem lê confere o PID e a porta antes de confiar.
- **Documentação para o usuário**: o manual e o `README.md` ganham a seção do
  modo ao vivo, com o aviso de que ligar abre uma porta local.
