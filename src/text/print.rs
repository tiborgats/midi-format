//! Prints texts between quotes. The library looks up in tables which letters can be seen, by an index in
//! its code.

use core::fmt;

/// A text as Rust would write it, but with every letter as it is that is no control character.
pub(crate) struct Quoted<'a>(pub &'a str);

impl fmt::Debug for Quoted<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("\"")?;
        for letter in self.0.chars() {
            quoted_letter(f, letter, '"')?;
        }
        f.write_str("\"")
    }
}

/// The same for one letter.
pub(crate) struct QuotedLetter(pub char);

impl fmt::Debug for QuotedLetter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("'")?;
        quoted_letter(f, self.0, '\'')?;
        f.write_str("'")
    }
}

/// A letter inside a text between quotes of this kind.
pub(crate) fn quoted_letter(f: &mut fmt::Formatter<'_>, letter: char, quote: char) -> fmt::Result {
    match letter {
        '\r' => f.write_str("\\r"),
        '\n' => f.write_str("\\n"),
        '\t' => f.write_str("\\t"),
        '\0' => f.write_str("\\0"),
        _ if letter.is_control() => write!(f, "\\u{{{:x}}}", u32::from(letter)),
        _ => {
            if letter == quote || letter == '\\' {
                f.write_str("\\")?;
            }
            f.write_str(letter.encode_utf8(&mut [0; 4]))
        }
    }
}
