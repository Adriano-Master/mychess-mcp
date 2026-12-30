# Modo en vivo: la ventana de MyChess como servidor MCP local (spec M10-2).

action-live-dialog = Abrir la ventana del servidor MCP en vivo
menu-tools-live = Servidor MCP en vivo...

live-title = Servidor MCP en vivo
live-close = Cerrar
live-enabled = Servir esta ventana a un asistente de IA
live-warning = Mientras está activo, MyChess escucha en un puerto local. Solo un cliente con el token de esta sesión puede leer o cambiar la ventana.
live-copy = Copiar

live-status-off = Apagado: ningún puerto abierto.
live-status-starting = Abriendo el puerto...
live-status-on = Sirviendo en el puerto { $port }.
live-status-stopping = Cerrando el puerto...
live-status-failed = No se pudo iniciar: { $reason }

live-url = Dirección
live-url-none = Active el modo para obtener una dirección.
live-token = Token de la sesión
live-token-placeholder = PEGUE-EL-TOKEN-AQUI
live-config = Configuración del cliente
live-tools = { $count } herramientas: { $groups }

live-log = Lo que hizo el asistente en esta sesión ({ $changes } cambios)
live-log-empty = Nada todavía.
live-log-refused = rechazada: { $code }

live-notice-started = El servidor MCP en vivo está activo.
live-notice-stopped = El servidor MCP en vivo está apagado.
live-notice-start-failed = El servidor MCP en vivo no pudo iniciarse.
live-notice-window-changed = El asistente cambió la ventana.
live-notice-online-lock = Se rechazó una llamada del asistente: hay una partida en línea en curso.
live-notice-study-reloaded = El capítulo del estudio cambió y se cargó de nuevo.
