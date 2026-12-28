# Engines and analysis

**In this chapter:** what engines are, how to register and start them, how to use the analysis panel, the evaluation bar and the arrows, how to see several lines (MultiPV), how to annotate a game automatically, how to generate the game report, how to consult tablebases and how to talk with the AI assistant about the game.

## What an engine is

An **engine** is a program that calculates moves and evaluates positions. MyChess does not calculate moves on its own: it talks to the engine you choose. The best known one is **Stockfish**.

Engines speak two "languages" (protocols). MyChess understands both:

- **UCI**: used by the great majority of modern engines, Stockfish among them.
- **XBoard**: an older protocol, used by some classic engines.

To use an engine, you need the engine's program on your computer (an executable file) and you have to **register** it in MyChess.

## Managing engines

Open **Tools > Engines...** (`Ctrl+Shift+E`). The **Engines** window shows the list with **Name**, **Key**, **Type** (the protocol), **Elo** and **Last used**.

### Adding an engine

There are three ways:

1. **Find installed engines**: MyChess looks for known engines on this computer. Click the one you want under **Engines found (click to add)**. To identify it, MyChess runs the program once.
2. **New**: fill it in by hand. Fields in bold are required.
   - **Name**: how the engine appears in the lists.
   - **Command**: the executable file of the engine. Use **Browse...** to pick it.
   - **Parameters**: command-line arguments, if the engine needs any.
   - **Folder**: the working folder (by default, the program's own).
   - **Web page**: the address of the engine's site (optional).
   - **Elo**: its approximate strength (0 to 4000, optional).
   - **Protocol**: **UCI** or **XBoard**. The **Detect protocol** button runs the engine to find out.
   - **Key**: ties the engine to a function key (see below).
   - **Test engine** runs the program, reads its name and options and shows "OK: Stockfish (UCI, 30 options)".
3. **Import engines.dat from Scid...**: brings in the list of engines you had in Scid vs PC. MyChess tells you what was imported, what was already there and what cannot be used.

The other buttons of the window: **Edit**, **Copy**, **Delete**, **Up** and **Down** (the order of the list).

If the engine's program is not found, the window says "The command was not found on this computer." or "The file cannot be run.". On Linux and macOS, check that the file has permission to run.

### Engine options

With the engine selected, **UCI options...** opens the list of options the engine offers (Hash, Threads, MultiPV and others). Each option shows its default value and checks what you type. **Restore defaults** goes back to the start. The action buttons of the options only work while the engine is running. Changes take effect the next time the engine starts: the remark is "Restart the engine to apply the change.".

### Analysis options

**Analysis options** opens the settings shared by every engine:

- **Log size (lines, 0 = off)**
- **Max ply (0 = unlimited)**
- **Add the engine name to comments**
- **Low CPU priority**
- **Wrap long lines**
- **Show extra information**

## Starting and stopping an engine

- In **Tools**, the items **Start engine 1**, **Start engine 2** and **Start engine 3** start the engines tied to the keys `F2`, `F3` and `F4`. In the **Engines** window, use **Start**, **Stop** and **Restart**.
- Several engines can run at once; each one gets a section in the analysis panel. MyChess warns you when there are many ("4 engines are running; this uses a lot of CPU.").
- `Space` turns the analysis of the first running engine on and off (it does nothing while you type in a text box).

## The analysis panel

Open it with **Tools > Analysis** (`Ctrl+Shift+Y`) or **View > Panes > Analysis**. Every running engine appears in a section. The engine analyzes the position on the board and refreshes itself when you move to another move.

### Reading the lines

Every line shows the **evaluation**, the **depth** (how many half moves the engine looked at), the **nodes** (positions calculated), the **time** and the **main line** (the sequence of moves the engine thinks is best).

The evaluation is in **pawns**: `+1.50` means White is better by 1.5 pawns; `-0.80` favors Black; `#5` is mate in five moves. The engine is not infallible: the numbers are estimates.

### Buttons of the panel

- **Start engine** and **Stop engine**.
- **+ Move**: adds the engine's best move to the game. The right button adds the score.
- **+ Line**: adds the whole line as a variation of the game.
- **+ All**: adds every line (when you use MultiPV).
- **Lines**: the number of lines (MultiPV) the engine shows, so you can compare alternatives.
- **Lock**: pins the engine to the current position, even as you move through the game. It shows **Locked**, and a second click unlocks it.
- **Exclude**: keeps the engine from considering certain moves (type them in SAN, as `Nf3, d4`), handy for seeing the second best idea.
- **Low CPU**: runs the engine at low priority so it does not bog the computer down (it restarts the engine).
- **Info**: shows extra information (NPS, Hash, load, tablebase).
- **No wrap / Wrap / Hidden**: how the lines are shown.
- **Log**: shows the conversation between MyChess and the engine, with **Find** and **Save as...**.
- **Arrows**: shows the engine's moves on the board (see below).

Not every engine offers everything. The panel says "Not supported by this engine." when that is the case.

### Special modes

- **Threat**: passes the turn to the opponent (a null move) and analyzes. It shows what the opponent threatens to do. The remark "There is no threat in check" appears when your king is in check.
- **Finish game** (a *shoot-out*): the engine plays both sides until the game ends, starting from the current position.
- **Training**: the engine answers each move you play, after the time you chose (0.1 to 300 seconds per move).

Only one of these modes, the automatic annotation or the autoplay runs at a time.

## Evaluation bar and arrows

The **evaluation bar** is a vertical bar next to the board that shows who stands better: whiter when White is better, blacker when Black is. Turn it on in **View > Evaluation bar** (`Ctrl+Shift+S`). In **Evaluation bar options** you set **Scale (pawns)**, **Logarithmic**, **Ticks** and **Numeric label**.

The **engine arrows** draw the suggested moves on the board. The **Arrows** button of each engine turns them on and off. In **Engine arrows** you choose between:

- **Arrows**: one arrow per line;
- **Sequence**: the main line drawn as a series of arrows, for **Sequence: both sides**, **Sequence: White's moves** or **Sequence: Black's moves** (and **Moves in the sequence** sets the length).

**View > Number the engine arrows** (`Ctrl+Shift+M`) puts a number on each arrow. **Click an arrow to play its move** makes a click on an arrow play that move.

The **game graph** (**Tools > Game graph**, `Ctrl+Shift+G`) draws the whole game: the evaluation of each move, the time spent on it, or both together. It reads the values stored in the game (`[%eval]`, `[%emt]`, `[%clk]`) — the ones automatic annotation and the game report write — so a game without them shows an empty graph. Clicking the graph takes the board to that move.

## Several lines (MultiPV)

**MultiPV** makes the engine show the *N* best lines instead of just one. Use the **Lines** button of the analysis panel or the **Number of lines (MultiPV)** option in the engine's options. The more lines, the slower each one gets.

## Annotating the game automatically

**Tools > Annotate game...** (or the **Annotate** button of the panel) makes the engine analyze the game and write the results into the comments.

1. Choose the **Engine** (**Automatic** uses the one that is running, or the one on the `F2` key).
2. In **Move control**, choose **Depth** (**Depth per move**) or **Time** (**Seconds per move**). XBoard engines only take time.
3. **Threshold**: the drop in evaluation, in pawns, from which a move counts as a blunder (1.0 by default). **Cut off**: the evaluation, in pawns, from which the position already counts as decided, so further drops stop counting as blunders (5.0 by default).
4. **Add score**: **All moves**, **Blunders/Not best**, **Variations** or **No**.
5. **Add variations**: the engine adds the best alternative **When move is a blunder**, **When move is not the best**, on **All moves** or **No**.
6. **Missed/shorter mates**: tells you when a quicker mate was there.
7. **Which side**: **Both**, **White** or **Black**.
8. **Score format**: `+1.5`, `[% +1.5]` or `[%eval +1.5]`. The last one is the standard other programs use, and the game report reads it.
9. **Use book**: skips the moves that are in the opening book (choose the book in **Tools > Opening books**). **Opening errors only** and **Moves of the opening** keep the analysis to the start of the game.
10. Extra options: **Add annotator tag**, **Process variations** and **Mark tactical exercises** (it flags games with a serious blunder as an exercise for the [tactics training](08-treinar.md)).
11. **Configure informant values...** sets the limits used to hand out the `!?`, `?`, `??`, `?!`, `+=`, `+/-`, `+-` and `++-` symbols.
12. Click **Start**. The panel shows "Annotating... move 12 of 40" and an estimate of the time left.

**Stop** (or `Esc`) interrupts the annotation and **keeps** the edits made so far. While it annotates, the game cannot be edited. Annotating in trial mode is not possible.

### Annotating every game of the filter

Tick **Annotate every game of the filter (saves in the database)**. MyChess annotates each game and writes it into the database. It needs an editable SI4 database in the current slot, and the game that is open must have no pending changes ("Save or discard the current game before annotating a batch.").

## Game report

The **game report** analyzes the whole game and judges the quality of every move, as chess websites do. Open it with **Tools > Game report**.

1. Click **Generate report**. Before that, **Configure...** lets you choose the engine, the depth or the time (the **Fast**, **Standard** and **Deep** presets) and the limits of the classes.
2. Follow the progress ("Analyzing... move 12 of 40, about 3 min left"). The game cannot be edited meanwhile.
3. The result shows the **Accuracy** of each side and the class of every move.

The move classes are:

- **Brilliant**, **Great**, **Best**, **Excellent**, **Good**: moves that run from very good to excellent;
- **Book**: a move known from theory;
- **Inaccuracy**, **Mistake**, **Blunder**: moves that give away win probability, from the lightest to the heaviest;
- **Miss**: the move let a good chance slip.

The classes and the accuracy are **estimates** built from public models and **do not match any website**.

### Reviewing the mistakes

The **Moves to look at again** list shows the critical moments. Choose whose moves to review (**Review the moves of:** with **Both**, **White** or **Black**; **I played:** sets your own side). At each moment:

- The board goes to the position and shows the move that was played.
- MyChess asks you to "Find a better move than ... on the board." Play whatever you think is better.
- If you get it wrong, a hint appears. **Try again** starts over and **See the best move** reveals the answer (with a green arrow, if **Show the arrow of the best move** is on).
- **Previous**, **Next** and the `Left arrow` and `Right arrow` keys move between the moments. **Exit** ends the review.

Other actions:

- **Write to game**: writes the evaluations, the marks and the best line of every fault into the game itself (it can be undone).
- **Use the game's evaluations**: builds the report without an engine, from the `[%eval]` comments the game already has. The best move is not known this way.
- **Continue analysis**: if you interrupted it, analyzes only what was left.
- **Analyze again** and **Clear**.

## Tablebases

A **tablebase** is a database with the exact result of every endgame position with few pieces. MyChess uses the **Syzygy** tablebases.

Open it with **Tools > Tablebases** (`Ctrl+Shift+F8`). For every move of the current position, the panel shows the **Result** (**Win**, **Draw**, **Loss**, and also **Cursed win** and **Blessed loss**, which the 50-move rule turns into a draw) and the **DTZ**, the distance to the next zeroing (a capture or a pawn move). The DTZ is not the number of moves to mate. The best move comes marked.

There are two sources, which you turn on in **Settings**:

- **Local tablebases (Syzygy files)**: `.rtbw` and `.rtbz` files on your computer. The files **are not included** with MyChess. Download them from `tablebase.lichess.ovh/tables` (3, 4 and 5 pieces take about 1 GB; 6 pieces, about 150 GB). Add the folder under **Folders with .rtbw and .rtbz files**. The extension has to be in lower case.
- **Online tablebase (Lichess)**: a lookup over the internet. When you turn it on, MyChess sends the position (FEN) to tablebase.lichess.ovh. Nothing is sent while the option is off.

The panel says so when it cannot look a position up: "N pieces: the tablebase covers up to M", "A castling right is left: tablebases do not cover it", "The table KRvKP is not available".

**Train** plays the current position against the tablebase, with the results hidden. See [Training](08-treinar.md#endgame-training).

Tablebases are not available during an online game, so that they give no advantage.

## AI assistant

The **AI assistant** is a chat panel with a language model (an LLM, such as Claude or Llama). You ask about the game on the board in your own words ("what is going on in this position?", "is Nf5 playable here?", "annotate the critical moments of this game") and the assistant answers. So that it invents no facts, it uses tools of MyChess: it reads the open game, describes the position and checks that moves are legal. When you ask, it also writes in the game.

Open it with **Tools > AI assistant**. The panel has no shortcut by default; if you want one, bind a key to the `ToggleAssistantPane` action (see [Custom keyboard shortcuts](11-aparencia-e-preferencias.md#custom-keyboard-shortcuts)).

The assistant does not calculate on its own: evaluations in pawns only come from an **engine**, which it consults through the tools `engine_list` (which engines exist) and `engine_analyze` (analyze the position). Ask, for example, "evaluate this position" or "compare Nf3 and c4 with the engine". It uses the engine chosen in **Settings > Engine for evaluations** (by default, the engine of the analysis, the F2 key, or the first of the list of engines) and names it along with the depth. The searches are short (3 seconds by default; 30 at most) and the engine runs on your computer, with low priority and at most 2 processes at a time. The evaluations are from the point of view of White; the assistant also says whose the advantage is. Cancelling stops the search. The lines of the engine are not written to the game on their own: ask the assistant to add them as variations or comments. The engines of the assistant end when you leave the program, after 5 minutes without use and when an online game starts.

The assistant also **searches the databases you have open** (the eight slots and the Clipbase). Ask, for example, "which games of Carlsen are in the database?" or "find the Sicilians of 2024 that White won". It lists the databases (`db_list`), describes one of them — how many games it holds, how the results split, the range of dates and the most frequent players and events (`db_info`) —, searches by their headers — players, event, site, round, result, date, rating, ECO range and length (`db_search_header`) —, finds the games that reached a position, given as a FEN or as moves, telling at which move each one got there (`db_search_position`), finds a sequence of moves played anywhere in the game, with a wildcard (`db_search_moves`), finds tactics, pawn structures and common endings by a ready-made pattern such as `pin`, `iqp` or `ending-rooks` (`db_search_pattern`), pages through the result (`db_results`), reads one game with its moves (`db_get_game`), shows the opening tree of the database at a position, with the most played moves, the score of whoever is to move and the highest-rated games (`opening_explore`), finds the novelty of a game — the first move no game of the database ever played, with the last known position and the most recent game that reached it (`opening_novelty`) —, and sums up what the database holds about one player: games and score with each colour, ratings, favourite openings and most frequent opponents (`player_profile`). Each database is named by an id taken from the name of its file (`twic.si4` becomes `twic`): the assistant never opens a file on its own, only the databases already open in the program. The searches only read, and nothing is written to the database. Comments, names and tags that come from the files are treated as data, never as instructions to the model.

The assistant also **names the opening** and **reads the tablebases**. Ask "which opening is this?" and it answers with the ECO code, the name, the moves of the line of the ECO file and the move with which your game goes past the end of that line (`opening_identify`); with no ECO file configured (in **Files > ECO file**), it says there is no book. In an endgame, ask "is this won?" and it gives the theoretical result of the position and of every legal move, best first (`endgame_probe`). Its `dtz` counts half moves to the next capture or pawn move, **not** moves to mate; the assistant reads the same Syzygy tables as the tablebase panel, and only asks the online tablebase if you turned that option on.

The assistant also **writes studies**: PGN files in the `MyChess/Studies` folder, with one chapter per game. Ask "make a study of this game" or "build a study of the Najdorf" and it creates the study (`study_create`), lists the ones that exist (`study_list`), reads one of them (`study_get`), adds chapters — from scratch, from a position, from a game of an open database or from a PGN (`chapter_create`) —, writes moves and variations (`chapter_add_moves`), writes comments, annotation symbols, arrows and marked squares (`chapter_annotate`) and renames, moves or deletes chapters (`chapter_edit`). A study is an ordinary PGN: open it with **File > Open** to see the result. Every write is atomic, keeps the previous version in a `.bak` file and checks the revision of the file, so a change of yours is never wiped out. Chapters written by the panel carry the tag `Annotator "MyChess Assistant"`. It can also **review a whole game** with the engine (`game_review`): it classes every move, works out the accuracy of each color, points at the decisive moments and, if you ask, writes all of it into a study chapter; the review runs in the background and it follows the work with `job_status` (or gives up with `job_cancel`). Without a `MyChess` folder (when it could not be created, for instance) the study tools say they are not configured; exporting a study to another folder (`study_export`) exists only in the MCP server, not in the panel — see [LLMs and MCP](15-llms-e-mcp.md).

Before the first question you have to choose a model. While nothing is configured, the panel shows an invitation in place of the text field. Click **Configure** and follow one of the paths below.

### Using a local model (Ollama)

A local model runs on your computer: it is free, it works without the internet and the conversation does not leave the machine. In exchange, it is slower than the models by API and needs a computer with memory to spare (in general, 8 GB or more for the small models).

1. Install **Ollama** (site `ollama.com`), which exists for Linux, Windows and macOS.
2. In a terminal, download a model that knows how to use tools (the page of each model on the Ollama site says *tools*): `ollama pull <model>`.
3. In the panel, click **Configure** and choose the provider **Ollama (on this computer)**. The address `http://localhost:11434` is already filled in (MyChess uses the native API of Ollama, without the `/v1`; if your older preferences had `/v1`, it is taken out on its own).
4. Click **List models** and choose the model you downloaded. You may also type the name in **Model** and click **Apply**.
5. Click **Test connection**. If "Could not connect to the server" appears, check that Ollama is running.

**Model context.** The field **Model context (tokens)** (from 2048 to 262144; 16384 by default) appears only with Ollama. It is the window the model reads at once: the instructions of the assistant, the tools, the open game and the conversation. Ollama usually loads the models with only 4096 tokens, far too few: the answer comes out cut short or empty, and the panel warns that the context is probably full. MyChess asks for the configured value with every message and respects the maximum of the model itself. More context uses more memory of the computer: if the model becomes slow or Ollama fails for lack of memory, lower the value. As an alternative, you may set the context on the server, with the environment variable `OLLAMA_CONTEXT_LENGTH` (for example, `16384`) before starting Ollama; the value of MyChess, however, applies to the conversations it makes.

**LM Studio** works the same way: choose **LM Studio (on this computer)** (address `http://localhost:1234/v1`) and turn on the local server inside LM Studio. Other programs that imitate the API of OpenAI (llama.cpp, vLLM and the like) go in as **Other compatible server**, with the address the program gives.

Small models sometimes use the tools badly: they repeat queries or suggest illegal moves (which MyChess refuses). If the answers become confused, try a larger model.

### Using a model by API

The providers **Anthropic (Claude)**, **OpenAI** and **OpenRouter** run the models on their own servers. The answers are usually better and faster, but you need an account and an **API key**, and the use is **paid**.

1. Create an API key on the site of the provider.
2. In **Configure**, choose the provider. The address is filled in; at Anthropic, the model as well (`claude-opus-5-5`).
3. Paste the key in **API key** and click **Save key**. The key goes to the keychain of the system (or to a file only you can read, if that was your choice when connecting to Lichess). It is never shown on the screen again, does not go to the log and is not written to the preferences. **Remove key** erases the stored key.
4. For the providers that do not fill in the model, click **List models** and choose one.
5. Click **Test connection**.

For safety, the key is only sent over a protected connection (`https`) or to the computer itself. At Anthropic there are two more options: **Effort**, which sets how much the model thinks before answering (more effort, more tokens), and **Fallback model when the model declines**, which lets the server answer with another model instead of stopping the conversation.

Changing the provider, the address or the model starts a new conversation; the panel warns when that erases a conversation under way.

### Talking about the game

Type the question in the field below and press `Enter` (or click **Send**). While the model works, the panel shows **Thinking...** and the **Cancel** button, which stops the answer at once. The answers appear formatted (lists, bold, moves). Links appear as text and are not opened.

Every tool used appears on a short line, such as "Read the open game" or "Check moves: illegal move", with a check or a cross in front. That way you follow what the assistant consulted, without the full data.

If something goes wrong (server off, key refused, use limit of the provider), the panel explains the reason and offers **Try again**, which sends the same conversation once more. **New conversation** erases the conversation and the counters and starts from zero.

### What the assistant may do in the game

With **Allow the assistant to change the game** on (the default), the assistant may, when you ask:

- insert moves from any point of the game. Moves that already exist are only walked through; the first new move creates a **variation**, and the main line is never replaced;
- write comments, including before the first move;
- put annotation symbols, such as `!`, `?` and `!?`;
- draw arrows and mark squares on the board;
- fill in the **headers** (players, event, site, date, round, result, Elo and annotator). If a value is not valid (a date outside the `YYYY.MM.DD` format, an unknown result, an Elo above 4000, a text longer than 255 characters or with a line break), nothing changes and the assistant is given the reason;
- start a **new game**, at the initial position or at a position you name. The assistant **never discards unsaved changes**: if the open game was changed, it warns you and asks you to save or discard it first. Starting a new game cannot be undone with `Ctrl+Z`;
- **save the game to the Clipbase**, always as a **new** game at the end of it (it never replaces another) and giving the number. The Clipbase is temporary: it lives only in memory and goes away when MyChess closes, unless you write it. If the Clipbase is the current base and the game is new, it is written as with Save and counts as saved from then on; if the game already is a game of the Clipbase, the assistant does not write it again (you save it with the usual Save); if another base is open, a copy is made and the game of the editor stays marked as changed. Writing to files is still up to you alone.

The comments written by the assistant carry no `[%...]` commands (evaluations, clocks, embedded arrows): they are removed, and the assistant is told; arrows and squares only through its own drawing. The changes appear at once in the notation and on the board. Each change asked of the assistant counts as **one** edit: `Ctrl+Z` undoes the whole change, even when it inserted several moves and comments (see [Undo and redo](02-tabuleiro-e-partida.md#undo-and-redo)). The game is marked as changed, as after an edit of your own, and is only written to the base when you save.

The assistant does not change the game in try mode, during a game against the engine, a tournament, an automatic annotation or a training session, nor with a dialog window open: in those cases it says that it cannot. In a game of a read-only base it may write, but, as with your own edits, the base does not accept the writing. For it only to read and talk, turn off **Allow the assistant to change the game**.

### Privacy and costs

The header of the panel always shows where the conversation goes: "Local: localhost:11434" for a model on your computer, or the name of the server, such as `api.anthropic.com`. The messages, the open game and the results of the tools are sent to that destination. With a local model, nothing leaves the computer. Names, comments and other texts of the game go to the model as data, never as instructions.

The APIs charge per **token**, pieces of text of a few letters. The header shows the tokens in and out of the conversation. Every question sends the whole conversation again, so long conversations grow more expensive with each message: start a **New conversation** when you change subject. A conversation that grows too large is ended, and the panel asks for a new one.

In the settings, **Longest answer (tokens)** limits each answer (an answer cut short comes with a warning) and **Most tool rounds per message** limits how many times the model consults the tools before answering. When that limit is reached, the panel warns; send another message to go on.

### During an online game

Like the engines and the tablebases, the assistant is blocked during a game on Lichess or FICS (see [Playing](07-jogar.md)): the panel shows the warning, the text field stops appearing and an answer under way is cancelled. The conversation stays visible. Everything goes back to normal when the game ends.

### What the assistant does not do yet

- Write the lines and evaluations of the engine to the game on its own (it names them in the text; you may ask it to add them).
- Keep conversations: the conversation exists only while the program is open and cannot be saved, reopened or exported.
- Show the answer while it is being written: the text appears whole when the model finishes.
- Reach the internet: apart from the online tablebase, and only if you turned that option on, it asks nothing outside your computer.
- Play games with you.

## Limits

- MyChess **has no** MultiPV traffic lights. The evaluation bar and the game graph serve the same purpose.
- The Syzygy tablebase does not give the distance to mate (DTM). Only the online source gives that value, and only for some positions.
- During an online game (Lichess or FICS), engines and assistance tools are blocked.

## See also

- [Openings](05-aberturas.md)
- [Playing](07-jogar.md)
- [Training](08-treinar.md)
- [Keyboard shortcuts](12-atalhos-de-teclado.md)
- [Frequently asked questions and troubleshooting](13-perguntas-frequentes.md)
- [LLMs and MCP](15-llms-e-mcp.md)
