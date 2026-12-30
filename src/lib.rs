//! Reads, edits, and writes MIDI files (`.mid`, `.rmi`, `.midi2`, `.syx`), and decodes/encodes live MIDI 1.0 and 2.0 streams.
//!
//! You pass bytes or 32-bit words, and get structured tracks, paired notes, seconds, bars, decoded lyrics, and a full diagnostic
//! report — or encode back to bytes. File I/O, device connections, and audio synthesis stay in your program.
//!
//! `read()` handles both file formats: Standard MIDI Files (`.mid` and RIFF-wrapped `.rmi`) as `Smf`, and MIDI 2.0 Clip Files
//! (`.midi2`) as `Clip`.
//!
//! # Quickstart
//!
//! ```
//! # #[cfg(feature = "alloc")]
//! # mod quickstart {
//! # pub fn run() { main().unwrap() }
//! use midi_format::{
//!     ReadOptions,
//!     names::{Spelling, note_name},
//!     read,
//! };
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0C\0\x90\x3C\x40\x60\x80\x3C\x40\0\xFF\x2F\0";
//!
//!     // Refuse files larger than 10 MB. Before calling `into_standard()`, inspect `reading.report`.
//!     let smf = read(bytes, &ReadOptions::new(10_000_000))?.into_standard().ok_or("a MIDI 2.0 clip, not a .mid file")?;
//!     // For format 2 files (multiple independent patterns), iterate over `smf.music()?` instead.
//!     let music = smf.single_music()?;
//!     let tempo = music.tempo_map();
//!     for note in music.notes().all() {
//!         // `key` is `None` if its byte was damaged. `4` labels middle C as "C4" (some tools use C3 or C5).
//!         let key = note.key.map_or("an unknown key".to_string(), |key| note_name(key, 4, Spelling::Sharps).to_string());
//!         let start = tempo.time_at(note.start.at);
//!         let length = note.end.and_then(|end| tempo.time_between(note.start.at, end.tick.at));
//!         println!("channel {}: {key} at {start:?} for {length:?}", note.channel.number());
//!     }
//!     Ok(())
//! }
//! # }
//! # #[cfg(feature = "alloc")]
//! # quickstart::run();
//! ```
//!
//! It prints `channel 1: C4 at Some(0ns) for Some(500ms)`. A time is `None` only when the file cannot define it (for example, the
//! length of a note that never ends, or an invalid tick division).
//!
//! # Module map
//!
//! **Files (`.mid`, `.rmi`, `.midi2`)**
//!
//! | Task | Module |
//! |---|---|
//! | Read a file or sniff its format | `read` |
//! | Inspect faults, byte stretches, and trust levels | `report` |
//! | Accept known mistakes from specific programs | [`habit`], [`program`] |
//! | Inspect tracks, events, headers, and chunks of a `.mid` | `smf` |
//! | Build a `.mid`, add notes/events, or repair damage | `smf::build` |
//! | Cut, append, transpose, reformat, or clean up a `.mid` | `smf::edit` |
//! | Write a `.mid` or `.rmi` and inspect changes/refusals | `smf::write` |
//! | Query paired notes, seconds, bars, channel state, and decoded lyrics | `music` |
//! | Read, build, repair, and write a `.midi2` clip | `clip` |
//! | Convert between `.mid` and `.midi2` | `convert` |
//! | Inspect or wrap RIFF `.rmi` containers directly | `riff` |
//!
//! **Live MIDI & SysEx**
//!
//! | Task | Module |
//! |---|---|
//! | Decode/encode live MIDI 1.0 bytes and MIDI 2.0 UMP packets | [`live`] |
//! | Translate live streams between MIDI 1.0 and 2.0 | [`translate`] |
//! | Read and write `.syx` SysEx dump files | `live::syx` |
//!
//! **Shared primitives**
//!
//! | Task | Module |
//! |---|---|
//! | MIDI 1.0 channel/system/SysEx/Universal and MIDI 2.0 UMP types | [`message`] |
//! | Note, key signature, controller, RPN, and General MIDI names | [`names`] |
//! | Legacy text decoding/guessing, RP-026 lyric markup, and NFC (for listed scripts) | `text` |
//! | Range-checked `U7`, `U14`, `Channel`, and `Group` | [`value`] |
//! | Bit-depth scaling between 7, 14, 16, and 32 bits (M2-115) | [`scale`] |
//! | Low-level byte parsing and fallible OOM-safe allocation helpers | [`bytes`], `mem` |
//!
//! # Mental model
//!
//! ## Three file representations
//!
//! | Type | Format | Mutable? | What it gives you |
//! |---|---|---|---|
//! | `Smf` | `.mid`, `.rmi` | Yes (`build`, `edit`) | Raw tracks, events in ticks, chunks, RIFF blocks |
//! | `music::Music` | From `Smf` | No (call `Smf::music`) | Paired notes, seconds, bars, channel state, decoded texts |
//! | `Clip` | `.midi2` | Yes (`clip::build`, `settle*`) | Four event sections (`profiles`, `before`, `after`, `after_end`) framed by `Start of Clip` and `End of Clip` (use `Clip::to_smf` for `Music`) |
//!
//! ## Location types & 0-based vs 1-based numbering
//!
//! | Type | Identifies | Where it appears |
//! |---|---|---|
//! | `report::Place` | Byte range in file + optional `Tick` | `report::Finding` |
//! | `music::Spot` | `(track, event)` in read-only `Music` (incl. after-end) | `music::Note`, `music::TimedEvent` |
//! | `smf::write::EventPlace` | `(track, event)` in `Track::events` (for mutation) | `Smf::replace`, `Smf::end_notes`, `EditError` |
//! | `smf::write::At` | Any writable target (`File`, `Track`, `Event`, `Clip`, …) | `smf::write::Change`, `smf::write::Refusal` |
//! | `clip::ClipPlace` | Section + index in a `.midi2` clip | `Clip`, `smf::write::At::Clip` |
//!
//! **Numbering rule:** Tracks, events, byte offsets, ports, keys (60 = middle C), controllers, and programs count from **0**.
//! Human-facing [`value::Channel::number`] (1–16), [`value::Group::number`] (1–16), and `music::BarBeat` (bar 1, beat 1) count
//! from **1**; `.get()` on `Channel` and `Group` returns the 0-based wire value (0–15).
//!
//! ## Reading, trust levels, and writing
//!
//! - **A damaged file is not an `Err`.** `read()` returns `Err(Refused)` only when there is no MIDI header or track, the file
//!   exceeds `ReadOptions::largest`, or memory runs out. Otherwise it returns everything readable alongside a `Report`.
//! - **Every event, note, and text carries a `Level`:** `Exact`, `Repaired`, `Uncertain`, or `Lost`. Track damage marks the entire
//!   track `Uncertain`, because corruption is often detected several bytes after it began. Unparseable events stay in place as
//!   `smf::What::Damaged`.
//! - **Why `write()` can still refuse an `Exact` or `Repaired` file:** `report.accepts(Level::Repaired)` means reading was
//!   unambiguous, *not* that the file satisfies every writing rule. `Smf::write` and `Clip::write` also refuse open notes,
//!   guessed text encodings, misplaced duplicate meta events, or off-grid clip tempos until you resolve them explicitly (see
//!   `Smf::settle` and `Clip::settle`).
//! - Findings, changes, refusals, events, and messages implement `Display` as one concise line of plain English.
//!
//! # Safety and memory
//!
//! - **Checked panic-free:** A binary checker in this repository (`check/`) inspects compiled machine code (`panic=abort`,
//!   x86-64/i686/ARM64 on audited Rust versions): the optimised build (`opt-level=3`) for panics or aborts, and the unoptimised
//!   build for recursion and stack depth (direct calls and local tables; indirect calls through user closures/trait objects cannot
//!   be followed), backed by clippy lints, source checks, and allocation-failure tests across all builds.
//! - **Fallible OOM handling:** Heap allocations return `OutOfMemory` instead of aborting. Types that own heap buffers omit
//!   `Clone`; where copying is supported they provide `try_clone(&self) -> Result<Self, OutOfMemory>` instead.
//! - **Bounded reading memory:** Reading never allocates more than 72× input size + 80 KB (and you can set a stricter cap for
//!   `read()` via `ReadOptions::with_most_memory`, or for building `music::Music` via
//!   `smf::Smf::music_within`). Later `Music` queries, edits, and writes do not carry a memory cap.
//! - Zero dependencies, `#![forbid(unsafe_code)]`, `#![no_std]`. The default `alloc` feature enables files, editing, writing,
//!   and `Music`; disable it (`default-features = false`) on bare-metal targets without a heap allocator to use live MIDI 1.0
//!   and 2.0 (`live`, `message::{channel, system, packet, sysex}`, `translate`, `scale`, `names`, `value`, `bytes`, `habit`,
//!   `program`).
#![no_std]
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented,
    clippy::indexing_slicing,
    clippy::string_slice,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::exit,
    clippy::disallowed_methods,
    clippy::disallowed_macros,
    clippy::disallowed_types,
    missing_docs
)]
// The examples are whole programs, to be copied as they stand. Clippy of Rust 1.88 would have them without `main`.
#![allow(clippy::needless_doctest_main)]

#[cfg(feature = "alloc")]
extern crate alloc;

pub mod bytes;
#[cfg(feature = "alloc")]
pub mod clip;
#[cfg(feature = "alloc")]
pub mod convert;
pub mod habit;
pub mod live;
#[cfg(feature = "alloc")]
pub mod mem;
pub mod message;
#[cfg(feature = "alloc")]
pub mod music;
pub mod names;
mod numbered;
mod parameter;
pub mod program;
#[cfg(feature = "alloc")]
pub mod read;
#[cfg(feature = "alloc")]
pub mod report;
#[cfg(feature = "alloc")]
pub mod riff;
pub mod scale;
#[cfg(feature = "alloc")]
pub mod smf;
#[cfg(feature = "alloc")]
pub mod text;
pub mod translate;
pub mod value;
mod words;

#[cfg(feature = "alloc")]
pub use clip::Clip;
#[cfg(feature = "alloc")]
pub use mem::OutOfMemory;
#[cfg(feature = "alloc")]
pub use read::{Content, ReadOptions, Reading, Refused, read};
#[cfg(feature = "alloc")]
pub use report::{Level, Report};
#[cfg(feature = "alloc")]
pub use smf::Smf;

// The rules for tests are not those for `src/`, so it stands with the others.
#[cfg(test)]
#[path = "../tests/unit/without_alloc.rs"]
mod tests;
