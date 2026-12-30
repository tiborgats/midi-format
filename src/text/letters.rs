//! The script and the case of the letters that the guessed encodings hold: Windows-1250 to -1253 and
//! Shift-JIS.
//!
//! The library knows them for all of Unicode, but by tables with an index in their code, so that a way
//! to a panic stays in it. A letter from outside those five tables is asked for only where a text is valid UTF-8, and
//! there only whether it is Latin, Greek or Cyrillic.

/// The script of a letter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Script {
    Latin,
    Greek,
    Cyrillic,
    /// Kana and kanji.
    Japanese,
}

impl Script {
    /// `None` if it is no letter. The signs `ª` and `º`, for "a" and "o" after a number, count as none, and neither does `µ`, which
    /// is used alone.
    pub(super) const fn of(letter: char) -> Option<Self> {
        Some(match letter {
            // Signs among the letters: × ÷ and the Greek accents alone.
            '\u{D7}' | '\u{F7}' | '\u{384}' | '\u{385}' => return None,
            'A'..='Z'
            | 'a'..='z'
            | '\u{C0}'..='\u{24F}'
            | '\u{1E00}'..='\u{1EFF}'
            | '\u{212B}'
            | '\u{FF21}'..='\u{FF3A}'
            | '\u{FF41}'..='\u{FF5A}' => Self::Latin,
            '\u{370}'..='\u{3FF}' | '\u{1F00}'..='\u{1FFF}' => Self::Greek,
            '\u{400}'..='\u{52F}' => Self::Cyrillic,
            '\u{3005}'..='\u{3007}'
            | '\u{3041}'..='\u{3096}'
            | '\u{309D}'..='\u{309F}'
            | '\u{30A1}'..='\u{30FA}'
            | '\u{30FC}'..='\u{30FF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FF66}'..='\u{FF9F}' => Self::Japanese,
            _ => return None,
        })
    }
}

/// Whether it is a capital. Every other Latin, Greek and Cyrillic letter of the tables is a small one.
pub(super) fn is_capital(letter: char) -> bool {
    match letter {
        // Pairs, the capital first: at an even number, but at an odd one in the second row.
        '\u{100}'..='\u{137}' | '\u{14A}'..='\u{177}' | '\u{490}'..='\u{491}' => is_even(letter),
        '\u{139}'..='\u{148}' | '\u{179}'..='\u{17E}' => !is_even(letter),
        'A'..='Z'
        | '\u{C0}'..='\u{DE}'
        | '\u{178}'
        | '\u{386}'..='\u{38F}'
        | '\u{391}'..='\u{3AB}'
        | '\u{400}'..='\u{42F}'
        | '\u{212B}'
        | '\u{FF21}'..='\u{FF3A}' => true,
        _ => false,
    }
}

fn is_even(letter: char) -> bool {
    u32::from(letter) & 1 == 0
}
