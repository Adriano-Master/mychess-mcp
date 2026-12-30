//! The MCP resources (spec section 8, D4738): the PGN of a study, of one of
//! its chapters and of a game of a database, plus the annotation guide.
//!
//! The three PGN resources are templates (`resources/templates/list`); the
//! guide is a fixed resource (`resources/list`). There are no subscriptions
//! in the v1: `subscriptions/listen` belongs to the live mode (M10-2).
//!
//! A resource is addressed by a `mychess://` URI and nothing else: the ids in
//! it are the same `study_id` and `base_id` the tools use, so no path of the
//! user's computer ever appears in a URI (D4707). The PGN itself comes from
//! `mychess_app::llm_tools::export`, which the `study_export` tool shares.

use mychess_app::llm_tools::{
    CallError, ErrorCode, ToolContext, ToolError, call_async, export, window,
};
use rmcp::ErrorData;
use rmcp::model::{
    CacheScope, ListResourceTemplatesResult, ListResourcesResult, ReadResourceResult, Resource,
    ResourceContents, ResourceTemplate,
};

use crate::text::ANNOTATION_GUIDE;

/// The scheme of every resource of this server.
const SCHEME: &str = "mychess://";

/// URI of the state of the window, which only the live mode serves (spec
/// M10-2 section 8, D5120). It has a scheme of its own, because it is not a
/// file of the user: it is what the window is showing right now.
pub(super) const LIVE_STATE_URI: &str = "live://state";

/// URI of the annotation guide.
const GUIDE_URI: &str = "mychess://guides/annotation";

/// Media type of a PGN resource (spec section 8).
const PGN_MIME: &str = "application/vnd.chess-pgn";

/// Media type of the annotation guide.
const MARKDOWN_MIME: &str = "text/markdown";

/// Media type of the state of the window.
const JSON_MIME: &str = "application/json";

/// How long a client may treat a listing or the guide as fresh, in
/// milliseconds (SEP-2549): both are compiled into the binary, so they
/// cannot change while the server runs.
const STATIC_TTL_MS: u64 = 3_600_000;

/// How long the PGN of a database game stays fresh: databases are read-only
/// here (D4710), but the file itself could be replaced on disk.
const GAME_TTL_MS: u64 = 60_000;

/// How long the PGN of a study stays fresh: never, because the study tools
/// rewrite it (spec section 8).
const STUDY_TTL_MS: u64 = 0;

/// Longest piece of a client URI that goes into an error message.
const MAX_URI_CHARS: usize = 200;

/// What a `mychess://` URI names.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ResourceRef {
    /// The PGN of a whole study.
    Study { study_id: String },
    /// The PGN of one chapter, counted from 1.
    Chapter { study_id: String, chapter: u32 },
    /// The PGN of one game of a database, counted from 1.
    Game { base_id: String, number: u32 },
    /// The annotation guide.
    AnnotationGuide,
    /// The state of the MyChess window (live mode only).
    LiveState,
}

/// A positive number as a URI writes it: ASCII digits only, no sign, no
/// space and no leading zero, so one game has exactly one URI.
fn number_of(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if text.starts_with('0') {
        return None;
    }
    text.parse().ok()
}

/// What `uri` names, or `None` when it is not a resource of this server.
/// Percent-escapes are refused instead of decoded: study and database ids
/// never need them.
fn parse_uri(uri: &str) -> Option<ResourceRef> {
    if uri == LIVE_STATE_URI {
        return Some(ResourceRef::LiveState);
    }
    let rest = uri.strip_prefix(SCHEME)?;
    if rest.contains(['%', '?', '#']) {
        return None;
    }
    let parts: Vec<&str> = rest.split('/').collect();
    match parts.as_slice() {
        ["studies", id] if !id.is_empty() => Some(ResourceRef::Study {
            study_id: (*id).to_owned(),
        }),
        ["studies", id, "chapters", chapter] if !id.is_empty() => Some(ResourceRef::Chapter {
            study_id: (*id).to_owned(),
            chapter: number_of(chapter)?,
        }),
        ["bases", id, "games", number] if !id.is_empty() => Some(ResourceRef::Game {
            base_id: (*id).to_owned(),
            number: number_of(number)?,
        }),
        ["guides", "annotation"] => Some(ResourceRef::AnnotationGuide),
        _ => None,
    }
}

/// `text` cut to `limit` characters, for an error message about a URI the
/// client wrote.
fn clip(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    text.chars().take(limit).collect::<String>() + "..."
}

/// A tool error as a protocol error: a resource read has no `isError`
/// result, so what a tool would report to the model becomes the JSON-RPC
/// error of the read. An unknown id is `resource_not_found` (the SDK turns
/// it into `invalid_params` for 2026-07-28 peers); anything else is an
/// internal error. The structured body travels in `data`, so the client
/// still sees the stable code.
fn read_error(error: &ToolError) -> ErrorData {
    let data = serde_json::to_value(error.body()).ok();
    let message = error.summary();
    match error.code() {
        ErrorCode::UnknownStudy
        | ErrorCode::UnknownChapter
        | ErrorCode::UnknownBase
        | ErrorCode::InvalidArguments
        | ErrorCode::NotConfigured => ErrorData::resource_not_found(message, data),
        _ => ErrorData::internal_error(message, data),
    }
}

/// The fixed resources (spec section 8): the annotation guide, plus the
/// state of the window where there is one (spec M10-2, D5120).
pub(super) fn list(live: bool) -> ListResourcesResult {
    let mut items = vec![
        Resource::new(GUIDE_URI, "annotation-guide")
            .with_title("Annotation guide")
            .with_description(
                "How to annotate a study: the glyphs (NAGs) the tools accept, the colours of arrows and squares, what a comment may hold, and the rule that moves inside a comment are written in English SAN.",
            )
            .with_mime_type(MARKDOWN_MIME)
            .with_size(annotation_guide_size()),
    ];
    if live {
        items.push(
            Resource::new(LIVE_STATE_URI, "window-state")
                .with_title("State of the MyChess window")
                .with_description(
                    "What the open MyChess window is showing: the headers of the game, the position, the size of the main line, whether there are unsaved changes, the open databases and the visible panels. The same answer window_state gives, for clients that prefer a resource to a tool.",
                )
                .with_mime_type(JSON_MIME),
        );
    }
    // The listing itself is fixed; the state of the window is read fresh
    // every time, which `read` says with a TTL of its own.
    ListResourcesResult::with_all_items(items)
        .with_ttl_ms(STATIC_TTL_MS)
        .with_cache_scope(CacheScope::Private)
}

/// The size of the guide in bytes, for the listing.
fn annotation_guide_size() -> u64 {
    u64::try_from(ANNOTATION_GUIDE.len()).unwrap_or(u64::MAX)
}

/// The resource templates (spec section 8): the PGN of a study, of a chapter
/// and of a game of a database.
pub(super) fn templates() -> ListResourceTemplatesResult {
    ListResourceTemplatesResult::with_all_items(vec![
        ResourceTemplate::new("mychess://studies/{study_id}", "study-pgn")
            .with_title("Study as PGN")
            .with_description(
                "The whole study as PGN, one game per chapter, in chapter order. study_id is the id study_list returns.",
            )
            .with_mime_type(PGN_MIME),
        ResourceTemplate::new(
            "mychess://studies/{study_id}/chapters/{chapter}",
            "study-chapter-pgn",
        )
        .with_title("Study chapter as PGN")
        .with_description("One chapter of a study as PGN. chapter counts from 1.")
        .with_mime_type(PGN_MIME),
        ResourceTemplate::new("mychess://bases/{base_id}/games/{number}", "database-game-pgn")
            .with_title("Database game as PGN")
            .with_description(
                "One game of a database as PGN, with its headers. base_id is the id db_list returns and number counts from 1.",
            )
            .with_mime_type(PGN_MIME),
    ])
    .with_ttl_ms(STATIC_TTL_MS)
    .with_cache_scope(CacheScope::Private)
}

/// Reads the resource `uri` over the studies and databases of `ctx`.
///
/// # Errors
///
/// `resource_not_found` for a URI this server does not serve and for an
/// unknown study, chapter, base or game number; an internal error when the
/// files cannot be read.
pub(super) async fn read(
    ctx: &ToolContext,
    uri: &str,
    live: bool,
) -> Result<ReadResourceResult, ErrorData> {
    let target = parse_uri(uri).filter(|target| live || *target != ResourceRef::LiveState);
    let Some(target) = target else {
        return Err(ErrorData::resource_not_found(
            format!("No resource is named {}.", clip(uri, MAX_URI_CHARS)),
            None,
        ));
    };
    let (text, mime, ttl) = match target {
        ResourceRef::AnnotationGuide => (ANNOTATION_GUIDE.to_owned(), MARKDOWN_MIME, STATIC_TTL_MS),
        ResourceRef::Study { study_id } => (
            export::study_pgn_async(ctx, &study_id, None)
                .await
                .map_err(|error| read_error(&error))?,
            PGN_MIME,
            STUDY_TTL_MS,
        ),
        ResourceRef::Chapter { study_id, chapter } => (
            export::study_pgn_async(ctx, &study_id, Some(chapter))
                .await
                .map_err(|error| read_error(&error))?,
            PGN_MIME,
            STUDY_TTL_MS,
        ),
        // The state is never cached: the user is moving the board.
        ResourceRef::LiveState => (window_state(ctx).await?, JSON_MIME, 0),
        ResourceRef::Game { base_id, number } => (
            export::game_pgn_async(ctx, &base_id, number)
                .await
                .map_err(|error| read_error(&error))?,
            PGN_MIME,
            GAME_TTL_MS,
        ),
    };
    Ok(
        ReadResourceResult::new(vec![ResourceContents::TextResourceContents {
            uri: uri.to_owned(),
            mime_type: Some(mime.to_owned()),
            text,
            meta: None,
        }])
        .with_ttl_ms(ttl)
        .with_cache_scope(CacheScope::Private),
    )
}

/// The state of the window as JSON, straight from the `window_state` tool:
/// one answer, whether the client asked for the tool or for the resource.
async fn window_state(ctx: &ToolContext) -> Result<String, ErrorData> {
    let output = call_async(ctx, window::STATE_NAME, &serde_json::json!({}))
        .await
        .map_err(|error| match error {
            CallError::Tool(error) => read_error(&error),
            // `CallError` is non-exhaustive: an unknown kind is still a
            // failed read.
            _ => ErrorData::internal_error("the window could not be read", None),
        })?;
    serde_json::to_string_pretty(&output.structured).map_err(|error| {
        ErrorData::internal_error(
            format!("cannot write the state of the window: {error}"),
            None,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_study_uri_names_the_study_and_a_chapter_uri_its_chapter() {
        assert_eq!(
            parse_uri("mychess://studies/najdorf"),
            Some(ResourceRef::Study {
                study_id: "najdorf".to_owned()
            })
        );
        assert_eq!(
            parse_uri("mychess://studies/najdorf/chapters/2"),
            Some(ResourceRef::Chapter {
                study_id: "najdorf".to_owned(),
                chapter: 2
            })
        );
    }

    #[test]
    fn a_game_uri_names_the_base_and_the_number() {
        assert_eq!(
            parse_uri("mychess://bases/twic/games/1234"),
            Some(ResourceRef::Game {
                base_id: "twic".to_owned(),
                number: 1234
            })
        );
    }

    #[test]
    fn the_state_of_the_window_has_a_scheme_of_its_own() {
        assert_eq!(parse_uri(LIVE_STATE_URI), Some(ResourceRef::LiveState));
        // Nothing else of the live scheme is a resource.
        for uri in ["live://", "live://state/", "live://other", "live:state"] {
            assert_eq!(parse_uri(uri), None, "{uri}");
        }
    }

    #[test]
    fn only_a_host_with_a_window_lists_the_state() {
        let names: Vec<String> = list(false)
            .resources
            .iter()
            .map(|resource| resource.name.clone())
            .collect();
        assert_eq!(names, ["annotation-guide"]);
        let names: Vec<String> = list(true)
            .resources
            .iter()
            .map(|resource| resource.name.clone())
            .collect();
        assert_eq!(names, ["annotation-guide", "window-state"]);
    }

    #[test]
    fn the_guide_has_one_fixed_uri() {
        assert_eq!(
            parse_uri(GUIDE_URI),
            Some(ResourceRef::AnnotationGuide),
            "the listed URI must parse back"
        );
    }

    #[test]
    fn anything_else_names_no_resource() {
        for uri in [
            "",
            "mychess://",
            "mychess://studies",
            "mychess://studies/",
            "mychess://studies/x/chapters",
            "mychess://studies/x/chapters/0",
            "mychess://studies/x/chapters/01",
            "mychess://studies/x/chapters/-1",
            "mychess://studies/x/chapters/2/extra",
            "mychess://bases/twic/games/x",
            "mychess://bases/twic/games/4294967296",
            "mychess://guides/annotation/extra",
            "mychess://guides/other",
            "file:///etc/passwd",
            "mychess://studies/..%2F..%2Fetc",
            "mychess://studies/x?y=1",
        ] {
            assert_eq!(parse_uri(uri), None, "{uri}");
        }
    }

    #[test]
    fn the_templates_and_the_listing_are_private_and_cacheable() {
        let resources = list(false);
        assert_eq!(resources.resources.len(), 1);
        assert_eq!(resources.cache_scope, Some(CacheScope::Private));
        assert_eq!(resources.ttl_ms, Some(STATIC_TTL_MS));
        let templates = templates();
        assert_eq!(templates.resource_templates.len(), 3);
        assert_eq!(templates.cache_scope, Some(CacheScope::Private));
    }

    #[test]
    fn an_unknown_study_reads_as_resource_not_found() {
        let error = read_error(&ToolError::new(ErrorCode::UnknownStudy, "no such study"));
        assert_eq!(error.code, rmcp::model::ErrorCode::RESOURCE_NOT_FOUND);
        assert!(error.data.is_some(), "the stable code travels in data");
        let error = read_error(&ToolError::new(ErrorCode::CorruptFile, "broken"));
        assert_eq!(error.code, rmcp::model::ErrorCode::INTERNAL_ERROR);
    }

    #[test]
    fn long_uris_are_clipped_in_messages() {
        let long = "a".repeat(500);
        assert_eq!(clip(&long, 10), "aaaaaaaaaa...");
        assert_eq!(clip("short", 10), "short");
    }
}
