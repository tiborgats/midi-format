//! What was found about notes, controllers and texts.

use core::fmt;

use super::said;
use crate::{
    music::{EndedBy, NoteFindingKind, Remark},
    names::controller_name,
    text::{Encoding, Known, LyricPart, MarkFault, MarkFaultKind, Quoted, ValuePart},
};

said!(NoteFindingKind, {
    Self::PerhapsNote => "Note On with velocity 0 may have been intended as a note",
    Self::NoEnd => "note has no end in the file",
    Self::Overlap => "another note on the same key began before this one ended",
    Self::NoStart => "note end without a matching sounding note",
    Self::EndInOtherTrack => "note ends in a different track",
    Self::EndedByMode => "note has no Note Off; ended by a channel mode message",
});

impl fmt::Display for EndedBy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::NoteOff => "Note Off",
            Self::VelocityZero => "Note On with velocity 0",
            Self::Mode(controller) => {
                write!(f, "channel mode message {}", controller.get())?;
                if let Some(name) = controller_name(*controller) {
                    write!(f, " ({name})")?;
                }
                return Ok(());
            }
        })
    }
}

impl fmt::Display for Remark {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BankHalf { missing } => write!(f, "program change sent without the {missing} half of its bank number"),
            Self::ParameterHalf { missing } => write!(f, "parameter value sent without the {missing} half of its number"),
            Self::NoParameter => f.pad("parameter value sent while no parameter is selected"),
            Self::StepFromUnknown => f.pad("parameter stepped up or down from an unknown value"),
        }
    }
}

said!(Encoding, {
    Self::Utf8 => "UTF-8",
    Self::Utf16Be => "UTF-16 (big-endian)",
    Self::Utf16Le => "UTF-16 (little-endian)",
    Self::Windows1250 => "Windows-1250",
    Self::Windows1251 => "Windows-1251",
    Self::Windows1252 => "Windows-1252",
    Self::Windows1253 => "Windows-1253",
    Self::ShiftJis => "Shift-JIS",
});

/// The encoding, and how it is known.
impl fmt::Display for Known {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ascii => f.pad("ASCII"),
            Self::Declared(encoding) => write!(f, "{encoding} (declared in the file)"),
            Self::ByStandard => write!(f, "{} (RP-026 default when undeclared)", Encoding::Windows1252),
            Self::Utf8 => write!(f, "{} (valid UTF-8 bytes)", Encoding::Utf8),
            Self::Guessed(encoding) => write!(f, "{encoding} (guessed)"),
            Self::UndefinedCodeSet => f.pad("undefined encoding (not in RP-026)"),
            Self::Set => f.pad("held as Unicode; encoded when the file is written"),
        }
    }
}

said!(MarkFaultKind, {
    Self::Undefined => "undefined or misplaced RP-026 lyric mark",
    Self::NotClosed => "unclosed bracket",
    Self::ClosedByNext => "unclosed bracket implicitly closed by what follows",
    Self::OneByteLineEnd => "single-byte line ending in a UTF-16 lyric",
});

/// What is wrong and where.
impl fmt::Display for MarkFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (byte {} of text)", self.kind, self.at)
    }
}

/// Words between quotes, and names for the rest: `"Hel"`, `end of line`.
impl fmt::Display for LyricPart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(words) => write!(f, "{:?}", Quoted(words)),
            Self::LineEnd => f.pad("end of line"),
            Self::ParagraphEnd => f.pad("end of paragraph"),
            Self::Tab => f.pad("tab"),
            Self::Ruby(letters) => write!(f, "{:?} (ruby above previous text)", Quoted(letters)),
            Self::Song { field, value } => {
                write!(f, "song info {:?}:", Quoted(field))?;
                for part in value {
                    write!(f, " {part}")?;
                }
                Ok(())
            }
        }
    }
}

/// Words between quotes; ruby annotations are marked.
impl fmt::Display for ValuePart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(words) => write!(f, "{:?}", Quoted(words)),
            Self::Ruby(letters) => write!(f, "{:?} (ruby above previous text)", Quoted(letters)),
        }
    }
}
