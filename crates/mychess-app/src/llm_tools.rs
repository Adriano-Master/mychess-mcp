//! The tools an LLM can use, shared by every host (spec `m10-3-assistente`
//! section 3, D4905; ADR 0020 and 0020).
//!
//! This module is **pure**: plain Rust functions over `serde` types that call
//! the domain crates. It has no `AppState`, `Message`, `Effect`, `update` or
//! `perform`, and no interface type. Two hosts use it: the MCP server
//! (`mychess-mcp`, which adds the protocol and the online-game lock marker)
//! and the in-app assistant.
//!
//! - [`error`]: [`ToolError`] and the stable [`ErrorCode`]s;
//! - the catalog ([`CATALOG`], [`Group`], [`Exposure`]);
//! - [`position`]: `position_describe` and `moves_validate`;
//! - [`movetext`]: the PGN movetext reader behind `moves_validate`;
//! - the online-lock family table ([`FAMILIES`], [`family_for`]);
//! - [`engine`]: `engine_list` and `engine_analyze`, which need a
//!   [`ToolContext`] (engines, ceilings, [`EnginePool`]);
//! - [`review`]: `game_review`, and [`jobs`]: the registry behind it with
//!   `job_status` and `job_cancel`;
//! - [`window`]: the five tools of the live mode, which only a host with the
//!   MyChess window answers (spec M10-2, D5170);
//! - the generic interface: [`specs`], [`call`] (pure tools) and
//!   [`call_async`] (all tools).

mod catalog;
pub mod chapter;
mod context;
pub mod db;
mod dispatch;
pub mod endgame;
pub mod engine;
pub mod error;
pub mod export;
mod families;
pub mod jobs;
pub mod movetext;
pub mod node;
pub mod opening;
mod pool;
pub mod position;
pub mod review;
pub mod study;
pub mod window;

pub(crate) use catalog::clip_chars;
pub use catalog::{
    CATALOG, Exposure, Group, MAX_DESCRIPTION_CHARS, MAX_SUMMARY_BYTES, ToolInfo, UnknownGroup,
    clip_summary,
};
pub use context::{
    AllowedEngine, EcoHandle, EngineLimits, MAX_SEARCH_SECS_LIMIT, OnlineTables, TablebaseHandle,
    ToolContext, executable_exists,
};
pub use db::{
    AllowedBase, BaseFormat, PatternParams, PositionMatch, PresetId, ResultSets, SearchSide,
    unique_base_id,
};
pub(crate) use dispatch::parse_arguments;
pub use dispatch::{ToolOutput, ToolSpec, call, call_async, needs_context, specs};
pub use error::{CallError, ErrorCode, ToolError, ToolErrorBody};
pub use families::{FAMILIES, Rule, family_for};
pub use jobs::Jobs;
pub use opening::{OpeningExploreParams, OpeningTree};
pub use pool::{EnginePool, IDLE_AFTER, MAX_ALIVE};
pub use window::{WindowAnswer, WindowBridge, WindowFuture, is_window_tool};
