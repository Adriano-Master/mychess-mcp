//! The glue of the assistant with [`AppState`] (spec M10-3 section 5.2,
//! D4942-D4949): the loop of the agent, the tools of the open game, the keys
//! and the connection test.
//!
//! `update` never touches the network, the key stores or the disk: the call to
//! the model, the domain tools and the key operations are effects. The tools
//! of the open game run here, in `update`, over the session.

use std::collections::HashMap;
use std::fmt;

use mychess_llm::{ChatResponse, StopReason, ToolCall, ToolResult, Turn};

use crate::assistant::game_tools::{self, Host};
use crate::assistant::{
    AssistantEffect, AssistantError, AssistantHandle, AssistantMessage, AssistantPrefs,
    AssistantStatus, AssistantView, AssistantWarning, ChatEntry, ChatItem, ChatJob, ChatOutcome,
    ConnectionStatus, Destination, EndpointSpec, EngineSetup, KeyState, MAX_CALLS_PER_RESPONSE,
    MAX_CONVERSATION_BYTES, MAX_USER_CHARS, ModelsPurpose, TokenTotals, ToolActivity, ToolJob,
    ToolReport, error_report, log_label, provider_options, report_of, system_prompt, tool_defs,
};
use crate::bases::BaseKind;
use crate::effect::Effect;
use crate::engines::Hotkey;
use crate::llm_tools::{
    AllowedBase, BaseFormat, EcoHandle, ErrorCode, OnlineTables, TablebaseHandle, ToolError,
    unique_base_id,
};
use crate::prefs::{LanguagePref, PrefChange, PrefsMessage};
use crate::state::AppState;
use crate::study::STUDIES_DIR;

/// The name the database tools give the Clipbase (the interface translates
/// its own label; a tool answer is not interface text).
const CLIPBASE_NAME: &str = "Clipbase";

/// What the loop is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Phase {
    #[default]
    Idle,
    WaitingModel,
    RunningTools,
}

/// The calls of one response and the reports gathered so far.
#[derive(Debug)]
struct PendingTools {
    calls: Vec<ToolCall>,
    reports: Vec<Option<ToolReport>>,
    /// The round limit was reached: no call ran, the loop stops after the
    /// results are recorded (D4947).
    over_limit: bool,
}

/// The state of the assistant.
pub(crate) struct AssistantFlow {
    open: bool,
    handle: AssistantHandle,
    generation: u64,
    phase: Phase,
    turns: Vec<Turn>,
    items: Vec<ChatEntry>,
    next_id: u64,
    bytes: usize,
    usage: TokenTotals,
    error: Option<AssistantError>,
    rounds: u32,
    pending: Option<PendingTools>,
    /// The tag the front-end announced (`SetLanguage`).
    language: Option<String>,
    /// The tag frozen for the conversation in progress.
    conv_language: Option<String>,
    keys: HashMap<crate::assistant::AssistantPreset, KeyState>,
    key_busy: bool,
    key_error: Option<AssistantError>,
    connection: ConnectionStatus,
    models: Vec<String>,
    listing: bool,
    ticket: u64,
    /// An engine tool was dispatched since the last `StopEngines` (D5042).
    engines_used: bool,
}

impl Default for AssistantFlow {
    fn default() -> AssistantFlow {
        AssistantFlow {
            open: false,
            handle: AssistantHandle::new(),
            generation: 0,
            phase: Phase::Idle,
            turns: Vec::new(),
            items: Vec::new(),
            next_id: 0,
            bytes: 0,
            usage: TokenTotals::default(),
            error: None,
            rounds: 0,
            pending: None,
            language: None,
            conv_language: None,
            keys: HashMap::new(),
            key_busy: false,
            key_error: None,
            connection: ConnectionStatus::Unknown,
            models: Vec::new(),
            listing: false,
            ticket: 0,
            engines_used: false,
        }
    }
}

impl fmt::Debug for AssistantFlow {
    /// Counts only: the conversation is private.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AssistantFlow")
            .field("open", &self.open)
            .field("phase", &self.phase)
            .field("generation", &self.generation)
            .field("turns", &self.turns.len())
            .finish_non_exhaustive()
    }
}

impl AssistantFlow {
    fn push_item(&mut self, item: ChatItem) {
        self.next_id += 1;
        self.items.push(ChatEntry {
            id: self.next_id,
            item,
        });
    }

    fn warn(&mut self, warning: AssistantWarning) {
        self.push_item(ChatItem::Warning(warning));
    }

    fn push_turn(&mut self, turn: Turn) {
        self.bytes = self.bytes.saturating_add(turn_bytes(&turn));
        self.turns.push(turn);
    }

    fn push_activity(&mut self, name: &str, report: &ToolReport) {
        self.push_item(ChatItem::Tool(ToolActivity {
            name: name.to_owned(),
            ok: !report.is_error,
            code: report.code,
            summary: report.summary.clone(),
        }));
    }

    /// Answers every call that has no report with `cancelled`/`limit`, records
    /// the results as one turn and shows the activities.
    fn record_results(&mut self, pending: PendingTools, fill: &ToolReport) {
        let mut results = Vec::with_capacity(pending.calls.len());
        for (call, report) in pending.calls.iter().zip(pending.reports) {
            let report = report.unwrap_or_else(|| fill.clone());
            self.push_activity(&call.name, &report);
            results.push(ToolResult {
                call_id: call.id.clone(),
                content: report.content,
                is_error: report.is_error,
            });
        }
        self.push_turn(Turn::ToolResults(results));
    }

    fn reset_conversation(&mut self) {
        self.generation += 1;
        self.handle.set_live(self.generation);
        self.phase = Phase::Idle;
        self.pending = None;
        self.turns.clear();
        self.items.clear();
        self.bytes = 0;
        self.usage = TokenTotals::default();
        self.error = None;
        self.rounds = 0;
        self.conv_language = None;
    }

    fn can_retry(&self) -> bool {
        self.phase == Phase::Idle
            && self.error.is_some()
            && matches!(
                self.turns.last(),
                Some(Turn::User { .. } | Turn::ToolResults(_))
            )
    }
}

fn turn_bytes(turn: &Turn) -> usize {
    match turn {
        Turn::User { text } => text.len(),
        Turn::Assistant(assistant) => assistant.native.to_string().len(),
        Turn::ToolResults(results) => results.iter().map(|r| r.content.len()).sum(),
    }
}

fn limit_report(message: &str) -> ToolReport {
    error_report(&ToolError::new(ErrorCode::LimitExceeded, message))
}

fn cancelled_report() -> ToolReport {
    error_report(&ToolError::new(
        ErrorCode::Cancelled,
        "cancelled by the user",
    ))
}

fn valid_language(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= 35
        && tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

impl AppState {
    /// Whether the assistant is open.
    pub fn assistant_open(&self) -> bool {
        self.flow.assistant.open
    }

    /// Uses another handle (tests and embedders: fake key stores, a client
    /// with short waits). Call it before the assistant is used.
    pub fn set_assistant_handle(&mut self, handle: AssistantHandle) {
        self.flow.assistant.handle = handle;
    }

    /// What the panel draws.
    pub fn assistant_view(&self) -> AssistantView<'_> {
        let f = &self.flow.assistant;
        let prefs = &*self.prefs.assistant;
        let blocked = self.assist_locked();
        let status = if blocked {
            AssistantStatus::Blocked
        } else {
            match f.phase {
                Phase::Idle => AssistantStatus::Idle,
                Phase::WaitingModel => AssistantStatus::WaitingModel,
                Phase::RunningTools => AssistantStatus::RunningTools,
            }
        };
        AssistantView {
            open: f.open,
            status,
            items: &f.items,
            error: f.error.as_ref(),
            can_retry: f.can_retry(),
            prefs,
            preset: prefs.preset,
            destination: Destination::of(&prefs.base_url),
            tokens: f.usage,
            configured: self.assistant_configured(),
            has_key_slot: prefs.preset.has_key_slot(),
            key_required: prefs.preset.requires_key(),
            key: self.assistant_key_state(),
            key_busy: f.key_busy,
            key_error: f.key_error.as_ref(),
            blocked,
            conversation_full: f.bytes > MAX_CONVERSATION_BYTES,
            conversation_empty: f.turns.is_empty(),
            models: &f.models,
            listing_models: f.listing,
            connection: &f.connection,
            engines: self
                .engines
                .engines()
                .iter()
                .map(|e| e.name.as_str())
                .collect(),
        }
    }

    fn assistant_key_state(&self) -> KeyState {
        self.flow
            .assistant
            .keys
            .get(&self.prefs.assistant.preset)
            .copied()
            .unwrap_or(KeyState::Unknown)
    }

    fn assistant_configured(&self) -> bool {
        let prefs = &*self.prefs.assistant;
        !prefs.model.trim().is_empty()
            && Destination::of(&prefs.base_url) != Destination::Unset
            && !(prefs.preset.requires_key() && self.assistant_key_state() != KeyState::Present)
    }

    fn assistant_language(&self) -> String {
        self.flow.assistant.language.clone().unwrap_or_else(|| {
            match self.prefs.general.language {
                LanguagePref::PtBr => "pt-BR",
                _ => "en-US",
            }
            .to_owned()
        })
    }

    /// Why the open game cannot be edited now, if it cannot (the tools answer
    /// `not_available` with it).
    pub(super) fn assistant_edit_block(&self) -> Option<&'static str> {
        if self.assist_locked() {
            Some("an online game is in progress")
        } else if self.play_live() {
            Some("a game against an engine is in progress")
        } else if self.tournament_live() {
            Some("a tournament between engines is running")
        } else if self.annotation_running() {
            Some("the automatic annotation is running")
        } else if self.tactics_live() {
            Some("a tactics training is running")
        } else if self.opening_live() {
            Some("the opening trainer is running")
        } else if self.calvar_live() {
            Some("a calculation exercise is running")
        } else if self.modal_open() {
            Some("a dialog is open")
        } else {
            None
        }
    }

    /// Cancels what the assistant is doing: the request is aborted and the
    /// pending tool calls are answered `cancelled` so the conversation stays
    /// valid. Used by Cancel, by closing the panel, by `Quit` and by the lock
    /// of an online game.
    pub(crate) fn assistant_cancel(&mut self) {
        let f = &mut self.flow.assistant;
        if f.phase == Phase::Idle {
            return;
        }
        f.generation += 1;
        f.handle.set_live(f.generation);
        f.phase = Phase::Idle;
        if let Some(pending) = f.pending.take() {
            f.record_results(pending, &cancelled_report());
        }
        f.warn(AssistantWarning::Cancelled);
    }

    #[allow(clippy::too_many_lines)] // one flat match over the messages reads best
    pub(crate) fn assistant_message(
        &mut self,
        message: AssistantMessage,
        effects: &mut Vec<Effect>,
    ) {
        match message {
            AssistantMessage::SetOpen(open) => {
                self.flow.assistant.open = open;
                if open {
                    self.assistant_check_key(effects);
                } else {
                    self.assistant_cancel();
                }
            }
            AssistantMessage::Send(text) => self.assistant_send(&text, effects),
            AssistantMessage::Cancel => self.assistant_cancel(),
            AssistantMessage::Retry => {
                if self.flow.assistant.can_retry() && !self.assist_locked() {
                    self.flow.assistant.error = None;
                    self.assistant_request(effects);
                }
            }
            AssistantMessage::NewConversation => self.flow.assistant.reset_conversation(),
            AssistantMessage::SetPrefs(prefs) => self.assistant_set_prefs(*prefs, effects),
            AssistantMessage::SaveKey(key) => {
                let preset = self.prefs.assistant.preset;
                let f = &mut self.flow.assistant;
                if preset.has_key_slot() && !f.key_busy && !key.is_empty() {
                    f.key_busy = true;
                    f.key_error = None;
                    effects.push(
                        AssistantEffect::SaveKey {
                            handle: f.handle.clone(),
                            preset,
                            key,
                            store: self.prefs.online.token_store,
                        }
                        .into_effect(),
                    );
                }
            }
            AssistantMessage::RemoveKey => {
                let preset = self.prefs.assistant.preset;
                let f = &mut self.flow.assistant;
                if preset.has_key_slot() && !f.key_busy {
                    f.key_busy = true;
                    f.key_error = None;
                    effects.push(
                        AssistantEffect::RemoveKey {
                            handle: f.handle.clone(),
                            preset,
                        }
                        .into_effect(),
                    );
                }
            }
            AssistantMessage::ListModels => self.assistant_models(ModelsPurpose::List, effects),
            AssistantMessage::TestConnection => {
                self.assistant_models(ModelsPurpose::Test, effects);
            }
            AssistantMessage::SetLanguage(tag) => {
                if valid_language(&tag) {
                    self.flow.assistant.language = Some(tag);
                }
            }
            AssistantMessage::Answered {
                generation,
                outcome,
            } => self.assistant_answered(generation, *outcome, effects),
            AssistantMessage::ToolsDone {
                generation,
                reports,
            } => self.assistant_tools_done(generation, reports, effects),
            AssistantMessage::EnginesStopped => {}
            AssistantMessage::KeyChecked { preset, result } => {
                let f = &mut self.flow.assistant;
                f.key_busy = false;
                match result {
                    Ok(present) => {
                        let state = if present {
                            KeyState::Present
                        } else {
                            KeyState::Absent
                        };
                        f.keys.insert(preset, state);
                    }
                    Err(error) => f.key_error = Some(error),
                }
            }
            AssistantMessage::KeySaved { preset, result } => {
                let f = &mut self.flow.assistant;
                f.key_busy = false;
                match result {
                    Ok(()) => {
                        f.keys.insert(preset, KeyState::Present);
                        f.connection = ConnectionStatus::Unknown;
                    }
                    Err(error) => f.key_error = Some(error),
                }
            }
            AssistantMessage::KeyRemoved { preset, result } => {
                let f = &mut self.flow.assistant;
                f.key_busy = false;
                // The key is not used any more even when a store failed.
                f.keys.insert(preset, KeyState::Absent);
                f.connection = ConnectionStatus::Unknown;
                if let Err(error) = result {
                    f.key_error = Some(error);
                }
            }
            AssistantMessage::ModelsListed {
                ticket,
                purpose,
                result,
            } => {
                let f = &mut self.flow.assistant;
                if ticket != f.ticket {
                    return;
                }
                match purpose {
                    ModelsPurpose::List => f.listing = false,
                    ModelsPurpose::Test => {}
                }
                match result {
                    Ok(models) => {
                        f.connection = ConnectionStatus::Ok {
                            models: models.len(),
                        };
                        f.models = models;
                    }
                    Err(error) => f.connection = ConnectionStatus::Failed(error),
                }
            }
        }
    }

    fn assistant_check_key(&mut self, effects: &mut Vec<Effect>) {
        let preset = self.prefs.assistant.preset;
        let f = &mut self.flow.assistant;
        if preset.has_key_slot() && !f.key_busy && !f.keys.contains_key(&preset) {
            f.key_busy = true;
            effects.push(
                AssistantEffect::LoadKey {
                    handle: f.handle.clone(),
                    preset,
                }
                .into_effect(),
            );
        }
    }

    fn assistant_models(&mut self, purpose: ModelsPurpose, effects: &mut Vec<Effect>) {
        let endpoint = EndpointSpec::of(&self.prefs.assistant);
        let f = &mut self.flow.assistant;
        f.ticket += 1;
        match purpose {
            ModelsPurpose::List => f.listing = true,
            ModelsPurpose::Test => f.connection = ConnectionStatus::Testing,
        }
        effects.push(
            AssistantEffect::Models {
                ticket: f.ticket,
                purpose,
                handle: f.handle.clone(),
                endpoint,
            }
            .into_effect(),
        );
    }

    fn assistant_set_prefs(&mut self, prefs: AssistantPrefs, effects: &mut Vec<Effect>) {
        let prefs = prefs.sanitized();
        if prefs == *self.prefs.assistant {
            return;
        }
        let moved = !self.prefs.assistant.same_endpoint(&prefs);
        self.prefs_message(
            PrefsMessage::Set(PrefChange::Assistant(Box::new(prefs))),
            effects,
        );
        if moved {
            let f = &mut self.flow.assistant;
            let had_conversation = !f.turns.is_empty();
            f.reset_conversation();
            f.connection = ConnectionStatus::Unknown;
            f.models.clear();
            f.listing = false;
            // An answer of the old server must not land on the new one.
            f.ticket += 1;
            f.key_error = None;
            if had_conversation {
                f.warn(AssistantWarning::ConversationRestarted);
            }
            if f.open {
                self.assistant_check_key(effects);
            }
        }
    }

    fn assistant_send(&mut self, text: &str, effects: &mut Vec<Effect>) {
        if self.assist_locked() || self.flow.assistant.phase != Phase::Idle {
            return;
        }
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        if text.chars().count() > MAX_USER_CHARS {
            self.flow.assistant.warn(AssistantWarning::TextTooLong);
            return;
        }
        if self.flow.assistant.bytes > MAX_CONVERSATION_BYTES {
            self.flow.assistant.warn(AssistantWarning::ConversationFull);
            return;
        }
        if !self.assistant_configured() {
            // D4990: an unknown key counts as missing; ask the store so the
            // next send works once the key is `Present`.
            self.assistant_check_key(effects);
            self.flow.assistant.warn(AssistantWarning::NotConfigured);
            return;
        }
        let language = self.assistant_language();
        let f = &mut self.flow.assistant;
        f.conv_language.get_or_insert(language);
        f.error = None;
        f.rounds = 0;
        f.push_item(ChatItem::User(text.to_owned()));
        f.push_turn(Turn::User {
            text: text.to_owned(),
        });
        self.assistant_request(effects);
    }

    /// Asks the model for the next message of the conversation.
    fn assistant_request(&mut self, effects: &mut Vec<Effect>) {
        let prefs = &*self.prefs.assistant;
        let f = &mut self.flow.assistant;
        f.generation += 1;
        f.handle.set_live(f.generation);
        f.phase = Phase::WaitingModel;
        let language = f.conv_language.clone().unwrap_or_default();
        effects.push(
            AssistantEffect::Chat(Box::new(ChatJob {
                generation: f.generation,
                handle: f.handle.clone(),
                endpoint: EndpointSpec::of(prefs),
                system: system_prompt(&language),
                turns: f.turns.clone(),
                tools: tool_defs().to_vec(),
                max_tokens: prefs.max_tokens,
                options: provider_options(prefs),
            }))
            .into_effect(),
        );
    }

    fn assistant_answered(
        &mut self,
        generation: u64,
        outcome: ChatOutcome,
        effects: &mut Vec<Effect>,
    ) {
        let f = &mut self.flow.assistant;
        if generation != f.generation || f.phase != Phase::WaitingModel {
            return;
        }
        match outcome {
            ChatOutcome::Cancelled => {}
            ChatOutcome::Failed(error) => {
                f.phase = Phase::Idle;
                f.error = Some(error);
            }
            ChatOutcome::Done(response) => self.assistant_response(*response, effects),
        }
    }

    fn assistant_response(&mut self, response: ChatResponse, effects: &mut Vec<Effect>) {
        let ChatResponse { turn, stop, usage } = response;
        let f = &mut self.flow.assistant;
        f.usage.input = f.usage.input.saturating_add(usage.input_tokens);
        f.usage.output = f.usage.output.saturating_add(usage.output_tokens);
        f.usage.cached = f.usage.cached.saturating_add(usage.cache_read_tokens);
        // D4985: an empty answer is not kept (it would be refused when sent
        // back); the next message of the user is an ordinary one.
        // The warning follows the stop reason first: a refusal or a cut with
        // no content is not an "empty reply".
        let cut = cut_warning(&self.prefs.assistant, usage.output_tokens);
        if turn.is_empty() {
            f.phase = Phase::Idle;
            f.warn(match stop {
                StopReason::MaxTokens => cut,
                StopReason::Refusal { category, .. } => AssistantWarning::Refused { category },
                StopReason::Other(reason) => AssistantWarning::Stopped {
                    reason: reason.chars().take(80).collect(),
                },
                _ => AssistantWarning::EmptyReply,
            });
            return;
        }
        let calls = turn.tool_calls.clone();
        if !turn.text.trim().is_empty() {
            f.push_item(ChatItem::Assistant(turn.text.clone()));
        }
        f.push_turn(Turn::Assistant(turn));
        if matches!(stop, StopReason::ToolUse) && !calls.is_empty() {
            self.assistant_begin_tools(calls, effects);
            return;
        }
        if !calls.is_empty() {
            // The answer ended some other way (cut, refused): the calls
            // cannot be trusted and are not run, but each gets a result.
            let reports = vec![None; calls.len()];
            let pending = PendingTools {
                calls,
                reports,
                over_limit: false,
            };
            f.record_results(
                pending,
                &limit_report("the answer ended before the tool call was complete; it was not run"),
            );
        }
        match stop {
            StopReason::MaxTokens => f.warn(cut),
            StopReason::Refusal { category, .. } => {
                f.warn(AssistantWarning::Refused { category });
            }
            StopReason::Other(reason) => f.warn(AssistantWarning::Stopped {
                reason: reason.chars().take(80).collect(),
            }),
            _ => {}
        }
        f.phase = Phase::Idle;
    }

    fn assistant_begin_tools(&mut self, calls: Vec<ToolCall>, effects: &mut Vec<Effect>) {
        let over_limit = self.flow.assistant.rounds >= self.prefs.assistant.max_tool_rounds;
        if !over_limit {
            self.flow.assistant.rounds += 1;
        }
        let mut reports: Vec<Option<ToolReport>> = Vec::with_capacity(calls.len());
        let mut jobs = Vec::new();
        for (index, call) in calls.iter().enumerate() {
            let report = if over_limit {
                Some(limit_report("tool round limit reached"))
            } else if index >= MAX_CALLS_PER_RESPONSE {
                Some(limit_report(
                    "too many tool calls in one response (limit 16); this one was not run",
                ))
            } else if let Some(reason) = &call.invalid_arguments {
                Some(error_report(
                    &ToolError::new(
                        ErrorCode::InvalidArguments,
                        format!("the arguments are not a JSON object: {reason}"),
                    )
                    .with_hint(
                        "Send the arguments as a JSON object that matches the input schema.",
                    ),
                ))
            } else if game_tools::is_game_tool(&call.name) {
                Some(self.assistant_game_tool(call))
            } else {
                jobs.push(ToolJob {
                    index,
                    name: call.name.clone(),
                    arguments: call.arguments.clone(),
                });
                None
            };
            reports.push(report);
        }
        let engines = self.assistant_engine_setup();
        let f = &mut self.flow.assistant;
        if jobs.iter().any(|j| {
            j.name == crate::llm_tools::engine::LIST_NAME
                || j.name == crate::llm_tools::engine::ANALYZE_NAME
        }) {
            f.engines_used = true;
        }
        f.pending = Some(PendingTools {
            calls,
            reports,
            over_limit,
        });
        if jobs.is_empty() {
            self.assistant_finish_round(effects);
        } else {
            f.phase = Phase::RunningTools;
            effects.push(
                AssistantEffect::Tools {
                    generation: f.generation,
                    jobs,
                    handle: f.handle.clone(),
                    engines: Box::new(engines),
                }
                .into_effect(),
            );
        }
    }

    /// The engines the engine tools may use (D5008): the engine list of the
    /// app; the one of the preference, else the F2 engine of the analysis
    /// (the first when none has the key).
    fn assistant_engine_setup(&self) -> EngineSetup {
        let preferred = self.prefs.assistant.engine.trim();
        let default_name = if preferred.is_empty() {
            self.engines
                .hotkey_owner(Hotkey::F2)
                .and_then(|id| self.engines.get(id))
                .map(|e| e.name.clone())
                .unwrap_or_default()
        } else {
            preferred.to_owned()
        };
        EngineSetup {
            entries: self.engines.engines().to_vec(),
            default_name,
            defaults: self.prefs.analysis.run_defaults(),
            bases: self.assistant_bases(),
            eco: self.eco_book.clone().map(EcoHandle::ready),
            // Only the sources the user turned on: the tools are assistance
            // like the panel, and ask nothing the panel would not ask.
            tables: self
                .tablebase_local()
                .filter(|local| self.prefs.tablebase.local && local.max_pieces() > 0)
                .map(|local| TablebaseHandle::ready(local.shared())),
            online_tables: self
                .prefs
                .tablebase
                .online
                .then(|| OnlineTables::new(self.tablebase_online().shared())),
            // `<MyChess>/Studies`, the same folder the MCP server uses
            // (D4705). Without a MyChess folder the study tools keep
            // answering `not_configured`.
            studies: self.start.root().map(|root| root.join(STUDIES_DIR)),
        }
    }

    /// The databases the database tools may read (D4707): the bases the user
    /// has open, the Clipbase included, each addressed by an id made from the
    /// name of its file. The path of a base never reaches the model: `root`
    /// shows the name of the file alone, never its folders.
    fn assistant_bases(&self) -> Vec<AllowedBase> {
        let mut bases: Vec<AllowedBase> = Vec::new();
        let mut taken: Vec<String> = Vec::new();
        for (_, slot) in self.bases.iter() {
            let (format, fallback) = match slot.kind {
                BaseKind::Si4 => (BaseFormat::Si4, "base"),
                BaseKind::Pgn => (BaseFormat::Pgn, "base"),
                BaseKind::Clipbase => (BaseFormat::Clipbase, "clipbase"),
            };
            let file = slot
                .path
                .as_deref()
                .and_then(|path| path.file_name())
                .map(|name| name.to_string_lossy().into_owned());
            let stem = slot
                .path
                .as_deref()
                .and_then(|path| path.file_stem())
                .map(|stem| stem.to_string_lossy().into_owned());
            let base_id = unique_base_id(stem.as_deref().unwrap_or(fallback), &taken);
            taken.push(base_id.clone());
            let name = match slot.kind {
                BaseKind::Clipbase => CLIPBASE_NAME.to_owned(),
                _ => stem.unwrap_or_else(|| base_id.clone()),
            };
            let display = file.unwrap_or_else(|| base_id.clone());
            bases.push(AllowedBase::new(
                base_id,
                name,
                format,
                display,
                slot.source.clone(),
            ));
        }
        bases
    }

    /// Ends the engines of the assistant (pool): on quit and when an online
    /// game starts (D5008).
    ///
    /// Only when an engine tool ran in the session (D5042); the pool kills
    /// its processes on drop anyway.
    pub(crate) fn assistant_close_engines(&mut self, effects: &mut Vec<Effect>) {
        if !std::mem::take(&mut self.flow.assistant.engines_used) {
            return;
        }
        effects.push(
            AssistantEffect::StopEngines {
                handle: self.flow.assistant.handle.clone(),
            }
            .into_effect(),
        );
    }

    /// Runs a tool of the open game in `update`, with the same log line as
    /// the tools of the batch (D5048). Without `ms`: these run in `update`,
    /// which never reads the clock (the rule the `rule65` test enforces),
    /// and they are a few microseconds of work on the game in memory.
    fn assistant_game_tool(&mut self, call: &ToolCall) -> ToolReport {
        let report = self.assistant_game_tool_now(call);
        tracing::info!(tool = %call.name, result = %log_label(&report), "tool call");
        report
    }

    fn assistant_game_tool_now(&mut self, call: &ToolCall) -> ToolReport {
        match call.name.as_str() {
            game_tools::NEW_NAME => return self.assistant_game_new(call),
            game_tools::SAVE_CLIPBASE_NAME => return self.assistant_game_save_clipbase(call),
            _ => {}
        }
        let blocked = self.assistant_edit_block();
        let allow_edits = self.prefs.assistant.allow_game_edits;
        let mut host = Host {
            session: &mut self.session,
            allow_edits,
            blocked,
        };
        match game_tools::run(&call.name, &call.arguments, &mut host) {
            Some(Ok(output)) => {
                if call.name == game_tools::SET_HEADERS_NAME {
                    // The names of the headers feed the autocompletion, as
                    // in the game information dialog.
                    self.names.observe_tags(self.session.game().tags());
                }
                report_of(Ok(output))
            }
            Some(Err(error)) => error_report(&error),
            None => error_report(&ToolError::new(ErrorCode::InvalidArguments, "unknown tool")),
        }
    }

    fn assistant_tools_done(
        &mut self,
        generation: u64,
        reports: Vec<(usize, ToolReport)>,
        effects: &mut Vec<Effect>,
    ) {
        let f = &mut self.flow.assistant;
        if generation != f.generation || f.phase != Phase::RunningTools {
            return;
        }
        let Some(pending) = f.pending.as_mut() else {
            return;
        };
        for (index, report) in reports {
            if let Some(slot) = pending.reports.get_mut(index) {
                *slot = Some(report);
            }
        }
        if pending.reports.iter().all(Option::is_some) {
            self.assistant_finish_round(effects);
        }
    }

    /// Every call of the response has its report: records them as one turn
    /// (in the order of the calls) and asks the model again, unless a limit
    /// stops the loop.
    fn assistant_finish_round(&mut self, effects: &mut Vec<Effect>) {
        let f = &mut self.flow.assistant;
        let Some(pending) = f.pending.take() else {
            return;
        };
        let over_limit = pending.over_limit;
        // Reports are all there; the filler is never used.
        f.record_results(pending, &cancelled_report());
        if over_limit {
            f.phase = Phase::Idle;
            f.warn(AssistantWarning::RoundLimit);
        } else if f.bytes > MAX_CONVERSATION_BYTES {
            f.phase = Phase::Idle;
            f.warn(AssistantWarning::ConversationFull);
        } else {
            self.assistant_request(effects);
        }
    }
}

/// The remark for an answer cut by the model's limit. A local server that
/// stopped far below the output limit (less than half) most likely ran out of
/// context window, not of output tokens (D5064).
fn cut_warning(prefs: &AssistantPrefs, output_tokens: u64) -> AssistantWarning {
    let local = matches!(Destination::of(&prefs.base_url), Destination::Local(_));
    if local && output_tokens > 0 && output_tokens < u64::from(prefs.max_tokens) / 2 {
        AssistantWarning::ContextFull
    } else {
        AssistantWarning::Truncated
    }
}

#[cfg(test)]
mod tests {
    use mychess_llm::{AssistantTurn, Usage};
    use serde_json::Value;

    use super::*;

    #[test]
    fn token_counters_saturate_instead_of_overflowing() {
        let mut app = AppState::default();
        let mut effects = Vec::new();
        for _ in 0..2 {
            let response = ChatResponse {
                turn: AssistantTurn {
                    text: String::new(),
                    tool_calls: Vec::new(),
                    native: Value::Null,
                },
                stop: StopReason::EndTurn,
                usage: Usage {
                    input_tokens: u64::MAX,
                    output_tokens: u64::MAX,
                    cache_read_tokens: u64::MAX,
                },
            };
            app.assistant_response(response, &mut effects);
        }
        let usage = app.flow.assistant.usage;
        assert_eq!(usage.input, u64::MAX);
        assert_eq!(usage.output, u64::MAX);
        assert_eq!(usage.cached, u64::MAX);
    }

    #[test]
    fn an_online_game_and_quit_end_the_engines_of_the_assistant() {
        let mut app = AppState::default();
        let mut effects = Vec::new();
        let stops = |effects: &[Effect]| {
            effects
                .iter()
                .any(|e| matches!(e, Effect::Assistant(AssistantEffect::StopEngines { .. })))
        };
        app.online_close_assist(&mut effects);
        assert!(!stops(&effects), "no engine call, no StopEngines");
        app.flow.assistant.engines_used = true;
        app.online_close_assist(&mut effects);
        assert!(stops(&effects));
        assert!(!app.flow.assistant.engines_used);
        effects.clear();
        app.online_close_assist(&mut effects);
        assert!(!stops(&effects));
    }

    #[test]
    fn quit_stops_the_engines_only_after_an_engine_call() {
        let stops = |effects: &[Effect]| {
            effects
                .iter()
                .any(|e| matches!(e, Effect::Assistant(AssistantEffect::StopEngines { .. })))
        };
        let mut app = AppState::default();
        assert!(!stops(&crate::update(&mut app, crate::Message::Quit)));
        let mut app = AppState::default();
        app.flow.assistant.engines_used = true;
        assert!(stops(&crate::update(&mut app, crate::Message::Quit)));
    }
}
