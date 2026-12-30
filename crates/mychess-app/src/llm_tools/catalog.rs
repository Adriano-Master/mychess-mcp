//! The tool catalog: groups, static facts about each tool and which tools a
//! server or assistant exposes.

use std::fmt;
use std::str::FromStr;

use super::{chapter, db, endgame, engine, export, jobs, opening, position, review, study, window};

/// Longest text summary of a result, in bytes (D4733).
pub const MAX_SUMMARY_BYTES: usize = 2048;

/// Longest tool description, in characters (D4735).
pub const MAX_DESCRIPTION_CHARS: usize = 600;

/// The groups `--toolsets` selects (spec 4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum Group {
    /// Position facts and move validation.
    Position,
    /// Engine analysis (slice c).
    Engine,
    /// Study authoring (slice b).
    Study,
    /// Opening identification and exploration (slices c and d).
    Opening,
    /// Endgame tablebases (slice c).
    Endgame,
    /// Databases (slice d).
    Db,
    /// Game review and jobs (slice e).
    Review,
    /// The window of MyChess: only the live mode has it (spec M10-2,
    /// D5115). An empty [`Exposure::toolsets`] never includes this group
    /// (D5171): a host without a window must not publish tools every call
    /// would answer `window_unavailable`.
    Window,
}

impl Group {
    /// Every group, in catalog order.
    pub const ALL: [Group; 8] = [
        Group::Position,
        Group::Engine,
        Group::Study,
        Group::Opening,
        Group::Endgame,
        Group::Db,
        Group::Review,
        Group::Window,
    ];

    /// The name used on the command line.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Group::Position => "position",
            Group::Engine => "engine",
            Group::Study => "study",
            Group::Opening => "opening",
            Group::Endgame => "endgame",
            Group::Db => "db",
            Group::Review => "review",
            Group::Window => "window",
        }
    }
}

impl fmt::Display for Group {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The text is not the name of a [`Group`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown tool group `{0}`")]
pub struct UnknownGroup(pub String);

impl FromStr for Group {
    type Err = UnknownGroup;

    /// Parses the exact name [`Group::as_str`] returns, except
    /// [`Group::Window`]: no command line selects the window group, because
    /// having a window is what turns it on (D5171).
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Group::ALL
            .into_iter()
            .filter(|group| *group != Group::Window)
            .find(|group| group.as_str() == text)
            .ok_or_else(|| UnknownGroup(text.to_owned()))
    }
}

/// Static facts about one tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolInfo {
    /// The tool name (`<domain>_<verb>`).
    pub name: &'static str,
    /// The `--toolsets` group.
    pub group: Group,
    /// Whether the tool can write (hidden by `--read-only`).
    pub writes: bool,
}

/// Every tool that exists, in the fixed order of `tools/list` (D4735).
pub const CATALOG: &[ToolInfo] = &[
    ToolInfo {
        name: position::DESCRIBE_NAME,
        group: Group::Position,
        writes: false,
    },
    ToolInfo {
        name: position::VALIDATE_NAME,
        group: Group::Position,
        writes: false,
    },
    ToolInfo {
        name: engine::LIST_NAME,
        group: Group::Engine,
        writes: false,
    },
    ToolInfo {
        name: engine::ANALYZE_NAME,
        group: Group::Engine,
        writes: false,
    },
    ToolInfo {
        name: study::CREATE_NAME,
        group: Group::Study,
        writes: true,
    },
    ToolInfo {
        name: study::LIST_NAME,
        group: Group::Study,
        writes: false,
    },
    ToolInfo {
        name: study::GET_NAME,
        group: Group::Study,
        writes: false,
    },
    ToolInfo {
        name: chapter::CREATE_NAME,
        group: Group::Study,
        writes: true,
    },
    ToolInfo {
        name: chapter::ADD_MOVES_NAME,
        group: Group::Study,
        writes: true,
    },
    ToolInfo {
        name: chapter::ANNOTATE_NAME,
        group: Group::Study,
        writes: true,
    },
    ToolInfo {
        name: chapter::EDIT_NAME,
        group: Group::Study,
        writes: true,
    },
    ToolInfo {
        name: export::NAME,
        group: Group::Study,
        writes: true,
    },
    ToolInfo {
        name: opening::IDENTIFY_NAME,
        group: Group::Opening,
        writes: false,
    },
    ToolInfo {
        name: opening::EXPLORE_NAME,
        group: Group::Opening,
        writes: false,
    },
    ToolInfo {
        name: opening::NOVELTY_NAME,
        group: Group::Opening,
        writes: false,
    },
    ToolInfo {
        name: endgame::PROBE_NAME,
        group: Group::Endgame,
        writes: false,
    },
    ToolInfo {
        name: db::LIST_NAME,
        group: Group::Db,
        writes: false,
    },
    ToolInfo {
        name: db::INFO_NAME,
        group: Group::Db,
        writes: false,
    },
    ToolInfo {
        name: db::SEARCH_HEADER_NAME,
        group: Group::Db,
        writes: false,
    },
    ToolInfo {
        name: db::SEARCH_POSITION_NAME,
        group: Group::Db,
        writes: false,
    },
    ToolInfo {
        name: db::SEARCH_MOVES_NAME,
        group: Group::Db,
        writes: false,
    },
    ToolInfo {
        name: db::SEARCH_PATTERN_NAME,
        group: Group::Db,
        writes: false,
    },
    ToolInfo {
        name: db::RESULTS_NAME,
        group: Group::Db,
        writes: false,
    },
    ToolInfo {
        name: db::GET_GAME_NAME,
        group: Group::Db,
        writes: false,
    },
    ToolInfo {
        name: db::PROFILE_NAME,
        group: Group::Db,
        writes: false,
    },
    // `game_review` writes only when `write` is given, which a read-only
    // host refuses by itself, exactly like `engine_analyze.insert` (spec
    // table 6.2).
    ToolInfo {
        name: review::NAME,
        group: Group::Review,
        writes: false,
    },
    ToolInfo {
        name: jobs::STATUS_NAME,
        group: Group::Review,
        writes: false,
    },
    ToolInfo {
        name: jobs::CANCEL_NAME,
        group: Group::Review,
        writes: false,
    },
    // The window group (spec M10-2 section 6.2). Showing a position or a
    // pane changes what the user sees, not a file, so none of them writes:
    // `--read-only` keeps them (D5171).
    ToolInfo {
        name: window::STATE_NAME,
        group: Group::Window,
        writes: false,
    },
    ToolInfo {
        name: window::BOARD_SHOW_NAME,
        group: Group::Window,
        writes: false,
    },
    ToolInfo {
        name: window::STUDY_OPEN_NAME,
        group: Group::Window,
        writes: false,
    },
    ToolInfo {
        name: window::GAME_OPEN_NAME,
        group: Group::Window,
        writes: false,
    },
    ToolInfo {
        name: window::PANE_SHOW_NAME,
        group: Group::Window,
        writes: false,
    },
];

/// Which tools `tools/list` shows and `tools/call` accepts (D4736).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Exposure {
    /// Groups to expose; empty means all.
    pub toolsets: Vec<Group>,
    /// Hide the tools that write.
    pub read_only: bool,
}

impl Exposure {
    /// Whether `tool` is exposed.
    ///
    /// [`Group::Window`] is the one group the "empty means all" rule leaves
    /// out: only a host that named it (the window itself) publishes the
    /// window tools (D5171).
    #[must_use]
    pub fn allows(&self, tool: &ToolInfo) -> bool {
        let in_set = if tool.group == Group::Window {
            self.toolsets.contains(&Group::Window)
        } else {
            self.toolsets.is_empty() || self.toolsets.contains(&tool.group)
        };
        in_set && !(self.read_only && tool.writes)
    }

    /// The same exposure with the window tools added (the live mode).
    #[must_use]
    pub fn with_window(mut self) -> Exposure {
        if self.toolsets.is_empty() {
            self.toolsets = Group::ALL.to_vec();
        } else if !self.toolsets.contains(&Group::Window) {
            self.toolsets.push(Group::Window);
        }
        self
    }

    /// The names of the exposed tools, in catalog order.
    #[must_use]
    pub fn names(&self) -> Vec<&'static str> {
        CATALOG
            .iter()
            .filter(|tool| self.allows(tool))
            .map(|tool| tool.name)
            .collect()
    }
}

/// Cuts `text` to at most `max` characters, marking a cut with `...`.
#[must_use]
pub(crate) fn clip_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_owned()
    } else {
        let mut out: String = text.chars().take(max).collect();
        out.push_str("...");
        out
    }
}

/// Cuts `text` to [`MAX_SUMMARY_BYTES`] on a character boundary, marking the
/// cut with an ellipsis.
#[must_use]
pub fn clip_summary(text: String) -> String {
    if text.len() <= MAX_SUMMARY_BYTES {
        return text;
    }
    let mut end = MAX_SUMMARY_BYTES - 3;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut clipped = text[..end].to_owned();
    clipped.push_str("...");
    clipped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_summaries_are_untouched() {
        assert_eq!(clip_summary("abc".to_owned()), "abc");
    }

    #[test]
    fn long_summaries_are_cut_on_a_char_boundary() {
        let text = "é".repeat(2000);
        let clipped = clip_summary(text);
        assert!(clipped.len() <= MAX_SUMMARY_BYTES);
        assert!(clipped.ends_with("..."));
    }

    #[test]
    fn exposure_filters_by_group_and_read_only() {
        let all = Exposure::default();
        assert_eq!(
            all.names(),
            vec![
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
            ]
        );
        let db = Exposure {
            toolsets: vec![Group::Db],
            read_only: false,
        };
        assert_eq!(
            db.names(),
            vec![
                "db_list",
                "db_info",
                "db_search_header",
                "db_search_position",
                "db_search_moves",
                "db_search_pattern",
                "db_results",
                "db_get_game",
                "player_profile"
            ]
        );
        let study = Exposure {
            toolsets: vec![Group::Study],
            read_only: false,
        };
        assert_eq!(
            study.names(),
            vec![
                "study_create",
                "study_list",
                "study_get",
                "chapter_create",
                "chapter_add_moves",
                "chapter_annotate",
                "chapter_edit",
                "study_export"
            ]
        );
        // With --read-only only the two tools that read are left.
        let read_only = Exposure {
            toolsets: vec![Group::Study],
            read_only: true,
        };
        assert_eq!(read_only.names(), vec!["study_list", "study_get"]);
        let position = Exposure {
            toolsets: vec![Group::Position],
            read_only: true,
        };
        assert_eq!(position.names().len(), 2);
    }

    #[test]
    fn group_names_round_trip_through_from_str() {
        for group in Group::ALL {
            if group == Group::Window {
                // The window group is not nameable on a command line: having
                // a window is what turns it on (D5171).
                assert_eq!(
                    group.as_str().parse::<Group>(),
                    Err(UnknownGroup("window".to_owned()))
                );
            } else {
                assert_eq!(group.as_str().parse::<Group>(), Ok(group));
            }
        }
        assert_eq!(
            "nothing".parse::<Group>(),
            Err(UnknownGroup("nothing".to_owned()))
        );
        assert!("Position".parse::<Group>().is_err());
    }

    #[test]
    fn group_names_are_unique() {
        let mut names: Vec<_> = Group::ALL.iter().map(|g| g.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), Group::ALL.len());
    }
}
