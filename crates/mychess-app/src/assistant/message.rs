//! Messages and effects of the assistant (spec M10-3, section 5.2).
//!
//! The messages the front-end sends are the first group of
//! [`AssistantMessage`]; the second group ("answers") is produced by
//! [`perform`] and must not be sent by the front-end.

use std::fmt;
use std::path::PathBuf;

use mychess_llm::{ChatRequest, ChatResponse, OpenAiTokenField, ProviderOptions, ToolDef, Turn};
use serde_json::Value;

use super::error::AssistantError;
use super::handle::{AssistantHandle, AssistantKey};
use super::prefs::{AssistantPrefs, AssistantPreset};
use crate::effect::Effect;
use crate::engines::{EngineEntry, RunDefaults};
use crate::llm_tools::{
    self, AllowedBase, AllowedEngine, CallError, EcoHandle, EngineLimits, ErrorCode, OnlineTables,
    TablebaseHandle, ToolContext, ToolError,
};
use crate::message::Message;
use crate::online::TokenStorePref;
use crate::study::StudyStore;

/// What the assistant did with a tool call, ready for the model and for the
/// panel.
#[derive(Clone, PartialEq)]
pub struct ToolReport {
    /// The text given to the model (JSON), at most 16 KiB.
    pub content: String,
    /// Whether the call failed.
    pub is_error: bool,
    /// The error code, when it failed.
    pub code: Option<ErrorCode>,
    /// A short line for the panel.
    pub summary: String,
}

// `Debug` shows sizes and codes only: the content is a tool result and may
// carry text of games (untrusted, private).
impl fmt::Debug for ToolReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToolReport")
            .field("is_error", &self.is_error)
            .field("code", &self.code)
            .field("content_len", &self.content.len())
            .finish_non_exhaustive()
    }
}

/// An event of the assistant. `Debug` never prints the text the user typed
/// (`Send` shows only its length); keys are hidden by their own `Debug`.
#[derive(Clone, PartialEq)]
#[non_exhaustive]
pub enum AssistantMessage {
    // ---- sent by the front-end -------------------------------------------
    /// Opens (`true`) or closes (`false`) the assistant. Opening checks
    /// whether a key is kept for the chosen preset. Closing cancels what is
    /// running (D4951).
    SetOpen(bool),
    /// Sends the text of the user (1 to 8000 characters, not only blanks).
    /// Ignored while a reply is on its way, when the conversation is full or
    /// when nothing is configured (the view says which).
    Send(String),
    /// Cancels the reply or the tools in progress: the request is aborted and
    /// pending calls are answered `cancelled`.
    Cancel,
    /// After an error: sends the same conversation again.
    Retry,
    /// Drops the conversation and the counters; cancels what is running.
    NewConversation,
    /// The new preferences of the assistant (sanitized). Changing the preset,
    /// the address or the model starts a new conversation (D4903): a warning
    /// item is shown when the old one was not empty. Build the value with
    /// [`AssistantPrefs::with_preset`] when the user picks another preset.
    SetPrefs(Box<AssistantPrefs>),
    /// Keeps the key of the chosen preset (keychain or file, as the Lichess
    /// token). The secret never appears in `Debug`.
    SaveKey(AssistantKey),
    /// Removes the key of the chosen preset.
    RemoveKey,
    /// Lists the models of the server (the result is in the view).
    ListModels,
    /// Tests the connection with the same request (the result is in the view).
    TestConnection,
    /// The interface language as a tag (`en-US`, `pt-BR`), for the line at the
    /// end of the system prompt. Frozen at the first message of a
    /// conversation. The default comes from the preferences.
    SetLanguage(String),

    // ---- answers of the effects (internal) -------------------------------
    /// The answer of [`AssistantEffect::Chat`].
    Answered {
        /// The generation of the request; an old one is dropped.
        generation: u64,
        /// What came back.
        outcome: Box<ChatOutcome>,
    },
    /// The answer of [`AssistantEffect::Tools`].
    ToolsDone {
        /// The generation of the request; an old one is dropped.
        generation: u64,
        /// `(index of the call, report)`.
        reports: Vec<(usize, ToolReport)>,
    },
    /// The answer of [`AssistantEffect::StopEngines`]; nothing to do.
    EnginesStopped,
    /// The answer of [`AssistantEffect::LoadKey`].
    KeyChecked {
        /// The preset asked about.
        preset: AssistantPreset,
        /// Whether a key is kept, or why it is not known.
        result: Result<bool, AssistantError>,
    },
    /// The answer of [`AssistantEffect::SaveKey`].
    KeySaved {
        /// The preset the key is for.
        preset: AssistantPreset,
        /// How it went.
        result: Result<(), AssistantError>,
    },
    /// The answer of [`AssistantEffect::RemoveKey`].
    KeyRemoved {
        /// The preset the key was for.
        preset: AssistantPreset,
        /// How it went.
        result: Result<(), AssistantError>,
    },
    /// The answer of [`AssistantEffect::Models`].
    ModelsListed {
        /// Correlates the answer; an old one is dropped.
        ticket: u64,
        /// Why the list was asked for.
        purpose: ModelsPurpose,
        /// The models, sorted, or why there are none.
        result: Result<Vec<String>, AssistantError>,
    },
}

impl fmt::Debug for AssistantMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SetOpen(open) => f.debug_tuple("SetOpen").field(open).finish(),
            Self::Send(text) => write!(f, "Send({} chars)", text.chars().count()),
            Self::Cancel => f.write_str("Cancel"),
            Self::Retry => f.write_str("Retry"),
            Self::NewConversation => f.write_str("NewConversation"),
            Self::SetPrefs(prefs) => f.debug_tuple("SetPrefs").field(prefs).finish(),
            Self::SaveKey(key) => f.debug_tuple("SaveKey").field(key).finish(),
            Self::RemoveKey => f.write_str("RemoveKey"),
            Self::ListModels => f.write_str("ListModels"),
            Self::TestConnection => f.write_str("TestConnection"),
            Self::SetLanguage(tag) => f.debug_tuple("SetLanguage").field(tag).finish(),
            Self::Answered {
                generation,
                outcome,
            } => f
                .debug_struct("Answered")
                .field("generation", generation)
                .field("outcome", outcome)
                .finish(),
            Self::ToolsDone {
                generation,
                reports,
            } => f
                .debug_struct("ToolsDone")
                .field("generation", generation)
                .field("reports", reports)
                .finish(),
            Self::EnginesStopped => f.write_str("EnginesStopped"),
            Self::KeyChecked { preset, result } => f
                .debug_struct("KeyChecked")
                .field("preset", preset)
                .field("result", result)
                .finish(),
            Self::KeySaved { preset, result } => f
                .debug_struct("KeySaved")
                .field("preset", preset)
                .field("result", result)
                .finish(),
            Self::KeyRemoved { preset, result } => f
                .debug_struct("KeyRemoved")
                .field("preset", preset)
                .field("result", result)
                .finish(),
            Self::ModelsListed {
                ticket,
                purpose,
                result,
            } => f
                .debug_struct("ModelsListed")
                .field("ticket", ticket)
                .field("purpose", purpose)
                .field("result", result)
                .finish(),
        }
    }
}

/// What came back from a chat request.
#[derive(Clone, PartialEq)]
pub enum ChatOutcome {
    /// The model answered.
    Done(Box<ChatResponse>),
    /// The request failed; nothing is added to the conversation.
    Failed(AssistantError),
    /// The request was aborted by Cancel.
    Cancelled,
}

// `Debug` never prints the text of the conversation: only the stop reason,
// the counters and whether the turn is empty.
impl fmt::Debug for ChatOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChatOutcome::Done(response) => f
                .debug_struct("Done")
                .field("stop", &response.stop)
                .field("usage", &response.usage)
                .field("empty_turn", &response.turn.is_empty())
                .finish(),
            ChatOutcome::Failed(error) => f.debug_tuple("Failed").field(error).finish(),
            ChatOutcome::Cancelled => f.write_str("Cancelled"),
        }
    }
}

/// Why the models were listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelsPurpose {
    /// "List models": fills the choice list.
    List,
    /// "Test connection": only the outcome counts.
    Test,
}

/// Where a request goes: preset, address and model (the key comes from the
/// handle).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointSpec {
    /// The preset (decides the protocol and the key slot).
    pub preset: AssistantPreset,
    /// The base URL.
    pub base_url: String,
    /// The model.
    pub model: String,
}

impl EndpointSpec {
    pub(crate) fn of(prefs: &AssistantPrefs) -> EndpointSpec {
        EndpointSpec {
            preset: prefs.preset,
            base_url: prefs.base_url.clone(),
            model: prefs.model.clone(),
        }
    }
}

/// A request to the model. `Debug` shows sizes only: the conversation is
/// private.
#[derive(Clone, PartialEq)]
pub struct ChatJob {
    /// Correlates the answer.
    pub generation: u64,
    /// The client and the key.
    pub handle: AssistantHandle,
    /// The server.
    pub endpoint: EndpointSpec,
    /// The system prompt.
    pub system: String,
    /// The conversation so far.
    pub turns: Vec<Turn>,
    /// The tools offered.
    pub tools: Vec<ToolDef>,
    /// Output limit.
    pub max_tokens: u32,
    /// Provider options (D4980 is decided where this is built).
    pub options: ProviderOptions,
}

impl fmt::Debug for ChatJob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChatJob")
            .field("generation", &self.generation)
            .field("endpoint", &self.endpoint)
            .field("turns", &self.turns.len())
            .field("tools", &self.tools.len())
            .finish_non_exhaustive()
    }
}

/// What the tools that need a context may use in one batch of calls (D5008):
/// the engine list of the app, which engine to use when the model names none,
/// the settings every run starts with, and the databases the app has open.
/// The context is built from it in `perform`.
#[derive(Debug, Clone, PartialEq)]
pub struct EngineSetup {
    /// The engines of the app.
    pub entries: Vec<EngineEntry>,
    /// The name of the engine to use when none is named (may be empty).
    pub default_name: String,
    /// Priority, log size and `info` interval of the runs.
    pub defaults: RunDefaults,
    /// The databases the app has open, the Clipbase included: the database
    /// tools read these and no other (D4707).
    pub bases: Vec<AllowedBase>,
    /// The ECO book of the app, when one is loaded: `opening_identify` and
    /// `opening_explore` name the openings with it (D4729).
    pub eco: Option<EcoHandle>,
    /// The Syzygy tables of the panel, when the user turned them on: the
    /// same files, read only once (D4731).
    pub tables: Option<TablebaseHandle>,
    /// The online tablebase, only when the user turned it on: the same
    /// client and cache as the panel (D4730).
    pub online_tables: Option<OnlineTables>,
    /// The studies folder (`<MyChess>/Studies`), when the launch found a
    /// MyChess folder: the study tools write there (D5047). A path and not a
    /// [`StudyStore`], because an `Effect` is `PartialEq` and the store is
    /// built in `perform`; building it touches no disk either way.
    pub studies: Option<PathBuf>,
}

impl EngineSetup {
    /// The context of the tools, over the pool, the stored searches of
    /// `handle` and the open databases. The longest search is 30 s (D5002) and `Threads`/`Hash`
    /// are limited to half the cores (at most 8) and 256 MiB.
    #[must_use]
    pub fn context(&self, handle: &AssistantHandle) -> ToolContext {
        let engines = self
            .entries
            .iter()
            .map(|entry| AllowedEngine::new(entry.name.clone(), entry.to_config(&self.defaults)))
            .collect();
        let default = (!self.default_name.trim().is_empty()).then(|| self.default_name.clone());
        let cores = std::thread::available_parallelism().map_or(2, std::num::NonZeroUsize::get);
        let threads = u32::try_from((cores / 2).clamp(1, 8)).unwrap_or(1);
        let context = ToolContext::new(
            engines,
            default,
            EngineLimits::new(30, threads, 256),
            handle.engine_pool().clone(),
        )
        .with_databases(self.bases.clone())
        .with_result_sets(handle.result_sets().clone())
        .with_jobs(handle.jobs().clone())
        .with_studies(self.studies.clone().map(StudyStore::new))
        // The panel is not the MCP server: a chapter it writes says so.
        .with_annotator("MyChess Assistant")
        .with_tablebase(self.tables.clone(), self.online_tables.clone());
        match &self.eco {
            Some(eco) => context.with_eco(eco.clone()),
            None => context,
        }
    }
}

/// A domain tool to run in a blocking thread.
#[derive(Clone, PartialEq)]
pub struct ToolJob {
    /// The index of the call in its response.
    pub index: usize,
    /// The tool name.
    pub name: String,
    /// The arguments.
    pub arguments: Value,
}

impl fmt::Debug for ToolJob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToolJob")
            .field("index", &self.index)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// What `perform` does for the assistant.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum AssistantEffect {
    /// Asks the model. The client is built here and the request runs in a
    /// task that Cancel aborts. Answers with [`AssistantMessage::Answered`].
    Chat(Box<ChatJob>),
    /// Runs domain tools in a task that Cancel aborts (the pure ones in
    /// `spawn_blocking`, the engine ones awaited). Answers with
    /// [`AssistantMessage::ToolsDone`].
    Tools {
        /// Correlates the answer.
        generation: u64,
        /// The calls.
        jobs: Vec<ToolJob>,
        /// The handle that owns the pool of engines and the task to abort.
        handle: AssistantHandle,
        /// The engines the engine tools may use.
        engines: Box<EngineSetup>,
    },
    /// Ends the engines of the assistant (the pool): on quit and when an
    /// online game locks the assistance. Answers with
    /// [`AssistantMessage::EnginesStopped`].
    StopEngines {
        /// The handle that owns the pool.
        handle: AssistantHandle,
    },
    /// Looks for the key of the preset in the key stores.
    LoadKey {
        /// The handle with the stores.
        handle: AssistantHandle,
        /// The preset.
        preset: AssistantPreset,
    },
    /// Keeps a key.
    SaveKey {
        /// The handle with the stores.
        handle: AssistantHandle,
        /// The preset.
        preset: AssistantPreset,
        /// The secret (hidden in `Debug`).
        key: AssistantKey,
        /// Where to keep it.
        store: TokenStorePref,
    },
    /// Removes a key.
    RemoveKey {
        /// The handle with the stores.
        handle: AssistantHandle,
        /// The preset.
        preset: AssistantPreset,
    },
    /// Lists the models of the server.
    Models {
        /// Correlates the answer.
        ticket: u64,
        /// Why.
        purpose: ModelsPurpose,
        /// The handle with the client.
        handle: AssistantHandle,
        /// The server.
        endpoint: EndpointSpec,
    },
}

impl AssistantEffect {
    pub(crate) fn into_effect(self) -> Effect {
        Effect::Assistant(self)
    }
}

fn answer(message: AssistantMessage) -> Message {
    Message::Assistant(message)
}

/// Most bytes of the text of one tool result given to the model (D4947).
pub const MAX_RESULT_BYTES: usize = 16 * 1024;

const CUT_MARK: &str = "\n[truncated: the result was too long]";

/// Cuts `text` to [`MAX_RESULT_BYTES`] on a character boundary, ending with a
/// mark when something was cut.
#[must_use]
pub fn clip_result(text: String) -> String {
    if text.len() <= MAX_RESULT_BYTES {
        return text;
    }
    let mut end = MAX_RESULT_BYTES - CUT_MARK.len();
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut clipped = text[..end].to_owned();
    clipped.push_str(CUT_MARK);
    clipped
}

/// The report of a tool that failed.
#[must_use]
pub fn error_report(error: &ToolError) -> ToolReport {
    let content = serde_json::to_string(error.body()).unwrap_or_else(|_| error.summary());
    let message: String = error.body().message.chars().take(160).collect();
    ToolReport {
        content: clip_result(content),
        is_error: true,
        code: Some(error.code()),
        summary: message,
    }
}

/// How a call ended, for the log: `ok` or the code of the error. Nothing
/// else of the report may be logged (D5048).
pub(crate) fn log_label(report: &ToolReport) -> &'static str {
    report.code.map_or("ok", ErrorCode::as_str)
}

/// The report of a finished tool call.
#[must_use]
pub fn report_of(result: Result<llm_tools::ToolOutput, CallError>) -> ToolReport {
    match result {
        Ok(output) => {
            let content = serde_json::to_string(&output.structured)
                .unwrap_or_else(|_| output.summary.clone());
            ToolReport {
                content: clip_result(content),
                is_error: false,
                code: None,
                summary: output.summary.chars().take(160).collect(),
            }
        }
        // `CallError` is `#[non_exhaustive]` for other crates only; a new
        // variant must be handled here.
        Err(CallError::Tool(error)) => error_report(&error),
    }
}

/// Runs an effect of the assistant. Never panics: a task that dies is an
/// [`AssistantError::Internal`] answer.
pub(crate) async fn perform(effect: AssistantEffect) -> Message {
    match effect {
        AssistantEffect::Chat(job) => {
            let generation = job.generation;
            let outcome = run_chat(*job).await;
            answer(AssistantMessage::Answered {
                generation,
                outcome: Box::new(outcome),
            })
        }
        AssistantEffect::Tools {
            generation,
            jobs,
            handle,
            engines,
        } => {
            let reports = run_tools(generation, jobs, &handle, &engines).await;
            answer(AssistantMessage::ToolsDone {
                generation,
                reports,
            })
        }
        AssistantEffect::StopEngines { handle } => {
            handle.engine_pool().shutdown().await;
            answer(AssistantMessage::EnginesStopped)
        }
        AssistantEffect::LoadKey { handle, preset } => {
            let result = match preset.key_slot() {
                Some(slot) => handle.key(slot).await.map(|key| key.is_some()),
                None => Ok(false),
            };
            answer(AssistantMessage::KeyChecked { preset, result })
        }
        AssistantEffect::SaveKey {
            handle,
            preset,
            key,
            store,
        } => {
            let result = match preset.key_slot() {
                Some(slot) => handle.save_key(slot, key, store).await,
                None => Err(AssistantError::InvalidRequest),
            };
            answer(AssistantMessage::KeySaved { preset, result })
        }
        AssistantEffect::RemoveKey { handle, preset } => {
            let result = match preset.key_slot() {
                Some(slot) => handle.remove_key(slot).await,
                None => Ok(()),
            };
            answer(AssistantMessage::KeyRemoved { preset, result })
        }
        AssistantEffect::Models {
            ticket,
            purpose,
            handle,
            endpoint,
        } => {
            let result = match handle
                .client(endpoint.preset, &endpoint.base_url, &endpoint.model)
                .await
            {
                Ok(client) => client
                    .list_models()
                    .await
                    .map_err(|e| AssistantError::from_llm(&e)),
                Err(error) => Err(error),
            };
            answer(AssistantMessage::ModelsListed {
                ticket,
                purpose,
                result,
            })
        }
    }
}

/// Runs the calls one after the other in a task that Cancel aborts: dropping
/// the task drops the search of an engine tool, which stops the engine (D5009).
async fn run_tools(
    generation: u64,
    jobs: Vec<ToolJob>,
    handle: &AssistantHandle,
    engines: &EngineSetup,
) -> Vec<(usize, ToolReport)> {
    let indexes: Vec<usize> = jobs.iter().map(|j| j.index).collect();
    let setup = engines.clone();
    let owner = handle.clone();
    let task = tokio::spawn(async move {
        // Built on first use and off the async threads: it looks for the
        // programs of the engines in `PATH` (D5044).
        let mut ctx: Option<ToolContext> = None;
        let mut reports = Vec::with_capacity(jobs.len());
        for job in jobs {
            let index = job.index;
            let name = job.name.clone();
            let started = std::time::Instant::now();
            let report = if llm_tools::needs_context(&job.name, &job.arguments) {
                if ctx.is_none() {
                    let (setup, owner) = (setup.clone(), owner.clone());
                    ctx = tokio::task::spawn_blocking(move || setup.context(&owner))
                        .await
                        .ok();
                }
                match &ctx {
                    Some(ctx) => {
                        report_of(llm_tools::call_async(ctx, &job.name, &job.arguments).await)
                    }
                    None => error_report(&ToolError::new(ErrorCode::Io, "the tool crashed")),
                }
            } else {
                let blocking = tokio::task::spawn_blocking(move || {
                    report_of(llm_tools::call(&job.name, &job.arguments))
                })
                .await;
                blocking.unwrap_or_else(|_| {
                    error_report(&ToolError::new(ErrorCode::Io, "the tool crashed"))
                })
            };
            // One line per call, as the MCP server writes (D4742, D5048):
            // what ran, how it ended and how long it took. Never the
            // arguments or the result, which carry the user's games.
            tracing::info!(
                tool = %name,
                result = %log_label(&report),
                ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                "tool call"
            );
            reports.push((index, report));
        }
        reports
    });
    if !handle.track(generation, &task.abort_handle()) {
        return Vec::new();
    }
    let joined = task.await;
    handle.untrack(generation);
    joined.unwrap_or_else(|error| {
        let report = if error.is_cancelled() {
            error_report(&ToolError::new(
                ErrorCode::Cancelled,
                "the call was cancelled",
            ))
        } else {
            error_report(&ToolError::new(ErrorCode::Io, "the tool crashed"))
        };
        indexes.into_iter().map(|i| (i, report.clone())).collect()
    })
}

async fn run_chat(job: ChatJob) -> ChatOutcome {
    let ChatJob {
        generation,
        handle,
        endpoint,
        system,
        turns,
        tools,
        max_tokens,
        options,
    } = job;
    if handle.live() != generation {
        return ChatOutcome::Cancelled;
    }
    let client = match handle
        .client(endpoint.preset, &endpoint.base_url, &endpoint.model)
        .await
    {
        Ok(client) => client,
        Err(error) => return ChatOutcome::Failed(error),
    };
    let task = tokio::spawn(async move {
        let request = ChatRequest {
            system,
            turns: &turns,
            tools: &tools,
            max_tokens,
            options,
        };
        client.chat(&request).await
    });
    if !handle.track(generation, &task.abort_handle()) {
        return ChatOutcome::Cancelled;
    }
    let joined = task.await;
    handle.untrack(generation);
    match joined {
        Ok(Ok(response)) => ChatOutcome::Done(Box::new(response)),
        Ok(Err(error)) => ChatOutcome::Failed(AssistantError::from_llm(&error)),
        Err(error) if error.is_cancelled() => ChatOutcome::Cancelled,
        Err(_) => ChatOutcome::Failed(AssistantError::Internal),
    }
}

/// The provider options of a request (D4943, D4980).
pub(crate) fn provider_options(prefs: &AssistantPrefs) -> ProviderOptions {
    // D4980: OpenAI's current models refuse `max_tokens`; every other
    // OpenAI-compatible server (Ollama, LM Studio, OpenRouter, custom) takes
    // it. This is the only place that decides the field.
    let openai_token_field = if prefs.preset == AssistantPreset::OpenAi {
        OpenAiTokenField::MaxCompletionTokens
    } else {
        OpenAiTokenField::MaxTokens
    };
    ProviderOptions {
        effort: prefs.effort.to_llm(),
        server_fallback: prefs.server_fallback,
        openai_token_field,
        // D5061: only the native Ollama adapter takes a context.
        ollama_num_ctx: (prefs.preset == AssistantPreset::Ollama).then_some(prefs.context_tokens),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn debug_of_send_shows_only_the_length() {
        let shown = format!("{:?}", AssistantMessage::Send("MARKERTEXT é".to_owned()));
        assert_eq!(shown, "Send(12 chars)");
        let wrapped = format!(
            "{:?}",
            Message::Assistant(AssistantMessage::Send("MARKERTEXT".to_owned()))
        );
        assert!(!wrapped.contains("MARKER"), "{wrapped}");
    }

    #[test]
    fn debug_of_the_answers_never_shows_the_conversation() {
        use mychess_llm::{AssistantTurn, StopReason, Usage};
        let turn = AssistantTurn {
            text: "MARKERTEXT".to_owned(),
            tool_calls: Vec::new(),
            native: json!({"content": "MARKERTEXT"}),
        };
        let done = Message::Assistant(AssistantMessage::Answered {
            generation: 1,
            outcome: Box::new(ChatOutcome::Done(Box::new(ChatResponse {
                turn,
                stop: StopReason::EndTurn,
                usage: Usage::default(),
            }))),
        });
        let tools = Message::Assistant(AssistantMessage::ToolsDone {
            generation: 1,
            reports: vec![(
                0,
                ToolReport {
                    content: "MARKERTEXT".to_owned(),
                    is_error: true,
                    code: Some(ErrorCode::IllegalMove),
                    summary: "MARKERTEXT".to_owned(),
                },
            )],
        });
        for message in [done, tools] {
            let text = format!("{message:?}");
            assert!(!text.contains("MARKERTEXT"), "{text}");
        }
    }

    #[test]
    fn short_results_are_kept_and_long_ones_are_cut_with_a_mark() {
        assert_eq!(clip_result("abc".to_owned()), "abc");
        let long = "é".repeat(MAX_RESULT_BYTES);
        let clipped = clip_result(long);
        assert!(clipped.len() <= MAX_RESULT_BYTES);
        assert!(clipped.ends_with("too long]"));
    }

    #[test]
    fn the_log_label_is_ok_or_the_code() {
        let ok = report_of(Ok(llm_tools::ToolOutput {
            structured: json!({"ok": true}),
            summary: "done".to_owned(),
        }));
        assert_eq!(log_label(&ok), "ok");
        let failed = error_report(&ToolError::new(ErrorCode::NotConfigured, "no folder"));
        assert_eq!(log_label(&failed), "not_configured");
    }

    #[test]
    fn error_reports_carry_the_code_and_the_body() {
        let report = error_report(&ToolError::new(ErrorCode::IllegalMove, "no").with_hint("try"));
        assert!(report.is_error);
        assert_eq!(report.code, Some(ErrorCode::IllegalMove));
        let body: Value = serde_json::from_str(&report.content).expect("json");
        assert_eq!(body["code"], json!("illegal_move"));
        assert_eq!(body["hint"], json!("try"));
    }

    #[test]
    fn the_token_field_follows_the_preset() {
        let mut prefs = AssistantPrefs::default();
        assert_eq!(
            provider_options(&prefs).openai_token_field,
            OpenAiTokenField::MaxTokens
        );
        prefs.preset = AssistantPreset::OpenAi;
        assert_eq!(
            provider_options(&prefs).openai_token_field,
            OpenAiTokenField::MaxCompletionTokens
        );
        assert_eq!(
            provider_options(&prefs).effort,
            Some(mychess_llm::Effort::Medium)
        );
    }

    #[test]
    fn effects_do_not_show_secrets_or_the_conversation() {
        let effect = AssistantEffect::SaveKey {
            handle: AssistantHandle::new(),
            preset: AssistantPreset::Anthropic,
            key: AssistantKey::new("sk-ant-SECRETVALUE"),
            store: TokenStorePref::Keyring,
        };
        assert!(!format!("{effect:?}").contains("SECRET"));
        let message = AssistantMessage::SaveKey(AssistantKey::new("sk-ant-SECRETVALUE"));
        assert!(!format!("{message:?}").contains("SECRET"));
    }
}
