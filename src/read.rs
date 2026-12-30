//! Reads a file, and says what is wrong with it.
//!
//! [`read`] takes the bytes of a file and returns its content, and a [`Report`] of everything that is wrong with it. [`kind`]
//! only looks at the first bytes and says what a file seems to be.
//!
//! ```
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use midi_format::read::{FileKind, OtherFormat, ReadOptions, RefusedKind, kind, read};
//!
//! let page = b"<html><body>Not found</body></html>";
//! assert_eq!(kind(page), Some(FileKind::Other(OtherFormat::WebPage)));
//!
//! let options = ReadOptions::new(10_000_000);
//! match read(page, &options) {
//!     Ok(reading) => println!("the worst that was found: {}", reading.report.worst()),
//!     Err(refused) => {
//!         // Prints "this is a web page".
//!         println!("{refused}");
//!         assert_eq!(refused.kind, RefusedKind::OtherFormat(OtherFormat::WebPage));
//!     }
//! }
//! # Ok(())
//! # }
//! ```

use crate::{
    clip::{self, Clip},
    habit::Habits,
    mem::{Limit, OutOfMemory},
    report::Report,
    riff::{self, Riff},
    smf::{self, Smf, frame::Lead},
};

/// Limits for reading, and mistakes to accept.
///
/// ```
/// use midi_format::{program::Program, read::ReadOptions};
///
/// let options = ReadOptions::new(10_000_000);
/// // The same for files of a program that is known to break a rule.
/// let options = options.with_accept(Program::EzDrummer.habits());
/// assert_eq!(options.largest, 10_000_000);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ReadOptions {
    /// The largest file to read, in bytes. A larger one is refused before anything is read. For the memory this can take see
    /// [`Self::most_memory`].
    pub largest: u32,
    /// Mistakes that shall not count as damage, because you know that the program that wrote the file always makes them. See
    /// [`habit`](crate::habit), and [`Program::habits`](crate::program::Program::habits) for known programs. It has no effect
    /// on a clip (`.midi2`).
    pub accept: Habits,
    /// The most memory in bytes that [`read`] may use at one time, its result included. If it would need more, it returns
    /// [`RefusedKind::MemoryLimit`] without taking that memory. `None`, which [`Self::new`] sets, means no limit.
    ///
    /// Set it where the system would end your program for taking too much memory, instead of refusing the memory. With 72 times
    /// [`Self::largest`] and 80 KB no file is ever refused for its memory. 40 times `largest` and 100 KB is enough for normal
    /// files: all real ones that were measured needed less.
    ///
    /// It counts exactly what is requested from the allocator. Not counted are the bytes of the file, the stack (crate frames
    /// stay under 16 KiB unoptimised on checked Linux/Android targets, excluding standard-library frames), and what the allocator
    /// adds for itself. It does not apply to later [`Music`](crate::music::Music) calls, editing, writing, or conversion: for
    /// building `Music` see [`Smf::music_within`].
    ///
    /// ```
    /// use midi_format::read::{ReadOptions, RefusedKind, read};
    ///
    /// let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0C\0\x90\x3C\x40\x60\x80\x3C\x40\0\xFF\x2F\0";
    /// let options = ReadOptions::new(1_000).with_most_memory(4_000);
    /// assert!(read(bytes, &options).is_ok());
    ///
    /// let options = options.with_most_memory(100);
    /// assert_eq!(read(bytes, &options).err().map(|refused| refused.kind), Some(RefusedKind::MemoryLimit));
    /// ```
    pub most_memory: Option<u64>,
}

impl ReadOptions {
    /// Reads files of up to `largest` bytes, accepts no mistakes, and sets no limit for memory.
    #[must_use]
    pub const fn new(largest: u32) -> Self {
        Self {
            largest,
            accept: Habits::NONE,
            most_memory: None,
        }
    }

    /// Returns a copy with [`Self::largest`] set to `largest` bytes.
    #[must_use]
    pub const fn with_largest(self, largest: u32) -> Self {
        Self { largest, ..self }
    }

    /// The same options, with these mistakes in [`Self::accept`] in place of those before.
    ///
    /// ```
    /// use midi_format::{program::Program, read::ReadOptions};
    ///
    /// const OPTIONS: ReadOptions = ReadOptions::new(10_000_000).with_accept(Program::Mido.habits()).with_most_memory(400_000_000);
    /// assert_eq!((OPTIONS.accept, OPTIONS.most_memory), (Program::Mido.habits(), Some(400_000_000)));
    /// ```
    #[must_use]
    pub const fn with_accept(self, accept: Habits) -> Self {
        Self { accept, ..self }
    }

    /// The same options, with this limit in bytes as [`Self::most_memory`].
    #[must_use]
    pub const fn with_most_memory(self, most: u64) -> Self {
        Self {
            most_memory: Some(most),
            ..self
        }
    }
}

/// The result of [`read`].
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Reading {
    /// What is in the file.
    pub content: Content,
    /// What is wrong with the file, and what each of its bytes is.
    pub report: Report,
}

impl Reading {
    /// The tracks and events of a Standard MIDI File (`.mid`, `.rmi`). `None` if the file is a MIDI 2.0 clip: see
    /// [`Self::into_clip`].
    ///
    /// This drops the report, so look at [`Self::report`] before. If your program handles both kinds of files, match
    /// [`Self::content`] instead.
    ///
    /// ```
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # use midi_format::read::{ReadOptions, read};
    /// # let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0C\0\x90\x3C\x40\x60\x80\x3C\x40\0\xFF\x2F\0";
    /// let reading = read(bytes, &ReadOptions::new(10_000_000))?;
    /// for finding in reading.report.faults() {
    ///     println!("{finding}");
    /// }
    /// let smf = reading.into_standard().ok_or("this is a clip, not a Standard MIDI File")?;
    /// assert_eq!(smf.tracks.len(), 1);
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn into_standard(self) -> Option<Smf> {
        match self.content {
            Content::Standard(smf) => Some(smf),
            Content::Clip(_) => None,
        }
    }

    /// The content of a MIDI 2.0 Clip File (`.midi2`). `None` if the file is a Standard MIDI File: see [`Self::into_standard`].
    /// This drops the report.
    #[must_use]
    pub fn into_clip(self) -> Option<Clip> {
        match self.content {
            Content::Clip(clip) => Some(clip),
            Content::Standard(_) => None,
        }
    }

    /// Borrows the Standard MIDI File (`.mid`, `.rmi`) without consuming [`Self::report`]. `None` for other file formats.
    #[must_use]
    pub const fn as_standard(&self) -> Option<&Smf> {
        match &self.content {
            Content::Standard(smf) => Some(smf),
            Content::Clip(_) => None,
        }
    }

    /// Borrows the MIDI 2.0 Clip File (`.midi2`) without consuming [`Self::report`]. `None` for other file formats.
    #[must_use]
    pub const fn as_clip(&self) -> Option<&Clip> {
        match &self.content {
            Content::Clip(clip) => Some(clip),
            Content::Standard(_) => None,
        }
    }

    /// A copy of the content and the report.
    pub fn try_clone(&self) -> Result<Self, OutOfMemory> {
        let content = match &self.content {
            Content::Standard(smf) => Content::Standard(smf.try_clone()?),
            Content::Clip(clip) => Content::Clip(clip.try_clone()?),
        };
        Ok(Self {
            content,
            report: self.report.try_clone()?,
        })
    }
}

/// What is in a file, by its kind. If you expect only one kind, use [`Reading::into_standard`] / [`Reading::as_standard`] or
/// [`Reading::into_clip`] / [`Reading::as_clip`].
///
/// Marked `#[non_exhaustive]` so future MIDI file formats (such as the MIDI 2.0 Container File) can be added without breaking
/// existing callers.
#[derive(Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Content {
    /// A Standard MIDI File (`.mid`), also from inside a `.rmi`.
    Standard(Smf),
    /// A MIDI 2.0 Clip File (`.midi2`).
    Clip(Clip),
}

/// The error of [`read`]: why nothing could be read. It prints as one line of English.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Refused {
    /// The reason.
    pub kind: RefusedKind,
    /// The place in the file, as the number of a byte, from 0. For too little memory this is how far reading came, for a file
    /// that is too large it is [`ReadOptions::largest`].
    pub at: u32,
}

impl Refused {
    /// Too little memory at this byte: either in the machine, or more would be needed than the caller allows.
    pub(crate) const fn for_memory(limit: &Limit, at: u32) -> Self {
        Self {
            kind: if limit.is_reached() {
                RefusedKind::MemoryLimit
            } else {
                RefusedKind::Memory
            },
            at,
        }
    }
}

/// Why [`read`] refuses a file. A file with other faults is read as far as possible.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RefusedKind {
    /// It is larger than [`ReadOptions::largest`].
    TooLarge,
    /// It has no bytes.
    Empty,
    /// It is a file of another kind.
    OtherFormat(OtherFormat),
    /// There is no header of a MIDI file in it.
    NoHeader,
    /// It has the header of a MIDI file, but no track.
    NoTrack,
    /// The machine has too little memory.
    Memory,
    /// It needs more memory than [`ReadOptions::most_memory`] allows.
    MemoryLimit,
    /// Reading took more steps than any file can need. This is a bug in this crate, not a fault of the file: please report it.
    Steps,
}

/// A file format that this crate recognises but does not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum OtherFormat {
    /// A RIFF file without a MIDI file in it, for example a sound file (`.wav`).
    Riff,
    /// XMID, a format for game music.
    Xmid,
    /// E-SEQ, the old format of Yamaha's Disklavier pianos.
    Eseq,
    /// A zip archive.
    Zip,
    /// A gzip archive.
    Gzip,
    /// A web page.
    WebPage,
    /// Plain text.
    Text,
}

/// What a file seems to be, judged by [`kind`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FileKind {
    /// A Standard MIDI File (`.mid`), also after the 128 bytes that a transfer from an old Macintosh puts before a file
    /// (MacBinary).
    Standard,
    /// A MIDI 2.0 Clip File (`.midi2`).
    Clip,
    /// A MIDI file inside a RIFF file (`.rmi`).
    Rmid,
    /// A format that this crate does not read.
    Other(OtherFormat),
}

/// Reads a MIDI file: `.mid`, `.rmi` or `.midi2`. `bytes` is the content of the whole file.
///
/// A damaged file is not an error. You get everything that could be read, and [`Reading::report`] says what is wrong. All byte
/// positions count from the start of `bytes`, also for a MIDI file inside a `.rmi`.
///
/// On a 64-bit machine it uses at most 72 times the size of the file and 4 KB of memory at one time, for a clip up to 76 KB
/// more. The result is included, `bytes` is not. Most files need far less. To set a limit use [`ReadOptions::most_memory`].
///
/// # Errors
///
/// [`Refused`], if there is no MIDI header or no track in it, if it is larger than you allow, or if there is not enough memory.
/// [`RefusedKind`] lists the reasons.
///
/// # Examples
///
/// ```
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use midi_format::{read::{ReadOptions, read}, report::Level};
///
/// let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0C\0\x90\x3C\x40\x60\x80\x3C\x40\0\xFF\x2F\0";
/// let reading = read(bytes, &ReadOptions::new(10_000_000))?;
/// assert!(reading.report.accepts(Level::Repaired));
///
/// let smf = reading.into_standard().ok_or("this is a clip, not a Standard MIDI File")?;
/// assert_eq!(smf.tracks.len(), 1);
/// # Ok(())
/// # }
/// ```
pub fn read(bytes: &[u8], options: &ReadOptions) -> Result<Reading, Refused> {
    let refused = |kind, at| Refused { kind, at };
    if u32::try_from(bytes.len()).map_or(true, |size| size > options.largest) {
        return Err(refused(RefusedKind::TooLarge, options.largest));
    }
    if bytes.is_empty() {
        return Err(refused(RefusedKind::Empty, 0));
    }
    let limit = &Limit::new(options.most_memory);
    if bytes.starts_with(clip::read::HEADER) {
        return clip_behind(bytes, None, limit);
    }
    if let Some(format) = marked(bytes) {
        return Err(refused(RefusedKind::OtherFormat(format), 0));
    }
    let wrapped =
        match riff::find_within(bytes, limit).map_err(|_| Refused::for_memory(limit, 0))? {
            Riff::Rmid(frame) if frame.midi.is_some() => Some(frame),
            Riff::Rmid(_) | Riff::OtherForm(_) => {
                return Err(refused(RefusedKind::OtherFormat(OtherFormat::Riff), 0));
            }
            Riff::No => None,
        };
    let is_wrapped = wrapped.is_some();
    if !is_wrapped
        && !bytes.starts_with(b"MThd")
        && let Some(lead) = smf::read::before_clip(bytes, limit)?
    {
        return clip_behind(bytes, Some(lead), limit);
    }
    match smf::read::read(bytes, wrapped, options.accept, limit) {
        Ok((smf, report)) => Ok(Reading {
            content: Content::Standard(smf),
            report,
        }),
        // Text is looked for last: it may stand before a header. Inside an RMID frame, a missing MThd is NoHeader.
        Err(Refused {
            kind: RefusedKind::NoHeader,
            at,
        }) if !is_wrapped => Err(refused(
            written(bytes).map_or(RefusedKind::NoHeader, RefusedKind::OtherFormat),
            at,
        )),
        Err(other) => Err(other),
    }
}

fn clip_behind(bytes: &[u8], lead: Option<Lead>, limit: &Limit) -> Result<Reading, Refused> {
    let (clip, report) = clip::read::read(bytes, lead, limit)?;
    Ok(Reading {
        content: Content::Clip(clip),
        report,
    })
}

/// Says what a file seems to be by its first bytes, without reading it. It never fails, but it does not prove that the file can
/// be read.
///
/// `None` if the start of the file is not recognised. [`read`] may still accept such a file, because it also finds a header
/// that comes after other bytes.
#[must_use]
pub fn kind(bytes: &[u8]) -> Option<FileKind> {
    const MAC_BINARY: usize = 128;
    if bytes.starts_with(b"MThd") {
        return Some(FileKind::Standard);
    }
    if is_rmid(bytes) {
        return Some(FileKind::Rmid);
    }
    if bytes.starts_with(clip::read::HEADER) {
        return Some(FileKind::Clip);
    }
    if let Some(other) = marked(bytes) {
        return Some(FileKind::Other(other));
    }
    if bytes.first() == Some(&0) && stands_at(bytes, MAC_BINARY, b"MThd") {
        return Some(FileKind::Standard);
    }
    written(bytes).map(FileKind::Other)
}

fn stands_at(bytes: &[u8], at: usize, mark: &[u8]) -> bool {
    bytes.get(at..).is_some_and(|rest| rest.starts_with(mark))
}

fn is_rmid(bytes: &[u8]) -> bool {
    bytes.starts_with(b"RIFF") && stands_at(bytes, 8, b"RMID")
}

/// Recognises the other formats by fixed bytes near their start.
fn marked(bytes: &[u8]) -> Option<OtherFormat> {
    let mark = |at, mark: &[u8]| stands_at(bytes, at, mark);
    if mark(0, b"RIFF") {
        (!is_rmid(bytes)).then_some(OtherFormat::Riff)
    } else if mark(0, b"FORM") && (8..64).any(|at| mark(at, b"XMID")) {
        // A list of the pieces may stand before the first of them.
        Some(OtherFormat::Xmid)
    } else if mark(7, b"COM-ESEQ") {
        Some(OtherFormat::Eseq)
    } else if mark(0, &[0x50, 0x4B, 0x03, 0x04]) {
        Some(OtherFormat::Zip)
    } else if mark(0, &[0x1F, 0x8B]) {
        Some(OtherFormat::Gzip)
    } else {
        None
    }
}

/// Whether it is a text or a web page, judged by its first bytes.
fn written(bytes: &[u8]) -> Option<OtherFormat> {
    const LOOKED_AT: usize = 512;
    let start = bytes.get(..LOOKED_AT).unwrap_or(bytes);
    // The first letters of a MIDI file that was cut off are no text.
    if start.is_empty()
        || start.starts_with(b"MThd")
        || b"MThd".starts_with(start)
        || clip::read::HEADER.starts_with(start)
    {
        return None;
    }
    if start.iter().any(|byte| {
        *byte == 0x7F || (*byte < 0x20 && !matches!(*byte, b'\t' | b'\n' | b'\r' | 0x0C))
    }) {
        return None;
    }
    // A letter that is cut at the end of the prefix is no fault, only if more bytes follow it.
    if core::str::from_utf8(start)
        .is_err_and(|error| bytes.len() <= LOOKED_AT || error.error_len().is_some())
    {
        return None;
    }
    let page = start.trim_ascii_start();
    let begins = |mark: &[u8]| {
        page.get(..mark.len())
            .is_some_and(|first| first.eq_ignore_ascii_case(mark))
    };
    Some(if begins(b"<!doctype") || begins(b"<html") {
        OtherFormat::WebPage
    } else {
        OtherFormat::Text
    })
}

impl core::fmt::Display for OtherFormat {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.pad(match self {
            Self::Riff => "a RIFF file without MIDI data",
            Self::Xmid => "an XMID file (game music)",
            Self::Eseq => "a Yamaha E-SEQ file",
            Self::Zip => "a zip archive",
            Self::Gzip => "a gzip archive",
            Self::WebPage => "a web page",
            Self::Text => "a text file",
        })
    }
}

impl core::fmt::Display for Refused {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self.kind {
            RefusedKind::TooLarge => {
                write!(f, "file exceeds the allowed limit of {} bytes", self.at)
            }
            RefusedKind::Empty => f.pad("file is empty"),
            RefusedKind::OtherFormat(format) => write!(f, "this is {format}"),
            RefusedKind::NoHeader => f.pad("file has no MIDI header"),
            RefusedKind::NoTrack => write!(
                f,
                "file has a MIDI header but no track (at byte {:#x})",
                self.at
            ),
            RefusedKind::Memory => write!(f, "out of memory (at byte {:#x})", self.at),
            RefusedKind::MemoryLimit => write!(
                f,
                "file exceeds ReadOptions::most_memory limit (at byte {:#x})",
                self.at
            ),
            RefusedKind::Steps => write!(
                f,
                "reading exceeded step limit (at byte {:#x}); please report this midi-format bug",
                self.at
            ),
        }
    }
}

impl core::error::Error for Refused {}
