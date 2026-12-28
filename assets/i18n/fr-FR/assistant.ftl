# The AI assistant panel (spec M10-3d, D4960-D4962, ADR 0021). No
# equivalent in the Scid.
action-toggle-assistant-pane = Afficher ou masquer le panneau de l'assistant IA
menu-tools-assistant = Assistant IA
pane-assistant = Assistant
pane-close-assistant = Fermer le panneau de l'assistant

# Header: provider, model, destination and tokens
assistant-header-model = { $provider } · { $model }
assistant-header-no-model = { $provider } · aucun modèle choisi
assistant-destination-local = Local : { $host }
assistant-destination-local-tip = Le modèle tourne sur cet ordinateur : la conversation n'en sort pas.
assistant-destination-remote = Envoyé à { $host }
assistant-destination-remote-tip = La conversation, la partie ouverte et les résultats des outils vont à { $host }.
assistant-destination-unset = Aucune adresse de serveur
assistant-tokens = Jetons : { $input } entrants, { $output } sortants
assistant-tokens-tip = Jetons de cette conversation : { $input } envoyés (dont { $cached } depuis le cache du prompt) et { $output } reçus. Les API payantes facturent au jeton.
assistant-new-conversation = Nouvelle conversation
assistant-new-conversation-tip = Efface la conversation et les compteurs de jetons. La partie n'est pas touchée.
assistant-configure = Configurer
assistant-configure-tip = Fournisseur, modèle, clé d'API et limites
assistant-configure-close = Revenir à la conversation

# Conversation
assistant-you = Vous
assistant-name = Assistant
assistant-empty = Posez vos questions sur la partie à l'échiquier : le plan, un coup, les moments critiques. L'assistant lit la partie avec ses outils et, si vous le demandez, y ajoute des variantes, des commentaires et des flèches.
assistant-input-placeholder = Posez une question à l'assistant (Entrée envoie)
assistant-send = Envoyer
assistant-cancel = Annuler
assistant-thinking = Réflexion...
assistant-running-tools = Utilisation des outils...
assistant-retry = Réessayer
assistant-blocked = L'assistant est désactivé pendant une partie en ligne, comme les moteurs et les tables de finales.

# Invitation to configure (shown instead of the input)
assistant-invite-title = L'assistant n'est pas encore configuré
assistant-invite-no-model = Choisissez un modèle dans les paramètres. Les modèles locaux (Ollama, LM Studio) sont gratuits et la conversation reste sur cet ordinateur ; les modèles par API demandent une clé et sont payants au jeton.
assistant-invite-no-key = { $provider } demande une clé d'API. Enregistrez-la dans les paramètres : elle va dans le trousseau du système.
assistant-invite-no-url = Saisissez l'adresse du serveur dans les paramètres.

# One line per tool call. The panel draws a check or a cross in front; a
# tool without a name of its own shows its technical name.
assistant-tool-position-describe = Décrire une position
assistant-tool-moves-validate = Vérifier des coups
assistant-tool-engine-list = Lister les moteurs
assistant-tool-engine-analyze = Analyser avec le moteur
assistant-tool-game-current = Lire la partie ouverte
assistant-tool-game-add-moves = Ajouter des coups à la partie
assistant-tool-game-annotate = Commenter la partie
assistant-tool-game-set-headers = Remplir les en-têtes
assistant-tool-game-new = Commencer une nouvelle partie
assistant-tool-game-save-clipbase = Enregistrer dans la Clipbase
assistant-tool-failed = { $tool } : { $reason }
assistant-tool-reason-illegal-move = coup illégal
assistant-tool-reason-invalid-position = position non valide
assistant-tool-reason-path-not-found = coup introuvable dans la partie
assistant-tool-reason-invalid-arguments = requête mal formée
assistant-tool-reason-limit-exceeded = limite atteinte
assistant-tool-reason-not-available = indisponible pour l'instant
assistant-tool-reason-read-only = la modification de la partie n'est pas autorisée
assistant-tool-reason-cancelled = annulé
assistant-tool-reason-online-lock = verrouillé pendant une partie en ligne
assistant-tool-reason-engine-unavailable = moteur indisponible
assistant-tool-reason-engine-failed = le moteur a échoué
assistant-tool-reason-busy = moteur occupé
assistant-tool-reason-other = erreur { $code }

# Remarks in the conversation (AssistantWarning)
assistant-warning-context-full = Le serveur a terminé la réponse bien avant la limite : la fenêtre de contexte du modèle est sans doute pleine. Augmentez le contexte du modèle dans les paramètres (Ollama) ou sur le serveur, ou commencez une nouvelle conversation.
assistant-warning-truncated = La réponse a été coupée à la limite de jetons. Demandez la suite ou augmentez la limite dans les paramètres.
assistant-warning-refused = Le modèle a refusé de répondre.
assistant-warning-refused-category = Le modèle a refusé de répondre (motif indiqué : { $category }).
assistant-warning-stopped = Le modèle s'est arrêté avant la fin ({ $reason }).
assistant-warning-round-limit = Limite de tours d'outils atteinte. Envoyez un autre message pour continuer.
assistant-warning-empty-reply = Le modèle a envoyé une réponse vide. Réessayez ou reformulez la question.
assistant-warning-cancelled = Annulé.
assistant-warning-conversation-full = Cette conversation est trop longue. Commencez une nouvelle conversation pour continuer.
assistant-warning-text-too-long = Le message est trop long ({ $max } caractères au plus).
assistant-warning-not-configured = L'assistant n'est pas encore configuré.
assistant-warning-restarted = Nouvelle conversation : le fournisseur, le serveur ou le modèle a changé.

# Failures, one per variant of AssistantError (never the provider's text)
assistant-error-auth = Le serveur a refusé la clé (401). Vérifiez la clé d'API dans les paramètres.
assistant-error-permission = La clé n'a peut-être pas le droit d'utiliser ce modèle ou cette fonction (403).
assistant-error-not-found = Introuvable (404) : vérifiez l'adresse du serveur et le nom du modèle.
assistant-error-rate-limited = Trop de requêtes (429). Patientez un peu et réessayez.
assistant-error-rate-limited-seconds = { $seconds ->
        [one] Trop de requêtes (429). Réessayez dans { $seconds } seconde.
       *[other] Trop de requêtes (429). Réessayez dans { $seconds } secondes.
    }
assistant-error-overloaded = Le fournisseur est surchargé (529). Réessayez dans quelques minutes.
assistant-error-bad-request = Le serveur a refusé la requête (400). Essayez un autre modèle ou commencez une nouvelle conversation.
assistant-error-server = Le serveur a eu une erreur interne (5xx). Réessayez plus tard.
assistant-error-http = Le serveur a répondu par l'erreur { $status }.
assistant-error-connect = Impossible de se connecter au serveur. Est-il démarré ? Vérifiez l'adresse dans les paramètres.
assistant-error-timeout = Le serveur n'a pas répondu à temps.
assistant-error-invalid-response = Le serveur a répondu dans un format inattendu. L'adresse est-elle bien celle d'un serveur compatible ?
assistant-error-too-large = La réponse du serveur est trop grande.
assistant-error-invalid-endpoint = L'adresse du serveur n'est pas valide. Utilisez http:// ou https:// suivi du nom du serveur.
assistant-error-insecure = La clé n'est envoyée qu'en https ou à cet ordinateur. Utilisez une adresse https.
assistant-error-invalid-request = La requête n'a pas pu être construite. Vérifiez le modèle dans les paramètres.
assistant-error-key-store = Impossible de lire ou d'enregistrer la clé stockée.
assistant-error-invalid-key = Ce texte ne peut pas être une clé d'API.
assistant-error-internal = Quelque chose s'est mal passé dans MyChess. Réessayez.
assistant-error-detail = Message du serveur : { $detail }

# Settings (inside the panel)
assistant-config-title = Paramètres de l'assistant
assistant-config-preset = Fournisseur
assistant-config-preset-tip = Choisir un fournisseur remplit l'adresse et le modèle ; les deux restent modifiables.
assistant-preset-anthropic = Anthropic (Claude)
assistant-preset-ollama = Ollama (sur cet ordinateur)
assistant-preset-lm-studio = LM Studio (sur cet ordinateur)
assistant-preset-openai = OpenAI
assistant-preset-openrouter = OpenRouter
assistant-preset-custom = Autre serveur compatible
assistant-config-base-url = Adresse du serveur
assistant-config-base-url-placeholder = https://... ou http://localhost:...
assistant-config-model = Modèle
assistant-config-model-placeholder = Nom du modèle
assistant-config-list-models = Lister les modèles
assistant-config-listing-models = Demande des modèles au serveur...
assistant-config-models-placeholder = Modèles du serveur
assistant-config-models-found = { $count ->
        [0] Le serveur ne liste aucun modèle. Saisissez le nom du modèle.
        [one] { $count } modèle trouvé.
       *[other] { $count } modèles trouvés.
    }
assistant-config-apply = Appliquer
assistant-config-restart-note = Changer le fournisseur, l'adresse ou le modèle commence une nouvelle conversation.
assistant-config-key = Clé d'API
assistant-config-key-placeholder = Collez la clé ici
assistant-config-key-save = Enregistrer la clé
assistant-config-key-remove = Retirer la clé
assistant-config-key-hint = La clé n'est plus jamais affichée, ni écrite dans le journal, ni enregistrée dans les préférences.
assistant-key-saved-keyring = Une clé est enregistrée dans le trousseau du système.
assistant-key-saved-file = Une clé est enregistrée dans un fichier que vous seul pouvez lire.
assistant-key-absent = Aucune clé enregistrée.
assistant-key-checking = Recherche d'une clé enregistrée...
assistant-key-required = Ce fournisseur demande une clé.
assistant-key-optional = La clé est facultative pour ce serveur.
assistant-key-not-needed = Un serveur sur cet ordinateur ne demande pas de clé.
assistant-config-max-tokens = Réponse la plus longue (jetons)
assistant-config-max-tokens-tip = De 256 à 64000. Sur les API payantes, les réponses plus longues coûtent plus cher.
assistant-config-effort = Effort
assistant-config-effort-tip = Plus d'effort donne des réponses plus soignées, plus lentes et avec plus de jetons.
assistant-effort-default = Valeur par défaut du fournisseur
assistant-effort-low = Faible
assistant-effort-medium = Moyen
assistant-effort-high = Élevé
assistant-config-fallback = Modèle de repli quand le modèle refuse
assistant-config-fallback-tip = Si le modèle choisi refuse une requête, le serveur d'Anthropic répond avec un autre modèle au lieu d'arrêter la conversation.
assistant-config-allow-edits = Autoriser l'assistant à modifier la partie
assistant-config-allow-edits-tip = Il peut ajouter des coups en variante, des commentaires, des symboles et des flèches. { $undo } défait chaque modification d'un seul coup.
assistant-config-engine = Moteur pour les évaluations
assistant-config-engine-default = Par défaut (le moteur de l'analyse)
assistant-config-engine-tip = Le moteur que l'assistant utilise quand vous demandez une évaluation. Par défaut, le moteur de l'analyse (F2), ou le premier de la liste. Il tourne sur votre ordinateur, quelques secondes à la fois.
assistant-config-max-rounds = Nombre maximal de tours d'outils par message
assistant-config-max-rounds-tip = De 1 à 25. Arrête un modèle qui n'arrête pas d'appeler des outils.
assistant-config-context = Contexte du modèle (jetons)
assistant-config-context-tip = De 2048 à 262144 (Ollama uniquement). La fenêtre que le modèle lit : prompt, outils et conversation. Trop petite, les réponses sont coupées ; plus de contexte consomme plus de mémoire. Le maximum propre au modèle est respecté.
assistant-config-number-invalid = Saisissez un nombre entier de { $min } à { $max }.
assistant-config-test = Tester la connexion
assistant-config-testing = Test de la connexion...
assistant-config-test-ok = { $count ->
        [0] Connecté. Le serveur ne liste aucun modèle.
        [one] Connecté : { $count } modèle disponible.
       *[other] Connecté : { $count } modèles disponibles.
    }
assistant-config-privacy = Les messages, la partie ouverte et les résultats des outils sont envoyés à { $destination }.
assistant-config-privacy-local = Ce serveur tourne sur cet ordinateur : rien n'en sort.
assistant-config-privacy-unset = Saisissez l'adresse du serveur pour voir où vont les messages.
