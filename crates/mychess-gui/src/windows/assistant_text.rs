//! The texts of the assistant panel (spec M10-3d, D4960-D4962): everything is
//! worded here from the view of the application, with Fluent. The text of a
//! provider is never the main line of an error (D4962).

use fluent_bundle::FluentArgs;
use mychess_app::assistant::{
    AssistantError, AssistantPreset, AssistantView, AssistantWarning, Destination, EffortPref,
    KeyState, MAX_USER_CHARS, ToolActivity,
};
use mychess_app::llm_tools::ErrorCode;
use mychess_app::online::TokenStorePref;

use crate::i18n::I18n;

/// Longest provider detail shown, in characters.
const MAX_DETAIL_CHARS: usize = 300;

/// The name of a provider preset.
pub fn preset_text(i18n: &I18n, preset: AssistantPreset) -> String {
    i18n.tr(match preset {
        AssistantPreset::Anthropic => "assistant-preset-anthropic",
        AssistantPreset::Ollama => "assistant-preset-ollama",
        AssistantPreset::LmStudio => "assistant-preset-lm-studio",
        AssistantPreset::OpenAi => "assistant-preset-openai",
        AssistantPreset::OpenRouter => "assistant-preset-openrouter",
        _ => "assistant-preset-custom",
    })
}

/// The name of an effort level.
pub fn effort_text(i18n: &I18n, effort: EffortPref) -> String {
    i18n.tr(match effort {
        EffortPref::Default => "assistant-effort-default",
        EffortPref::Low => "assistant-effort-low",
        EffortPref::High => "assistant-effort-high",
        _ => "assistant-effort-medium",
    })
}

/// A remark of the conversation.
pub fn warning_text(i18n: &I18n, warning: &AssistantWarning) -> String {
    let mut args = FluentArgs::new();
    match warning {
        AssistantWarning::Refused {
            category: Some(category),
        } if !category.trim().is_empty() => {
            args.set("category", category.clone());
            i18n.tr_args("assistant-warning-refused-category", &args)
        }
        AssistantWarning::Stopped { reason } => {
            args.set("reason", reason.clone());
            i18n.tr_args(warning.message_key(), &args)
        }
        AssistantWarning::TextTooLong => {
            args.set("max", i64::try_from(MAX_USER_CHARS).unwrap_or(i64::MAX));
            i18n.tr_args(warning.message_key(), &args)
        }
        other => i18n.tr(other.message_key()),
    }
}

/// The translated line of a failure.
pub fn error_text(i18n: &I18n, error: &AssistantError) -> String {
    let mut args = FluentArgs::new();
    match error {
        AssistantError::RateLimited {
            retry_after_secs: Some(seconds),
            ..
        } => {
            args.set("seconds", i64::try_from(*seconds).unwrap_or(i64::MAX));
            i18n.tr_args("assistant-error-rate-limited-seconds", &args)
        }
        AssistantError::Http { status, .. } => {
            args.set("status", i64::from(*status));
            i18n.tr_args(error.message_key(), &args)
        }
        other => i18n.tr(other.message_key()),
    }
}

/// The line with the message of the provider, when there is one: only a
/// detail under the translated line, cut to a sane length.
pub fn error_detail(i18n: &I18n, error: &AssistantError) -> Option<String> {
    let detail = error.detail()?;
    let mut shown: String = detail.chars().take(MAX_DETAIL_CHARS).collect();
    if detail.chars().count() > MAX_DETAIL_CHARS {
        shown.push('\u{2026}');
    }
    let mut args = FluentArgs::new();
    args.set("detail", shown);
    Some(i18n.tr_args("assistant-error-detail", &args))
}

/// The name of a tool for people; a tool without a name of its own shows its
/// technical name.
pub fn tool_label(i18n: &I18n, name: &str) -> String {
    let key = match name {
        "position_describe" => "assistant-tool-position-describe",
        "moves_validate" => "assistant-tool-moves-validate",
        "engine_list" => "assistant-tool-engine-list",
        "engine_analyze" => "assistant-tool-engine-analyze",
        "game_current" => "assistant-tool-game-current",
        "game_add_moves" => "assistant-tool-game-add-moves",
        "game_annotate" => "assistant-tool-game-annotate",
        "game_set_headers" => "assistant-tool-game-set-headers",
        "game_new" => "assistant-tool-game-new",
        "game_save_clipbase" => "assistant-tool-game-save-clipbase",
        other => return other.to_owned(),
    };
    i18n.tr(key)
}

/// Why a tool failed, in words; `None` without a code.
pub fn reason_text(i18n: &I18n, code: Option<ErrorCode>) -> Option<String> {
    let code = code?;
    let key = match code {
        ErrorCode::IllegalMove => "assistant-tool-reason-illegal-move",
        ErrorCode::InvalidPosition => "assistant-tool-reason-invalid-position",
        ErrorCode::PathNotFound => "assistant-tool-reason-path-not-found",
        ErrorCode::InvalidArguments => "assistant-tool-reason-invalid-arguments",
        ErrorCode::LimitExceeded => "assistant-tool-reason-limit-exceeded",
        ErrorCode::NotAvailable => "assistant-tool-reason-not-available",
        ErrorCode::ReadOnly => "assistant-tool-reason-read-only",
        ErrorCode::Cancelled => "assistant-tool-reason-cancelled",
        ErrorCode::OnlineLock => "assistant-tool-reason-online-lock",
        ErrorCode::EngineUnavailable => "assistant-tool-reason-engine-unavailable",
        ErrorCode::EngineFailed => "assistant-tool-reason-engine-failed",
        ErrorCode::Busy => "assistant-tool-reason-busy",
        other => {
            let mut args = FluentArgs::new();
            args.set("code", other.as_str());
            return Some(i18n.tr_args("assistant-tool-reason-other", &args));
        }
    };
    Some(i18n.tr(key))
}

/// The line of a tool call: its name and, when it failed, why. The summary
/// of the tool (English) goes only in a tooltip.
pub fn tool_line(i18n: &I18n, activity: &ToolActivity) -> String {
    let label = tool_label(i18n, &activity.name);
    if activity.ok {
        return label;
    }
    match reason_text(i18n, activity.code) {
        Some(reason) => {
            let mut args = FluentArgs::new();
            args.set("tool", label);
            args.set("reason", reason);
            i18n.tr_args("assistant-tool-failed", &args)
        }
        None => label,
    }
}

/// `provider · model`, or the provider and "no model chosen".
pub fn header_text(i18n: &I18n, view: &AssistantView<'_>) -> String {
    let mut args = FluentArgs::new();
    args.set("provider", preset_text(i18n, view.preset));
    let model = view.prefs.model.trim();
    if model.is_empty() {
        return i18n.tr_args("assistant-header-no-model", &args);
    }
    args.set("model", model.to_owned());
    i18n.tr_args("assistant-header-model", &args)
}

/// The badge of where the messages go, and its tooltip.
pub fn destination_text(i18n: &I18n, destination: &Destination) -> (String, Option<String>) {
    let mut args = FluentArgs::new();
    match destination {
        Destination::Local(host) => {
            args.set("host", host.clone());
            (
                i18n.tr_args("assistant-destination-local", &args),
                Some(i18n.tr("assistant-destination-local-tip")),
            )
        }
        Destination::Remote(host) => {
            args.set("host", host.clone());
            (
                i18n.tr_args("assistant-destination-remote", &args),
                Some(i18n.tr_args("assistant-destination-remote-tip", &args)),
            )
        }
        _ => (i18n.tr("assistant-destination-unset"), None),
    }
}

/// `Tokens: N in, M out`.
pub fn tokens_text(i18n: &I18n, view: &AssistantView<'_>) -> String {
    let mut args = FluentArgs::new();
    args.set("input", number(view.tokens.input));
    args.set("output", number(view.tokens.output));
    i18n.tr_args("assistant-tokens", &args)
}

/// The tooltip of the counters.
pub fn tokens_tip(i18n: &I18n, view: &AssistantView<'_>) -> String {
    let mut args = FluentArgs::new();
    args.set("input", number(view.tokens.input));
    args.set("output", number(view.tokens.output));
    args.set("cached", number(view.tokens.cached));
    i18n.tr_args("assistant-tokens-tip", &args)
}

fn number(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// The state of the API key of the chosen provider.
pub fn key_state_text(i18n: &I18n, view: &AssistantView<'_>, store: TokenStorePref) -> String {
    if !view.has_key_slot {
        return i18n.tr("assistant-key-not-needed");
    }
    if view.key_busy || view.key == KeyState::Unknown {
        return i18n.tr("assistant-key-checking");
    }
    if view.key == KeyState::Present {
        return i18n.tr(if matches!(store, TokenStorePref::File) {
            "assistant-key-saved-file"
        } else {
            "assistant-key-saved-keyring"
        });
    }
    let hint = i18n.tr(if view.key_required {
        "assistant-key-required"
    } else {
        "assistant-key-optional"
    });
    format!("{} {hint}", i18n.tr("assistant-key-absent"))
}

/// Why the panel invites to configure instead of showing the input.
pub fn invite_reason(i18n: &I18n, view: &AssistantView<'_>) -> String {
    if view.destination == Destination::Unset {
        return i18n.tr("assistant-invite-no-url");
    }
    if view.prefs.model.trim().is_empty() {
        return i18n.tr("assistant-invite-no-model");
    }
    let mut args = FluentArgs::new();
    args.set("provider", preset_text(i18n, view.preset));
    i18n.tr_args("assistant-invite-no-key", &args)
}

/// The privacy line of the settings: where the messages go (the address in
/// effect, not the draft).
pub fn privacy_text(i18n: &I18n, destination: &Destination) -> String {
    let mut args = FluentArgs::new();
    match destination {
        Destination::Local(host) | Destination::Remote(host) => {
            args.set("destination", host.clone());
            let line = i18n.tr_args("assistant-config-privacy", &args);
            if matches!(destination, Destination::Local(_)) {
                format!("{line} {}", i18n.tr("assistant-config-privacy-local"))
            } else {
                line
            }
        }
        _ => i18n.tr("assistant-config-privacy-unset"),
    }
}

/// The text of a number field that is not valid.
pub fn number_invalid_text(i18n: &I18n, min: u32, max: u32) -> String {
    let mut args = FluentArgs::new();
    args.set("min", i64::from(min));
    args.set("max", i64::from(max));
    i18n.tr_args("assistant-config-number-invalid", &args)
}

/// How many models the server listed.
pub fn models_found_text(i18n: &I18n, count: usize) -> String {
    let mut args = FluentArgs::new();
    args.set("count", i64::try_from(count).unwrap_or(i64::MAX));
    i18n.tr_args("assistant-config-models-found", &args)
}

/// The result of "Test connection" when it worked.
pub fn test_ok_text(i18n: &I18n, count: usize) -> String {
    let mut args = FluentArgs::new();
    args.set("count", i64::try_from(count).unwrap_or(i64::MAX));
    i18n.tr_args("assistant-config-test-ok", &args)
}
