# midi-format

[![Crates.io](https://img.shields.io/crates/v/midi-format.svg)](https://crates.io/crates/midi-format)
[![docs.rs](https://img.shields.io/docsrs/midi-format)](https://docs.rs/midi-format)
[![Checks](https://github.com/tiborgats/midi-format/actions/workflows/checks.yml/badge.svg?branch=master)](https://github.com/tiborgats/midi-format/actions/workflows/checks.yml)
[![License: MIT OR Apache-2.0 OR 0BSD](https://img.shields.io/badge/license-MIT%20%7C%20Apache--2.0%20%7C%200BSD-blue.svg)](#licence)
[![MSRV: 1.88.0](https://img.shields.io/badge/MSRV-1.88.0-blue.svg)](https://blog.rust-lang.org/2025/06/26/Rust-1.88.0/)

A Rust crate that reads, edits and writes MIDI files, and decodes and encodes live MIDI messages. It covers MIDI 1.0 and 2.0.

You give it bytes, and it gives you tracks, notes with times in seconds, tempo, lyrics and so on; or the other way round. Opening files and MIDI devices, and playing sound, is left to your program.

| It handles | What that is |
|---|---|
| `.mid` | the usual MIDI file (Standard MIDI File) |
| `.rmi` | a `.mid` packed into a RIFF file, an old Windows format |
| `.midi2` | the MIDI 2.0 file format (MIDI Clip File) |
| `.syx` | settings and sounds of a synthesizer, saved as System Exclusive messages |
| live messages | the bytes of MIDI 1.0 or the packets of MIDI 2.0 that you receive from, or send to, a device |

## Why this crate

- **A damaged file still opens.** Most crates return only an error, or drop the rest silently. This one gives you everything it can read, plus a report of what is wrong and where.
- **Checked against crashes.** A binary checker in this repository (`check/`) inspects compiled machine code (`panic=abort`, x86-64/i686/ARM64, Rust 1.101): the optimised build (`opt-level=3`) for panics or aborts, and the unoptimised build for recursion and stack depth (direct calls and local tables; indirect calls through user closures/trait objects cannot be followed), backed by clippy lints, source checks, and allocation-failure tests. Running out of memory returns an error (`OutOfMemory`) instead of aborting.
- **Saving loses nothing behind your back.** Unknown chunks and sequencer data are preserved. Whenever writing or editing has to alter anything you did not explicitly ask for, it returns a list of those changes.
- **It gives you music, not just raw events:** paired notes with start and duration, seconds, bars and beats, and decoded lyrics (including legacy encodings). You can cut, append, transpose, and build files.
- **Zero-delay live MIDI.** Every message is emitted in the call that delivers its final byte or word; decoding or encoding a note takes 1–5 nanoseconds on a desktop CPU.
- **Easy to integrate:** zero dependencies, `#![forbid(unsafe_code)]`, `#![no_std]` (works without a heap allocator for live MIDI via `default-features = false`; file handling uses the default-on `alloc` feature), MSRV Rust 1.88.

## Quickstart

Add `midi-format` to your `Cargo.toml`:

```toml
[dependencies]
midi-format = "0.9"
# On microcontrollers without a heap allocator (live MIDI 1.0/2.0, translation, scaling, names):
# midi-format = { version = "0.9", default-features = false }
# Or directly from GitHub:
# midi-format = { git = "https://github.com/tiborgats/midi-format" }
```

This program reads a `.mid` file and prints each note with its start time and duration:

```rust
use midi_format::{
    ReadOptions,
    names::{Spelling, note_name},
    read,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0C\0\x90\x3C\x40\x60\x80\x3C\x40\0\xFF\x2F\0";

    // Refuse files larger than 10 MB. Before calling `into_standard()`, inspect `reading.report`.
    let smf = read(bytes, &ReadOptions::new(10_000_000))?.into_standard().ok_or("a MIDI 2.0 clip, not a .mid file")?;
    // For format 2 files (multiple independent patterns), iterate over `smf.music()?` instead.
    let music = smf.single_music()?;
    let tempo = music.tempo_map();
    for note in music.notes().all() {
        // `key` is `None` if its byte was damaged. `4` labels middle C as "C4" (some tools use C3 or C5).
        let key = note.key.map_or("an unknown key".to_string(), |key| note_name(key, 4, Spelling::Sharps).to_string());
        let start = tempo.time_at(note.start.at);
        let length = note.end.and_then(|end| tempo.time_between(note.start.at, end.tick.at));
        println!("channel {}: {key} at {start:?} for {length:?}", note.channel.number());
    }
    Ok(())
}
```

It prints `channel 1: C4 at Some(0ns) for Some(500ms)`. A time is `None` only when the file cannot define it (for example, the length of a note that never ends, or a file with an invalid tick division).

[More examples](examples/README.md): list faults and accept program habits, repair and write a damaged file, create or edit a `.mid` (transpose, cut a passage, read bars), receive/send live MIDI 1.0 and 2.0, translate between 1.0 and 2.0, work with `.midi2` clips, and decode lyrics.

## What happens with a damaged file

![A file with three tracks; a byte in track 1 is damaged. Tracks 0 and 2 are read completely. In track 1 the note before the damage is read but marked uncertain, and the 16 bytes from the damage to the end of the track are lost.](docs/images/damaged-file.svg)

Every fault in `Reading::report` records its exact byte range, track, tick (when known), and what the reader did. Each event, note, and text carries a `Level`, so your program decides what to trust:

| Level | Meaning | Example |
|---|---|---|
| `Exact` | Read as written | A note in an undamaged track |
| `Repaired` | A rule was broken, but only one reading makes sense | Header states 3 tracks, file has 4 |
| `Uncertain` | May be wrong | An earlier note in a damaged track (damage may have begun before the detected byte) |
| `Lost` | Bytes that could not be read | Remaining bytes of a track after an invalid status byte |

Some programs always make the same mistake (such as omitting `End of Track`). When you know which program wrote a file, you can [accept that habit](examples/README.md#list-the-faults-of-a-file) via `ReadOptions::with_accept`, so it is graded `Repaired` instead of making the track `Uncertain`.

## The parts

![Overview of the modules. Files: read turns the bytes of a file into a report of its faults and into smf (a .mid or .rmi file) or clip (a .midi2 file). music works out notes, seconds, bars and lyrics from smf. smf::build and smf::edit change it. convert turns smf into clip and back. write gives the bytes of a file and a list of changes. Live messages: live turns bytes or packets into messages and back, translate turns messages of MIDI 1.0 into MIDI 2.0 and back.](docs/images/parts.svg)

A `.mid` / `.rmi` file is edited through `Smf` (raw tracks and events in ticks) and analyzed through `Music` (read-only derived notes, seconds, bars, channel state, and decoded texts). A `.midi2` file is held in `Clip` and converted via `Clip::to_smf` when you want a `Music` view:

![Three data models and time coordinate systems: Smf (mutable tracks in ticks), Music (derived read-only notes, TempoMap for seconds, BarMap for bars/beats, quarters for exact fractions), and Clip (mutable UMP timeline).](docs/images/models-and-time.svg)

`cargo doc --open` shows the full API documentation. For deeper details:

- [Specification](docs/specification.md): exact rules for every fault, edit, text encoding, and wire format
- [Rationale](docs/rationale.md): why the crate is designed this way and what alternatives were evaluated
- [Catalogue of faults](docs/research/faults.md): real-world MIDI faults and which programs produce them
- [How reliable the report is](docs/unseen-damage.md): trial results across 1.6 million damaged files (and why you still need a checksum if silent single-byte edits must be detected)

## Compared with other crates

### Files

We ran 19 MIDI crates on the same one million files: valid ones in which we had changed bytes at random (18 completed; `rimd` was stopped after 14 attempts). In 965,356 of them this broke the file; the others were still valid. Shown here are the most used crate (`midly`) and three of the strongest others; [the full survey](docs/research/crates.md) has all 19. ✅ is the best result of a row, ❌ means that the crate does not achieve this at all, no mark means that it does so only in part or less well.

| | midi-format 0.9.0 | midly 0.5.3 | midi_file 0.2.0 | oxideav-midi 0.0.6 | sim-lib-midi-smf 0.4.0 |
|---|---|---|---|---|---|
| **Damaged files** | | | | | |
| What you get | ✅ all that is readable, and a list of the faults | the readable part, without a warning ¹ | ❌ an error only | ❌ an error only | ❌ an error only |
| Accepted without any warning | ✅ **0** ² | 496,260 ¹ | 13,424 | 33,506 | 300 |
| The error says where in the file it is | ✅ byte, track and time | ❌ no | roughly ("around byte n") | ❌ no | byte |
| Can crash the program | ✅ no | ❌ yes, a file of 14 bytes does ³ | ✅ no | ✅ no | ✅ no |
| A tiny file can request huge memory | ✅ no | ✅ no | ❌ yes, 33 bytes request 268 MB | ✅ no | ✅ no |
| **What it can do** | | | | | |
| Notes with start and length | ✅ yes | ❌ events only | ❌ events only | yes, but notes without an end are missing, without a warning | ❌ events only |
| Times in seconds | ✅ yes | ❌ no | ❌ no | ✅ yes | ✅ yes |
| Times in bars and beats | ✅ yes | ❌ no | ❌ no | ❌ no | in quarter notes only |
| Decodes texts that are not UTF-8, for example Japanese lyrics | ✅ yes | ❌ no | ❌ no | ❌ no | ❌ no |
| Cut, join, transpose | ✅ yes | ❌ no | ❌ no | ❌ no | ❌ no |
| `.rmi` files | ✅ read, write | read | ❌ no | ❌ no | ❌ no |
| `.midi2` files | ✅ read, write | ❌ no | ❌ no | ✅ read, write | ❌ no |
| **Reading a file and saving it again** | | | | | |
| Events | all kept; a misplaced one is moved to where the standard wants it, and listed | ✅ all kept in place | ✅ all kept in place | ✅ all kept in place | ❌ changes the order of simultaneous events, without a warning |
| Sections that the standard does not define (extra chunks) | ✅ kept | ❌ dropped | ❌ dropped | ❌ dropped | ❌ file refused |
| **Cost** | | | | | |
| Memory while reading, compared with the size of the file ⁴ | 12–15 times | ✅ **11 times** | 35–42 times | 35–42 times | 95–115 times |
| Files with more than 1,000,000 events | ✅ yes | ✅ yes | ✅ yes | ❌ refused | refused, unless you raise the limit |
| Works without the standard library (`no_std`) | ✅ yes | ✅ yes | ❌ no | ❌ no | ❌ no |
| Other crates it needs directly | ✅ none | 1, can be switched off | ✅ none | 1 | 3 |
| `unsafe` code | ✅ none | 14 lines | ✅ none | ✅ only in tests | ✅ none |

¹ With its feature `strict`, `midly` returns an error instead, and still accepts 7,171 damaged files without a warning.
² Out of the 965,356 files broken by the random changes; edits that happen to stay valid MIDI require a checksum ([details](docs/unseen-damage.md)).
³ When compiled with overflow checks, which is the default for debug builds.
⁴ Real piano recordings. `midi-format` also notes for each event which bytes of the file it came from. [More on this measurement](docs/research/reading-speed.md).

### Live messages

How long the crate itself needs for one note, in nanoseconds. "Receive" is from the raw bytes to channel, key and velocity, "send" is the opposite. Measured on an AMD Ryzen 9 5950X (desktop processor), Rust 1.101.0, release build with overflow checks, on an otherwise idle computer, with all crates run in turn within each run. The ranges cover four runs. Another processor gives other numbers, so compare the columns.

| MIDI 1.0 | midi-format 0.9.0 | midly 0.5.3 | midi-convert 0.2.0 | midi-stream-parser 0.2.0 | manguebyte-midi 0.2.0 |
|---|---:|---:|---:|---:|---:|
| Receive a note | 2.9 ns | 11.4–11.7 ns | 12.0–12.3 ns | ✅ **2.6 ns** ¹ | 11.4–11.9 ns |
| Send a note | ✅ **1.2 ns** | 9.3–9.8 ns | 6.1–6.3 ns | ❌ cannot send | 6.0–6.2 ns |
| Receive time code, song position, song select, tune request | ✅ passed on at once | ❌ held back until the next message arrives | ✅ passed on at once | ✅ passed on at once | ✅ passed on at once |
| System Exclusive messages (settings and sounds of a device) | ✅ any length | up to 256 KB by default (16 KB without `alloc`); longer ones are dropped without a warning unless you supply a buffer | ❌ dropped, without a warning | any length, but one byte at a time | those longer than your buffer are dropped, without a warning |

| MIDI 2.0 | midi-format 0.9.0 | midi2 0.11.1 | zmidi-ump 0.1.0-alpha.1 | manguebyte-midi 0.2.0 |
|---|---:|---:|---:|---:|
| Receive a note | ✅ **5.2–5.3 ns** | 14.4–14.8 ns | 8.4–8.7 ns | 20.4–21.5 ns |
| Send a note | ✅ **1.2 ns** | 19.1–20.6 ns | 6.9–7.2 ns | 7.1–7.3 ns |
| Of the 67 messages that MIDI 2.0 defines, unchanged after decoding and encoding | ✅ **67 / 67** | 58 / 67 | ✅ **67 / 67** | ✅ **67 / 67** |
| Translates between MIDI 1.0 and 2.0 | ✅ yes | ❌ no | ✅ yes | ✅ yes |

¹ Gives only the raw bytes of a message, and takes one byte in each call (in the table, `midi-format` receives slices while `midi-stream-parser` receives single bytes).

You cannot hear differences of a few nanoseconds: a note takes about 1,000 ns over high-speed USB. Holding back a received message *is* audible: MIDI Time Code at 25 fps sends one quarter-frame every 10 ms, and because `midly` holds each one until the next message arrives, it delivers every time code message 10 ms (10,000,000 ns) late. [How this was measured, and how to keep your own program's latency small](docs/research/delay.md).

**Choose another crate** if you:

- want a built-in synthesizer too: `oxideav-midi` includes one;
- need single-pass streaming over huge files without loading the whole file into memory, or hard memory caps during editing, writing, and later `Music` queries (`ReadOptions::most_memory` bounds reading and `Smf::music_within` bounds building `Music`).

## Licence

[MIT](LICENSE-MIT), [Apache-2.0](LICENSE-APACHE) or [0BSD](LICENSE-0BSD), whichever you prefer.
