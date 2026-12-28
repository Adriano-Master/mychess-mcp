//! The address of a node: the moves from the start of the chapter to it
//! (format document section 5, D4712). `[]` is the position before the first
//! move. Input is tolerant (SAN or UCI); output is always the canonical SAN
//! of `mychess-core`.

use mychess_core::{Game, NodeId, SanMode};

use super::MAX_PATH_PLIES;

/// Why a path does not name a node.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PathError {
    /// The path holds more moves than [`MAX_PATH_PLIES`].
    #[error("the path has {plies} moves, more than the {MAX_PATH_PLIES} allowed")]
    TooLong {
        /// How many moves it holds.
        plies: usize,
    },
    /// The move at `index` is not a move of the position it reaches.
    #[error("move {index} of the path ({token}) is not playable here")]
    Unplayable {
        /// Position of the move in the path, from 0.
        index: usize,
        /// The move as it was written, clipped.
        token: String,
    },
    /// The move at `index` is legal but no node of the chapter plays it.
    #[error("the chapter has no node for move {index} of the path ({token})")]
    NotFound {
        /// Position of the move in the path, from 0.
        index: usize,
        /// The move as it was written, clipped.
        token: String,
        /// The moves the chapter does have there, in SAN.
        children: Vec<String>,
    },
    /// The tree of the chapter is broken.
    #[error("the chapter cannot be walked: {reason}")]
    Broken {
        /// What went wrong.
        reason: String,
    },
}

/// At most this many characters of a move reach an error message.
const MAX_ECHO_CHARS: usize = 24;

fn echo(token: &str) -> String {
    token.chars().take(MAX_ECHO_CHARS).collect()
}

/// The node `path` names in `game`, following variations.
///
/// # Errors
///
/// [`PathError`]: a path over the ceiling, a move that is not playable, a
/// move no node of the chapter plays, or a broken tree.
///
/// ```
/// use mychess_app::study::node_at;
/// use mychess_core::{Game, Position};
/// use mychess_pgn::read::{ReadOptions, parse_movetext};
///
/// let game = parse_movetext("1. e4 c5 2. Nf3 (2. Nc3 Nc6)", &Position::new(), &ReadOptions::default()).game;
/// let node = node_at(&game, &["e4".to_owned(), "c5".to_owned(), "Nc3".to_owned()]).expect("node");
/// assert_eq!(game.ply(node).expect("ply"), 3);
/// assert_eq!(node_at(&game, &[]).expect("root"), game.root());
/// ```
pub fn node_at(game: &Game, path: &[String]) -> Result<NodeId, PathError> {
    if path.len() > MAX_PATH_PLIES {
        return Err(PathError::TooLong { plies: path.len() });
    }
    let mut node = game.root();
    for (index, token) in path.iter().enumerate() {
        let position = game.position_at(node).map_err(|error| PathError::Broken {
            reason: error.to_string(),
        })?;
        let mv = position
            .parse_san(token, SanMode::Tolerant)
            .map(|parsed| parsed.mv)
            .or_else(|_| position.parse_uci(token))
            .map_err(|_| PathError::Unplayable {
                index,
                token: echo(token),
            })?;
        let found = game
            .find_child(node, mv)
            .map_err(|error| PathError::Broken {
                reason: error.to_string(),
            })?;
        node = found.ok_or_else(|| PathError::NotFound {
            index,
            token: echo(token),
            children: children_san(game, node),
        })?;
    }
    Ok(node)
}

/// The moves a node continues with, in SAN; empty when the tree is broken.
#[must_use]
pub fn children_san(game: &Game, node: NodeId) -> Vec<String> {
    let (Ok(children), Ok(position)) = (game.children(node), game.position_at(node)) else {
        return Vec::new();
    };
    children
        .iter()
        .filter_map(|child| {
            let mv = game.mv(*child).ok()?;
            Some(position.san(mv).unwrap_or_else(|_| position.uci(mv)))
        })
        .collect()
}

/// The path of `node`: its moves from the start of the chapter, in canonical
/// SAN. The root gives an empty path.
///
/// # Errors
///
/// [`PathError::Broken`] when the tree cannot be walked.
pub fn path_of_node(game: &Game, node: NodeId) -> Result<Vec<String>, PathError> {
    let broken = |error: mychess_core::GameError| PathError::Broken {
        reason: error.to_string(),
    };
    let nodes = game.path_to(node).map_err(broken)?;
    let mut path = Vec::with_capacity(nodes.len());
    let mut previous = game.root();
    for id in nodes {
        if id == game.root() {
            continue;
        }
        let mv = game.mv(id).map_err(broken)?;
        let position = game.position_at(previous).map_err(broken)?;
        path.push(position.san(mv).unwrap_or_else(|_| position.uci(mv)));
        previous = id;
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use mychess_core::Position;
    use mychess_pgn::read::{ReadOptions, parse_movetext};

    use super::*;

    fn game(text: &str) -> Game {
        parse_movetext(text, &Position::new(), &ReadOptions::default()).game
    }

    fn path(moves: &[&str]) -> Vec<String> {
        moves.iter().map(|m| (*m).to_owned()).collect()
    }

    #[test]
    fn a_path_reaches_a_node_of_a_variation() {
        let game = game("1. e4 c5 2. Nf3 (2. Nc3 Nc6 3. g3) 2... d6");
        let node = node_at(&game, &path(&["e4", "c5", "Nc3", "Nc6", "g3"])).expect("node");
        assert_eq!(game.ply(node).expect("ply"), 5);
        assert_eq!(
            path_of_node(&game, node).expect("path"),
            path(&["e4", "c5", "Nc3", "Nc6", "g3"])
        );
    }

    #[test]
    fn the_input_is_tolerant_and_the_output_is_canonical() {
        let game = game("1. e4 e5 2. Nf3 Nc6 3. Bb5");
        let node = node_at(&game, &path(&["e2e4", "e7e5", "Ngf3", "Nc6", "Bf1b5"])).expect("node");
        assert_eq!(
            path_of_node(&game, node).expect("path"),
            path(&["e4", "e5", "Nf3", "Nc6", "Bb5"])
        );
    }

    #[test]
    fn the_root_is_the_empty_path() {
        let game = game("1. e4");
        assert_eq!(node_at(&game, &[]).expect("root"), game.root());
        assert!(path_of_node(&game, game.root()).expect("path").is_empty());
    }

    #[test]
    fn a_move_the_chapter_does_not_have_names_the_ones_it_has() {
        let game = game("1. e4 c5 2. Nf3 (2. Nc3)");
        let error = node_at(&game, &path(&["e4", "c5", "d4"])).expect_err("not found");
        match error {
            PathError::NotFound {
                index, children, ..
            } => {
                assert_eq!(index, 2);
                assert_eq!(children, path(&["Nf3", "Nc3"]));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_move_that_is_not_playable_is_refused_before_the_tree() {
        let game = game("1. e4 c5");
        let error = node_at(&game, &path(&["e4", "Qd8"])).expect_err("unplayable");
        assert!(
            matches!(error, PathError::Unplayable { index: 1, .. }),
            "{error:?}"
        );
        let error = node_at(&game, &path(&["nonsense"])).expect_err("unparsable");
        assert!(
            matches!(error, PathError::Unplayable { index: 0, .. }),
            "{error:?}"
        );
    }

    #[test]
    fn a_path_over_the_ceiling_is_refused_without_walking_the_tree() {
        let game = game("1. e4");
        let long: Vec<String> = (0..=MAX_PATH_PLIES).map(|_| "e4".to_owned()).collect();
        assert!(matches!(
            node_at(&game, &long).expect_err("too long"),
            PathError::TooLong { .. }
        ));
    }
}
