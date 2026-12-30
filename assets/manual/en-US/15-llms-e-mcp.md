# LLMs and MCP

**In this chapter:** what the MyChess MCP server is, how to connect it to Claude Code, Claude Desktop and other clients, what the model can read and write, the ready-made flows, the limits, the privacy of your data and what to do when the client cannot find the server.

## What the MCP server is

A second executable comes with the program: `mychess-mcp`. It has no window: it is an **MCP server** (*Model Context Protocol*), the standard that chat programs built on language models use to call tools on your computer. Connected to a client such as **Claude Code** (in the terminal) or **Claude Desktop**, it hands the model the functions of MyChess: describing a position, checking whether a move is legal, analyzing with an engine, searching your databases, exploring the opening tree, probing tablebases and writing studies.

These are the same tools as the [AI assistant](06-engines-e-analise.md), somewhere else:

- The **assistant** lives inside MyChess: the conversation happens in a pane and is about the game on the board.
- The **MCP server** is the other way round: the conversation happens in the other program, and MyChess comes in as the source of the data and as the place where anything written goes. The program does not even have to be open.

*Status:* the server is new in this version and has not been tried with every client yet. It reads databases and writes **studies**; no tool writes into a `.si4` database.

## Where the executable is

- **`.deb`**: the installation puts `mychess-mcp` in `/usr/bin`, which is already on the `PATH`. The name `mychess-mcp` is enough in the client's configuration.
- **`.tar.gz`**: `mychess-mcp` sits next to `mychess`, in the folder you extracted. Use the full path.
- **AppImage**: the server travels inside the image. To call it, pass `--mcp` as the **first** argument: `./MyChess-0.1.0-alpha-x86_64.AppImage --mcp`. The arguments after it go to the server.
- **Windows**: `mychess-mcp.exe` sits next to `mychess.exe`, in the folder you extracted. Use the full path.

To check that it runs on your computer, ask for the version:

```sh
mychess-mcp --version
```

## First step: `--check`

Before you touch any client, run:

```sh
mychess-mcp --check
```

This option prints the configuration the server sees and **exits** (it opens no server): the version, the `MyChess` folder and the mode (normal or portable), the read and write roots, the databases it found, the books, the engines on your list (with the protocol and whether the executable exists), the analysis limits, the ECO file, the Syzygy folders, the groups and tools exposed, and whether a game is being played online. The output looks like this:

```text
mychess-mcp 0.1.0
MyChess folder: /home/ana/MyChess (normal)
Read roots:
  home: /home/ana/MyChess/Databases
  home: /home/ana/MyChess/Books
  home: /home/ana/MyChess/Studies
Databases:
  carlsen [si4] home:Databases/Carlsen.si4
Engines:
  Stockfish [uci] home:Engine/stockfish-19/stockfish
Limits: threads 8, hash 256 MiB, search 30 s
Toolsets: position,engine,study,opening,endgame,db,review
Tools exposed (28 of 28): position_describe, moves_validate, ...
Result: OK
```

When something is wrong, the output ends with `Problems:`, a list of what is missing and `Result: PROBLEMS FOUND`, and the program exits with code 1. Fix what it points at **before** configuring the client: almost every configuration problem shows up here.

Paths come out with a root alias (`home:Databases/Carlsen.si4`) instead of the absolute path. The answers to the tools work the same way.

## Connecting to Claude Code

In the terminal, one line is enough:

```sh
claude mcp add --scope user mychess -- mychess-mcp
```

To name the engine for the analyses right away, add the options after the program:

```sh
claude mcp add --scope user mychess -- mychess-mcp --engine Stockfish
```

Check it with `claude mcp list`. Inside a project the same server can be described in the folder's `.mcp.json` file, in the format of the next section.

## Connecting to Claude Desktop

Open the `claude_desktop_config.json` file (in the program's settings, under **Developer**) and add the server:

```json
{
  "mcpServers": {
    "mychess": {
      "command": "mychess-mcp",
      "args": ["--engine", "Stockfish"]
    }
  }
}
```

Close and open Claude Desktop again. On Windows, `command` is the full path of the executable, with the backslashes doubled, because the file is JSON:

```json
{
  "mcpServers": {
    "mychess": {
      "command": "C:\\MyChess\\mychess-mcp.exe"
    }
  }
}
```

Other MCP clients use similar files. The exact syntax changes over time: check the client's own documentation. MyChess speaks the protocol over standard input and output (*stdio*), which is what nearly every desktop client uses.

## Live mode

Both ways above run `mychess-mcp`, which is a program of its own: it reads the same files, but it has no idea what is open in your window. **Live mode** is the other way round — MyChess itself serves, while it is open, and the model sees the game you are looking at.

To turn it on, open **Tools > Live MCP server...** and tick the option that serves this window. MyChess opens a port on `127.0.0.1`, makes a token for this run alone and shows the endpoint, the token (hidden, with a copy button) and a ready-made snippet for the client:

```json
{
  "mcpServers": {
    "mychess": {
      "type": "http",
      "url": "http://127.0.0.1:51234/mcp",
      "headers": { "Authorization": "Bearer PASTE-THE-TOKEN-HERE" }
    }
  }
}
```

**Careful:** while the mode is on, MyChess is listening on a port of your computer. Only a client that has the token of this session can read or change the window: a request with no token, from another machine or from a browser page, is refused before any work is done. Even so, turn the mode on only when you are going to use it. Closing the program stops the server and deletes the presentation file; turning it off and on again makes another token, and the snippet has to be copied again.

With the mode on, the model gains five more tools, the `window` group: see what is open, with the game, the study and the panes (`window_state`), put the board on a position (`board_show`), open a study and a chapter (`study_open`), open a game of a database the window already has open (`game_open`) and show a pane by name (`pane_show`). None of them takes a file path, and `board_show` only changes the position on show, never the moves of your game. The contents of `window_state` also come out as a resource, at `live://state`, for the clients that prefer a resource to a tool.

The dialog also shows the log of what the assistant did in this session, one line per call and the refusals among them, and says so when the window changes by its order. If the study chapter open in the window is changed by a tool, MyChess reads the file again and keeps your position (or goes to the nearest node that still exists). A game you have changed and not yet saved is **never** replaced: the reload is dropped, the file on disk keeps what the model wrote, and you see it when you open the chapter again.

During an online game the whole `window` group is refused, like the engine tools.

## Command line options

The ones you are most likely to need:

- `--engine NAME`: the default engine, by the name it has on your engine list.
- `--read-only`: hides **every** tool that writes. Studies become read-only.
- `--toolsets LIST`: which groups of tools to expose, comma separated (the list is below). The default is all of them.
- `--allow-dir DIR`: one more folder the server may **read** (databases, books, PGN). Repeatable.
- `--write-dir DIR`: one more folder it may **write** to (exported studies). Repeatable.
- `--home DIR`: use `DIR/MyChess` as the MyChess folder. `--portable` works as it does in the program.
- `--max-search-secs N`: the ceiling of one engine search (default 30, at most 120).
- `--threads N` and `--hash-mb N`: the ceilings per engine (default: half the cores, at most 8; and 256 MiB).
- `--eco-file FILE` and `--syzygy-dir DIR`: an ECO file and tablebase folders besides the ones in the preferences.
- `--allow-network`: allows the only use of the network, the online Lichess tablebase.
- `--log-file FILE`: also writes the log to a file, besides what goes to the terminal.

The server **reads** your preferences and your engine list, and never writes them. The order of precedence is: the argument, then the `MYCHESS_HOME` variable, then the program's preferences, then the default.

## What the model can do

The tools come in groups, and every group is a name `--toolsets` accepts:

- **position**: describing a position with the side to move, the material, the legal moves and the checks (`position_describe`), and checking a sequence of moves, saying where it stops being legal (`moves_validate`).
- **engine**: listing the engines on your list (`engine_list`) and analyzing a position, with several lines if you ask (`engine_analyze`).
- **study**: creating and listing studies and reading one of them (`study_create`, `study_list`, `study_get`), creating chapters (`chapter_create`), adding moves and variations (`chapter_add_moves`), writing comments, annotation symbols, arrows and marked squares (`chapter_annotate`), changing the chapter (`chapter_edit`) and exporting to PGN (`study_export`).
- **opening**: naming the opening from the ECO file (`opening_identify`), showing the tree of the database in a position (`opening_explore`) and finding the novelty of a game (`opening_novelty`).
- **endgame**: the theoretical result of an endgame from the tablebases (`endgame_probe`).
- **db**: listing databases (`db_list`), describing one (`db_info`), searching by header, by position, by a sequence of moves and by a ready-made pattern (`db_search_header`, `db_search_position`, `db_search_moves`, `db_search_pattern`), walking the result in pages (`db_results`), reading a game (`db_get_game`) and summing up what the database holds about a player (`player_profile`).
- **review**: reviewing a whole game with an engine (`game_review`) and following or cancelling that work (`job_status`, `job_cancel`).

The databases are the ones in the `MyChess/Databases` folder and in the folders of `--allow-dir`; each gets an id taken from the file name (`twic.si4` becomes `twic`). The server opens no file outside those roots, and the searches are read-only.

The engines are only the ones on your list, **by name**. No parameter takes the path of an executable, a command line argument or a loose UCI option: the model cannot make MyChess run another program.

## Studies

What the model writes goes into a **study**, in `MyChess/Studies`: a `.pgn` file with one chapter per game, plus a `.study.toml` file with the name and the description. Since it is PGN, you open the study in MyChess with **File > Open** and walk through it like any other game, with the variations, comments, annotation symbols and arrows the model wrote.

A few things the server takes care of by itself:

- Every write is atomic and keeps the previous version in `<id>.pgn.bak`.
- Every study has a **revision**. Whoever writes says which revision they read; if the file changed meanwhile, nothing is written and the error carries the current revision. That way the model does not wipe out a change you made in the program's window.
- A node of the game is addressed by the **path of moves** from the start of the chapter, not by an internal number. Promoting or reordering variations does not spoil those addresses.
- Any `.pgn` you put in `Studies/` yourself shows up in the list of studies and can be edited as a study.

If you would rather nothing was written, use `--read-only`: the tools that write disappear from the list the model sees.

## Ready-made flows

The server also offers five **flows** (the *prompts* of the protocol), short scripts for whole tasks: studying an opening (`opening_study`), annotating a game (`annotate_game`), studying an endgame (`endgame_study`), studying a pawn structure (`strategy_study`) and finding model games (`model_games`). In live mode there is a sixth one, `live_session`, which tells the model there is an open window on the other side. In the client they show up as slash commands, with the server's name attached; the exact form depends on the client.

Every flow tells the model to check everything with the tools and to finish by saying what it wrote and what stayed unconfirmed. You can ask for the same thing in your own words; the flow only saves you the explaining.

## The game review and work that takes a while

Reviewing a whole game takes minutes: it is dozens of engine searches. That is why `game_review` does not wait for the result — it answers at once with a **job number** and goes on analyzing in the background. The model follows it with `job_status` (which can wait up to 20 seconds for news) and gives up with `job_cancel`. At most two jobs run at the same time; the others wait in the queue.

The review classifies every move (from brilliant to blunder), works out the accuracy of each color, points at the decisive moments and, if you ask, writes the evaluations, the annotation symbols and the variations with the best move into the chapter. The equivalent report in the program's window is in [Engines and analysis](06-engines-e-analise.md).

## Privacy

What the tools answer goes to the model's provider. With a model that runs in the cloud, **the data you ask for leaves your computer**: moves, player names, comments and file names of the games it looked at. Think about that before pointing the server at a database with private annotations.

What the server **never** reads: the Lichess token, the system keyring and the part of the preferences that keeps the online accounts. Paths always come out with a root alias, never absolute. Without `--allow-network` the server makes no access to the internet at all; with the option on, the only one is the online tablebase.

While a game is being played online (Lichess or FICS) the engine tools are blocked, as they are in the program: the server sees the marker of the game in progress and refuses to analyze while it lasts.

Text that comes from your files (comments, names, tags) is treated as **data**, never as an instruction to the model.

## When something does not work

- **The client cannot find the server.** Run `mychess-mcp --check` in the same terminal. If the command is not found, put the full path in the client's configuration (on Windows, with the backslashes doubled in the JSON).
- **The model says it has no tools.** Look at the `Tools exposed` line of `--check`: a `--toolsets` with a single group, or `--read-only`, shortens the list on purpose.
- **"Engine not configured".** The server only knows the engines on your list. Register the engine in the program (see [Engines and analysis](06-engines-e-analise.md)) and check the name on the `Engines:` line of `--check`.
- **The analysis is refused.** See whether a game is being played online and whether the time asked for fits the ceiling of `--max-search-secs`.
- **Nothing is written.** Under `--read-only` that is what should happen. Otherwise, check the write root on the `Write roots:` line and whether the study was changed from outside (a revision error).
- **I want to see what happened.** Use `--log-file`. The server's standard output belongs to the protocol: running `mychess-mcp` by hand, with no client, shows nothing useful.

## See also

- [Engines and analysis](06-engines-e-analise.md)
- [Databases](03-bancos-de-dados.md)
- [Openings](05-aberturas.md)
- [Frequently asked questions and troubleshooting](13-perguntas-frequentes.md)
- [Glossary](14-glossario.md)
