//! Presets (spec 4.1, D4921).

use mychess_llm::{ApiKey, Error, KeyPolicy, PRESETS, ProviderKind, preset};
use pretty_assertions::assert_eq;

#[test]
fn m10_3b_the_six_presets_match_the_table_in_order() {
    let table = [
        (
            "anthropic",
            ProviderKind::Anthropic,
            "https://api.anthropic.com",
            KeyPolicy::Required,
        ),
        (
            "ollama",
            ProviderKind::Ollama,
            "http://localhost:11434",
            KeyPolicy::None,
        ),
        (
            "lmstudio",
            ProviderKind::OpenAiCompatible,
            "http://localhost:1234/v1",
            KeyPolicy::None,
        ),
        (
            "openai",
            ProviderKind::OpenAiCompatible,
            "https://api.openai.com/v1",
            KeyPolicy::Required,
        ),
        (
            "openrouter",
            ProviderKind::OpenAiCompatible,
            "https://openrouter.ai/api/v1",
            KeyPolicy::Required,
        ),
        (
            "custom",
            ProviderKind::OpenAiCompatible,
            "",
            KeyPolicy::Optional,
        ),
    ];
    assert_eq!(PRESETS.len(), table.len());
    for (listed, (id, kind, url, key)) in PRESETS.iter().zip(table) {
        assert_eq!(listed.id, id);
        assert_eq!(
            (listed.kind, listed.base_url, listed.key),
            (kind, url, key),
            "{id}"
        );
        assert_eq!(listed.requires_key(), key == KeyPolicy::Required, "{id}");
        assert_eq!(preset(id), Some(listed));
        assert_ne!(listed.name, "");
    }
}

#[test]
fn m10_3b_initial_models_only_anthropic_has_one() {
    for p in PRESETS {
        if p.id == "anthropic" {
            assert_eq!(p.model, "claude-opus-5-5");
        } else {
            assert_eq!(p.model, "", "{}", p.id);
        }
    }
}

#[test]
fn m10_3b_unknown_or_oddly_cased_ids_are_none() {
    for id in [
        "",
        "x",
        "Anthropic",
        "OLLAMA",
        " ollama",
        "ollama ",
        "open ai",
    ] {
        assert_eq!(preset(id), None, "{id:?}");
    }
}

#[test]
fn m10_3b_ids_are_unique() {
    let mut ids: Vec<&str> = PRESETS.iter().map(|p| p.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), PRESETS.len());
}

#[test]
fn m10_3b_preset_endpoints_validate_and_the_custom_one_needs_a_url() {
    for p in PRESETS {
        let with_key = p.endpoint(Some(ApiKey::new("k")));
        assert_eq!(with_key.kind, p.kind);
        assert_eq!(with_key.base_url, p.base_url);
        assert_eq!(with_key.model, p.model);
        assert!(with_key.api_key.is_some());
        if p.id == "custom" {
            assert!(matches!(
                with_key.validate(),
                Err(Error::InvalidEndpoint { .. })
            ));
        } else {
            // Local presets use loopback, so a key is allowed over plain http.
            assert_eq!(with_key.validate(), Ok(()), "{}", p.id);
            assert_eq!(p.endpoint(None).validate(), Ok(()), "{}", p.id);
        }
    }
}
