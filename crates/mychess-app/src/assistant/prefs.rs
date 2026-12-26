//! The `[assistant]` table of the preferences (spec M10-3, section 5.1,
//! D4940).
//!
//! The API key is **not** here (D4941): it lives in the keychain or in a 0600
//! file, per preset, see [`AssistantKey`](super::AssistantKey).

use serde::Serialize;

/// Range of [`AssistantPrefs::max_tokens`].
pub const MAX_TOKENS_RANGE: std::ops::RangeInclusive<u32> = 256..=64_000;
/// Range of [`AssistantPrefs::context_tokens`] (D5061).
pub const CONTEXT_TOKENS_RANGE: std::ops::RangeInclusive<u32> = 2048..=262_144;
/// Default of [`AssistantPrefs::context_tokens`] (D5061).
pub const DEFAULT_CONTEXT_TOKENS: u32 = 16_384;
/// Range of [`AssistantPrefs::max_tool_rounds`].
pub const MAX_TOOL_ROUNDS_RANGE: std::ops::RangeInclusive<u32> = 1..=25;
/// Longest base URL kept, in characters.
pub const MAX_URL_CHARS: usize = 500;
/// Longest model name kept, in characters.
pub const MAX_MODEL_CHARS: usize = 200;

/// Where the assistant talks to (D4921). A preset only gives the initial
/// values of the URL and the model; both stay editable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[non_exhaustive]
pub enum AssistantPreset {
    /// The Anthropic Messages API.
    #[serde(rename = "anthropic")]
    Anthropic,
    /// Ollama on this computer (the default: local and free).
    #[serde(rename = "ollama")]
    Ollama,
    /// LM Studio on this computer.
    #[serde(rename = "lm_studio")]
    LmStudio,
    /// The OpenAI API.
    #[serde(rename = "openai")]
    OpenAi,
    /// OpenRouter.
    #[serde(rename = "openrouter")]
    OpenRouter,
    /// Any other OpenAI-compatible server.
    #[serde(rename = "custom")]
    Custom,
}

impl AssistantPreset {
    /// Every preset, in display order.
    pub const ALL: [AssistantPreset; 6] = [
        AssistantPreset::Anthropic,
        AssistantPreset::Ollama,
        AssistantPreset::LmStudio,
        AssistantPreset::OpenAi,
        AssistantPreset::OpenRouter,
        AssistantPreset::Custom,
    ];

    /// The spelling used in the TOML file.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            AssistantPreset::Anthropic => "anthropic",
            AssistantPreset::Ollama => "ollama",
            AssistantPreset::LmStudio => "lm_studio",
            AssistantPreset::OpenAi => "openai",
            AssistantPreset::OpenRouter => "openrouter",
            AssistantPreset::Custom => "custom",
        }
    }

    /// Reads the TOML spelling.
    #[must_use]
    pub fn from_name(text: &str) -> Option<AssistantPreset> {
        AssistantPreset::ALL
            .into_iter()
            .find(|p| p.as_str() == text)
    }

    /// The id of the matching `mychess_llm` preset.
    fn llm_id(self) -> &'static str {
        match self {
            AssistantPreset::LmStudio => "lmstudio",
            other => other.as_str(),
        }
    }

    fn llm(self) -> Option<&'static mychess_llm::Preset> {
        mychess_llm::preset(self.llm_id())
    }

    /// The initial base URL (empty for [`AssistantPreset::Custom`]).
    #[must_use]
    pub fn default_base_url(self) -> &'static str {
        self.llm().map_or("", |p| p.base_url)
    }

    /// The initial model (empty except for Anthropic).
    #[must_use]
    pub fn default_model(self) -> &'static str {
        self.llm().map_or("", |p| p.model)
    }

    /// Whether the provider refuses requests without a key.
    #[must_use]
    pub fn requires_key(self) -> bool {
        self.llm().is_some_and(mychess_llm::Preset::requires_key)
    }

    /// Whether a key can be kept for this preset (everything but the two
    /// local servers).
    #[must_use]
    pub fn has_key_slot(self) -> bool {
        self.key_slot().is_some()
    }

    /// The name under which the key is kept (keychain user
    /// `assistant:<slot>`, file `assistant-<slot>-key`); `None` for the local
    /// presets, which take no key.
    #[must_use]
    pub fn key_slot(self) -> Option<&'static str> {
        match self {
            AssistantPreset::Anthropic
            | AssistantPreset::OpenAi
            | AssistantPreset::OpenRouter
            | AssistantPreset::Custom => Some(self.as_str()),
            AssistantPreset::Ollama | AssistantPreset::LmStudio => None,
        }
    }

    /// The wire protocol of the preset.
    #[must_use]
    pub fn kind(self) -> mychess_llm::ProviderKind {
        self.llm()
            .map_or(mychess_llm::ProviderKind::OpenAiCompatible, |p| p.kind)
    }
}

/// The effort asked of an Anthropic model (D4943).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub enum EffortPref {
    /// Send nothing: the provider's own default.
    #[serde(rename = "default")]
    Default,
    /// `low`.
    #[serde(rename = "low")]
    Low,
    /// `medium` (the default of the assistant).
    #[serde(rename = "medium")]
    Medium,
    /// `high`.
    #[serde(rename = "high")]
    High,
}

impl EffortPref {
    /// Every value, in display order.
    pub const ALL: [EffortPref; 4] = [
        EffortPref::Default,
        EffortPref::Low,
        EffortPref::Medium,
        EffortPref::High,
    ];

    /// The spelling used in the TOML file.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            EffortPref::Default => "default",
            EffortPref::Low => "low",
            EffortPref::Medium => "medium",
            EffortPref::High => "high",
        }
    }

    /// Reads the TOML spelling.
    #[must_use]
    pub fn from_name(text: &str) -> Option<EffortPref> {
        EffortPref::ALL.into_iter().find(|e| e.as_str() == text)
    }

    pub(super) fn to_llm(self) -> Option<mychess_llm::Effort> {
        match self {
            EffortPref::Default => None,
            EffortPref::Low => Some(mychess_llm::Effort::Low),
            EffortPref::Medium => Some(mychess_llm::Effort::Medium),
            EffortPref::High => Some(mychess_llm::Effort::High),
        }
    }
}

/// What the user configured about the assistant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AssistantPrefs {
    /// The provider preset.
    pub preset: AssistantPreset,
    /// The server address (initially the one of the preset).
    pub base_url: String,
    /// The model (initially the one of the preset).
    pub model: String,
    /// The output limit of each answer (256 to 64000).
    pub max_tokens: u32,
    /// Anthropic only: the effort.
    pub effort: EffortPref,
    /// Anthropic only: the server-side fallback (D4924).
    pub server_fallback: bool,
    /// Whether the assistant may change the open game.
    pub allow_game_edits: bool,
    /// Most rounds of tool calls per user message (1 to 25).
    pub max_tool_rounds: u32,
    /// Ollama only: the context window asked of the model, in tokens (2048 to
    /// 262144). More context uses more memory (D5061).
    pub context_tokens: u32,
    /// The engine of `engine_analyze` when the model names none, by its name
    /// in the engine list. Empty: the default engine of the analysis, else
    /// the first (D5008).
    pub engine: String,
}

impl Default for AssistantPrefs {
    fn default() -> AssistantPrefs {
        AssistantPrefs::for_preset(AssistantPreset::Ollama)
    }
}

impl AssistantPrefs {
    /// The preferences of a fresh choice of `preset`: its URL and model, the
    /// defaults for everything else.
    #[must_use]
    pub fn for_preset(preset: AssistantPreset) -> AssistantPrefs {
        AssistantPrefs {
            preset,
            base_url: preset.default_base_url().to_owned(),
            model: preset.default_model().to_owned(),
            max_tokens: mychess_llm::DEFAULT_MAX_TOKENS,
            effort: EffortPref::Medium,
            server_fallback: true,
            allow_game_edits: true,
            max_tool_rounds: 10,
            context_tokens: DEFAULT_CONTEXT_TOKENS,
            engine: String::new(),
        }
    }

    /// The same preferences after the user picked another preset: the URL
    /// and the model go back to the values of the new preset.
    #[must_use]
    pub fn with_preset(mut self, preset: AssistantPreset) -> AssistantPrefs {
        self.preset = preset;
        preset.default_base_url().clone_into(&mut self.base_url);
        preset.default_model().clone_into(&mut self.model);
        self
    }

    /// Trims the texts and brings the numbers into their ranges.
    #[must_use]
    pub fn sanitized(mut self) -> AssistantPrefs {
        self.base_url = self.base_url.trim().chars().take(MAX_URL_CHARS).collect();
        self.model = self.model.trim().chars().take(MAX_MODEL_CHARS).collect();
        self.engine = self.engine.trim().chars().take(MAX_MODEL_CHARS).collect();
        self.max_tokens = self
            .max_tokens
            .clamp(*MAX_TOKENS_RANGE.start(), *MAX_TOKENS_RANGE.end());
        self.context_tokens = self
            .context_tokens
            .clamp(*CONTEXT_TOKENS_RANGE.start(), *CONTEXT_TOKENS_RANGE.end());
        self.max_tool_rounds = self
            .max_tool_rounds
            .clamp(*MAX_TOOL_ROUNDS_RANGE.start(), *MAX_TOOL_ROUNDS_RANGE.end());
        self
    }

    /// Whether `other` talks to the same server and model, so that the
    /// conversation can go on (D4903).
    #[must_use]
    pub fn same_endpoint(&self, other: &AssistantPrefs) -> bool {
        self.preset == other.preset
            && self.base_url.trim_end_matches('/') == other.base_url.trim_end_matches('/')
            && self.model == other.model
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_follow_the_spec() {
        let d = AssistantPrefs::default();
        assert_eq!(d.preset, AssistantPreset::Ollama);
        assert_eq!(d.base_url, "http://localhost:11434");
        assert_eq!(d.context_tokens, 16_384);
        assert_eq!(d.model, "");
        assert_eq!(d.max_tokens, 16_000);
        assert_eq!(d.effort, EffortPref::Medium);
        assert!(d.server_fallback && d.allow_game_edits);
        assert_eq!(d.max_tool_rounds, 10);
    }

    #[test]
    fn presets_map_to_the_llm_presets() {
        for preset in AssistantPreset::ALL {
            assert_eq!(AssistantPreset::from_name(preset.as_str()), Some(preset));
            assert!(preset.llm().is_some(), "{preset:?}");
        }
        let a = AssistantPreset::Anthropic;
        assert_eq!(a.default_model(), "claude-opus-5-5");
        assert!(a.requires_key() && a.has_key_slot());
        assert_eq!(
            AssistantPreset::LmStudio.default_base_url(),
            "http://localhost:1234/v1"
        );
        assert!(!AssistantPreset::Ollama.has_key_slot());
        assert_eq!(AssistantPreset::Custom.default_base_url(), "");
        assert!(!AssistantPreset::Custom.requires_key());
        assert_eq!(AssistantPreset::from_name("nope"), None);
    }

    #[test]
    fn sanitized_limits_numbers_and_texts() {
        let p = AssistantPrefs {
            max_tokens: 1,
            max_tool_rounds: 99,
            context_tokens: 5,
            model: format!("  {}  ", "m".repeat(500)),
            ..AssistantPrefs::default()
        }
        .sanitized();
        assert_eq!(p.max_tokens, 256);
        assert_eq!(p.max_tool_rounds, 25);
        assert_eq!(p.context_tokens, 2048);
        assert_eq!(p.model.chars().count(), MAX_MODEL_CHARS);
    }

    #[test]
    fn switching_preset_resets_url_and_model() {
        let p = AssistantPrefs {
            model: "llama3".to_owned(),
            ..AssistantPrefs::default()
        };
        let p = p.with_preset(AssistantPreset::Anthropic);
        assert_eq!(p.base_url, "https://api.anthropic.com");
        assert_eq!(p.model, "claude-opus-5-5");
    }

    #[test]
    fn same_endpoint_ignores_a_trailing_slash_and_the_other_knobs() {
        let a = AssistantPrefs::default();
        let mut b = a.clone();
        b.base_url.push('/');
        b.max_tokens = 300;
        assert!(a.same_endpoint(&b));
        b.model = "x".to_owned();
        assert!(!a.same_endpoint(&b));
    }
}
