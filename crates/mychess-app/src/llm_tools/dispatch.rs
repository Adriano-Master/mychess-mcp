//! The generic tool interface: [`specs`] publishes the tools, [`call`] runs one
//! by name with JSON arguments (D4906). Hosts that do not use the `rmcp` macros
//! (the in-app assistant) use only this.

use schemars::JsonSchema;
use schemars::generate::SchemaSettings;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::catalog::{CATALOG, Exposure, MAX_DESCRIPTION_CHARS, clip_chars};
use super::chapter::{
    self, AnnotationsApplied, ChapterAddMovesParams, ChapterAnnotateParams, ChapterCreateParams,
    ChapterCreated, ChapterEditParams, ChapterEdited, MovesAdded,
};
use super::context::ToolContext;
use super::db::{
    self, BaseInfo, BaseListing, DbGetGameParams, DbInfoParams, DbListParams, DbResultsParams,
    DbSearchHeaderParams, DbSearchMovesParams, DbSearchPatternParams, DbSearchPositionParams,
    GameDetail, PlayerProfile, PlayerProfileParams, ResultsPage, SearchOutcome,
};
use super::endgame::{self, EndgameProbeParams, EndgameReport};
use super::engine::{self, EngineAnalysis, EngineAnalyzeParams, EngineListParams, EngineListing};
use super::error::{CallError, ErrorCode, ToolError};
use super::export::{self, StudyExport, StudyExportParams};
use super::jobs::{self, JobCancelParams, JobCancelled, JobReport, JobStatusParams};
use super::node;
use super::opening::{
    self, NoveltyAnswer, OpeningExploreParams, OpeningIdentification, OpeningIdentifyParams,
    OpeningNoveltyParams, OpeningTree,
};
use super::position::{
    self, MovesValidateParams, MovesValidation, PositionDescribeParams, PositionDescription,
};
use super::review::{self, GameReviewParams, ReviewStarted};
use super::study::{
    self, StudyCreateParams, StudyCreated, StudyGetParams, StudyListParams, StudyListing, StudyView,
};
use super::window::{
    self, BoardShowParams, GameOpenParams, PaneShowParams, StudyOpenParams, WindowStateParams,
};

/// Longest part of a `serde_json` message that goes into an error, in characters.
const MAX_SERDE_MESSAGE_CHARS: usize = 300;

/// What a host needs to offer one tool to a model.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolSpec {
    /// The tool name (`<domain>_<verb>`).
    pub name: String,
    /// What the tool does and how to call it (at most [`MAX_DESCRIPTION_CHARS`]).
    pub description: String,
    /// JSON Schema (2020-12) of the arguments: an object schema without
    /// top-level `title` and `description`, as `tools/list` publishes it.
    pub input_schema: Value,
}

/// The outcome of a successful [`call`].
#[derive(Debug, Clone, PartialEq)]
pub struct ToolOutput {
    /// A short text for the model (at most `MAX_SUMMARY_BYTES`).
    pub summary: String,
    /// The full result as JSON.
    pub structured: Value,
}

/// The input schema of `T`, built exactly as the MCP server publishes it:
/// draft 2020-12 with the top-level `title` and `description` removed.
fn input_schema<T: JsonSchema>() -> Value {
    let schema = SchemaSettings::draft2020_12()
        .into_generator()
        .into_root_schema_for::<T>();
    let mut value = serde_json::to_value(schema).unwrap_or(Value::Null);
    if let Value::Object(object) = &mut value {
        object.remove("title");
        object.remove("description");
    }
    value
}

#[allow(clippy::too_many_lines)] // one flat match over every tool reads best
fn spec_of(name: &str) -> Option<ToolSpec> {
    let (description, schema) = match name {
        position::DESCRIBE_NAME => (
            position::DESCRIBE_DESCRIPTION,
            input_schema::<PositionDescribeParams>(),
        ),
        position::VALIDATE_NAME => (
            position::VALIDATE_DESCRIPTION,
            input_schema::<MovesValidateParams>(),
        ),
        engine::LIST_NAME => (engine::LIST_DESCRIPTION, input_schema::<EngineListParams>()),
        engine::ANALYZE_NAME => (
            engine::ANALYZE_DESCRIPTION,
            input_schema::<EngineAnalyzeParams>(),
        ),
        db::LIST_NAME => (db::LIST_DESCRIPTION, input_schema::<DbListParams>()),
        db::INFO_NAME => (db::INFO_DESCRIPTION, input_schema::<DbInfoParams>()),
        db::SEARCH_HEADER_NAME => (
            db::SEARCH_HEADER_DESCRIPTION,
            input_schema::<DbSearchHeaderParams>(),
        ),
        db::SEARCH_POSITION_NAME => (
            db::SEARCH_POSITION_DESCRIPTION,
            input_schema::<DbSearchPositionParams>(),
        ),
        db::SEARCH_MOVES_NAME => (
            db::SEARCH_MOVES_DESCRIPTION,
            input_schema::<DbSearchMovesParams>(),
        ),
        db::SEARCH_PATTERN_NAME => (
            db::SEARCH_PATTERN_DESCRIPTION,
            input_schema::<DbSearchPatternParams>(),
        ),
        db::RESULTS_NAME => (db::RESULTS_DESCRIPTION, input_schema::<DbResultsParams>()),
        db::GET_GAME_NAME => (db::GET_GAME_DESCRIPTION, input_schema::<DbGetGameParams>()),
        db::PROFILE_NAME => (
            db::PROFILE_DESCRIPTION,
            input_schema::<PlayerProfileParams>(),
        ),
        opening::EXPLORE_NAME => (
            opening::EXPLORE_DESCRIPTION,
            input_schema::<OpeningExploreParams>(),
        ),
        opening::NOVELTY_NAME => (
            opening::NOVELTY_DESCRIPTION,
            input_schema::<OpeningNoveltyParams>(),
        ),
        opening::IDENTIFY_NAME => (
            opening::IDENTIFY_DESCRIPTION,
            input_schema::<OpeningIdentifyParams>(),
        ),
        endgame::PROBE_NAME => (
            endgame::PROBE_DESCRIPTION,
            input_schema::<EndgameProbeParams>(),
        ),
        study::CREATE_NAME => (
            study::CREATE_DESCRIPTION,
            input_schema::<StudyCreateParams>(),
        ),
        study::LIST_NAME => (study::LIST_DESCRIPTION, input_schema::<StudyListParams>()),
        study::GET_NAME => (study::GET_DESCRIPTION, input_schema::<StudyGetParams>()),
        chapter::CREATE_NAME => (
            chapter::CREATE_DESCRIPTION,
            input_schema::<ChapterCreateParams>(),
        ),
        chapter::ADD_MOVES_NAME => (
            chapter::ADD_MOVES_DESCRIPTION,
            input_schema::<ChapterAddMovesParams>(),
        ),
        chapter::ANNOTATE_NAME => (
            chapter::ANNOTATE_DESCRIPTION,
            input_schema::<ChapterAnnotateParams>(),
        ),
        chapter::EDIT_NAME => (
            chapter::EDIT_DESCRIPTION,
            input_schema::<ChapterEditParams>(),
        ),
        export::NAME => (export::DESCRIPTION, input_schema::<StudyExportParams>()),
        review::NAME => (review::DESCRIPTION, input_schema::<GameReviewParams>()),
        jobs::STATUS_NAME => (jobs::STATUS_DESCRIPTION, input_schema::<JobStatusParams>()),
        jobs::CANCEL_NAME => (jobs::CANCEL_DESCRIPTION, input_schema::<JobCancelParams>()),
        window::STATE_NAME => (
            window::STATE_DESCRIPTION,
            input_schema::<WindowStateParams>(),
        ),
        window::BOARD_SHOW_NAME => (
            window::BOARD_SHOW_DESCRIPTION,
            input_schema::<BoardShowParams>(),
        ),
        window::STUDY_OPEN_NAME => (
            window::STUDY_OPEN_DESCRIPTION,
            input_schema::<StudyOpenParams>(),
        ),
        window::GAME_OPEN_NAME => (
            window::GAME_OPEN_DESCRIPTION,
            input_schema::<GameOpenParams>(),
        ),
        window::PANE_SHOW_NAME => (
            window::PANE_SHOW_DESCRIPTION,
            input_schema::<PaneShowParams>(),
        ),
        _ => return None,
    };
    debug_assert!(description.chars().count() <= MAX_DESCRIPTION_CHARS);
    Some(ToolSpec {
        name: name.to_owned(),
        description: description.to_owned(),
        input_schema: schema,
    })
}

/// The tools `exposure` allows, in catalog order, with the same name,
/// description and input schema `tools/list` publishes.
#[must_use]
pub fn specs(exposure: &Exposure) -> Vec<ToolSpec> {
    CATALOG
        .iter()
        .filter(|tool| exposure.allows(tool))
        .filter_map(|tool| spec_of(tool.name))
        .collect()
}

fn invalid_arguments(message: String) -> ToolError {
    ToolError::new(ErrorCode::InvalidArguments, message)
}

pub(crate) fn parse_arguments<T: DeserializeOwned>(arguments: &Value) -> Result<T, ToolError> {
    // A call without arguments is an empty object, as in MCP.
    let empty = Value::Object(serde_json::Map::new());
    let arguments = if arguments.is_null() {
        &empty
    } else {
        arguments
    };
    T::deserialize(arguments).map_err(|error| {
        invalid_arguments(format!(
            "The arguments do not match the tool: {}",
            clip_chars(&error.to_string(), MAX_SERDE_MESSAGE_CHARS)
        ))
        .with_hint("Check the input schema of the tool and send an object with its fields.")
    })
}

/// Refuses a `moves` array above [`position::MAX_MOVES`] before it is copied
/// into typed parameters, with the error the later validation would give.
pub(crate) fn check_moves_ceiling(arguments: &Value) -> Result<(), ToolError> {
    if let Some(Value::Array(moves)) = arguments.get("moves") {
        position::check_move_count(moves.len())?;
    }
    // The path of a `node` is a list of moves too, and it is counted before
    // the arguments are copied, exactly like `moves` (D4712).
    if let Some(Value::Array(path)) = arguments.pointer("/node/path") {
        position::check_move_count(path.len())?;
    }
    Ok(())
}

pub(super) fn output_of<T: Serialize>(
    result: &T,
    summary: impl FnOnce(&T) -> String,
) -> Result<ToolOutput, ToolError> {
    let structured = serde_json::to_value(result)
        .map_err(|_| ToolError::new(ErrorCode::Io, "cannot serialize the result"))?;
    Ok(ToolOutput {
        summary: summary(result),
        structured,
    })
}

/// Runs the tool `name` with `arguments` (a JSON object; `null` counts as an
/// empty one).
///
/// # Errors
///
/// A [`CallError`] holding a [`ToolError`]: `invalid_arguments` for an unknown
/// name (the hint lists the valid ones) or arguments that do not match the
/// input schema, or whatever error the tool itself reports.
///
/// The host must bound the total size of `arguments` before calling (the MCP
/// server does it in the transport; the assistant through the 8 MiB body
/// limit of `mychess-llm`). Here only the `moves` list is capped, before it is
/// copied, so a huge list is refused without allocating for it.
pub fn call(name: &str, arguments: &Value) -> Result<ToolOutput, CallError> {
    match name {
        position::DESCRIBE_NAME => {
            check_moves_ceiling(arguments)?;
            let params: PositionDescribeParams = parse_arguments(arguments)?;
            let result = position::describe(&params)?;
            Ok(output_of(&result, PositionDescription::summary)?)
        }
        position::VALIDATE_NAME => {
            check_moves_ceiling(arguments)?;
            let params: MovesValidateParams = parse_arguments(arguments)?;
            let result = position::validate(&params)?;
            Ok(output_of(&result, MovesValidation::summary)?)
        }
        name if needs_context(name, arguments) => Err(ToolError::new(
            ErrorCode::NotAvailable,
            "This tool needs an execution context.",
        )
        .with_hint("Call it through `call_async` with a `ToolContext`.")
        .into()),
        _ => {
            let names: Vec<&str> = CATALOG.iter().map(|tool| tool.name).collect();
            Err(
                invalid_arguments(format!("Unknown tool `{}`.", clip_chars(name, 100)))
                    .with_hint(format!("Valid tool names: {}.", names.join(", ")))
                    .into(),
            )
        }
    }
}

/// Whether the call `name` with `arguments` only answers through
/// [`call_async`], with a [`ToolContext`]: the engine tools, which run a
/// program, the database tools, which read the bases the host resolved, and
/// any call whose position is a study `node` (D4752). [`call`] refuses those
/// with `not_available` or `not_configured`.
#[must_use]
pub fn needs_context(name: &str, arguments: &Value) -> bool {
    // A `node` names a position inside a study, which only the host can read.
    if arguments.get("node").is_some_and(|node| !node.is_null()) {
        return true;
    }
    // Every window tool goes through the bridge of the context (D5170).
    if window::is_window_tool(name) {
        return true;
    }
    matches!(
        name,
        engine::LIST_NAME
            | engine::ANALYZE_NAME
            | db::LIST_NAME
            | db::INFO_NAME
            | db::SEARCH_HEADER_NAME
            | db::SEARCH_POSITION_NAME
            | db::SEARCH_MOVES_NAME
            | db::SEARCH_PATTERN_NAME
            | db::RESULTS_NAME
            | db::GET_GAME_NAME
            | db::PROFILE_NAME
            | opening::EXPLORE_NAME
            | opening::NOVELTY_NAME
            | opening::IDENTIFY_NAME
            | endgame::PROBE_NAME
            | study::CREATE_NAME
            | study::LIST_NAME
            | study::GET_NAME
            | chapter::CREATE_NAME
            | chapter::ADD_MOVES_NAME
            | chapter::ANNOTATE_NAME
            | chapter::EDIT_NAME
            | export::NAME
            | review::NAME
            | jobs::STATUS_NAME
            | jobs::CANCEL_NAME
    )
}

/// Runs the tool `name` with `arguments` like [`call`], and also the tools
/// that need a [`ToolContext`] ([`needs_context`]).
///
/// Dropping the future cancels the call; for `engine_analyze` that stops the
/// search and leaves the pool usable (D5004).
///
/// # Errors
///
/// As [`call`]; the engine tools add `engine_unavailable`, `engine_failed`,
/// `limit_exceeded` and `busy`.
pub async fn call_async(
    ctx: &ToolContext,
    name: &str,
    arguments: &Value,
) -> Result<ToolOutput, CallError> {
    match name {
        engine::LIST_NAME => {
            let _: EngineListParams = parse_arguments(arguments)?;
            Ok(output_of(&engine::list(ctx), EngineListing::summary)?)
        }
        engine::ANALYZE_NAME => {
            check_moves_ceiling(arguments)?;
            let params: EngineAnalyzeParams = parse_arguments(arguments)?;
            let result = engine::analyze(ctx, &params).await?;
            Ok(output_of(&result, EngineAnalysis::summary)?)
        }
        db::LIST_NAME => {
            let _: DbListParams = parse_arguments(arguments)?;
            let result = db::list_async(ctx).await?;
            Ok(output_of(&result, BaseListing::summary)?)
        }
        db::INFO_NAME => {
            let params: DbInfoParams = parse_arguments(arguments)?;
            let result = db::info_async(ctx, &params).await?;
            Ok(output_of(&result, BaseInfo::summary)?)
        }
        db::SEARCH_HEADER_NAME => {
            let params: DbSearchHeaderParams = parse_arguments(arguments)?;
            let result = db::search_async(ctx, &params).await?;
            Ok(output_of(&result, SearchOutcome::summary)?)
        }
        db::SEARCH_POSITION_NAME => {
            check_moves_ceiling(arguments)?;
            let params: DbSearchPositionParams = parse_arguments(arguments)?;
            let result = db::search_position_async(ctx, &params).await?;
            Ok(output_of(&result, SearchOutcome::summary)?)
        }
        db::SEARCH_MOVES_NAME => {
            // Its own ceiling is the 64 words of the search, checked before
            // the base is opened; `check_moves_ceiling` is about a line of
            // play, which this is not.
            let params: DbSearchMovesParams = parse_arguments(arguments)?;
            let result = db::search_moves_async(ctx, &params).await?;
            Ok(output_of(&result, SearchOutcome::summary)?)
        }
        db::SEARCH_PATTERN_NAME => {
            let params: DbSearchPatternParams = parse_arguments(arguments)?;
            let result = db::search_pattern_async(ctx, &params).await?;
            Ok(output_of(&result, SearchOutcome::summary)?)
        }
        db::RESULTS_NAME => {
            let params: DbResultsParams = parse_arguments(arguments)?;
            let result = db::results_async(ctx, &params).await?;
            Ok(output_of(&result, ResultsPage::summary)?)
        }
        db::GET_GAME_NAME => {
            let params: DbGetGameParams = parse_arguments(arguments)?;
            let result = db::get_game_async(ctx, &params).await?;
            Ok(output_of(&result, GameDetail::summary)?)
        }
        db::PROFILE_NAME => {
            let params: PlayerProfileParams = parse_arguments(arguments)?;
            let result = db::profile_async(ctx, &params).await?;
            Ok(output_of(&result, PlayerProfile::summary)?)
        }
        opening::EXPLORE_NAME => {
            check_moves_ceiling(arguments)?;
            let params: OpeningExploreParams = parse_arguments(arguments)?;
            let result = opening::explore_async(ctx, &params).await?;
            Ok(output_of(&result, OpeningTree::summary)?)
        }
        opening::NOVELTY_NAME => {
            let params: OpeningNoveltyParams = parse_arguments(arguments)?;
            let result = opening::novelty_async(ctx, &params).await?;
            Ok(output_of(&result, NoveltyAnswer::summary)?)
        }
        opening::IDENTIFY_NAME => {
            check_moves_ceiling(arguments)?;
            let params: OpeningIdentifyParams = parse_arguments(arguments)?;
            let result = opening::identify_async(ctx, &params).await?;
            Ok(output_of(&result, OpeningIdentification::summary)?)
        }
        endgame::PROBE_NAME => {
            check_moves_ceiling(arguments)?;
            let params: EndgameProbeParams = parse_arguments(arguments)?;
            let result = endgame::probe(ctx, &params).await?;
            Ok(output_of(&result, EndgameReport::summary)?)
        }
        review::NAME | jobs::STATUS_NAME | jobs::CANCEL_NAME => {
            review_async(ctx, name, arguments).await
        }
        name if window::is_window_tool(name) => window_async(ctx, name, arguments).await,
        _ => study_async(ctx, name, arguments).await,
    }
}

/// The game review and the two tools that follow it: they are the only ones
/// that answer with a job instead of the work itself.
///
/// # Errors
///
/// As [`call_async`].
async fn review_async(
    ctx: &ToolContext,
    name: &str,
    arguments: &Value,
) -> Result<ToolOutput, CallError> {
    match name {
        jobs::STATUS_NAME => {
            let params: JobStatusParams = parse_arguments(arguments)?;
            let result = ctx.jobs().status(&params).await?;
            Ok(output_of(&result, JobReport::summary)?)
        }
        jobs::CANCEL_NAME => {
            let params: JobCancelParams = parse_arguments(arguments)?;
            let result = ctx.jobs().cancel(&params)?;
            Ok(output_of(&result, JobCancelled::summary)?)
        }
        _ => {
            let params: GameReviewParams = parse_arguments(arguments)?;
            let result = review::review(ctx, &params).await?;
            Ok(output_of(&result, ReviewStarted::summary)?)
        }
    }
}

/// A study tool, plus the signal that tells a window holding the chapter to
/// read it again when the call wrote something (spec M10-2, D5114).
///
/// # Errors
///
/// As [`call_async`].
async fn study_async(
    ctx: &ToolContext,
    name: &str,
    arguments: &Value,
) -> Result<ToolOutput, CallError> {
    let answer = call_study_async(ctx, name, arguments).await;
    if answer.is_ok() {
        note_study_written(ctx, name, arguments);
    }
    answer
}

/// Tells the window that a study was written, so a window holding one of its
/// chapters reads it again (spec M10-2, D5114).
///
/// It runs after a successful call only, and only for a tool the catalogue
/// marks as writing: a read of a study changes nothing to reload.
fn note_study_written(ctx: &ToolContext, name: &str, arguments: &Value) {
    let Some(window) = ctx.window() else {
        return;
    };
    if !CATALOG.iter().any(|tool| tool.name == name && tool.writes) {
        return;
    }
    if let Some(study_id) = arguments.get("study_id").and_then(Value::as_str) {
        window.study_written(study_id);
    }
}

/// Hands a window tool to the bridge of the context, or reports that this
/// host has no window (spec M10-2, D5170).
///
/// The arguments are not parsed here: the window parses them itself, so one
/// place decides what a window call means.
async fn window_async(
    ctx: &ToolContext,
    name: &str,
    arguments: &Value,
) -> Result<ToolOutput, CallError> {
    let Some(window) = ctx.window() else {
        return Err(ToolError::new(
            ErrorCode::WindowUnavailable,
            "This tool only works inside the MyChess window, and this server has none.",
        )
        .with_hint("Use the tools of the other groups, which do not need the window.")
        .into());
    };
    Ok(window.call(name, arguments.clone()).await?)
}

/// The tools of the studies (spec 6.4), apart so that [`call_async`] stays
/// short. A name that is not one of them falls back to [`call`], which reports
/// the unknown tool.
async fn call_study_async(
    ctx: &ToolContext,
    name: &str,
    arguments: &Value,
) -> Result<ToolOutput, CallError> {
    match name {
        study::CREATE_NAME => {
            let params: StudyCreateParams = parse_arguments(arguments)?;
            let result = study::create_async(ctx, &params).await?;
            Ok(output_of(&result, StudyCreated::summary)?)
        }
        study::LIST_NAME => {
            let params: StudyListParams = parse_arguments(arguments)?;
            let result = study::list_async(ctx, &params).await?;
            Ok(output_of(&result, StudyListing::summary)?)
        }
        study::GET_NAME => {
            let params: StudyGetParams = parse_arguments(arguments)?;
            let result = study::get_async(ctx, &params).await?;
            Ok(output_of(&result, StudyView::summary)?)
        }
        chapter::CREATE_NAME => {
            let params: ChapterCreateParams = parse_arguments(arguments)?;
            let result = chapter::create_async(ctx, &params).await?;
            Ok(output_of(&result, ChapterCreated::summary)?)
        }
        chapter::ADD_MOVES_NAME => {
            // The chapter itself takes at most 400 moves; this only bounds
            // the list before it is copied into the parameters.
            check_moves_ceiling(arguments)?;
            let params: ChapterAddMovesParams = parse_arguments(arguments)?;
            let result = chapter::add_moves_async(ctx, &params).await?;
            Ok(output_of(&result, MovesAdded::summary)?)
        }
        chapter::ANNOTATE_NAME => {
            let params: ChapterAnnotateParams = parse_arguments(arguments)?;
            let result = chapter::annotate_async(ctx, &params).await?;
            Ok(output_of(&result, AnnotationsApplied::summary)?)
        }
        chapter::EDIT_NAME => {
            let params: ChapterEditParams = parse_arguments(arguments)?;
            let result = chapter::edit_async(ctx, &params).await?;
            Ok(output_of(&result, ChapterEdited::summary)?)
        }
        export::NAME => {
            let params: StudyExportParams = parse_arguments(arguments)?;
            let result = export::export_async(ctx, &params).await?;
            Ok(output_of(&result, StudyExport::summary)?)
        }
        // The only tool that answers both ways: a `node` needs the host's
        // studies folder, a `fen` does not (D4752).
        position::DESCRIBE_NAME => {
            check_moves_ceiling(arguments)?;
            let params: PositionDescribeParams = parse_arguments(arguments)?;
            let result = node::describe(ctx, &params).await?;
            Ok(output_of(&result, PositionDescription::summary)?)
        }
        _ => call(name, arguments),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::llm_tools::family_for;

    fn code(result: Result<ToolOutput, CallError>) -> ErrorCode {
        match result {
            Err(CallError::Tool(error)) => error.code(),
            Ok(_) => panic!("expected an error"),
        }
    }

    /// The exposure of the live mode: every group, the window one included.
    fn everything() -> Exposure {
        Exposure::default().with_window()
    }

    #[test]
    fn the_sweep_every_catalog_tool_is_callable_specified_and_in_the_table() {
        let published = specs(&everything());
        for tool in CATALOG {
            assert!(
                published.iter().any(|s| s.name == tool.name),
                "{} has no spec",
                tool.name
            );
            assert!(
                crate::llm_tools::FAMILIES
                    .iter()
                    .any(|(n, _)| *n == tool.name),
                "{} has no family",
                tool.name
            );
            // `{}` is a valid argument object for every tool that has no
            // required field; whatever the answer, it is never "unknown tool".
            if let Err(CallError::Tool(error)) = call(tool.name, &json!({})) {
                assert!(
                    !error.body().message.starts_with("Unknown tool"),
                    "{} is not routed",
                    tool.name
                );
            }
            let _ = family_for(tool.name, None);
        }
        assert_eq!(published.len(), CATALOG.len());
    }

    #[test]
    fn every_catalog_tool_has_a_spec_in_catalog_order() {
        let names: Vec<String> = specs(&everything()).into_iter().map(|s| s.name).collect();
        let catalog: Vec<&str> = CATALOG.iter().map(|t| t.name).collect();
        assert_eq!(
            names, catalog,
            "a CATALOG tool has no arm in `spec_of` (or the order differs)"
        );
    }

    #[test]
    fn a_huge_moves_list_is_refused_before_it_is_parsed() {
        let moves: Vec<Value> = vec![json!(7); position::MAX_MOVES + 1];
        for tool in ["position_describe", "moves_validate"] {
            // Elements of the wrong type would be `invalid_arguments` if parsed.
            assert_eq!(
                code(call(tool, &json!({ "moves": moves }))),
                ErrorCode::LimitExceeded,
                "{tool}"
            );
        }
    }

    #[test]
    fn specs_follow_the_exposure() {
        let review = Exposure {
            toolsets: vec![super::super::Group::Review],
            read_only: false,
        };
        let review_names: Vec<String> = specs(&review).into_iter().map(|s| s.name).collect();
        assert_eq!(review_names, ["game_review", "job_status", "job_cancel"]);
        let names: Vec<String> = specs(&Exposure::default())
            .into_iter()
            .map(|s| s.name)
            .collect();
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
                "job_cancel"
            ],
            "an empty toolsets never publishes the window group (D5171)"
        );
        let window = Exposure {
            toolsets: vec![super::super::Group::Window],
            read_only: false,
        };
        let window_names: Vec<String> = specs(&window).into_iter().map(|s| s.name).collect();
        assert_eq!(
            window_names,
            [
                "window_state",
                "board_show",
                "study_open",
                "game_open",
                "pane_show"
            ]
        );
        assert_eq!(specs(&everything()).len(), CATALOG.len());
    }

    #[tokio::test]
    async fn a_window_tool_without_a_window_answers_window_unavailable() {
        let ctx = ToolContext::new(
            Vec::new(),
            None,
            crate::llm_tools::EngineLimits::default(),
            crate::llm_tools::EnginePool::new(),
        );
        for tool in window::NAMES {
            let answer = call_async(&ctx, tool, &json!({})).await;
            assert_eq!(code(answer), ErrorCode::WindowUnavailable, "{tool}");
        }
    }

    #[test]
    fn spec_schemas_are_plain_object_schemas() {
        for spec in specs(&everything()) {
            assert_eq!(spec.input_schema["type"], "object", "{}", spec.name);
            assert!(spec.input_schema.get("title").is_none());
            assert!(spec.input_schema.get("description").is_none());
            assert!(spec.description.chars().count() <= MAX_DESCRIPTION_CHARS);
        }
    }

    #[test]
    fn describe_runs_and_returns_text_and_json() {
        let out = call("position_describe", &json!({})).expect("ok");
        assert!(!out.summary.is_empty());
        assert_eq!(out.structured["side_to_move"], "white");
        let null_args = call("position_describe", &Value::Null).expect("null is empty");
        assert_eq!(null_args.structured, out.structured);
    }

    #[test]
    fn validate_runs_and_reports_a_bad_move_as_data() {
        let out = call("moves_validate", &json!({"moves": ["e4", "e5", "Qh9"]})).expect("ok");
        assert_eq!(out.structured["valid"], false);
    }

    #[test]
    fn exactly_one_of_moves_and_movetext() {
        let both = call(
            "moves_validate",
            &json!({"moves": ["e4"], "movetext": "1.e4"}),
        );
        assert_eq!(code(both), ErrorCode::InvalidArguments);
        assert_eq!(
            code(call("moves_validate", &json!({}))),
            ErrorCode::InvalidArguments
        );
    }

    #[test]
    fn unknown_tool_lists_the_valid_names() {
        let Err(CallError::Tool(error)) = call("nope", &json!({})) else {
            panic!("expected a tool error");
        };
        assert_eq!(error.code(), ErrorCode::InvalidArguments);
        let hint = error.hint().expect("hint");
        assert!(hint.contains("position_describe") && hint.contains("moves_validate"));
    }

    #[test]
    fn bad_arguments_are_invalid_arguments_with_a_clipped_message() {
        for args in [
            json!({"surprise": 1}),
            json!({"moves": "e4"}),
            json!({"detail": "huge"}),
            json!([1, 2]),
            json!("text"),
            json!(42),
        ] {
            assert_eq!(
                code(call("position_describe", &args)),
                ErrorCode::InvalidArguments,
                "{args}"
            );
        }
        let long = "x".repeat(1000);
        let Err(CallError::Tool(error)) = call("position_describe", &json!({ long: 1 })) else {
            panic!("expected an error");
        };
        assert!(error.body().message.chars().count() < 400);
    }
}
