# Live mode: the MyChess window as a local MCP server (spec M10-2).

action-live-dialog = Open the live MCP server window
menu-tools-live = Live MCP server...

live-title = Live MCP server
live-close = Close
live-enabled = Serve this window to an AI assistant
live-warning = While it is on, MyChess listens on a local port. Only a client that has the token of this session can read or change the window.
live-copy = Copy

live-status-off = Off: no port is open.
live-status-starting = Opening the port...
live-status-on = Serving on port { $port }.
live-status-stopping = Closing the port...
live-status-failed = It could not start: { $reason }

live-url = Endpoint
live-url-none = Turn the mode on to get an address.
live-token = Session token
live-token-placeholder = PASTE-THE-TOKEN-HERE
live-config = Client configuration
live-tools = { $count } tools: { $groups }

live-log = What the assistant did in this session ({ $changes } changes)
live-log-empty = Nothing yet.
live-log-refused = refused: { $code }

live-notice-started = The live MCP server is on.
live-notice-stopped = The live MCP server is off.
live-notice-start-failed = The live MCP server could not start.
live-notice-window-changed = The assistant changed the window.
live-notice-online-lock = An assistant call was refused: an online game is on.
live-notice-study-reloaded = The study chapter changed and was loaded again.
