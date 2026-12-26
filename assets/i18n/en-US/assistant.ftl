# The AI assistant panel (spec M10-3d, D4960-D4962, ADR 0021). No
# equivalent in the Scid.
action-toggle-assistant-pane = Show or hide the AI assistant panel
menu-tools-assistant = AI assistant
pane-assistant = Assistant
pane-close-assistant = Close the assistant panel

# Header: provider, model, destination and tokens
assistant-header-model = { $provider } · { $model }
assistant-header-no-model = { $provider } · no model chosen
assistant-destination-local = Local: { $host }
assistant-destination-local-tip = The model runs on this computer: the conversation does not leave it.
assistant-destination-remote = Sent to { $host }
assistant-destination-remote-tip = The conversation, the open game and the results of the tools go to { $host }.
assistant-destination-unset = No server address
assistant-tokens = Tokens: { $input } in, { $output } out
assistant-tokens-tip = Tokens of this conversation: { $input } sent ({ $cached } of them from the prompt cache) and { $output } received. Paid APIs charge per token.
assistant-new-conversation = New conversation
assistant-new-conversation-tip = Clears the conversation and the token counters. The game is not touched.
assistant-configure = Configure
assistant-configure-tip = Provider, model, API key and limits
assistant-configure-close = Back to the conversation

# Conversation
assistant-you = You
assistant-name = Assistant
assistant-empty = Ask about the game on the board: the plan, a move, the critical moments. The assistant reads the game with its tools and, when you ask, adds variations, comments and arrows to it.
assistant-input-placeholder = Ask the assistant (Enter sends)
assistant-send = Send
assistant-cancel = Cancel
assistant-thinking = Thinking...
assistant-running-tools = Using the tools...
assistant-retry = Try again
assistant-blocked = The assistant is off during an online game, like engines and tablebases.

# Invitation to configure (shown instead of the input)
assistant-invite-title = The assistant is not configured yet
assistant-invite-no-model = Choose a model in the settings. Local models (Ollama, LM Studio) are free and the conversation stays on this computer; API models need a key and are paid per token.
assistant-invite-no-key = { $provider } needs an API key. Save it in the settings: it goes to the keychain of the system.
assistant-invite-no-url = Enter the address of the server in the settings.

# One line per tool call. The panel draws a check or a cross in front; a
# tool without a name of its own shows its technical name.
assistant-tool-position-describe = Describe a position
assistant-tool-moves-validate = Check moves
assistant-tool-engine-list = List the engines
assistant-tool-engine-analyze = Analyze with the engine
assistant-tool-game-current = Read the open game
assistant-tool-game-add-moves = Add moves to the game
assistant-tool-game-annotate = Annotate the game
assistant-tool-game-set-headers = Fill in the headers
assistant-tool-game-new = Start a new game
assistant-tool-game-save-clipbase = Save to the Clipbase
assistant-tool-failed = { $tool }: { $reason }
assistant-tool-reason-illegal-move = illegal move
assistant-tool-reason-invalid-position = invalid position
assistant-tool-reason-path-not-found = move not found in the game
assistant-tool-reason-invalid-arguments = malformed request
assistant-tool-reason-limit-exceeded = limit reached
assistant-tool-reason-not-available = not available now
assistant-tool-reason-read-only = changing the game is not allowed
assistant-tool-reason-cancelled = cancelled
assistant-tool-reason-online-lock = locked during an online game
assistant-tool-reason-engine-unavailable = engine not available
assistant-tool-reason-engine-failed = the engine failed
assistant-tool-reason-busy = engine busy
assistant-tool-reason-other = error { $code }

# Remarks in the conversation (AssistantWarning)
assistant-warning-context-full = The server ended the answer well before the limit: the model's context window is probably full. Raise the model context in the settings (Ollama) or in the server, or start a new conversation.
assistant-warning-truncated = The answer was cut at the token limit. Ask for the rest or raise the limit in the settings.
assistant-warning-refused = The model declined to answer.
assistant-warning-refused-category = The model declined to answer (reason given: { $category }).
assistant-warning-stopped = The model stopped before the end ({ $reason }).
assistant-warning-round-limit = Tool round limit reached. Send another message to continue.
assistant-warning-empty-reply = The model sent an empty answer. Try again or rephrase the question.
assistant-warning-cancelled = Cancelled.
assistant-warning-conversation-full = This conversation is too long. Start a new conversation to go on.
assistant-warning-text-too-long = The message is too long (at most { $max } characters).
assistant-warning-not-configured = The assistant is not configured yet.
assistant-warning-restarted = New conversation: the provider, the server or the model changed.

# Failures, one per variant of AssistantError (never the provider's text)
assistant-error-auth = The server refused the key (401). Check the API key in the settings.
assistant-error-permission = The key may not use this model or feature (403).
assistant-error-not-found = Not found (404): check the server address and the name of the model.
assistant-error-rate-limited = Too many requests (429). Wait a little and try again.
assistant-error-rate-limited-seconds = { $seconds ->
        [one] Too many requests (429). Try again in { $seconds } second.
       *[other] Too many requests (429). Try again in { $seconds } seconds.
    }
assistant-error-overloaded = The provider is overloaded (529). Try again in a few minutes.
assistant-error-bad-request = The server refused the request (400). Try another model or start a new conversation.
assistant-error-server = The server had an internal error (5xx). Try again later.
assistant-error-http = The server answered with error { $status }.
assistant-error-connect = Could not connect to the server. Is it running? Check the address in the settings.
assistant-error-timeout = The server did not answer in time.
assistant-error-invalid-response = The server answered in an unexpected format. Is the address that of a compatible server?
assistant-error-too-large = The answer of the server is too large.
assistant-error-invalid-endpoint = The server address is not valid. Use http:// or https:// followed by the name of the server.
assistant-error-insecure = The key is only sent over https or to this computer. Use an https address.
assistant-error-invalid-request = The request could not be built. Check the model in the settings.
assistant-error-key-store = Could not read or save the stored key.
assistant-error-invalid-key = This text cannot be an API key.
assistant-error-internal = Something went wrong inside MyChess. Try again.
assistant-error-detail = Message from the server: { $detail }

# Settings (inside the panel)
assistant-config-title = Assistant settings
assistant-config-preset = Provider
assistant-config-preset-tip = Choosing a provider fills in the address and the model; both stay editable.
assistant-preset-anthropic = Anthropic (Claude)
assistant-preset-ollama = Ollama (on this computer)
assistant-preset-lm-studio = LM Studio (on this computer)
assistant-preset-openai = OpenAI
assistant-preset-openrouter = OpenRouter
assistant-preset-custom = Other compatible server
assistant-config-base-url = Server address
assistant-config-base-url-placeholder = https://... or http://localhost:...
assistant-config-model = Model
assistant-config-model-placeholder = Name of the model
assistant-config-list-models = List models
assistant-config-listing-models = Asking the server for its models...
assistant-config-models-placeholder = Models of the server
assistant-config-models-found = { $count ->
        [0] The server lists no model. Type the name of the model.
        [one] { $count } model found.
       *[other] { $count } models found.
    }
assistant-config-apply = Apply
assistant-config-restart-note = Changing the provider, the address or the model starts a new conversation.
assistant-config-key = API key
assistant-config-key-placeholder = Paste the key here
assistant-config-key-save = Save key
assistant-config-key-remove = Remove key
assistant-config-key-hint = The key is never shown again, written to the log or saved in the preferences.
assistant-key-saved-keyring = A key is saved in the keychain of the system.
assistant-key-saved-file = A key is saved in a file only you can read.
assistant-key-absent = No key saved.
assistant-key-checking = Looking for a saved key...
assistant-key-required = This provider needs a key.
assistant-key-optional = A key is optional for this server.
assistant-key-not-needed = A server on this computer needs no key.
assistant-config-max-tokens = Longest answer (tokens)
assistant-config-max-tokens-tip = From 256 to 64000. On paid APIs, longer answers cost more.
assistant-config-effort = Effort
assistant-config-effort-tip = More effort gives more careful answers, slower and with more tokens.
assistant-effort-default = Provider default
assistant-effort-low = Low
assistant-effort-medium = Medium
assistant-effort-high = High
assistant-config-fallback = Fallback model when the model declines
assistant-config-fallback-tip = If the chosen model declines a request, the Anthropic server answers with another model instead of stopping the conversation.
assistant-config-allow-edits = Allow the assistant to change the game
assistant-config-allow-edits-tip = It may add moves as variations, comments, symbols and arrows. { $undo } undoes each change as a whole.
assistant-config-engine = Engine for evaluations
assistant-config-engine-default = Default (the analysis engine)
assistant-config-engine-tip = The engine the assistant uses when you ask for an evaluation. By default, the engine of the analysis (F2), or the first of the list. It runs on your computer, for a few seconds at a time.
assistant-config-max-rounds = Most tool rounds per message
assistant-config-max-rounds-tip = From 1 to 25. Stops a model that keeps calling tools.
assistant-config-context = Model context (tokens)
assistant-config-context-tip = From 2048 to 262144 (Ollama only). The window the model reads: prompt, tools and conversation. Too small and answers are cut short; more context uses more memory. The model's own maximum is respected.
assistant-config-number-invalid = Enter a whole number from { $min } to { $max }.
assistant-config-test = Test connection
assistant-config-testing = Testing the connection...
assistant-config-test-ok = { $count ->
        [0] Connected. The server lists no model.
        [one] Connected: { $count } model available.
       *[other] Connected: { $count } models available.
    }
assistant-config-privacy = Messages, the open game and the results of the tools are sent to { $destination }.
assistant-config-privacy-local = This server runs on this computer: nothing leaves it.
assistant-config-privacy-unset = Enter the server address to see where the messages go.
