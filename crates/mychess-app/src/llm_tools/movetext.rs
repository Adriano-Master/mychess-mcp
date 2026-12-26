//! A small reader for the main line of PGN movetext (`1.e4 e5 2.Nf3`).
//!
//! `mychess_pgn::read::parse_movetext` builds a whole game tree, but it drops
//! unparsable tokens and keeps no trace of the text as written, so it cannot
//! tell the LLM *which* token of its input is wrong (D4750). This reader only
//! separates the moves of the main line from the rest; every move is then
//! validated by `mychess-core`, exactly as the `moves` list is.

/// Most characters of movetext accepted in one call.
pub const MAX_MOVETEXT_CHARS: usize = 64 * 1024;

/// What [`read_main_line`] found.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MainLine {
    /// The move tokens of the main line, as written (numbers removed).
    pub moves: Vec<String>,
    /// What was ignored, in plain English (each remark at most once).
    pub warnings: Vec<String>,
}

#[derive(Default)]
struct Reader {
    out: MainLine,
    token: String,
    depth: usize,
    comments: bool,
    variations: bool,
    nags: bool,
    finished: bool,
}

impl Reader {
    fn warn_once(&mut self, flag: fn(&mut Reader) -> &mut bool, text: &str) {
        let slot = flag(self);
        if !*slot {
            *slot = true;
            self.out.warnings.push(text.to_owned());
        }
    }

    fn flush(&mut self) {
        if self.token.is_empty() {
            return;
        }
        let token = std::mem::take(&mut self.token);
        if self.finished {
            return;
        }
        if self.depth > 0 {
            // Inside a variation: skipped.
            return;
        }
        if is_result(&token) {
            self.finished = true;
            return;
        }
        if token.starts_with('$') {
            self.warn_once(|r| &mut r.nags, "NAGs ($n) were ignored");
            return;
        }
        let stripped = strip_move_number(&token);
        // A move is never only dots or only digits (`...`, `1`, `1 . e4`).
        let loose = stripped.chars().all(|c| matches!(c, '.' | '\u{2026}'))
            || stripped.bytes().all(|b| b.is_ascii_digit());
        if !loose {
            self.out.moves.push(stripped.to_owned());
        }
    }
}

fn is_result(token: &str) -> bool {
    matches!(token, "1-0" | "0-1" | "1/2-1/2" | "*" | "\u{bd}-\u{bd}")
}

/// Removes a leading move number: `12.` and `12...` and the number of
/// `12.Nf3`. Text that does not start with digits and a dot (`0-0`) is kept.
fn strip_move_number(token: &str) -> &str {
    let digits = token.bytes().take_while(u8::is_ascii_digit).count();
    let rest = if digits > 0 && token.as_bytes().get(digits) == Some(&b'.') {
        &token[digits..]
    } else {
        token
    };
    // Dots or ellipses glued to the move (`1...e5`, `\u{2026}e5`) go too.
    rest.trim_start_matches(['.', '\u{2026}'])
}

/// Reads the main line of `text`. Comments (`{...}` and `;...`), variations
/// (`(...)`), NAGs (`$n`), escape lines (`%...`), move numbers and the final
/// result token are skipped; the first four are reported in `warnings`.
#[must_use]
pub fn read_main_line(text: &str) -> MainLine {
    let mut reader = Reader::default();
    let mut chars = text.chars().peekable();
    let mut at_line_start = true;
    while let Some(c) = chars.next() {
        match c {
            '{' => {
                reader.flush();
                reader.warn_once(|r| &mut r.comments, "comments were ignored");
                for c in chars.by_ref() {
                    if c == '}' {
                        break;
                    }
                }
            }
            ';' => {
                reader.flush();
                reader.warn_once(|r| &mut r.comments, "comments were ignored");
                for c in chars.by_ref() {
                    if c == '\n' || c == '\r' {
                        break;
                    }
                }
                at_line_start = true;
                continue;
            }
            '%' if at_line_start && reader.token.is_empty() => {
                for c in chars.by_ref() {
                    if c == '\n' || c == '\r' {
                        break;
                    }
                }
                continue;
            }
            '(' => {
                reader.flush();
                reader.warn_once(|r| &mut r.variations, "variations were ignored");
                reader.depth += 1;
            }
            ')' => {
                reader.flush();
                reader.depth = reader.depth.saturating_sub(1);
            }
            c if c.is_whitespace() => reader.flush(),
            c => reader.token.push(c),
        }
        at_line_start = c == '\n' || c == '\r';
    }
    reader.flush();
    reader.out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moves(text: &str) -> Vec<String> {
        read_main_line(text).moves
    }

    #[test]
    fn reads_numbers_glued_to_moves() {
        assert_eq!(moves("1.e4 e5 2.Nf3 Nc6"), ["e4", "e5", "Nf3", "Nc6"]);
        assert_eq!(moves("1. e4 e5 2... Nc6"), ["e4", "e5", "Nc6"]);
        assert_eq!(moves("12...Nf6"), ["Nf6"]);
    }

    #[test]
    fn castling_with_zeros_is_a_move_not_a_number() {
        assert_eq!(moves("1.0-0 0-0-0"), ["0-0", "0-0-0"]);
    }

    #[test]
    fn stops_at_the_result() {
        assert_eq!(moves("1.e4 e5 1-0 2.Nf3"), ["e4", "e5"]);
        assert_eq!(moves("1.e4 *"), ["e4"]);
    }

    #[test]
    fn comments_variations_and_nags_are_skipped_with_warnings() {
        let line = read_main_line("1.e4 {king pawn} e5 $1 (1...c5 2.Nf3) 2.Nf3 ; rest\n Nc6");
        assert_eq!(line.moves, ["e4", "e5", "Nf3", "Nc6"]);
        assert_eq!(line.warnings.len(), 3, "{:?}", line.warnings);
    }

    #[test]
    fn nested_variations_and_unbalanced_parentheses_do_not_panic() {
        assert_eq!(moves("1.e4 (1.d4 (1.c4) d5) e5"), ["e4", "e5"]);
        assert_eq!(moves(")) 1.e4 (1.d4"), ["e4"]);
        assert_eq!(moves("{open comment 1.e4"), Vec::<String>::new());
    }

    #[test]
    fn loose_dots_and_loose_numbers_are_skipped() {
        assert_eq!(moves("1.e4 {c} ... e5"), ["e4", "e5"]);
        assert_eq!(moves("1 . e4 1 ... e5"), ["e4", "e5"]);
        assert_eq!(moves("1.e4 \u{2026} e5"), ["e4", "e5"]);
        assert_eq!(moves("1.e4 \u{2026}e5"), ["e4", "e5"]);
        assert_eq!(moves("\u{2026}e5 ...Nf6"), ["e5", "Nf6"]);
    }

    #[test]
    fn escape_lines_are_skipped() {
        assert_eq!(moves("% comment line\n1.e4"), ["e4"]);
    }

    #[test]
    fn empty_and_number_only_texts_have_no_moves() {
        assert_eq!(moves(""), Vec::<String>::new());
        assert_eq!(moves("1. 2. 3..."), Vec::<String>::new());
    }
}
