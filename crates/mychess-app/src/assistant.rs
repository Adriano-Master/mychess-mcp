//! The AI assistant of the panel "Assistant" (spec `m10-3-assistente`
//! section 5, D4940-D4959; ADR 0021).
//!
//! The assistant talks to a language model (Anthropic, or any server that
//! speaks the OpenAI chat format: Ollama, LM Studio, OpenAI, OpenRouter...)
//! through `mychess-llm`, and gives it tools: the shared ones of
//! [`llm_tools`](crate::llm_tools) (describe a position, validate moves) and
//! the ones of the open game ([`game_tools`]). The front-end never sees
//! `mychess-llm`; it sends [`AssistantMessage`]s and draws an
//! [`AssistantView`].
//!
//! - `prefs`: [`AssistantPrefs`] (`[assistant]` in `preferences.toml`; the
//!   API key is **not** there);
//! - `message`: [`AssistantMessage`], [`AssistantEffect`] and `perform`;
//! - `handle`: [`AssistantKey`] and [`AssistantHandle`] (client, key cache,
//!   request in flight);
//! - `error`: [`AssistantError`], worded by the front-end from the variant;
//! - `game_tools`: `game_current`, `game_add_moves`, `game_annotate`,
//!   `game_set_headers`, `game_new`, `game_save_clipbase`;
//! - `view`: [`AssistantView`], the snapshot to draw.
//!
//! The loop of the agent (rounds, limits, cancel, retry) is in
//! `state/assistant_flow.rs`.
//!
//! # For the front-end
//!
//! 1. Open with `SetOpen(true)` (it looks for the key of the preset) and close
//!    with `SetOpen(false)` (it cancels what is running).
//! 2. Draw [`AppState::assistant_view`](crate::AppState::assistant_view):
//!    `status`, `items`, `error` with "Try again" when `can_retry`, the
//!    destination and the token counters. Without `configured`, show an
//!    invitation to configure instead of the input.
//! 3. `Send(text)` sends, `Cancel` aborts the request, `Retry` repeats the last
//!    request after an error, `NewConversation` starts over.
//! 4. Configuration: `SetPrefs` with the whole [`AssistantPrefs`] (use
//!    [`AssistantPrefs::with_preset`] when the user picks a preset; apply
//!    text fields on submit, because a changed provider, address or model
//!    starts a new conversation), `SaveKey` (the field is cleared as soon as
//!    the message is sent), `RemoveKey`, `ListModels` and `TestConnection`
//!    (results in the view).
//! 5. Tell the app the interface language with `SetLanguage("pt-BR")`.
//! 6. Keep the panel closed while `status` is `Blocked`.

mod error;
pub mod game_tools;
mod handle;
mod message;
mod prefs;
mod view;

use std::sync::OnceLock;

use mychess_llm::ToolDef;

pub use error::AssistantError;
pub use handle::{AssistantHandle, AssistantKey};
pub use message::{
    AssistantEffect, AssistantMessage, ChatJob, ChatOutcome, EndpointSpec, EngineSetup,
    MAX_RESULT_BYTES, ModelsPurpose, ToolJob, ToolReport, clip_result, error_report, report_of,
};
pub(crate) use message::{log_label, perform, provider_options};
pub use prefs::{
    AssistantPrefs, AssistantPreset, CONTEXT_TOKENS_RANGE, DEFAULT_CONTEXT_TOKENS, EffortPref,
    MAX_MODEL_CHARS, MAX_TOKENS_RANGE, MAX_TOOL_ROUNDS_RANGE, MAX_URL_CHARS,
};
pub use view::{
    AssistantStatus, AssistantView, AssistantWarning, ChatEntry, ChatItem, ConnectionStatus,
    Destination, KeyState, TokenTotals, ToolActivity,
};

/// The system prompt (spec 5.5): English, stable between requests so that the
/// prompt cache works. Text from games and databases never goes here.
pub const SYSTEM_PROMPT: &str = include_str!("assistant/prompt.md");

/// Longest message of the user, in characters.
pub const MAX_USER_CHARS: usize = 8000;
/// Most tool calls run per response; the others get `limit_exceeded`.
pub const MAX_CALLS_PER_RESPONSE: usize = 16;
/// Text of a conversation above which a new one is needed, in bytes.
pub const MAX_CONVERSATION_BYTES: usize = 400 * 1024;

/// The system prompt of a conversation: the fixed text and, at the end, the
/// interface language (frozen when the conversation starts).
#[must_use]
pub fn system_prompt(language: &str) -> String {
    format!(
        "{}\nThe user's interface language is {language}.",
        SYSTEM_PROMPT.trim_end()
    )
}

/// The tools offered to the model, in a fixed order (the prompt cache depends
/// on the list never changing): the shared ones, then the ones of the open
/// game.
#[must_use]
pub fn tool_defs() -> &'static [ToolDef] {
    static DEFS: OnceLock<Vec<ToolDef>> = OnceLock::new();
    DEFS.get_or_init(|| {
        crate::llm_tools::specs(&crate::llm_tools::Exposure::default())
            .into_iter()
            .chain(game_tools::specs())
            .map(|spec| ToolDef {
                name: spec.name,
                description: spec.description,
                input_schema: spec.input_schema,
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prompt_ends_with_the_language_line_only() {
        let a = system_prompt("pt-BR");
        let b = system_prompt("en-US");
        assert!(a.ends_with("The user's interface language is pt-BR."));
        let common = a.len() - "pt-BR.".len();
        assert_eq!(a[..common], b[..common]);
        assert!(SYSTEM_PROMPT.contains("game_current") && SYSTEM_PROMPT.contains("Untrusted text"));
        assert!(SYSTEM_PROMPT.contains("db_list") && SYSTEM_PROMPT.contains("base_id"));
    }

    #[test]
    fn the_tools_come_in_a_fixed_order() {
        let names: Vec<&str> = tool_defs().iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "position_describe",
                "moves_validate",
                "engine_list",
                "engine_analyze",
                "study_create",
                "study_list",
                "study_get",
                "chapter_create",
                "chapter_add_moves",
                "chapter_annotate",
                "chapter_edit",
                "study_export",
                "opening_identify",
                "opening_explore",
                "opening_novelty",
                "endgame_probe",
                "db_list",
                "db_info",
                "db_search_header",
                "db_search_position",
                "db_search_moves",
                "db_search_pattern",
                "db_results",
                "db_get_game",
                "player_profile",
                "game_review",
                "job_status",
                "job_cancel",
                "game_current",
                "game_add_moves",
                "game_annotate",
                "game_set_headers",
                "game_new",
                "game_save_clipbase"
            ]
        );
    }
}
