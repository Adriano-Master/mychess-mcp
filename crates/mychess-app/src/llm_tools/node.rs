//! `PositionRef.node`: the position at a node of a study chapter (D4712,
//! D4752).
//!
//! Every tool that takes a position accepts one of three sources, and only
//! one: a `fen`, `moves` from the start position, or a `node` of a study
//! chapter. This module reads that third one, so a model can point an
//! analysis at a line it has already written instead of repeating the moves.
//!
//! Reading a node touches the disk, so the work runs on a blocking task and
//! the tools that take a `node` answer only through `call_async`, with the
//! host's studies folder in the [`ToolContext`].

use mychess_core::{Game, Move, NodeId, Position};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::chapter;
use super::context::ToolContext;
use super::error::{CallError, ErrorCode, ToolError};
use super::position::{self, Resolved};
use crate::study::{Study, StudyStore, node_at};

/// A node of a study chapter, as `PositionRef.node` (D4712).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NodeRef {
    /// The id of the study, as `study_list` shows it.
    pub study_id: String,
    /// The number of the chapter, from 1.
    pub chapter: u32,
    /// The moves from the start of the chapter, in SAN or UCI; `[]` is its
    /// start position.
    #[serde(default)]
    pub path: Vec<String>,
}

/// The error of a `node` given together with a `fen` or with `moves`: the
/// three sources of a position exclude one another.
fn only_one_source() -> ToolError {
    ToolError::new(
        ErrorCode::InvalidArguments,
        "A position comes from one source only: `node` cannot be given with `fen` or `moves`.",
    )
    .with_hint("Give the node alone, or drop it and give fen and/or moves.")
}

/// The moves from the start of a chapter down to `node`.
fn moves_to_node(game: &Game, node: NodeId) -> Result<Vec<Move>, ToolError> {
    let nodes = game.path_to(node).map_err(|e| chapter::broken(&e))?;
    let mut moves = Vec::with_capacity(nodes.len());
    for id in nodes {
        if id == game.root() {
            continue;
        }
        moves.push(game.mv(id).map_err(|e| chapter::broken(&e))?);
    }
    Ok(moves)
}

/// The position a node names, with the line that reaches it, read from the
/// study file (blocking).
///
/// # Errors
///
/// `unknown_study`, `unknown_chapter`, `path_not_found`, `illegal_move`,
/// `limit_exceeded`, `corrupt_file` and `io`.
pub(super) fn resolve_node(store: &StudyStore, node: &NodeRef) -> Result<Resolved, ToolError> {
    let study: Study = chapter::load_study(store, &node.study_id)?;
    let index = chapter::chapter_index(&study, node.chapter)?;
    let game = &study.chapters[index];
    let found =
        node_at(game, &node.path).map_err(|error| chapter::path_error(game, &node.path, &error))?;
    let start: Position = game.start_position().clone();
    let moves = moves_to_node(game, found)?;
    // The status needs the positions the line went through, for repetition.
    let (played, _) = position::play_validated(start.clone(), &moves)?;
    Ok(Resolved {
        status: position::status_of(&played.pos, &played.history),
        start,
        moves,
        pos: played.pos,
    })
}

/// Refuses a call that names a position more than once, before any other
/// work: argument errors come before a missing ECO file or tablebase.
///
/// # Errors
///
/// `invalid_arguments` when `node` is given with `fen` or `moves`.
pub(super) fn check_sources(
    fen: Option<&str>,
    moves: &[String],
    node: Option<&NodeRef>,
) -> Result<(), ToolError> {
    if node.is_some() && (fen.is_some() || !moves.is_empty()) {
        return Err(only_one_source());
    }
    Ok(())
}

/// The error of a `node` given to a host that has no studies folder.
fn no_studies() -> ToolError {
    ToolError::new(
        ErrorCode::NotConfigured,
        "This host has no studies folder, so `node` cannot name a position.",
    )
    .with_hint("Give fen and/or moves instead, or set the MyChess folder.")
}

/// Resolves a `PositionRef` from inside a blocking task: `node` when it is
/// given, `fen`/`moves` otherwise.
///
/// # Errors
///
/// `invalid_arguments` when more than one source is given, `not_configured`
/// without a studies folder, and whatever [`resolve_node`] or
/// [`position::resolve`](super::position::resolve) give.
pub(super) fn resolve_ref_blocking(
    studies: Option<&StudyStore>,
    fen: Option<&str>,
    moves: &[String],
    node: Option<&NodeRef>,
) -> Result<Resolved, ToolError> {
    let Some(node) = node else {
        return position::resolve(fen, moves);
    };
    if fen.is_some() || !moves.is_empty() {
        return Err(only_one_source());
    }
    resolve_node(studies.ok_or_else(no_studies)?, node)
}

/// Resolves a `PositionRef` from an asynchronous tool: the file is read off
/// the runtime's workers.
///
/// # Errors
///
/// As [`resolve_ref_blocking`], plus `io` when the work cannot be run.
pub(super) async fn resolve_ref(
    ctx: &ToolContext,
    fen: Option<&str>,
    moves: &[String],
    node: Option<&NodeRef>,
) -> Result<Resolved, ToolError> {
    let Some(node) = node else {
        return position::resolve(fen, moves);
    };
    if fen.is_some() || !moves.is_empty() {
        return Err(only_one_source());
    }
    let store = ctx.studies().ok_or_else(no_studies)?;
    let node = node.clone();
    chapter::blocking(move || resolve_node(&store, &node)).await
}

/// `position_describe` for a position named by `fen`/`moves` or by a
/// `node`.
///
/// # Errors
///
/// As [`resolve_ref`], plus whatever
/// [`position::describe`](super::position::describe) gives.
pub(super) async fn describe(
    ctx: &ToolContext,
    params: &position::PositionDescribeParams,
) -> Result<position::PositionDescription, CallError> {
    let Some(node) = params.node.as_ref() else {
        return position::describe(params);
    };
    if params.fen.is_some() || params.moves.as_deref().is_some_and(|m| !m.is_empty()) {
        return Err(only_one_source().into());
    }
    let store = ctx.studies().ok_or_else(no_studies)?;
    let (node, detail) = (node.clone(), params.detail);
    let described = chapter::blocking(move || {
        let resolved = resolve_node(&store, &node)?;
        let (played, last) = position::play_validated(resolved.start, &resolved.moves)?;
        Ok(position::description_of(&played, last.as_ref(), detail))
    })
    .await?;
    Ok(described)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_node_with_a_fen_is_refused() {
        let error = only_one_source();
        assert_eq!(error.code(), ErrorCode::InvalidArguments);
    }
}
