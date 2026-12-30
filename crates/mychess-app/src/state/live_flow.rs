//! The window calls of the live mode (spec M10-2 section 6.2, slice c).
//!
//! A call arrives as [`LiveMessage::Call`] and leaves as
//! [`LiveEffect::Answer`]: `update` answers it and never waits for the client
//! (D5102). Three of the five tools answer at once, because everything they
//! need is in the state; `study_open` reads a file, so it answers after
//! [`LiveEffect::OpenStudy`]; and `game_open` asks the bases flow for the
//! game and is settled by [`AppState::live_settle`] when the editor holds it
//! (D5178).
//!
//! The online lock is checked here and not by
//! [`family_of`](crate::online::family_of): a call the generic guard dropped
//! would leave the client waiting for the deadline instead of hearing
//! `online_lock` (D5176).

use mychess_core::Position;
use serde::Serialize;
use serde_json::Value;

use crate::bases::SlotId;
use crate::effect::Effect;
use crate::flow::AppNotice;
use crate::flow::Replacement;
use crate::live::{
    LiveEffect, LiveHub, LiveMessage, LiveNotice, LiveRequestId, LiveStatus, LoadedChapter, Wait,
};
use crate::llm_tools::window::{
    BoardShowParams, BoardShown, BoardState, GameHeaders, GameOpenParams, GameOpened, OpenBase,
    OpenStudy, PaneShowParams, PaneShown, StudyOpenParams, StudyOpened, WindowState,
    WindowStateParams,
};
use crate::llm_tools::window::{MAX_HEADER_CHARS, MAX_NAME_CHARS};
use crate::llm_tools::{ErrorCode, ToolError, ToolOutput, WindowAnswer, clip_summary, window};
use crate::prefs::{LayoutNode, PaneKind};
use crate::session::{GameMessage, Nav};
use crate::study::STUDIES_DIR;

use super::AppState;

/// Builds the answer of a window tool from its result.
fn output<T: Serialize>(result: &T, summary: String) -> WindowAnswer {
    let structured = serde_json::to_value(result)
        .map_err(|_| ToolError::new(ErrorCode::Io, "cannot report the state of the window"))?;
    Ok(ToolOutput {
        summary: clip_summary(summary),
        structured,
    })
}

fn unavailable(message: impl Into<String>, hint: &str) -> ToolError {
    ToolError::new(ErrorCode::WindowUnavailable, message).with_hint(hint.to_owned())
}

/// The refusal every `window` tool gets during an online game (D5122).
fn online_lock() -> ToolError {
    ToolError::new(
        ErrorCode::OnlineLock,
        "MyChess is playing an online game: the window tools are locked.",
    )
    .with_hint("Wait for the game to end; nothing of the window may be read or changed until then.")
}

/// The refusal of a tool that would replace the game of a window whose game
/// has changes the user has not saved.
fn unsaved_changes() -> ToolError {
    unavailable(
        "The game open in the window has changes that are not saved.",
        "Ask the user to save or discard them before opening another game.",
    )
}

fn clip(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

impl AppState {
    /// Handles one event of the live mode.
    pub(super) fn live_message(&mut self, message: LiveMessage, effects: &mut Vec<Effect>) {
        match message {
            LiveMessage::Call { hub, id, call } => {
                let locked = self.assist_locked();
                let answer = if locked {
                    self.notice = Some(AppNotice::Live(LiveNotice::OnlineLock));
                    Some(Err(online_lock()))
                } else {
                    self.live_run(&hub, id, &call.tool, &call.arguments, effects)
                };
                if let Some(answer) = &answer {
                    self.live_record(&call, answer.as_ref().err());
                }
                if let Some(answer) = answer {
                    effects.push(Effect::Live(LiveEffect::Answer { hub, id, answer }));
                }
            }
            LiveMessage::StudyLoaded {
                hub,
                id,
                target,
                loaded,
            } => {
                let answer = self.live_install_chapter(*loaded, effects);
                self.live_record_tool(window::STUDY_OPEN_NAME, &target, answer.as_ref().err());
                effects.push(Effect::Live(LiveEffect::Answer { hub, id, answer }));
            }
            LiveMessage::Ack => {}
            LiveMessage::StudyWritten { study_id } => {
                self.live_study_written(&study_id, effects);
            }
            LiveMessage::StudyReloaded { loaded } => {
                self.live_reload_chapter(*loaded, effects);
            }
            LiveMessage::SetDialogOpen(open) => self.live.set_dialog_open(open),
            LiveMessage::Enable => self.live_enable(effects),
            LiveMessage::Disable => self.live_disable(effects),
            LiveMessage::Started { url, port } => {
                self.live.set_status(LiveStatus::On { url, port });
                self.notice = Some(AppNotice::Live(LiveNotice::Started));
            }
            LiveMessage::StartFailed(reason) => {
                self.live.set_status(LiveStatus::Failed(reason));
                self.notice = Some(AppNotice::Live(LiveNotice::StartFailed));
            }
            LiveMessage::Stopped => {
                self.live.set_status(LiveStatus::Off);
                self.live.clear_session();
                if self.live.quit_waiting() {
                    // The quit was waiting for the socket: carry on with it
                    // instead of remarking on a window that is closing.
                    self.live.set_quit_waiting(false);
                    self.finish_quit(effects);
                } else {
                    self.notice = Some(AppNotice::Live(LiveNotice::Stopped));
                }
            }
        }
    }

    /// Turns the mode on: the front-end opens the socket (D5180).
    fn live_enable(&mut self, effects: &mut Vec<Effect>) {
        if self.live.status().is_on() || self.live.status().is_busy() {
            return;
        }
        let prefs = self.prefs.live.clone().sanitized();
        self.live.set_status(LiveStatus::Starting);
        self.live.clear_session();
        // The switch also writes the preference, so the file records what the
        // user last chose; MyChess still never opens the port by itself at
        // start (D5109, D5182).
        if !self.prefs.live.enabled {
            self.prefs.live.enabled = true;
            self.prefs_dirty = true;
        }
        effects.push(Effect::StartLiveServer {
            port: prefs.port,
            allowed_origins: prefs.allowed_origins,
        });
    }

    /// Turns the mode off: the front-end closes the socket, answers
    /// `cancelled` to what is pending and deletes the presentation file.
    pub(crate) fn live_disable(&mut self, effects: &mut Vec<Effect>) {
        if !self.live.status().is_on() {
            // Nothing is listening: a failed attempt only clears its
            // message, and a start in flight is left alone (the switch of
            // the window is disabled while it is busy).
            if !self.live.status().is_busy() {
                self.live.set_status(LiveStatus::Off);
            }
            return;
        }
        self.live.set_status(LiveStatus::Stopping);
        if self.prefs.live.enabled {
            self.prefs.live.enabled = false;
            self.prefs_dirty = true;
        }
        effects.push(Effect::StopLiveServer);
    }

    /// Writes the line of a finished window call in the session log, and
    /// lights the notice when the call changed the window (D5123).
    fn live_record(&mut self, call: &crate::live::WindowCall, error: Option<&ToolError>) {
        let tool = window::NAMES
            .iter()
            .find(|name| **name == call.tool)
            .copied()
            .unwrap_or("unknown");
        self.live_record_tool(tool, &live_call_target(call), error);
    }

    fn live_record_tool(&mut self, tool: &'static str, target: &str, error: Option<&ToolError>) {
        let entry = crate::live::LiveLogEntry {
            at: crate::study::now_rfc3339(),
            tool,
            target: crate::live::log_target(target),
            refused: error.map(|error| error.code().as_str()),
        };
        if entry.is_change() {
            self.notice = Some(AppNotice::Live(LiveNotice::WindowChanged));
        }
        self.live.record(entry);
    }

    /// Runs one window call. `None` means the answer comes later: the call is
    /// parked, or an effect was pushed that answers it.
    fn live_run(
        &mut self,
        hub: &LiveHub,
        id: LiveRequestId,
        tool: &str,
        arguments: &Value,
        effects: &mut Vec<Effect>,
    ) -> Option<WindowAnswer> {
        let answer = match tool {
            window::STATE_NAME => crate::llm_tools::parse_arguments::<WindowStateParams>(arguments)
                .and_then(|_| self.live_window_state()),
            window::BOARD_SHOW_NAME => {
                crate::llm_tools::parse_arguments::<BoardShowParams>(arguments)
                    .and_then(|params| self.live_board_show(&params, effects))
            }
            window::PANE_SHOW_NAME => {
                crate::llm_tools::parse_arguments::<PaneShowParams>(arguments)
                    .and_then(|params| self.live_pane_show(&params, effects))
            }
            window::STUDY_OPEN_NAME => {
                match crate::llm_tools::parse_arguments::<StudyOpenParams>(arguments) {
                    Ok(params) => return self.live_study_open(hub, id, &params, effects),
                    Err(error) => Err(error),
                }
            }
            window::GAME_OPEN_NAME => {
                match crate::llm_tools::parse_arguments::<GameOpenParams>(arguments) {
                    Ok(params) => return self.live_game_open(hub, id, &params, effects),
                    Err(error) => Err(error),
                }
            }
            other => Err(ToolError::new(
                ErrorCode::InvalidArguments,
                format!("`{}` is not a tool of the window.", clip(other, 64)),
            )
            .with_hint(format!(
                "The window tools are: {}.",
                window::NAMES.join(", ")
            ))),
        };
        Some(answer)
    }

    // -----------------------------------------------------------------
    // window_state
    // -----------------------------------------------------------------

    /// The headers of the game the window holds.
    fn live_headers(&self) -> GameHeaders {
        let pairs = self.session.game().tags().pgn_pairs();
        let value = |key: &str| {
            pairs.iter().find(|(name, _)| name == key).map_or_else(
                || "?".to_owned(),
                |(_, value)| clip(value, MAX_HEADER_CHARS),
            )
        };
        GameHeaders {
            white: value("White"),
            black: value("Black"),
            event: value("Event"),
            site: value("Site"),
            date: value("Date"),
            round: value("Round"),
            result: value("Result"),
        }
    }

    /// What the board of the window shows.
    fn live_board_state(&self) -> Result<BoardState, ToolError> {
        let game = self.session.game();
        let nodes = game
            .path_to(self.session.cursor())
            .map_err(|e| crate::assistant::game_tools::game_error(&e))?;
        let path = crate::assistant::game_tools::san_path(game, &nodes)?;
        let position = self.session.position();
        let start = game.start_position();
        Ok(BoardState {
            fen: position.fen(),
            path,
            side_to_move: crate::assistant::game_tools::side_name(position).to_owned(),
            mainline_plies: u32::try_from(game.mainline().count()).unwrap_or(u32::MAX),
            start_fen: (start != &Position::new()).then(|| start.fen()),
            unsaved_changes: self.session.is_dirty(),
        })
    }

    /// The databases the window has open.
    fn live_bases(&self) -> Vec<OpenBase> {
        let current = self.bases.current();
        self.bases
            .iter()
            .map(|(id, slot)| OpenBase {
                slot: u32::try_from(id.number()).unwrap_or(0),
                name: live_base_name(id, slot),
                games: slot.total(),
                current_game: slot.current_game,
                active: id == current,
            })
            .collect()
    }

    /// The panes the window shows, by the names `pane_show` takes.
    ///
    /// They come from the saved layout, which the front-end keeps in step
    /// with what it draws: every change of the panes goes back into the
    /// preferences (D5177).
    fn live_panes(&self) -> Vec<String> {
        let layout = self
            .prefs
            .layout
            .clone()
            .unwrap_or_else(LayoutNode::default_layout);
        layout
            .panes()
            .into_iter()
            .map(|pane| pane.name().to_owned())
            .collect()
    }

    fn live_window_state(&self) -> WindowAnswer {
        let state = WindowState {
            headers: self.live_headers(),
            board: self.live_board_state()?,
            study: self.live.study(self.session.generation()).cloned(),
            bases: self.live_bases(),
            panes: self.live_panes(),
            // Always false in an answer, because a locked window refuses this
            // tool before it runs; the `live://state` resource of slice e
            // reports the lock itself.
            online_game: self.assist_locked(),
        };
        let summary = state.summary();
        output(&state, summary)
    }

    // -----------------------------------------------------------------
    // board_show
    // -----------------------------------------------------------------

    fn live_board_show(
        &mut self,
        params: &BoardShowParams,
        effects: &mut Vec<Effect>,
    ) -> WindowAnswer {
        let moves = match (&params.moves, &params.node) {
            (Some(_), Some(_)) => {
                return Err(ToolError::new(
                    ErrorCode::InvalidArguments,
                    "A position comes from one source only: `moves` or `node`.",
                )
                .with_hint("Give the moves of the game of the window, or a node of its study."));
            }
            (Some(moves), None) => moves.clone(),
            (None, Some(node)) => {
                let open = self
                    .live
                    .study(self.session.generation())
                    .ok_or_else(|| {
                        unavailable(
                            "The window has no study chapter open.",
                            "Call study_open first, then board_show with a node of that chapter.",
                        )
                    })?
                    .clone();
                if open.study_id != node.study_id || open.chapter != node.chapter {
                    return Err(unavailable(
                        format!(
                            "The window has chapter {} of study {} open, not the node asked for.",
                            open.chapter, open.study_id
                        ),
                        "Call study_open for that chapter first.",
                    ));
                }
                node.path.clone()
            }
            (None, None) => Vec::new(),
        };
        let node = crate::assistant::game_tools::resolve_path(self.session.game(), &moves)?;
        effects.extend(
            self.session
                .update(GameMessage::Navigate(Nav::GoToNode(node))),
        );
        let board = self.live_board_state()?;
        let shown = BoardShown {
            fen: board.fen,
            path: board.path,
            side_to_move: board.side_to_move,
        };
        let summary = shown.summary();
        output(&shown, summary)
    }

    // -----------------------------------------------------------------
    // pane_show
    // -----------------------------------------------------------------

    fn live_pane_show(
        &mut self,
        params: &PaneShowParams,
        effects: &mut Vec<Effect>,
    ) -> WindowAnswer {
        let Some(pane) = PaneKind::from_name(params.pane.trim()) else {
            let names: Vec<&str> = PaneKind::ALL.iter().map(|pane| pane.name()).collect();
            return Err(unavailable(
                format!(
                    "The window has no pane called `{}`.",
                    clip(&params.pane, 64)
                ),
                &format!("The panes are: {}.", names.join(", ")),
            ));
        };
        let was_visible = self.live_panes().iter().any(|name| name == pane.name());
        if !was_visible {
            effects.push(Effect::ShowPane(pane));
        }
        let shown = PaneShown {
            pane: pane.name().to_owned(),
            was_visible,
        };
        let summary = shown.summary();
        output(&shown, summary)
    }

    // -----------------------------------------------------------------
    // study_open
    // -----------------------------------------------------------------

    fn live_study_open(
        &mut self,
        hub: &LiveHub,
        id: LiveRequestId,
        params: &StudyOpenParams,
        effects: &mut Vec<Effect>,
    ) -> Option<WindowAnswer> {
        let chapter = params.chapter.unwrap_or(1);
        if chapter == 0 {
            return Some(Err(ToolError::new(
                ErrorCode::UnknownChapter,
                "Chapters are numbered from 1.",
            )));
        }
        if let Err(error) = self.live_can_replace_game() {
            return Some(Err(error));
        }
        let Some(studies) = self.start.root().map(|root| root.join(STUDIES_DIR)) else {
            return Some(Err(unavailable(
                "MyChess has no studies folder in this run.",
                "Ask the user to restart MyChess so it finds its folder.",
            )));
        };
        effects.push(Effect::Live(LiveEffect::OpenStudy {
            hub: hub.clone(),
            id,
            studies,
            study_id: params.study_id.clone(),
            chapter,
        }));
        None
    }

    /// A tool of this session wrote `study_id`: when the window holds one of
    /// its chapters, the file is read again (spec M10-2, D5114).
    ///
    /// Nothing is refused here and nothing answers: the call that wrote the
    /// study is already over. A window whose game the user has changed keeps
    /// what the user has.
    fn live_study_written(&mut self, study_id: &str, effects: &mut Vec<Effect>) {
        let Some(open) = self.live.study(self.session.generation()) else {
            return;
        };
        if open.study_id != study_id {
            return;
        }
        let chapter = open.chapter;
        if self.live_can_replace_game().is_err() {
            return;
        }
        let Some(studies) = self.start.root().map(|root| root.join(STUDIES_DIR)) else {
            return;
        };
        effects.push(Effect::Live(LiveEffect::ReloadStudy {
            studies,
            study_id: study_id.to_owned(),
            chapter,
        }));
    }

    /// Installs the chapter that was read again, keeping the position of the
    /// user: the same node when its moves still exist, and the deepest one
    /// that does when they do not (D5114).
    fn live_reload_chapter(
        &mut self,
        loaded: Result<LoadedChapter, ToolError>,
        effects: &mut Vec<Effect>,
    ) {
        let Ok(loaded) = loaded else {
            // The study could not be read again: the window keeps what it
            // has, and the next write tries again.
            return;
        };
        // The window may have moved on while the file was being read.
        let Some(open) = self.live.study(self.session.generation()) else {
            return;
        };
        if open.study_id != loaded.study_id || open.chapter != loaded.chapter {
            return;
        }
        if self.live_can_replace_game().is_err() {
            return;
        }
        let path = self
            .live_board_state()
            .map(|board| board.path)
            .unwrap_or_default();
        let study = OpenStudy {
            study_id: loaded.study_id.clone(),
            chapter: loaded.chapter,
            chapter_name: clip(&loaded.chapter_name, MAX_NAME_CHARS),
        };
        self.begin_replace(
            Replacement::Loaded {
                game: loaded.game,
                origin: crate::files::GameOrigin::New,
                dirty: false,
                collection: None,
            },
            effects,
        );
        self.live.set_study(study, self.session.generation());
        let node = deepest_node(self.session.game(), &path);
        effects.extend(
            self.session
                .update(GameMessage::Navigate(Nav::GoToNode(node))),
        );
        // The log line comes first, because recording a change of the window
        // lights a notice of its own and this one says more.
        self.live_record_tool(window::STUDY_OPEN_NAME, &loaded.study_id, None);
        self.notice = Some(AppNotice::Live(LiveNotice::StudyReloaded));
    }

    /// Installs the chapter `study_open` read, and answers the call.
    fn live_install_chapter(
        &mut self,
        loaded: Result<LoadedChapter, ToolError>,
        effects: &mut Vec<Effect>,
    ) -> WindowAnswer {
        let loaded = loaded?;
        // The game may have changed while the file was being read.
        self.live_can_replace_game()?;
        let plies = u32::try_from(loaded.game.mainline().count()).unwrap_or(u32::MAX);
        self.begin_replace(
            Replacement::Loaded {
                game: loaded.game,
                origin: crate::files::GameOrigin::New,
                dirty: false,
                collection: None,
            },
            effects,
        );
        let opened = StudyOpened {
            study_id: loaded.study_id.clone(),
            chapter: loaded.chapter,
            chapter_name: clip(&loaded.chapter_name, MAX_NAME_CHARS),
            mainline_plies: plies,
        };
        self.live.set_study(
            OpenStudy {
                study_id: opened.study_id.clone(),
                chapter: opened.chapter,
                chapter_name: opened.chapter_name.clone(),
            },
            self.session.generation(),
        );
        let summary = opened.summary();
        output(&opened, summary)
    }

    // -----------------------------------------------------------------
    // game_open
    // -----------------------------------------------------------------

    fn live_game_open(
        &mut self,
        hub: &LiveHub,
        id: LiveRequestId,
        params: &GameOpenParams,
        effects: &mut Vec<Effect>,
    ) -> Option<WindowAnswer> {
        let Some(slot) = usize::try_from(params.base)
            .ok()
            .and_then(SlotId::from_number)
        else {
            return Some(Err(unavailable(
                format!("The window has no database slot {}.", params.base),
                "The slots are 1 to 9; window_state lists the ones that are open.",
            )));
        };
        let Some(open) = self.bases.slot(slot) else {
            return Some(Err(unavailable(
                format!("The window has no database open in slot {}.", params.base),
                "Call window_state to see which databases are open.",
            )));
        };
        let total = open.total();
        if params.number < 1 || params.number > total {
            return Some(Err(unavailable(
                format!(
                    "Database {} has {total} game(s), so there is no game {}.",
                    params.base, params.number
                ),
                "Call window_state for the number of games, or db_search_header to find one.",
            )));
        }
        if let Err(error) = self.live_can_replace_game() {
            return Some(Err(error));
        }
        let before = self.flow.base_game.as_ref().map(|game| game.request);
        self.select_slot(slot);
        self.request_base_game(slot, params.number, None, effects);
        let Some(request) = self
            .flow
            .base_game
            .as_ref()
            .map(|game| game.request)
            .filter(|request| Some(*request) != before)
        else {
            // The read never started: the list is busy with a job of the
            // same database, which the notice already says.
            return Some(Err(unavailable(
                "The window is busy with that database.",
                "Try again in a moment.",
            )));
        };
        self.live.park(
            hub.clone(),
            id,
            Wait::BaseGame {
                request,
                slot,
                number: params.number,
            },
        );
        None
    }

    /// Answers the window calls whose work has finished. Runs after every
    /// message, so no parked call outlives the thing it waits for.
    pub(super) fn live_settle(&mut self, effects: &mut Vec<Effect>) {
        if self.live.parked() == 0 {
            return;
        }
        let in_flight = self.flow.base_game.as_ref().map(|game| game.request);
        let settled = self.live.take_settled(|wait| match wait {
            Wait::BaseGame { request, .. } => Some(*request) != in_flight,
        });
        for call in settled {
            let answer = match call.wait {
                Wait::BaseGame { slot, number, .. } => self.live_game_opened(slot, number),
            };
            effects.push(Effect::Live(LiveEffect::Answer {
                hub: call.hub,
                id: call.id,
                answer,
            }));
        }
    }

    /// The answer of a `game_open` whose read has finished: the editor holds
    /// the game, or it does not and the window says why.
    fn live_game_opened(&self, slot: SlotId, number: u32) -> WindowAnswer {
        let holds = self
            .bases
            .slot(slot)
            .is_some_and(|open| open.current_game == Some(number));
        if !holds {
            return Err(unavailable(
                format!("The window did not open game {number}."),
                "Call window_state to see what it holds; the game may be unreadable.",
            ));
        }
        let opened = GameOpened {
            base: u32::try_from(slot.number()).unwrap_or(0),
            number,
            headers: self.live_headers(),
            mainline_plies: u32::try_from(self.session.game().mainline().count())
                .unwrap_or(u32::MAX),
        };
        let summary = opened.summary();
        output(&opened, summary)
    }

    /// Whether a tool may replace the game of the window.
    fn live_can_replace_game(&self) -> Result<(), ToolError> {
        if self.session.is_dirty() {
            return Err(unsaved_changes());
        }
        if self.discard_prompt.is_some() {
            return Err(unavailable(
                "The window is asking the user about unsaved changes.",
                "Wait for the user to answer, then try again.",
            ));
        }
        Ok(())
    }
}

/// What a call acted on, for the session log: a few words taken from the
/// arguments, never the whole call.
/// The node `path` names, or the deepest one of its moves that the game
/// still has: a chapter the model edited may have lost the line the user was
/// looking at (D5114).
fn deepest_node(game: &mychess_core::Game, path: &[String]) -> mychess_core::NodeId {
    let mut node = game.root();
    for token in path {
        let Ok(position) = game.position_at(node) else {
            break;
        };
        let Ok(mv) = crate::assistant::game_tools::read_move(position, token) else {
            break;
        };
        match game.find_child(node, mv) {
            Ok(Some(child)) => node = child,
            _ => break,
        }
    }
    node
}

fn live_call_target(call: &crate::live::WindowCall) -> String {
    let field = |name: &str| {
        call.arguments
            .get(name)
            .and_then(|value| match value {
                Value::String(text) => Some(text.clone()),
                Value::Number(number) => Some(number.to_string()),
                _ => None,
            })
            .unwrap_or_default()
    };
    match call.tool.as_str() {
        name if name == window::PANE_SHOW_NAME => field("pane"),
        name if name == window::STUDY_OPEN_NAME => {
            let chapter = call
                .arguments
                .get("chapter")
                .map_or(1, |value| value.as_u64().unwrap_or(1));
            format!("{} chapter {chapter}", field("study_id"))
        }
        name if name == window::GAME_OPEN_NAME => {
            format!("database {} game {}", field("base"), field("number"))
        }
        _ => String::new(),
    }
}

/// The name of a slot as the window tools report it: the file name, never a
/// path (D4707).
fn live_base_name(id: SlotId, slot: &crate::bases::BaseSlot) -> String {
    if id.is_clipbase() {
        return "Clipbase".to_owned();
    }
    slot.path
        .as_ref()
        .and_then(|path| path.file_name())
        .map_or_else(
            || format!("Database {}", id.number()),
            |name| clip(&name.to_string_lossy(), MAX_NAME_CHARS),
        )
}
