//! The settings of the assistant panel (spec M10-3d, D4961): provider, address,
//! model, API key, limits and the privacy line. The text fields are drafts
//! applied on Enter or "Apply" (D4958): every change of provider, address or
//! model starts a new conversation.

use iced::widget::{
    checkbox, column, container, pick_list, row, scrollable, text, text_input, tooltip,
};
use iced::{Alignment, Element, Length};
use mychess_app::Message as AppMessage;
use mychess_app::assistant::{
    AssistantMessage, AssistantPreset, AssistantView, CONTEXT_TOKENS_RANGE, ConnectionStatus,
    Destination, EffortPref, KeyState, MAX_TOKENS_RANGE, MAX_TOOL_ROUNDS_RANGE,
};

use crate::i18n::I18n;
use crate::shell::Message;
use crate::theme;
use crate::windows::assistant_panel::{AssistantUi, AssistantUiMessage as U, bold, tipped};
use crate::windows::assistant_text::{
    effort_text, error_detail, error_text, key_state_text, models_found_text, number_invalid_text,
    preset_text, privacy_text, test_ok_text,
};
use crate::windows::panel_kit::Choice;

/// Id of the scrollable settings.
pub const ASSISTANT_CONFIG_ID: &str = "assistant-config";
/// Id of the list of providers.
pub const ASSISTANT_PRESET_ID: &str = "assistant-preset";
/// Id of the field of the address.
pub const ASSISTANT_URL_ID: &str = "assistant-url";
/// Id of the field of the model.
pub const ASSISTANT_MODEL_ID: &str = "assistant-model";
/// Id of the list of models of the server.
pub const ASSISTANT_MODELS_ID: &str = "assistant-models";
/// Id of the "List models" button.
pub const ASSISTANT_LIST_MODELS_ID: &str = "assistant-list-models";
/// Id of the "Apply" button.
pub const ASSISTANT_APPLY_ID: &str = "assistant-apply";
/// Id of the field of the API key.
pub const ASSISTANT_KEY_ID: &str = "assistant-key";
/// Id of the "Save key" button.
pub const ASSISTANT_KEY_SAVE_ID: &str = "assistant-key-save";
/// Id of the "Remove key" button.
pub const ASSISTANT_KEY_REMOVE_ID: &str = "assistant-key-remove";
/// Id of the field of the longest answer.
pub const ASSISTANT_MAX_TOKENS_ID: &str = "assistant-max-tokens";
/// Id of the field of the context window (Ollama only).
pub const ASSISTANT_CONTEXT_ID: &str = "assistant-context";
/// Id of the list of efforts.
pub const ASSISTANT_EFFORT_ID: &str = "assistant-effort";
/// Id of the checkbox of the fallback model.
pub const ASSISTANT_FALLBACK_ID: &str = "assistant-fallback";
/// Id of the checkbox that allows changing the game.
pub const ASSISTANT_ALLOW_EDITS_ID: &str = "assistant-allow-edits";
/// Id of the list of engines of the assistant.
pub const ASSISTANT_ENGINE_ID: &str = "assistant-engine";
/// Id of the field of the most tool rounds.
pub const ASSISTANT_MAX_ROUNDS_ID: &str = "assistant-max-rounds";
/// Id of the "Test connection" button.
pub const ASSISTANT_TEST_ID: &str = "assistant-test";
/// Id of the privacy line.
pub const ASSISTANT_PRIVACY_ID: &str = "assistant-privacy";

/// The text fields that take the keyboard (for the probe of the focus).
pub const FIELD_IDS: [&str; 7] = [
    crate::windows::assistant_panel::ASSISTANT_INPUT_ID,
    ASSISTANT_URL_ID,
    ASSISTANT_MODEL_ID,
    ASSISTANT_MAX_TOKENS_ID,
    ASSISTANT_MAX_ROUNDS_ID,
    ASSISTANT_CONTEXT_ID,
    ASSISTANT_KEY_ID,
];

fn ui(message: U) -> Message {
    Message::AssistantUi(message)
}

fn send(message: AssistantMessage) -> Message {
    Message::App(AppMessage::Assistant(message))
}

fn label<'a>(i18n: &I18n, key: &str) -> Element<'a, Message> {
    text(i18n.tr(key)).size(13).font(bold()).into()
}

fn muted<'a>(content: String) -> Element<'a, Message> {
    text(content).size(12).style(theme::muted_text).into()
}

fn with_tip<'a>(content: impl Into<Element<'a, Message>>, tip: String) -> Element<'a, Message> {
    tooltip(content, text(tip).size(12), tooltip::Position::Bottom)
        .style(theme::tooltip_box)
        .into()
}

fn field<'a>(
    id: &'static str,
    placeholder: &str,
    value: &str,
    edit: fn(String) -> U,
) -> Element<'a, Message> {
    text_input(placeholder, value)
        .id(id)
        .on_input(move |t| ui(edit(t)))
        .on_submit(ui(U::ApplyDrafts))
        .size(13)
        .padding([3, 6])
        .into()
}

fn provider<'a>(view: &AssistantView<'_>, i18n: &I18n) -> Element<'a, Message> {
    let options: Vec<Choice<AssistantPreset>> = AssistantPreset::ALL
        .into_iter()
        .map(|value| Choice {
            value,
            label: preset_text(i18n, value),
        })
        .collect();
    let current = Choice {
        value: view.preset,
        label: preset_text(i18n, view.preset),
    };
    let list = pick_list(options, Some(current), |c: Choice<AssistantPreset>| {
        ui(U::PickPreset(c.value))
    })
    .text_size(13);
    column![
        label(i18n, "assistant-config-preset"),
        with_tip(
            container(list).id(ASSISTANT_PRESET_ID),
            i18n.tr("assistant-config-preset-tip")
        ),
    ]
    .spacing(4)
    .into()
}

fn model<'a>(view: &AssistantView<'_>, state: &AssistantUi, i18n: &I18n) -> Element<'a, Message> {
    let no_server = view.destination == Destination::Unset;
    let mut page = column![
        label(i18n, "assistant-config-model"),
        row![
            field(
                ASSISTANT_MODEL_ID,
                &i18n.tr("assistant-config-model-placeholder"),
                &state.drafts.model,
                U::ModelEdit
            ),
            tipped(
                ASSISTANT_LIST_MODELS_ID,
                i18n.tr("assistant-config-list-models"),
                None,
                (!view.listing_models && !no_server).then(|| send(AssistantMessage::ListModels)),
                false,
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    ]
    .spacing(4);
    if view.listing_models {
        page = page.push(muted(i18n.tr("assistant-config-listing-models")));
    } else if !view.models.is_empty() {
        let selected = view
            .models
            .iter()
            .find(|m| **m == state.drafts.model)
            .cloned();
        page = page.push(
            container(
                pick_list(view.models.to_vec(), selected, |m: String| {
                    ui(U::PickModel(m))
                })
                .placeholder(i18n.tr("assistant-config-models-placeholder"))
                .text_size(13),
            )
            .id(ASSISTANT_MODELS_ID),
        );
        page = page.push(muted(models_found_text(i18n, view.models.len())));
    }
    page.into()
}

fn numbers<'a>(view: &AssistantView<'_>, state: &AssistantUi, i18n: &I18n) -> Element<'a, Message> {
    let tokens_ok = state
        .drafts
        .max_tokens
        .trim()
        .parse::<u32>()
        .is_ok_and(|n| MAX_TOKENS_RANGE.contains(&n));
    let rounds_ok = state
        .drafts
        .max_rounds
        .trim()
        .parse::<u32>()
        .is_ok_and(|n| MAX_TOOL_ROUNDS_RANGE.contains(&n));
    let mut page = column![
        label(i18n, "assistant-config-max-tokens"),
        with_tip(
            field(
                ASSISTANT_MAX_TOKENS_ID,
                "",
                &state.drafts.max_tokens,
                U::MaxTokensEdit
            ),
            i18n.tr("assistant-config-max-tokens-tip")
        ),
    ]
    .spacing(4);
    if !tokens_ok {
        page = page.push(
            text(number_invalid_text(
                i18n,
                *MAX_TOKENS_RANGE.start(),
                *MAX_TOKENS_RANGE.end(),
            ))
            .size(12)
            .style(theme::book_styles::danger_text),
        );
    }
    page = page.push(label(i18n, "assistant-config-max-rounds"));
    page = page.push(with_tip(
        field(
            ASSISTANT_MAX_ROUNDS_ID,
            "",
            &state.drafts.max_rounds,
            U::MaxRoundsEdit,
        ),
        i18n.tr("assistant-config-max-rounds-tip"),
    ));
    if !rounds_ok {
        page = page.push(
            text(number_invalid_text(
                i18n,
                *MAX_TOOL_ROUNDS_RANGE.start(),
                *MAX_TOOL_ROUNDS_RANGE.end(),
            ))
            .size(12)
            .style(theme::book_styles::danger_text),
        );
    }
    if view.preset == AssistantPreset::Ollama {
        let context_ok = state
            .drafts
            .context_tokens
            .trim()
            .parse::<u32>()
            .is_ok_and(|n| CONTEXT_TOKENS_RANGE.contains(&n));
        page = page.push(label(i18n, "assistant-config-context"));
        page = page.push(with_tip(
            field(
                ASSISTANT_CONTEXT_ID,
                "",
                &state.drafts.context_tokens,
                U::ContextEdit,
            ),
            i18n.tr("assistant-config-context-tip"),
        ));
        if !context_ok {
            page = page.push(
                text(number_invalid_text(
                    i18n,
                    *CONTEXT_TOKENS_RANGE.start(),
                    *CONTEXT_TOKENS_RANGE.end(),
                ))
                .size(12)
                .style(theme::book_styles::danger_text),
            );
        }
    }
    page.into()
}

fn key<'a>(
    view: &AssistantView<'_>,
    state: &AssistantUi,
    i18n: &I18n,
    store: mychess_app::online::TokenStorePref,
) -> Element<'a, Message> {
    let mut page = column![label(i18n, "assistant-config-key")].spacing(4);
    if !view.has_key_slot {
        return page.push(muted(i18n.tr("assistant-key-not-needed"))).into();
    }
    let input = text_input(
        &i18n.tr("assistant-config-key-placeholder"),
        state.key.expose(),
    )
    .id(ASSISTANT_KEY_ID)
    .secure(true)
    .on_input(|t| ui(U::KeyEdit(crate::windows::online_ui::Secret::new(t))))
    .on_submit(ui(U::SaveKey))
    .size(13)
    .padding([3, 6]);
    let can_save = !state.key.is_blank() && !view.key_busy;
    let can_remove = view.key == KeyState::Present && !view.key_busy;
    page = page.push(
        row![
            input,
            tipped(
                ASSISTANT_KEY_SAVE_ID,
                i18n.tr("assistant-config-key-save"),
                None,
                can_save.then(|| ui(U::SaveKey)),
                false,
            ),
            tipped(
                ASSISTANT_KEY_REMOVE_ID,
                i18n.tr("assistant-config-key-remove"),
                None,
                can_remove.then(|| send(AssistantMessage::RemoveKey)),
                false,
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    );
    page = page.push(text(key_state_text(i18n, view, store)).size(12));
    if let Some(error) = view.key_error {
        page = page.push(
            text(error_text(i18n, error))
                .size(12)
                .style(theme::book_styles::danger_text),
        );
    }
    page = page.push(muted(i18n.tr("assistant-config-key-hint")));
    page.into()
}

fn anthropic_only<'a>(view: &AssistantView<'_>, i18n: &I18n) -> Option<Element<'a, Message>> {
    if view.preset != AssistantPreset::Anthropic {
        return None;
    }
    let options: Vec<Choice<EffortPref>> = EffortPref::ALL
        .into_iter()
        .map(|value| Choice {
            value,
            label: effort_text(i18n, value),
        })
        .collect();
    let current = Choice {
        value: view.prefs.effort,
        label: effort_text(i18n, view.prefs.effort),
    };
    let list = pick_list(options, Some(current), |c: Choice<EffortPref>| {
        ui(U::Effort(c.value))
    })
    .text_size(13);
    let fallback = checkbox(view.prefs.server_fallback)
        .label(i18n.tr("assistant-config-fallback"))
        .size(15)
        .text_size(13)
        .on_toggle(|on| ui(U::Fallback(on)));
    Some(
        column![
            label(i18n, "assistant-config-effort"),
            with_tip(
                container(list).id(ASSISTANT_EFFORT_ID),
                i18n.tr("assistant-config-effort-tip")
            ),
            with_tip(
                container(fallback).id(ASSISTANT_FALLBACK_ID),
                i18n.tr("assistant-config-fallback-tip")
            ),
        ]
        .spacing(4)
        .into(),
    )
}

/// The choice of the engine `engine_analyze` uses when the model names none
/// (D5011): "default" (the analysis engine of the app) or one of the list.
fn engine<'a>(view: &AssistantView<'_>, i18n: &I18n) -> Element<'a, Message> {
    let default = Choice {
        value: String::new(),
        label: i18n.tr("assistant-config-engine-default"),
    };
    let mut options = vec![default.clone()];
    options.extend(view.engines.iter().map(|name| Choice {
        value: (*name).to_owned(),
        label: (*name).to_owned(),
    }));
    let current = options
        .iter()
        .find(|c| c.value.eq_ignore_ascii_case(&view.prefs.engine))
        .cloned()
        .unwrap_or_else(|| Choice {
            // A name that is no longer in the list stays visible.
            value: view.prefs.engine.clone(),
            label: view.prefs.engine.clone(),
        });
    let list = pick_list(options, Some(current), |c: Choice<String>| {
        ui(U::PickEngine(c.value))
    })
    .text_size(13);
    column![
        label(i18n, "assistant-config-engine"),
        with_tip(
            container(list).id(ASSISTANT_ENGINE_ID),
            i18n.tr("assistant-config-engine-tip")
        ),
    ]
    .spacing(4)
    .into()
}

fn connection<'a>(view: &AssistantView<'_>, i18n: &I18n) -> Element<'a, Message> {
    let testing = *view.connection == ConnectionStatus::Testing;
    let mut page = column![tipped(
        ASSISTANT_TEST_ID,
        i18n.tr("assistant-config-test"),
        None,
        (!testing && view.destination != Destination::Unset)
            .then(|| send(AssistantMessage::TestConnection)),
        false,
    )]
    .spacing(4);
    match view.connection {
        ConnectionStatus::Testing => {
            page = page.push(muted(i18n.tr("assistant-config-testing")));
        }
        ConnectionStatus::Ok { models } => {
            page = page.push(text(test_ok_text(i18n, *models)).size(12));
        }
        ConnectionStatus::Failed(error) => {
            page = page.push(
                text(error_text(i18n, error))
                    .size(12)
                    .style(theme::book_styles::danger_text),
            );
            if let Some(detail) = error_detail(i18n, error) {
                page = page.push(muted(detail));
            }
        }
        _ => {}
    }
    page.into()
}

/// The settings section for `view`.
pub fn view<'a>(
    view: &AssistantView<'_>,
    state: &AssistantUi,
    i18n: &I18n,
    undo_label: &str,
    store: mychess_app::online::TokenStorePref,
) -> Element<'a, Message> {
    let applied = state.drafts.applied(view.prefs);
    let changed = applied.as_ref().is_some_and(|next| next != view.prefs);
    let mut body = column![
        text(i18n.tr("assistant-config-title"))
            .size(14)
            .font(bold()),
        provider(view, i18n),
        label(i18n, "assistant-config-base-url"),
        field(
            ASSISTANT_URL_ID,
            &i18n.tr("assistant-config-base-url-placeholder"),
            &state.drafts.base_url,
            U::UrlEdit
        ),
        model(view, state, i18n),
        tipped(
            ASSISTANT_APPLY_ID,
            i18n.tr("assistant-config-apply"),
            None,
            changed.then(|| ui(U::ApplyDrafts)),
            changed,
        ),
        muted(i18n.tr("assistant-config-restart-note")),
        key(view, state, i18n, store),
        numbers(view, state, i18n),
    ]
    .spacing(10)
    .padding([0, 4]);
    if let Some(extra) = anthropic_only(view, i18n) {
        body = body.push(extra);
    }
    let mut args = fluent_bundle::FluentArgs::new();
    args.set("undo", undo_label.to_owned());
    let allow = checkbox(view.prefs.allow_game_edits)
        .label(i18n.tr("assistant-config-allow-edits"))
        .size(15)
        .text_size(13)
        .on_toggle(|on| ui(U::AllowEdits(on)));
    body = body.push(with_tip(
        container(allow).id(ASSISTANT_ALLOW_EDITS_ID),
        i18n.tr_args("assistant-config-allow-edits-tip", &args),
    ));
    body = body.push(engine(view, i18n));
    body = body.push(connection(view, i18n));
    body =
        body.push(container(muted(privacy_text(i18n, &view.destination))).id(ASSISTANT_PRIVACY_ID));
    scrollable(body)
        .id(ASSISTANT_CONFIG_ID)
        .height(Length::Fill)
        .width(Length::Fill)
        .into()
}
