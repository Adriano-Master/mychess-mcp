//! The `study_id`: the name of the file, made from the name of the study
//! (format document section 2).

/// Characters a `study_id` may hold.
pub const MAX_STUDY_ID_CHARS: usize = 64;

/// Names Windows refuses as a file name, whatever the extension.
const RESERVED: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// The ASCII letters an accented Latin letter folds to, so that
/// `"Defesa Índia"` gives `defesa-india` and not `defesa-ndia`. Only the
/// Latin-1 Supplement and Latin Extended-A are covered, which is every
/// language the interface has; anything else becomes a hyphen.
fn fold(c: char) -> Option<&'static str> {
    Some(match c {
        'À'..='Å' | 'à'..='å' | 'Ā'..='ă' | 'Ą' | 'ą' => "a",
        'Æ' | 'æ' => "ae",
        'Ç' | 'ç' | 'Ć'..='ď' => "c",
        'È'..='Ë' | 'è'..='ë' | 'Ē'..='ě' => "e",
        'Ì'..='Ï' | 'ì'..='ï' | 'Ĩ'..='ı' => "i",
        'Ð' | 'ð' | 'Đ' | 'đ' => "d",
        'Ñ' | 'ñ' | 'Ń'..='ň' => "n",
        'Ò'..='Ö' | 'Ø' | 'ò'..='ö' | 'ø' | 'Ō'..='ő' => "o",
        'Œ' | 'œ' => "oe",
        'Ù'..='Ü' | 'ù'..='ü' | 'Ũ'..='ų' => "u",
        'Ý' | 'ý' | 'ÿ' | 'Ŷ'..='Ÿ' => "y",
        'ß' => "ss",
        'Þ' | 'þ' => "th",
        'Ĝ'..='ġ' => "g",
        'Ĥ' | 'ĥ' | 'Ħ' | 'ħ' => "h",
        'Ĵ' | 'ĵ' => "j",
        'Ķ'..='ĸ' => "k",
        'Ĺ'..='ŀ' | 'Ł' | 'ł' => "l",
        'Ŕ'..='ř' => "r",
        'Ś'..='š' | 'ſ' => "s",
        'Ţ'..='ŧ' => "t",
        'Ŵ' | 'ŵ' => "w",
        'Ź'..='ž' => "z",
        _ => return None,
    })
}

/// The `study_id` of `name`: folded to ASCII, lower case, with every other
/// run of characters as one hyphen, at most [`MAX_STUDY_ID_CHARS`]
/// characters, never empty and never a name Windows reserves.
///
/// ```
/// use mychess_app::study::study_id_of;
///
/// assert_eq!(study_id_of("Najdorf: 6.Bg5!"), "najdorf-6-bg5");
/// assert_eq!(study_id_of("Defesa Índia"), "defesa-india");
/// assert_eq!(study_id_of("***"), "study");
/// assert_eq!(study_id_of("con"), "con-study");
/// ```
#[must_use]
pub fn study_id_of(name: &str) -> String {
    let mut id = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            id.push(c.to_ascii_lowercase());
        } else if let Some(folded) = fold(c) {
            id.push_str(folded);
        } else if !id.ends_with('-') {
            id.push('-');
        }
    }
    // Truncating on a character boundary is safe: the id is ASCII by now.
    id.truncate(MAX_STUDY_ID_CHARS);
    let id = id.trim_matches('-');
    if id.is_empty() {
        return "study".to_owned();
    }
    if RESERVED.contains(&id) {
        return format!("{id}-study");
    }
    id.to_owned()
}

/// Whether `id` may be used as a `study_id` read from a call: only
/// `[a-z0-9-]`, 1 to [`MAX_STUDY_ID_CHARS`] characters, and never a path.
///
/// ```
/// use mychess_app::study::valid_study_id;
///
/// assert!(valid_study_id("najdorf-6-bg5"));
/// assert!(!valid_study_id("../etc/passwd"));
/// assert!(!valid_study_id("Najdorf"));
/// assert!(!valid_study_id(""));
/// ```
#[must_use]
pub fn valid_study_id(id: &str) -> bool {
    !id.is_empty()
        && id.chars().count() <= MAX_STUDY_ID_CHARS
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The `study_id` of `name` that no id of `taken` holds, ignoring case (the
/// file systems of Windows and macOS do): `-2`, `-3`... are appended.
#[must_use]
pub fn unique_study_id(name: &str, taken: &[String]) -> String {
    let base = study_id_of(name);
    let free = |candidate: &str| !taken.iter().any(|id| id.eq_ignore_ascii_case(candidate));
    if free(&base) {
        return base;
    }
    // The suffix must still fit the ceiling, so the stem gives way to it.
    (2..=u32::MAX)
        .map(|n| {
            let suffix = format!("-{n}");
            let room = MAX_STUDY_ID_CHARS.saturating_sub(suffix.len());
            let mut stem = base.clone();
            stem.truncate(room);
            format!("{}{suffix}", stem.trim_end_matches('-'))
        })
        .find(|candidate| free(candidate))
        .unwrap_or(base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_id_keeps_letters_digits_and_single_hyphens() {
        assert_eq!(study_id_of("  The  King's   Gambit  "), "the-king-s-gambit");
        assert_eq!(study_id_of("Ruy López — 3...a6"), "ruy-lopez-3-a6");
        assert_eq!(study_id_of("Grünfeld"), "grunfeld");
        assert_eq!(
            study_id_of("Trompowsky (1.d4 Nf6 2.Bg5)"),
            "trompowsky-1-d4-nf6-2-bg5"
        );
    }

    #[test]
    fn the_id_is_never_longer_than_the_ceiling() {
        let id = study_id_of(&"a".repeat(200));
        assert_eq!(id.chars().count(), MAX_STUDY_ID_CHARS);
        assert!(valid_study_id(&id));
    }

    #[test]
    fn every_reserved_name_of_windows_gets_a_suffix() {
        for name in RESERVED {
            let id = study_id_of(name);
            assert_eq!(id, format!("{name}-study"));
            assert!(valid_study_id(&id));
        }
    }

    #[test]
    fn a_taken_id_gets_a_number_whatever_its_case() {
        let taken = vec!["najdorf".to_owned(), "NAJDORF-2".to_owned()];
        assert_eq!(unique_study_id("Najdorf", &taken), "najdorf-3");
        assert_eq!(unique_study_id("Other", &taken), "other");
    }

    #[test]
    fn the_number_of_a_long_name_still_fits_the_ceiling() {
        let long = "b".repeat(200);
        let taken = vec![study_id_of(&long)];
        let next = unique_study_id(&long, &taken);
        assert!(next.ends_with("-2"), "{next}");
        assert!(next.chars().count() <= MAX_STUDY_ID_CHARS);
        assert!(valid_study_id(&next));
    }

    #[test]
    fn an_id_from_a_call_is_never_a_path() {
        for bad in [
            "../x",
            "a/b",
            "a\\b",
            "..",
            ".",
            "Najdorf",
            "najdorf_6",
            "nah dorf",
            "",
            &"a".repeat(65),
        ] {
            assert!(!valid_study_id(bad), "{bad}");
        }
    }
}
