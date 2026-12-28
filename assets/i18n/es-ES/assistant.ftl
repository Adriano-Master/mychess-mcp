# The AI assistant panel (spec M10-3d, D4960-D4962, ADR 0021). No
# equivalent in the Scid.
action-toggle-assistant-pane = Mostrar u ocultar el panel del asistente de IA
menu-tools-assistant = Asistente de IA
pane-assistant = Asistente
pane-close-assistant = Cerrar el panel del asistente

# Header: provider, model, destination and tokens
assistant-header-model = { $provider } · { $model }
assistant-header-no-model = { $provider } · ningún modelo elegido
assistant-destination-local = Local: { $host }
assistant-destination-local-tip = El modelo se ejecuta en este ordenador: la conversación no sale de él.
assistant-destination-remote = Se envía a { $host }
assistant-destination-remote-tip = La conversación, la partida abierta y los resultados de las herramientas van a { $host }.
assistant-destination-unset = Sin dirección del servidor
assistant-tokens = Tokens: { $input } de entrada, { $output } de salida
assistant-tokens-tip = Tokens de esta conversación: { $input } enviados ({ $cached } de ellos desde la caché del prompt) y { $output } recibidos. Las API de pago cobran por token.
assistant-new-conversation = Conversación nueva
assistant-new-conversation-tip = Borra la conversación y los contadores de tokens. La partida no se toca.
assistant-configure = Configurar
assistant-configure-tip = Proveedor, modelo, clave de API y límites
assistant-configure-close = Volver a la conversación

# Conversation
assistant-you = Tú
assistant-name = Asistente
assistant-empty = Pregunta sobre la partida del tablero: el plan, una jugada, los momentos críticos. El asistente lee la partida con sus herramientas y, cuando se lo pides, le añade variantes, comentarios y flechas.
assistant-input-placeholder = Pregunta al asistente (Intro envía)
assistant-send = Enviar
assistant-cancel = Cancelar
assistant-thinking = Pensando...
assistant-running-tools = Usando las herramientas...
assistant-retry = Intentar de nuevo
assistant-blocked = El asistente está desactivado durante una partida en línea, igual que los motores y las tablebases.

# Invitation to configure (shown instead of the input)
assistant-invite-title = El asistente aún no está configurado
assistant-invite-no-model = Elige un modelo en los ajustes. Los modelos locales (Ollama, LM Studio) son gratuitos y la conversación se queda en este ordenador; los modelos por API necesitan una clave y se pagan por token.
assistant-invite-no-key = { $provider } necesita una clave de API. Guárdala en los ajustes: va al llavero del sistema.
assistant-invite-no-url = Escribe la dirección del servidor en los ajustes.

# One line per tool call. The panel draws a check or a cross in front; a
# tool without a name of its own shows its technical name.
assistant-tool-position-describe = Describir una posición
assistant-tool-moves-validate = Comprobar jugadas
assistant-tool-engine-list = Listar los motores
assistant-tool-engine-analyze = Analizar con el motor
assistant-tool-game-current = Leer la partida abierta
assistant-tool-game-add-moves = Añadir jugadas a la partida
assistant-tool-game-annotate = Anotar la partida
assistant-tool-game-set-headers = Rellenar las cabeceras
assistant-tool-game-new = Empezar una partida nueva
assistant-tool-game-save-clipbase = Guardar en la Clipbase
assistant-tool-failed = { $tool }: { $reason }
assistant-tool-reason-illegal-move = jugada ilegal
assistant-tool-reason-invalid-position = posición no válida
assistant-tool-reason-path-not-found = jugada no encontrada en la partida
assistant-tool-reason-invalid-arguments = petición mal formada
assistant-tool-reason-limit-exceeded = límite alcanzado
assistant-tool-reason-not-available = no disponible ahora
assistant-tool-reason-read-only = no se permite cambiar la partida
assistant-tool-reason-cancelled = cancelado
assistant-tool-reason-online-lock = bloqueado durante una partida en línea
assistant-tool-reason-engine-unavailable = motor no disponible
assistant-tool-reason-engine-failed = el motor falló
assistant-tool-reason-busy = motor ocupado
assistant-tool-reason-other = error { $code }

# Remarks in the conversation (AssistantWarning)
assistant-warning-context-full = El servidor terminó la respuesta mucho antes del límite: seguramente la ventana de contexto del modelo está llena. Aumenta el contexto del modelo en los ajustes (Ollama) o en el servidor, o empieza una conversación nueva.
assistant-warning-truncated = La respuesta se cortó en el límite de tokens. Pide el resto o aumenta el límite en los ajustes.
assistant-warning-refused = El modelo se negó a responder.
assistant-warning-refused-category = El modelo se negó a responder (motivo indicado: { $category }).
assistant-warning-stopped = El modelo se detuvo antes del final ({ $reason }).
assistant-warning-round-limit = Se alcanzó el límite de rondas de herramientas. Envía otro mensaje para continuar.
assistant-warning-empty-reply = El modelo envió una respuesta vacía. Inténtalo de nuevo o reformula la pregunta.
assistant-warning-cancelled = Cancelado.
assistant-warning-conversation-full = Esta conversación es demasiado larga. Empieza una conversación nueva para seguir.
assistant-warning-text-too-long = El mensaje es demasiado largo (como mucho { $max } caracteres).
assistant-warning-not-configured = El asistente aún no está configurado.
assistant-warning-restarted = Conversación nueva: cambió el proveedor, el servidor o el modelo.

# Failures, one per variant of AssistantError (never the provider's text)
assistant-error-auth = El servidor rechazó la clave (401). Comprueba la clave de API en los ajustes.
assistant-error-permission = Puede que la clave no pueda usar este modelo o esta función (403).
assistant-error-not-found = No encontrado (404): comprueba la dirección del servidor y el nombre del modelo.
assistant-error-rate-limited = Demasiadas peticiones (429). Espera un poco e inténtalo de nuevo.
assistant-error-rate-limited-seconds = { $seconds ->
        [one] Demasiadas peticiones (429). Inténtalo de nuevo en { $seconds } segundo.
       *[other] Demasiadas peticiones (429). Inténtalo de nuevo en { $seconds } segundos.
    }
assistant-error-overloaded = El proveedor está sobrecargado (529). Inténtalo de nuevo en unos minutos.
assistant-error-bad-request = El servidor rechazó la petición (400). Prueba con otro modelo o empieza una conversación nueva.
assistant-error-server = El servidor tuvo un error interno (5xx). Inténtalo más tarde.
assistant-error-http = El servidor respondió con el error { $status }.
assistant-error-connect = No se pudo conectar con el servidor. ¿Está en marcha? Comprueba la dirección en los ajustes.
assistant-error-timeout = El servidor no respondió a tiempo.
assistant-error-invalid-response = El servidor respondió en un formato inesperado. ¿La dirección es la de un servidor compatible?
assistant-error-too-large = La respuesta del servidor es demasiado grande.
assistant-error-invalid-endpoint = La dirección del servidor no es válida. Usa http:// o https:// seguido del nombre del servidor.
assistant-error-insecure = La clave solo se envía por https o a este ordenador. Usa una dirección https.
assistant-error-invalid-request = No se pudo construir la petición. Comprueba el modelo en los ajustes.
assistant-error-key-store = No se pudo leer ni guardar la clave almacenada.
assistant-error-invalid-key = Este texto no puede ser una clave de API.
assistant-error-internal = Algo salió mal dentro de MyChess. Inténtalo de nuevo.
assistant-error-detail = Mensaje del servidor: { $detail }

# Settings (inside the panel)
assistant-config-title = Ajustes del asistente
assistant-config-preset = Proveedor
assistant-config-preset-tip = Elegir un proveedor rellena la dirección y el modelo; ambos siguen siendo editables.
assistant-preset-anthropic = Anthropic (Claude)
assistant-preset-ollama = Ollama (en este ordenador)
assistant-preset-lm-studio = LM Studio (en este ordenador)
assistant-preset-openai = OpenAI
assistant-preset-openrouter = OpenRouter
assistant-preset-custom = Otro servidor compatible
assistant-config-base-url = Dirección del servidor
assistant-config-base-url-placeholder = https://... o http://localhost:...
assistant-config-model = Modelo
assistant-config-model-placeholder = Nombre del modelo
assistant-config-list-models = Listar modelos
assistant-config-listing-models = Pidiendo al servidor sus modelos...
assistant-config-models-placeholder = Modelos del servidor
assistant-config-models-found = { $count ->
        [0] El servidor no lista ningún modelo. Escribe el nombre del modelo.
        [one] { $count } modelo encontrado.
       *[other] { $count } modelos encontrados.
    }
assistant-config-apply = Aplicar
assistant-config-restart-note = Cambiar el proveedor, la dirección o el modelo empieza una conversación nueva.
assistant-config-key = Clave de API
assistant-config-key-placeholder = Pega aquí la clave
assistant-config-key-save = Guardar la clave
assistant-config-key-remove = Quitar la clave
assistant-config-key-hint = La clave no se vuelve a mostrar, no se escribe en el registro ni se guarda en las preferencias.
assistant-key-saved-keyring = Hay una clave guardada en el llavero del sistema.
assistant-key-saved-file = Hay una clave guardada en un archivo que solo tú puedes leer.
assistant-key-absent = Ninguna clave guardada.
assistant-key-checking = Buscando una clave guardada...
assistant-key-required = Este proveedor necesita una clave.
assistant-key-optional = La clave es opcional para este servidor.
assistant-key-not-needed = Un servidor en este ordenador no necesita clave.
assistant-config-max-tokens = Respuesta más larga (tokens)
assistant-config-max-tokens-tip = De 256 a 64000. En las API de pago, las respuestas más largas cuestan más.
assistant-config-effort = Esfuerzo
assistant-config-effort-tip = Más esfuerzo da respuestas más cuidadas, más lentas y con más tokens.
assistant-effort-default = Predeterminado del proveedor
assistant-effort-low = Bajo
assistant-effort-medium = Medio
assistant-effort-high = Alto
assistant-config-fallback = Modelo de reserva cuando el modelo se niega
assistant-config-fallback-tip = Si el modelo elegido se niega a atender una petición, el servidor de Anthropic responde con otro modelo en vez de parar la conversación.
assistant-config-allow-edits = Permitir que el asistente cambie la partida
assistant-config-allow-edits-tip = Puede añadir jugadas como variantes, comentarios, símbolos y flechas. { $undo } deshace cada cambio por entero.
assistant-config-engine = Motor para las evaluaciones
assistant-config-engine-default = Predeterminado (el motor del análisis)
assistant-config-engine-tip = El motor que usa el asistente cuando le pides una evaluación. De forma predeterminada, el motor del análisis (F2), o el primero de la lista. Se ejecuta en tu ordenador, durante unos segundos cada vez.
assistant-config-max-rounds = Máximo de rondas de herramientas por mensaje
assistant-config-max-rounds-tip = De 1 a 25. Detiene a un modelo que no para de llamar herramientas.
assistant-config-context = Contexto del modelo (tokens)
assistant-config-context-tip = De 2048 a 262144 (solo Ollama). La ventana que lee el modelo: prompt, herramientas y conversación. Si es demasiado pequeña, las respuestas se cortan; más contexto usa más memoria. Se respeta el máximo propio del modelo.
assistant-config-number-invalid = Escribe un número entero de { $min } a { $max }.
assistant-config-test = Probar la conexión
assistant-config-testing = Probando la conexión...
assistant-config-test-ok = { $count ->
        [0] Conectado. El servidor no lista ningún modelo.
        [one] Conectado: { $count } modelo disponible.
       *[other] Conectado: { $count } modelos disponibles.
    }
assistant-config-privacy = Los mensajes, la partida abierta y los resultados de las herramientas se envían a { $destination }.
assistant-config-privacy-local = Este servidor se ejecuta en este ordenador: nada sale de él.
assistant-config-privacy-unset = Escribe la dirección del servidor para ver adónde van los mensajes.
