//! The online-game lock families of the tools (D4731).
//!
//! While MyChess plays an online game every tool of an assistive family must
//! answer `online_lock`. This table says which family each tool belongs to;
//! whoever hosts the tools (the MCP server, the assistant) reads the lock
//! marker and applies it. The table itself does no I/O.

use serde_json::{Map, Value};

use super::chapter::{
    ADD_MOVES_NAME, ANNOTATE_NAME, CREATE_NAME as CHAPTER_CREATE_NAME, EDIT_NAME,
};
use super::db::{
    GET_GAME_NAME, INFO_NAME, LIST_NAME as DB_LIST_NAME, PROFILE_NAME, RESULTS_NAME,
    SEARCH_HEADER_NAME, SEARCH_MOVES_NAME, SEARCH_PATTERN_NAME, SEARCH_POSITION_NAME,
};
use super::endgame::PROBE_NAME;
use super::engine::{ANALYZE_NAME, LIST_NAME};
use super::export::NAME as EXPORT_NAME;
use super::jobs::{CANCEL_NAME, STATUS_NAME};
use super::opening::{EXPLORE_NAME, IDENTIFY_NAME, NOVELTY_NAME};
use super::position::{DESCRIBE_NAME, VALIDATE_NAME};
use super::review::NAME as REVIEW_NAME;
use super::study::{
    CREATE_NAME as STUDY_CREATE_NAME, GET_NAME as STUDY_GET_NAME, LIST_NAME as STUDY_LIST_NAME,
};
use super::window::{
    BOARD_SHOW_NAME, GAME_OPEN_NAME, PANE_SHOW_NAME, STATE_NAME as WINDOW_STATE_NAME,
    STUDY_OPEN_NAME,
};
use crate::online::Family;

/// How a tool relates to the online lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Rule {
    /// Never locked.
    Free,
    /// Always in this family.
    Always(Family),
    /// In this family only when the argument `detail` is `"full"`.
    WhenFullDetail(Family),
}

/// The family of every tool that exists (spec table 6.2). A tool of the
/// catalog without an entry here fails the sweep test.
pub const FAMILIES: &[(&str, Rule)] = &[
    (DESCRIBE_NAME, Rule::WhenFullDetail(Family::Evaluation)),
    (VALIDATE_NAME, Rule::Free),
    (LIST_NAME, Rule::Free),
    (ANALYZE_NAME, Rule::Always(Family::Engines)),
    (DB_LIST_NAME, Rule::Free),
    (INFO_NAME, Rule::Free),
    (SEARCH_HEADER_NAME, Rule::Free),
    (SEARCH_POSITION_NAME, Rule::Always(Family::Openings)),
    (SEARCH_MOVES_NAME, Rule::Always(Family::Openings)),
    (SEARCH_PATTERN_NAME, Rule::Free),
    (RESULTS_NAME, Rule::Free),
    (GET_GAME_NAME, Rule::Free),
    (PROFILE_NAME, Rule::Free),
    (EXPLORE_NAME, Rule::Always(Family::Openings)),
    (NOVELTY_NAME, Rule::Always(Family::Openings)),
    (IDENTIFY_NAME, Rule::Always(Family::Openings)),
    (PROBE_NAME, Rule::Always(Family::Tablebases)),
    (STUDY_CREATE_NAME, Rule::Free),
    (STUDY_LIST_NAME, Rule::Free),
    (STUDY_GET_NAME, Rule::Free),
    (CHAPTER_CREATE_NAME, Rule::Free),
    (ADD_MOVES_NAME, Rule::Free),
    (ANNOTATE_NAME, Rule::Free),
    (EDIT_NAME, Rule::Free),
    (EXPORT_NAME, Rule::Free),
    (REVIEW_NAME, Rule::Always(Family::Engines)),
    (STATUS_NAME, Rule::Free),
    (CANCEL_NAME, Rule::Free),
    // The whole window group is assistance during an online game (D5122):
    // reading what the window shows is reading the position being played.
    (WINDOW_STATE_NAME, Rule::Always(Family::Window)),
    (BOARD_SHOW_NAME, Rule::Always(Family::Window)),
    (STUDY_OPEN_NAME, Rule::Always(Family::Window)),
    (GAME_OPEN_NAME, Rule::Always(Family::Window)),
    (PANE_SHOW_NAME, Rule::Always(Family::Window)),
];

/// The family `tool` belongs to for a call with these `arguments`, if any.
#[must_use]
pub fn family_for(tool: &str, arguments: Option<&Map<String, Value>>) -> Option<Family> {
    let (_, rule) = FAMILIES.iter().find(|(name, _)| *name == tool)?;
    match *rule {
        Rule::Free => None,
        Rule::Always(family) => Some(family),
        Rule::WhenFullDetail(family) => arguments
            .and_then(|args| args.get("detail"))
            .and_then(Value::as_str)
            .is_some_and(|detail| detail == "full")
            .then_some(family),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm_tools::CATALOG;

    #[test]
    fn every_window_tool_is_in_the_window_family() {
        for name in crate::llm_tools::window::NAMES {
            assert_eq!(
                family_for(name, None),
                Some(Family::Window),
                "{name} is not locked during an online game (D5122)"
            );
        }
    }

    fn args(json: &str) -> Map<String, Value> {
        serde_json::from_str(json).expect("json object")
    }

    #[test]
    fn every_tool_of_the_catalog_has_a_family_entry_and_vice_versa() {
        for tool in CATALOG {
            assert!(
                FAMILIES.iter().any(|(name, _)| *name == tool.name),
                "{} has no entry in FAMILIES",
                tool.name
            );
        }
        for (name, _) in FAMILIES {
            assert!(
                CATALOG.iter().any(|t| t.name == *name),
                "{name} is not a tool"
            );
        }
    }

    #[test]
    fn full_detail_is_evaluation_and_basic_is_free() {
        assert_eq!(
            family_for(DESCRIBE_NAME, Some(&args(r#"{"detail":"full"}"#))),
            Some(Family::Evaluation)
        );
        assert_eq!(
            family_for(DESCRIBE_NAME, Some(&args(r#"{"detail":"basic"}"#))),
            None
        );
        assert_eq!(family_for(DESCRIBE_NAME, Some(&args("{}"))), None);
        assert_eq!(family_for(DESCRIBE_NAME, None), None);
        assert_eq!(
            family_for(VALIDATE_NAME, Some(&args(r#"{"detail":"full"}"#))),
            None
        );
        assert_eq!(family_for("unknown_tool", None), None);
    }

    #[test]
    fn analysis_is_the_engines_family_and_the_list_is_free() {
        assert_eq!(family_for(ANALYZE_NAME, None), Some(Family::Engines));
        assert_eq!(family_for(LIST_NAME, None), None);
    }
}
