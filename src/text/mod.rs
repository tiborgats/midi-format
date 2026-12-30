//! Character encodings of texts, the marks in lyrics, and letters with accents.
//!
//! Most MIDI files do not state a text encoding. When decoding a file via [`Music::texts`](crate::music::Music::texts) or
//! [`Music::lyrics`](crate::music::Music::lyrics), the crate resolves each text in five steps and records how in [`Known`]:
//!
//! 1. **Declared:** RP-026 lyric tag (`{@LATIN}`, `{@JP}`) or UTF-16/UTF-8 BOM → [`Known::Declared`] (or [`Known::UndefinedCodeSet`]).
//! 2. **Plain ASCII:** all bytes `< 0x80` → [`Known::Ascii`].
//! 3. **Valid UTF-8:** unambiguous multi-byte UTF-8 → [`Known::Utf8`].
//! 4. **Shift-JIS:** whole-file Japanese evidence (kana/kanji pairs across texts) → [`Known::Guessed`].
//! 5. **Windows single-byte encodings:** remaining texts scored together across Windows-1252, Windows-1250, Windows-1251, and
//!    Windows-1253 (ties broken by caller `prefer`, else the first tied encoding in that order) → [`Known::ByStandard`] for
//!    Windows-1252 lyrics, else [`Known::Guessed`].
//!
//! If a guess is wrong, [`Text::as_encoding`] re-decodes the preserved original bytes in any encoding.
//!
//! The functions here work on single texts:
//!
//! | You want to | Use |
//! |---|---|
//! | convert between bytes and characters | [`decode`], [`encode`] |
//! | find the encodings of several texts | [`guess`] |
//! | read the marks in a lyric, such as the end of a line | [`parts`], or [`pieces`] for several lyrics in a row |
//! | write a lyric with its marks | [`escaped`], [`escaped_pieces`] |
//! | join letters and accents into one character each | [`compose`] |
//!
//! ```
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use midi_format::text::{Encoding, Known, LyricPart, Text, decode, encode, parts};
//!
//! let bytes = encode("Őszi dal", Encoding::Windows1250)?;
//! assert_eq!(decode(&bytes, Encoding::Windows1250)?, "Őszi dal");
//! // The same bytes, wrongly taken for Western European, and put right.
//! let text = Text::read(bytes, Known::Guessed(Encoding::Windows1252))?;
//! assert_eq!(text.text, "Õszi dal");
//! assert_eq!(text.as_encoding(Encoding::Windows1250)?, "Őszi dal");
//!
//! // The marks in a lyric: here the end of a line, written as the two characters `\` and `r`.
//! assert_eq!(parts("la\\r")?.parts, [LyricPart::Text("la".into()), LyricPart::LineEnd]);
//! # Ok(())
//! # }
//! ```

mod encoding;
mod guess;
mod letters;
mod lyrics;
mod normal;
mod print;
mod tables;

use alloc::{string::String, vec::Vec};
use core::fmt;

use crate::mem::{self, OutOfMemory};

pub use encoding::{EncodeError, Encoding, decode, encode};
pub(crate) use encoding::{by_mark, each_letter, encode_into, recode_into};
pub use guess::guess;
pub(crate) use guess::{Heard, in_utf8, judged, needs_utf8_mark};
pub(crate) use lyrics::{
    InRow, Letters, as_events, code_set, only_states_code_set, pieces_behind, statement,
};
pub use lyrics::{
    LyricError, LyricPart, LyricParts, LyricPiece, LyricPieces, MarkFault, MarkFaultKind,
    ValuePart, escaped, escaped_pieces, parts, pieces,
};
pub use normal::compose;
pub(crate) use print::{Quoted, QuotedLetter, quoted_letter};

/// A text: its bytes, its characters, and how its encoding was found.
/// Does not implement `Clone` to stay OOM-safe; use [`Text::try_clone`].
#[derive(PartialEq, Eq)]
pub struct Text {
    /// The bytes as in the file. For [`Known::Set`], which has none there yet, UTF-8.
    pub bytes: Vec<u8>,
    /// The characters, without a byte order mark and without one zero at the end. The marks of a lyric are still in it;
    /// [`Self::parts`] resolves them. Bytes that are no character in the encoding appear as U+FFFD (�). Empty if nobody knows the
    /// encoding ([`Known::UndefinedCodeSet`]).
    pub text: String,
    /// How its encoding was found.
    pub known: Known,
}

impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Text {{ bytes: {:?}, text: {:?}, known: {:?} }}",
            self.bytes,
            Quoted(&self.text),
            self.known
        )
    }
}

/// How the encoding of a text was found, and so how far its characters can be trusted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Known {
    /// It is plain ASCII, so its characters are certain.
    Ascii,
    /// The file states it: by a mark in the lyrics such as `{@LATIN}`, or by a byte order mark.
    Declared(Encoding),
    /// A lyric for which the file states nothing. The standard sets Windows-1252 for these, and the texts of the file fit it.
    ByStandard,
    /// It is valid UTF-8, which a text in another encoding hardly ever is by chance. If the only character beyond ASCII is one of
    /// U+0250–U+07FF (except combining marks U+0300–U+033F) beside a Latin letter and a Windows encoding reads the bytes with no
    /// breaks, the text goes to guessing ([`Self::Guessed`] or [`Self::ByStandard`]).
    Utf8,
    /// The file does not say it. This is the most likely one, and it may be wrong.
    Guessed(Encoding),
    /// A lyric that states an encoding ("code set") which no document defines. Only its bytes are known.
    UndefinedCodeSet,
    /// A lyric that your program has set as characters. It gets its encoding when the file is written; until then [`Text::bytes`]
    /// holds UTF-8.
    Set,
}

impl Known {
    /// The encoding with which the bytes can be decoded. `None` for [`Self::UndefinedCodeSet`].
    #[must_use]
    pub const fn encoding(self) -> Option<Encoding> {
        match self {
            Self::Ascii | Self::Utf8 | Self::Set => Some(Encoding::Utf8),
            Self::Declared(encoding) | Self::Guessed(encoding) => Some(encoding),
            Self::ByStandard => Some(Encoding::Windows1252),
            Self::UndefinedCodeSet => None,
        }
    }
}

impl Text {
    /// Decodes `bytes` in the encoding that `known` names. [`guess`] finds that for you.
    pub fn read(bytes: Vec<u8>, known: Known) -> Result<Self, OutOfMemory> {
        let text = match known.encoding() {
            Some(encoding) => decode(&bytes, encoding)?,
            None => String::new(),
        };
        Ok(Self { bytes, text, known })
    }

    /// Decodes the same bytes in another encoding, for example if the guess was wrong.
    pub fn as_encoding(&self, encoding: Encoding) -> Result<String, OutOfMemory> {
        decode(&self.bytes, encoding)
    }

    /// Reads it as a lyric: words, line ends and so on.
    pub fn parts(&self) -> Result<LyricParts, OutOfMemory> {
        let mut found = lyrics::parts_behind(self.in_row())?;
        if let Some(fault) = self.fault() {
            mem::push(&mut found.faults, fault)?;
        }
        Ok(found)
    }

    /// The lyric for a row. Whether it begins with the mark of a code set is judged by its bytes: in UTF-16 the same letters are no
    /// such mark. A newly set lyric (`Known::Set`) never declares a code set; an undefined code set keeps its mark length so it
    /// still terminates an earlier open ruby bracket.
    pub(crate) fn in_row(&self) -> InRow<'_> {
        let mark = match self.known {
            Known::Set => 0,
            Known::UndefinedCodeSet => lyrics::code_set(&self.bytes).map_or(0, |(_, len)| len),
            _ => lyrics::mark_len(&self.bytes),
        };
        (&self.text, mark)
    }

    /// What is wrong with it as a lyric, apart from its marks.
    pub(crate) fn fault(&self) -> Option<MarkFault> {
        let is_utf16 = self.known.encoding().is_some_and(Encoding::is_utf16);
        let is_one_byte = matches!(*self.bytes, [0x0D | 0x0A]);
        (is_utf16 && is_one_byte).then_some(MarkFault {
            kind: MarkFaultKind::OneByteLineEnd,
            at: 0,
        })
    }

    /// A copy.
    pub fn try_clone(&self) -> Result<Self, OutOfMemory> {
        Ok(Self {
            bytes: mem::copy(&self.bytes)?,
            text: mem::text(&self.text)?,
            known: self.known,
        })
    }
}
