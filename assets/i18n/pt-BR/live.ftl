# Modo ao vivo: a janela do MyChess como servidor MCP local (spec M10-2).

action-live-dialog = Abrir a janela do servidor MCP ao vivo
menu-tools-live = Servidor MCP ao vivo...

live-title = Servidor MCP ao vivo
live-close = Fechar
live-enabled = Servir esta janela a um assistente de IA
live-warning = Enquanto está ligado, o MyChess escuta numa porta local. Só um cliente com o token desta sessão lê ou muda a janela.
live-copy = Copiar

live-status-off = Desligado: nenhuma porta aberta.
live-status-starting = Abrindo a porta...
live-status-on = Servindo na porta { $port }.
live-status-stopping = Fechando a porta...
live-status-failed = Não foi possível iniciar: { $reason }

live-url = Endereço
live-url-none = Ligue o modo para obter um endereço.
live-token = Token da sessão
live-token-placeholder = COLE-O-TOKEN-AQUI
live-config = Configuração do cliente
live-tools = { $count } ferramentas: { $groups }

live-log = O que o assistente fez nesta sessão ({ $changes } mudanças)
live-log-empty = Nada ainda.
live-log-refused = recusada: { $code }

live-notice-started = O servidor MCP ao vivo está ligado.
live-notice-stopped = O servidor MCP ao vivo está desligado.
live-notice-start-failed = O servidor MCP ao vivo não pôde iniciar.
live-notice-window-changed = O assistente mudou a janela.
live-notice-online-lock = Uma chamada do assistente foi recusada: há partida online em curso.
live-notice-study-reloaded = O capítulo do estudo mudou e foi carregado de novo.
