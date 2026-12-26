# Painel do assistente de IA (spec M10-3d, D4960-D4962, ADR 0021). Sem
# equivalente no Scid.
action-toggle-assistant-pane = Mostrar ou ocultar o painel do assistente de IA
menu-tools-assistant = Assistente de IA
pane-assistant = Assistente
pane-close-assistant = Fechar o painel do assistente

# Cabeçalho: provedor, modelo, destino e tokens
assistant-header-model = { $provider } · { $model }
assistant-header-no-model = { $provider } · nenhum modelo escolhido
assistant-destination-local = Local: { $host }
assistant-destination-local-tip = O modelo roda neste computador: a conversa não sai dele.
assistant-destination-remote = Enviado a { $host }
assistant-destination-remote-tip = A conversa, a partida aberta e os resultados das ferramentas vão para { $host }.
assistant-destination-unset = Sem endereço de servidor
assistant-tokens = Tokens: { $input } de entrada, { $output } de saída
assistant-tokens-tip = Tokens desta conversa: { $input } enviados ({ $cached } deles vindos do cache) e { $output } recebidos. As APIs pagas cobram por token.
assistant-new-conversation = Nova conversa
assistant-new-conversation-tip = Limpa a conversa e os contadores de tokens. A partida não é alterada.
assistant-configure = Configurar
assistant-configure-tip = Provedor, modelo, chave de API e limites
assistant-configure-close = Voltar à conversa

# Conversa
assistant-you = Você
assistant-name = Assistente
assistant-empty = Pergunte sobre a partida do tabuleiro: o plano, um lance, os momentos críticos. O assistente lê a partida com as ferramentas dele e, quando você pede, acrescenta variantes, comentários e setas.
assistant-input-placeholder = Pergunte ao assistente (Enter envia)
assistant-send = Enviar
assistant-cancel = Cancelar
assistant-thinking = Pensando...
assistant-running-tools = Usando as ferramentas...
assistant-retry = Tentar de novo
assistant-blocked = O assistente fica desligado durante uma partida online, como as engines e as tablebases.

# Convite para configurar (no lugar da entrada)
assistant-invite-title = O assistente ainda não está configurado
assistant-invite-no-model = Escolha um modelo nas configurações. Modelos locais (Ollama, LM Studio) são gratuitos e a conversa fica neste computador; modelos por API exigem uma chave e são cobrados por token.
assistant-invite-no-key = { $provider } exige uma chave de API. Salve a chave nas configurações: ela vai para o chaveiro do sistema.
assistant-invite-no-url = Informe o endereço do servidor nas configurações.

# Uma linha por chamada de ferramenta. O painel desenha um sinal de certo ou
# de erro na frente; uma ferramenta sem nome próprio mostra o nome técnico.
assistant-tool-position-describe = Descrever uma posição
assistant-tool-moves-validate = Conferir lances
assistant-tool-engine-list = Listar as engines
assistant-tool-engine-analyze = Analisar com a engine
assistant-tool-game-current = Ler a partida aberta
assistant-tool-game-add-moves = Inserir lances na partida
assistant-tool-game-annotate = Anotar a partida
assistant-tool-game-set-headers = Preencher os cabeçalhos
assistant-tool-game-new = Começar uma partida nova
assistant-tool-game-save-clipbase = Salvar na Clipbase
assistant-tool-failed = { $tool }: { $reason }
assistant-tool-reason-illegal-move = lance ilegal
assistant-tool-reason-invalid-position = posição inválida
assistant-tool-reason-path-not-found = lance não encontrado na partida
assistant-tool-reason-invalid-arguments = pedido mal formado
assistant-tool-reason-limit-exceeded = limite atingido
assistant-tool-reason-not-available = indisponível agora
assistant-tool-reason-read-only = alterar a partida não é permitido
assistant-tool-reason-cancelled = cancelada
assistant-tool-reason-online-lock = bloqueada durante partida online
assistant-tool-reason-engine-unavailable = engine indisponível
assistant-tool-reason-engine-failed = a engine falhou
assistant-tool-reason-busy = engine ocupada
assistant-tool-reason-other = erro { $code }

# Avisos na conversa (AssistantWarning)
assistant-warning-context-full = O servidor encerrou a resposta bem antes do limite: provavelmente a janela de contexto do modelo está cheia. Aumente o contexto do modelo nas configurações (Ollama) ou no servidor, ou comece outra conversa.
assistant-warning-truncated = A resposta foi cortada no limite de tokens. Peça a continuação ou aumente o limite nas configurações.
assistant-warning-refused = O modelo se recusou a responder.
assistant-warning-refused-category = O modelo se recusou a responder (motivo informado: { $category }).
assistant-warning-stopped = O modelo parou antes do fim ({ $reason }).
assistant-warning-round-limit = Limite de rodadas de ferramentas atingido. Envie outra mensagem para continuar.
assistant-warning-empty-reply = O modelo mandou uma resposta vazia. Tente de novo ou reformule a pergunta.
assistant-warning-cancelled = Cancelado.
assistant-warning-conversation-full = Esta conversa ficou grande demais. Comece uma nova conversa para continuar.
assistant-warning-text-too-long = A mensagem é longa demais (máximo de { $max } caracteres).
assistant-warning-not-configured = O assistente ainda não está configurado.
assistant-warning-restarted = Nova conversa: o provedor, o servidor ou o modelo mudou.

# Falhas, uma por variante de AssistantError (nunca o texto do provedor)
assistant-error-auth = O servidor recusou a chave (401). Confira a chave de API nas configurações.
assistant-error-permission = A chave não tem permissão para este modelo ou recurso (403).
assistant-error-not-found = Não encontrado (404): confira o endereço do servidor e o nome do modelo.
assistant-error-rate-limited = Pedidos demais (429). Espere um pouco e tente de novo.
assistant-error-rate-limited-seconds = { $seconds ->
        [one] Pedidos demais (429). Tente de novo em { $seconds } segundo.
       *[other] Pedidos demais (429). Tente de novo em { $seconds } segundos.
    }
assistant-error-overloaded = O provedor está sobrecarregado (529). Tente de novo em alguns minutos.
assistant-error-bad-request = O servidor recusou o pedido (400). Tente outro modelo ou comece uma nova conversa.
assistant-error-server = Erro interno do servidor (5xx). Tente de novo mais tarde.
assistant-error-http = O servidor respondeu com o erro { $status }.
assistant-error-connect = Não foi possível conectar ao servidor. Ele está rodando? Confira o endereço nas configurações.
assistant-error-timeout = O servidor não respondeu a tempo.
assistant-error-invalid-response = O servidor respondeu num formato inesperado. O endereço é de um servidor compatível?
assistant-error-too-large = A resposta do servidor é grande demais.
assistant-error-invalid-endpoint = O endereço do servidor não é válido. Use http:// ou https:// seguido do nome do servidor.
assistant-error-insecure = A chave só é enviada por https ou para este computador. Use um endereço https.
assistant-error-invalid-request = Não foi possível montar o pedido. Confira o modelo nas configurações.
assistant-error-key-store = Não foi possível ler ou gravar a chave guardada.
assistant-error-invalid-key = Este texto não pode ser uma chave de API.
assistant-error-internal = Algo deu errado dentro do MyChess. Tente de novo.
assistant-error-detail = Mensagem do servidor: { $detail }

# Configurações (dentro do painel)
assistant-config-title = Configurações do assistente
assistant-config-preset = Provedor
assistant-config-preset-tip = Escolher um provedor preenche o endereço e o modelo; os dois continuam editáveis.
assistant-preset-anthropic = Anthropic (Claude)
assistant-preset-ollama = Ollama (neste computador)
assistant-preset-lm-studio = LM Studio (neste computador)
assistant-preset-openai = OpenAI
assistant-preset-openrouter = OpenRouter
assistant-preset-custom = Outro servidor compatível
assistant-config-base-url = Endereço do servidor
assistant-config-base-url-placeholder = https://... ou http://localhost:...
assistant-config-model = Modelo
assistant-config-model-placeholder = Nome do modelo
assistant-config-list-models = Listar modelos
assistant-config-listing-models = Pedindo a lista de modelos ao servidor...
assistant-config-models-placeholder = Modelos do servidor
assistant-config-models-found = { $count ->
        [0] O servidor não lista nenhum modelo. Digite o nome do modelo.
        [one] { $count } modelo encontrado.
       *[other] { $count } modelos encontrados.
    }
assistant-config-apply = Aplicar
assistant-config-restart-note = Trocar o provedor, o endereço ou o modelo começa uma nova conversa.
assistant-config-key = Chave de API
assistant-config-key-placeholder = Cole a chave aqui
assistant-config-key-save = Salvar chave
assistant-config-key-remove = Remover chave
assistant-config-key-hint = A chave nunca volta a ser exibida, não vai para o log e não é gravada nas preferências.
assistant-key-saved-keyring = Há uma chave salva no chaveiro do sistema.
assistant-key-saved-file = Há uma chave salva em um arquivo que só você lê.
assistant-key-absent = Nenhuma chave salva.
assistant-key-checking = Procurando uma chave salva...
assistant-key-required = Este provedor exige uma chave.
assistant-key-optional = Para este servidor a chave é opcional.
assistant-key-not-needed = Um servidor neste computador não precisa de chave.
assistant-config-max-tokens = Tamanho máximo da resposta (tokens)
assistant-config-max-tokens-tip = De 256 a 64000. Nas APIs pagas, respostas maiores custam mais.
assistant-config-effort = Esforço
assistant-config-effort-tip = Mais esforço dá respostas mais cuidadosas, mais lentas e com mais tokens.
assistant-effort-default = Padrão do provedor
assistant-effort-low = Baixo
assistant-effort-medium = Médio
assistant-effort-high = Alto
assistant-config-fallback = Modelo reserva quando o modelo recusar
assistant-config-fallback-tip = Se o modelo escolhido recusar um pedido, o servidor da Anthropic responde com outro modelo em vez de interromper a conversa.
assistant-config-allow-edits = Permitir que o assistente altere a partida
assistant-config-allow-edits-tip = Ele pode inserir lances como variantes, comentários, símbolos e setas. { $undo } desfaz cada alteração inteira.
assistant-config-engine = Engine para avaliações
assistant-config-engine-default = Padrão (a engine da análise)
assistant-config-engine-tip = A engine que o assistente usa quando você pede uma avaliação. Por padrão, a engine da análise (F2) ou a primeira da lista. Ela roda no seu computador, por alguns segundos de cada vez.
assistant-config-max-rounds = Máximo de rodadas de ferramentas por mensagem
assistant-config-max-rounds-tip = De 1 a 25. Interrompe um modelo que não para de chamar ferramentas.
assistant-config-context = Contexto do modelo (tokens)
assistant-config-context-tip = De 2048 a 262144 (só no Ollama). A janela que o modelo lê: instruções, ferramentas e conversa. Pequena demais, as respostas saem cortadas; mais contexto usa mais memória. O máximo do próprio modelo é respeitado.
assistant-config-number-invalid = Digite um número inteiro de { $min } a { $max }.
assistant-config-test = Testar conexão
assistant-config-testing = Testando a conexão...
assistant-config-test-ok = { $count ->
        [0] Conectado. O servidor não lista nenhum modelo.
        [one] Conectado: { $count } modelo disponível.
       *[other] Conectado: { $count } modelos disponíveis.
    }
assistant-config-privacy = As mensagens, a partida aberta e os resultados das ferramentas são enviados a { $destination }.
assistant-config-privacy-local = Este servidor roda neste computador: nada sai dele.
assistant-config-privacy-unset = Informe o endereço do servidor para ver para onde vão as mensagens.
