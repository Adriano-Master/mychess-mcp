//! The prompts of the server: five on every host, plus `live_session` where
//! there is a window (spec M10-1 section 7, D4737; spec M10-2 section 7,
//! D5119).
//!
//! A prompt is a flow the user starts from their client (in Claude Code it
//! shows up as a slash command). The text is English, written in
//! `src/text/prompts/`, and tells the model to write the study in the
//! language the `language` argument asks for; every prompt repeats the golden
//! rules of the instructions (section 9) and ends by asking for a summary of
//! what was written and what stayed unverified (D4737, D4740).
//!
//! The arguments the user filled in are appended to the text as a short
//! block, so the model reads them with the flow instead of guessing them.

use std::fmt::Write as _;

use schemars::JsonSchema;
use serde::Deserialize;

/// The text of `opening_study`.
pub const OPENING_STUDY: &str = include_str!("../text/prompts/opening-study.md");
/// The text of `annotate_game`.
pub const ANNOTATE_GAME: &str = include_str!("../text/prompts/annotate-game.md");
/// The text of `endgame_study`.
pub const ENDGAME_STUDY: &str = include_str!("../text/prompts/endgame-study.md");
/// The text of `strategy_study`.
pub const STRATEGY_STUDY: &str = include_str!("../text/prompts/strategy-study.md");
/// The text of `model_games`.
pub const MODEL_GAMES: &str = include_str!("../text/prompts/model-games.md");
/// The text of `live_session`, the prompt only the live mode offers.
pub const LIVE_SESSION: &str = include_str!("../text/prompts/live-session.md");

/// At most this many characters of one argument reach the message: an
/// argument is user text, and a prompt is not a place for a whole PGN
/// (`annotate_game` takes one, so that one is allowed to be long).
const MAX_ARGUMENT_CHARS: usize = 4096;

/// The names of the prompts, in the order of section 7 (`prompts/list`
/// gives them in alphabetical order, as `tools/list` does).
pub const NAMES: [&str; 5] = [
    "opening_study",
    "annotate_game",
    "endgame_study",
    "strategy_study",
    "model_games",
];

/// The prompt only a host with a window offers (spec M10-2, D5119). A server
/// without one takes its route out, exactly as it does with the `window`
/// tools.
pub const LIVE_NAME: &str = "live_session";

/// Arguments of `opening_study`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpeningStudyArgs {
    /// The opening: its name ("Najdorf") or its moves ("1. e4 c5 2. Nf3 d6").
    pub opening: String,
    /// Whose repertoire the study is for: white or black.
    #[serde(default)]
    pub side: Option<String>,
    /// The `base_id` of the database to explore (`db_list` shows them).
    #[serde(default)]
    pub base: Option<String>,
    /// How deep the lines go, in plies.
    #[serde(default)]
    pub depth: Option<String>,
    /// The language of the study text (default: the language of the chat).
    #[serde(default)]
    pub language: Option<String>,
}

/// Arguments of `annotate_game`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnnotateGameArgs {
    /// The `base_id` of the database the game is in (`db_list` shows them).
    #[serde(default)]
    pub base: Option<String>,
    /// The number of the game in that database, from 1.
    #[serde(default)]
    pub number: Option<String>,
    /// The game as PGN, instead of base and number.
    #[serde(default)]
    pub pgn: Option<String>,
    /// Seconds the engine spends on each position (default 1, at most 10).
    #[serde(default)]
    pub seconds_per_move: Option<String>,
    /// The language of the comments (default: the language of the chat).
    #[serde(default)]
    pub language: Option<String>,
}

/// Arguments of `endgame_study`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EndgameStudyArgs {
    /// The theme: "Lucena", "Philidor", "the square of the pawn".
    pub theme: String,
    /// A starting position as FEN, when the user has one in mind.
    #[serde(default)]
    pub fen: Option<String>,
    /// The `base_id` of a database for practical examples.
    #[serde(default)]
    pub base: Option<String>,
    /// The language of the study text (default: the language of the chat).
    #[serde(default)]
    pub language: Option<String>,
}

/// Arguments of `strategy_study`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StrategyStudyArgs {
    /// The theme, as a pattern preset: `iqp`, `hanging_pawns`, `maroczy`.
    pub theme: String,
    /// The `base_id` of the database the model games come from.
    pub base: String,
    /// The language of the study text (default: the language of the chat).
    #[serde(default)]
    pub language: Option<String>,
}

/// Arguments of `model_games`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ModelGamesArgs {
    /// What to look for, in plain words.
    pub query: String,
    /// The `base_id` of the database to search (`db_list` shows them).
    pub base: String,
}

/// Arguments of `live_session`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LiveSessionArgs {
    /// What the user wants done with the game that is open, in plain words.
    pub task: Option<String>,
    /// The language of what is written into a study or a comment.
    pub language: Option<String>,
}

/// One argument as the user filled it in.
type Given<'a> = (&'a str, Option<&'a str>);

/// The text of a prompt with the arguments the user gave appended. An empty
/// argument counts as absent.
fn message(text: &str, given: &[Given<'_>]) -> String {
    let mut out = text.trim_end().to_owned();
    let filled: Vec<&Given<'_>> = given
        .iter()
        .filter(|(_, value)| value.is_some_and(|v| !v.trim().is_empty()))
        .collect();
    out.push_str("\n\n## Arguments\n\n");
    if filled.is_empty() {
        out.push_str("None was given: ask the user for what you need.\n");
        return out;
    }
    for (name, value) in filled {
        let value = value.unwrap_or_default().trim();
        let clipped: String = value.chars().take(MAX_ARGUMENT_CHARS).collect();
        let _ = writeln!(out, "- `{name}`: {clipped}");
    }
    out
}

impl OpeningStudyArgs {
    /// The message the prompt answers with.
    #[must_use]
    pub fn message(&self) -> String {
        message(
            OPENING_STUDY,
            &[
                ("opening", Some(self.opening.as_str())),
                ("side", self.side.as_deref()),
                ("base", self.base.as_deref()),
                ("depth", self.depth.as_deref()),
                ("language", self.language.as_deref()),
            ],
        )
    }
}

impl AnnotateGameArgs {
    /// The message the prompt answers with.
    #[must_use]
    pub fn message(&self) -> String {
        message(
            ANNOTATE_GAME,
            &[
                ("base", self.base.as_deref()),
                ("number", self.number.as_deref()),
                ("pgn", self.pgn.as_deref()),
                ("seconds_per_move", self.seconds_per_move.as_deref()),
                ("language", self.language.as_deref()),
            ],
        )
    }
}

impl EndgameStudyArgs {
    /// The message the prompt answers with.
    #[must_use]
    pub fn message(&self) -> String {
        message(
            ENDGAME_STUDY,
            &[
                ("theme", Some(self.theme.as_str())),
                ("fen", self.fen.as_deref()),
                ("base", self.base.as_deref()),
                ("language", self.language.as_deref()),
            ],
        )
    }
}

impl StrategyStudyArgs {
    /// The message the prompt answers with.
    #[must_use]
    pub fn message(&self) -> String {
        message(
            STRATEGY_STUDY,
            &[
                ("theme", Some(self.theme.as_str())),
                ("base", Some(self.base.as_str())),
                ("language", self.language.as_deref()),
            ],
        )
    }
}

impl ModelGamesArgs {
    /// The message the prompt answers with.
    #[must_use]
    pub fn message(&self) -> String {
        message(
            MODEL_GAMES,
            &[
                ("query", Some(self.query.as_str())),
                ("base", Some(self.base.as_str())),
            ],
        )
    }
}

impl LiveSessionArgs {
    /// The message the prompt answers with.
    #[must_use]
    pub fn message(&self) -> String {
        message(
            LIVE_SESSION,
            &[
                ("task", self.task.as_deref()),
                ("language", self.language.as_deref()),
            ],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_text_repeats_the_rules_and_asks_for_a_summary() {
        for text in [
            OPENING_STUDY,
            ANNOTATE_GAME,
            ENDGAME_STUDY,
            STRATEGY_STUDY,
            MODEL_GAMES,
            LIVE_SESSION,
        ] {
            assert!(
                text.contains("Never state a"),
                "the first golden rule is missing"
            );
            assert!(text.contains("## Finish"), "no closing summary");
            assert!(text.contains("summary"), "no closing summary");
        }
    }

    #[test]
    fn the_arguments_the_user_gave_are_appended() {
        let args = OpeningStudyArgs {
            opening: "Najdorf".to_owned(),
            side: Some("black".to_owned()),
            base: None,
            depth: Some("  ".to_owned()),
            language: Some("pt-BR".to_owned()),
        };
        let text = args.message();
        let listed = text
            .split_once("## Arguments")
            .expect("the arguments block")
            .1
            .to_owned();
        assert!(listed.contains("- `opening`: Najdorf"), "{listed}");
        assert!(listed.contains("- `side`: black"), "{listed}");
        assert!(listed.contains("- `language`: pt-BR"), "{listed}");
        // An absent or blank argument is not listed.
        assert!(!listed.contains("`base`"), "{listed}");
        assert!(!listed.contains("`depth`"), "{listed}");
    }

    #[test]
    fn a_prompt_without_arguments_says_so() {
        let text = AnnotateGameArgs::default().message();
        assert!(text.contains("None was given"), "{text}");
    }

    #[test]
    fn a_huge_argument_is_clipped() {
        let args = ModelGamesArgs {
            query: "x".repeat(MAX_ARGUMENT_CHARS * 2),
            base: "twic".to_owned(),
        };
        let text = args.message();
        assert!(text.len() < MODEL_GAMES.len() + MAX_ARGUMENT_CHARS + 100);
    }
}
