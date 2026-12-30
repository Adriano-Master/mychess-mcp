# Mode en direct : la fenêtre de MyChess comme serveur MCP local (spec M10-2).

action-live-dialog = Ouvrir la fenêtre du serveur MCP en direct
menu-tools-live = Serveur MCP en direct...

live-title = Serveur MCP en direct
live-close = Fermer
live-enabled = Servir cette fenêtre à un assistant IA
live-warning = Tant qu'il est actif, MyChess écoute sur un port local. Seul un client qui a le jeton de cette session peut lire ou modifier la fenêtre.
live-copy = Copier

live-status-off = Arrêté : aucun port ouvert.
live-status-starting = Ouverture du port...
live-status-on = En service sur le port { $port }.
live-status-stopping = Fermeture du port...
live-status-failed = Démarrage impossible : { $reason }

live-url = Adresse
live-url-none = Activez le mode pour obtenir une adresse.
live-token = Jeton de la session
live-token-placeholder = COLLEZ-LE-JETON-ICI
live-config = Configuration du client
live-tools = { $count } outils : { $groups }

live-log = Ce que l'assistant a fait dans cette session ({ $changes } modifications)
live-log-empty = Rien pour l'instant.
live-log-refused = refusé : { $code }

live-notice-started = Le serveur MCP en direct est actif.
live-notice-stopped = Le serveur MCP en direct est arrêté.
live-notice-start-failed = Le serveur MCP en direct n'a pas pu démarrer.
live-notice-window-changed = L'assistant a modifié la fenêtre.
live-notice-online-lock = Un appel de l'assistant a été refusé : une partie en ligne est en cours.
live-notice-study-reloaded = Le chapitre de l'étude a changé et a été rechargé.
