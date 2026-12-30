# midi-format: Specification

This document says exactly what the crate does with each kind of input, faulty input included, and what it writes. You do not need it to use the crate: start with the [README](../README.md) and `cargo doc --open`. Look here to find out how a certain case is handled, or before you change the crate. The reasons are in the [rationale](rationale.md).

## How this document is arranged

| Section | Content |
|---|---|
| [1](#1-what-it-covers) | the files and messages that are supported |
| [2](#2-reading) | reading a file: when it is refused, how each fault is read, and what the report says |
| [3](#3-the-two-models) | the types that hold a file, and the functions that build and edit one |
| [4](#4-the-view-of-the-music) | notes, seconds, bars and lyrics, worked out from the events |
| [5](#5-texts) | character encodings and the marks in lyrics |
| [6](#6-writing) | what is written, what is changed on the way, and what is refused |
| [7](#7-from-one-kind-to-the-other) | converting between `.mid` and `.midi2`; live messages |
| [8](#8-safety), [9](#9-proof) | limits of memory, stack and time; how all of this is tested |
| [10](#10-who-uses-it), [11](#11-the-damage-trial) | what stays with the user, and the damage trial |

Two other documents are part of this specification:

- The [inventory of the standard](research/standard/README.md) has the tables of all messages, with their numbers and layouts.
- The [catalogue of faults](research/faults.md) describes each fault. What it says under "This crate" for a fault applies here too.

**Where they differ from this text, this text counts.**

References in brackets:

| Written | Means |
|---|---|
| fault B6 | entry B6 of the [catalogue of faults](research/faults.md#4-the-catalogue) |
| open point F3 | entry F3 of the [list of points that the standard leaves open](research/standard/ambiguities.md); section 2.5 says how each is read |
| RP-001, M1, M2-104, M2-115, M2-116 | the standard: Standard MIDI Files; MIDI 1.0; MIDI 2.0 packets and protocol; scaling of values; MIDI Clip File. Other numbers are in the [list of documents](research/standard/documents.md) |

Bytes are written in hexadecimal, such as `F0`. Controller numbers, keys and velocities are decimal, except in messages that are written out byte by byte.

## Terms

**In the report**

| Term | Meaning |
|---|---|
| level | how far something can be trusted: Exact, Repaired, Uncertain or Lost ([2.1](#21-levels)) |
| certain | of the level Exact or Repaired. A time is certain if `Tick::certain` is `true` |
| finding | an entry of the report: one kind of fault, or a harmless fact, with all places where it occurs in one track |
| fault | something that breaks a rule of the standard: a finding with a level above Exact |
| damage | a fault that may come from bytes that were changed, lost or added. It makes its whole track Uncertain, because nothing shows where in the track that happened |
| habit | one of ten faults that some programs always make, but that look like damage. You can accept each of them before reading; it then no longer counts as damage ([list](#breaches-that-the-caller-may-accept)) |
| place | a range of bytes in the file, with its tick if one is known. The first byte of the file is 0, and the end is the first byte after the range. In an RMID file it counts from the start of the whole file |
| account | the second list of the report: what each byte of the file was taken for ([2.2](#22-the-report)) |

**In files**

| Term | Meaning |
|---|---|
| chunk | a piece of a Standard MIDI File: a name of four letters, a length, and as many bytes. `MThd` is the header, `MTrk` a track |
| RMID, frame, block | a MIDI file inside a RIFF file; the frame is everything around the MIDI file. The chunks of RIFF are called blocks here |
| stated end | where a chunk ends by its length. For a track it is *confirmed* if the file ends there or another chunk begins there |
| readable `MTrk` | the letters `MTrk` with a first event after them that can be read. The letters alone can occur by chance |
| plain reading | reading a track event by event from its start, without skipping anything. A track *reads plainly* up to a point if every event up to there can be read |
| tick, division | the unit of time in a file, and its size: ticks in a quarter note, or in a frame of film |
| delta time | the ticks from one event of a track to the next |
| running status | a status byte that is left out because it is the same as the one before |
| End of Track | the event `FF 2F 00`, which must be the last of every track |
| meta event | an event `FF …`, which is for programs and is not sent to an instrument: tempo, text, End of Track |
| SysEx | System Exclusive message, `F0 … F7`. In a file it can be divided into *parts* at different times: an `F0` event, then `F7` events. An `F7` event that continues no message is an *escape*: any bytes to be sent as they are |
| port | up to 16 channels that belong to one output; a track chooses it with `FF 21`. A track without that event is on port 0 |
| playing order | by tick, then by track, then by position in the track (open point F16) |
| clip | a MIDI Clip File: a row of MIDI 2.0 *packets* of 4 to 16 bytes. A *group* has 16 channels, and a clip has 16 groups. A *clockstamp* (Delta Clockstamp) is a packet with the ticks since the last event; NOOP is an empty packet |

**In what the functions do**

| Term | Meaning |
|---|---|
| caller | your program |
| refused | the function returns an error and changes nothing. Errors of writing and editing name all events that are in the way, not only the first |
| listed | returned as a `Change`: what was done, and at which event of the old file |
| to settle | to decide what the reader could not. `Smf::settle()` takes everything Uncertain as it is |
| open note | a note without a known end |

The terms for lyrics (code set, ruby, song fact) are in [section 5](#5-texts).

## 1. What it covers

| Part | Reads | Writes |
|---|---|---|
| Standard MIDI File (`.mid`), formats 0, 1, 2 | yes | yes |
| RMID (`.rmi`), version 1 of RP-029 | yes | yes |
| MIDI Clip File (`.midi2`), M2-116 1.0 | yes | yes |
| `.syx` files: SysEx messages one after the other, without a header | yes | yes |
| Every channel, system and meta message of MIDI 1.0 | as values | yes |
| Every packet of MIDI 2.0, M2-104 1.1.2 | as values; reserved ones as a whole packet | yes |
| SysEx | in clips joined from its parts; in Standard MIDI Files each part is an event of its own. Of a whole message the manufacturer and the number of a universal message | yes |
| – contents: tuning, master volume, balance and tuning, General MIDI on and off, MIDI Time Code (whole time), time signature, bar number, key-based control, controller destination, global parameters, polyphony, Identity Request and Reply, Set Profile On | as values | yes |
| – all other universal messages | the name; the contents as bytes | from bytes |
| Live messages: a stream of MIDI 1.0 bytes or of MIDI 2.0 packets, as a connection delivers them | yes | yes |
| – the connection itself: finding and opening a device, USB, Bluetooth, sending at a given time | no | no |
| Scaling of values between resolutions (M2-115: by minimum, centre and maximum; by adding zeros; stepped values) and the Default Translation between MIDI 1.0 and 2.0 (M2-104 App. D) | both ways | – |
| Pitches of MIDI 2.0 and of tunings: key and fraction of a semitone, one exact type wherever they occur | yes | yes |
| MIDI Project Container File | no: the format is not published | – |
| Piano Profile 1.0 (M2-126), MPE 1.1 (M1-100) | their messages like any others, with the names of their numbers: attribute type 4, per-note controllers `0D` to `0F`, registered parameters `41/00` to `0A` and `41/20` to `2D`, Flex Data `01 0D` ([piano-profile.md](research/standard/piano-profile.md)). Their curves and rules for playing are left to the instrument | yes |
| The rules of General MIDI Lite for files (RP-033) | not checked; such a file is a standard file | left to the caller |

## 2. Reading

```rust
pub fn read(bytes: &[u8], options: &ReadOptions) -> Result<Reading, Refused>;

#[non_exhaustive]
pub struct ReadOptions {
    pub largest: u32,                  // bytes; more is refused before reading
    pub accept: Habits,                // breaches that are not to count as damage (2.4)
    pub most_memory: Option<u64>,      // bytes that reading may hold at one time; None: no limit
}                                      // construct with ReadOptions::new(largest) + with_* builders

#[non_exhaustive]
pub struct Reading { pub content: Content, pub report: Report }  // as_standard/as_clip, into_standard/into_clip
#[non_exhaustive]
pub enum Content { Standard(Smf), Clip(Clip) }

#[non_exhaustive]
pub struct Refused { pub kind: RefusedKind, pub at: u32 }
#[non_exhaustive]
pub enum RefusedKind { TooLarge, Empty, OtherFormat(OtherFormat), NoHeader, NoTrack, Memory, MemoryLimit, Steps }
```

- **`Refused::at`** is a byte position in the file.
- **`largest`** is the size in bytes above which a file is refused before it is read. It has no default: only the caller knows its machine. `ReadOptions::new(largest)` accepts no habit and sets no limit for memory.
- **`most_memory`** is for systems that end a program when it takes too much memory, instead of returning an error. Reading any kind of file then never holds more than this at one time, the result included. Before it would, it ends with `MemoryLimit`. Everything requested from the allocator counts; while a list grows, that is its old and its new memory. The file itself, the stack and what the allocator adds do not count. A limit that is large enough changes nothing in the result.
- **A file is refused only if** it is larger than allowed; it is empty; it is another format (named if it is recognised); it has no header; it has a header but no track; there is too little memory; it needs more memory than allowed; or the budget of steps is used up ([section 8](#8-safety)), which only a bug in the crate can cause. Every other file is read as far as possible.
- **`kind(bytes)`** says what a file looks like without reading it. It uses the same tests as `read`, but only `read` decides.
- Every public function that takes memory returns a `Result`.
- The crate never opens a file itself.

### RMID files

A RIFF file of the form `RMID` is read like the MIDI file in it, as `Content::Standard`. Its other blocks are in `Smf::riff`, which is `Some` for every such file. All places, in events, findings, the account and a refusal, count from the start of the whole file, and every byte of the frame is in the account. Changed line ends (fault A5) are not looked for in an RMID file. A RIFF file of another form, or of the form `RMID` without any `data` block or MIDI start, is refused as `OtherFormat`; an `RMID` file whose `data` block contains no `MThd` header is refused as `NoHeader`.

**Which block holds the MIDI file.** A *MIDI start* means here: `MThd` with a length of at least 6, followed by a chunk. The first rule that applies counts:

1. A MIDI start less than eight bytes before the content of the first block `data`: the size of that block lost bytes, and the MIDI file begins there.
2. The first block `data`, if the letters `MThd` occur in it.
3. A block whose content begins with a MIDI start: the first one named `data`, else the first of any name, because one changed letter turns `data` into another name.
4. Only if there is no block `data`: the first MIDI start in the file. Its name `data`, or a part of name and size, is damaged. As long as there is a block `data`, a MIDI file deeper inside another block, such as a `LIST`, is not used.

In cases 1, 3 and 4 the blocks before the MIDI file are kept, an empty `data` too. The last eight bytes before the MIDI file, or fewer if a block ends within them, are reported as the remains of name and size, unless they are a whole name `data` and size. The bytes before those belong to no block, unless they begin with the name and the size of one. The size of that block then leads into the MIDI file or past it, and the bytes are its content.

**Where the MIDI file ends.** Two things say it: the size of the block (*end by size*), and the chunks of the MIDI file, followed one after the other (*end by chunks*).

- Each of the two is usable if the file ends or a block begins there, with or without the padding byte of an odd size, and if the MIDI file is then longer than its header of 14 bytes.
- The chunks are followed from the end of the header; or, if the length of the header is not 6, from an `MTrk` before that end, because the length then leads past a track ([2.4](#24-damage)).
- The end by chunks is after the last track and the chunks that follow it, but before a chunk named `vers`, `LIST` or `RIFF`. It is also before an empty chunk with a block or the end of the file after it: an empty chunk and an empty block look alike, so where the size does not fit, an empty chunk after the last track is taken for a block.

| Situation | The end is |
|---|---|
| Both give the same end, and a whole `FF 2F 00` ends the last track | this end, whatever follows: a block with a wrong size, or bytes that belong to no block. Without that End of Track the agreement proves nothing, because one byte lost or added in the last track moves both alike |
| Only one is usable | that one |
| Both are usable and differ | the end by size, with two exceptions |
| – the size is odd, the byte after it would be the padding byte, but by the chunks it is the last byte of the MIDI file; and no whole `FF 2F 00` is before it | the end by chunks |
| – the size leads past whole blocks: blocks followed from the end by chunks end exactly where the size does, and one of them is not empty | the end by chunks |
| None is usable, and they do not agree | the end of the file |

**Findings about the frame.** None of them touches an event or makes one uncertain:

| Finding | Level |
|---|---|
| the file is wrapped in RIFF (`Wrapped`), which is no fault | Exact |
| the size of the whole RIFF is wrong; the size of `data` is not the one found by the rules above | Repaired |
| no whole name `data` and size before the MIDI file (`RiffDataMissing`), so also if it is in a block of another name. The place is what is left of name and size, at most eight bytes | Repaired |
| the size of another block leads into the MIDI file or past the end of the file: it is wrong, or the file was cut off | Uncertain |
| `data` is not the first block; a second `data`, which is kept with the other blocks; a padding byte that is not 0 | Repaired |
| bytes that belong to no block, after the last block or before a `data` that was found by its `MThd` | as between chunks: Lost; Repaired if all are 0 or the caller accepts them |

### 2.1 Levels

`Exact < Repaired < Uncertain < Lost`, as [the catalogue defines them](research/faults.md#6-how-a-reader-tells-what-it-found). **Certain** means Exact or Repaired.

| What has a level | Which level |
|---|---|
| Finding | set by its kind, and by whether the caller accepted it ([2.4](#24-damage)) |
| Event | the worst of the findings about its bytes; at least Uncertain if its track has damage. Whether its *time* is certain is separate, in its tick |
| Track, file | the worst of the findings **about bytes** (catalogue A to D, G, H) |
| Note | the worst of its two events **and of how its start and end were paired** (catalogue E). This counts for the note alone: overlapping or open notes do not make a sound file uncertain |
| Text | that of its event. How its encoding is known is separate, in `Text::known` ([section 5](#5-texts)), and counts for the text alone |

### 2.2 The report

```rust
#[non_exhaustive]
pub struct Finding {
    pub kind: FindingKind,             // one entry for each fault; the list can grow
    pub level: Level,
    pub track: Option<TrackPlace>,     // which MTrk, and which chunk
    pub done: Done,                    // what the reader did
    pub also: Option<Done>,            // what else was possible; only where it had to choose
    pub damage: bool,                  // it makes its whole track Uncertain
    pub expected: bool,                // the caller had accepted it
    ..
}
impl Finding { pub fn places(&self) -> &[Place]; }                   // every place, in the order found; never empty
pub struct Place { pub bytes: Range<u32>, pub tick: Option<Tick> }   // None: the time is not known

pub struct Stretch { pub bytes: Range<u32>, pub kind: StretchKind }
#[non_exhaustive]
pub enum StretchKind { Header, Frame, Events(u32), Parts, Chunk, Skipped, Lost, RemovedLineEnds }
```

**Findings**

- `track` names the `MTrk` and the chunk, both counted from 0; the header is chunk 0.
- Findings of one kind and level in one track are one entry **with all its places**, so that a program can show the list and let its user approve the file.
- Order: first the findings about the whole file, then those of one track after the other. Two kinds come last: different tempos or time signatures at one tick, and in an RMID file the bytes after the last block.
- **An empty place** (`38..38`) is the point before the byte of that number. Something is missing there, as with `FileCut` after a whole event, `EndOfTrackMissing`, or a `RiffDataMissing` with nothing left. If the number is the size of the file, it is the end of the file.
- The report is about the bytes of the file. What is noticed about notes, silences and half-sent messages is in the view of the music ([section 4](#4-the-view-of-the-music)); how the encoding of a text is known is with the text ([section 5](#5-texts)).
- `findings()` gives all findings. `faults()` gives those above Exact, so not the harmless facts, such as a missing tempo. `unexpected()` gives those that the caller had not accepted. `worst()` is the worst level, and `accepts(level)` says whether nothing is worse than `level`.
- The crate gives kinds and values, not sentences: these belong to your program and its language. For programs without their own, `Display` gives one line of plain English, without names from the code, for findings, their kinds, levels and places, for what was done, for changes and for refusals. No program has to show `Debug` output to people.

**The account**

- `account()` gives the list of all stretches of the file. They do not overlap and add up to the size of the file. The reader writes the list while it reads; a test compares it with the places of the events.
- Events of a track that follow each other directly are one stretch, with their number.
- In a clip, `Frame` is the packets for ticks per quarter note, Start of Clip and End of Clip with their clockstamps. `Parts` are further packets of a long message that are separated from its beginning by other packets.

### 2.3 What an event is

```rust
pub struct Event { pub what: What, .. }          // tick(), bytes(), level()
pub struct Tick { pub at: u64, pub certain: bool }

#[non_exhaustive]
pub enum What {
    Channel(ChannelMessage),
    SysEx(Vec<u8>),                    // F0, without the F0
    Escape(Vec<u8>),                   // F7: a further part, or an escape
    Meta(Meta),                        // a meta event of fixed form
    MetaLonger(Meta, Vec<u8>),         // the same with surplus bytes
    Text(TextKind, Vec<u8>),           // FF 01 to 0F, as bytes
    Sequencer(Vec<u8>),                // FF 7F
    UnknownMeta(u8, Vec<u8>),          // any other type, 10 to 7E
    NewLyric(String),                  // a lyric set as characters (3.1); never made by reading
    Damaged(DamageReason, Vec<u8>),
}
```

- **Time.** `Tick` counts from the start of the track and says whether it is certain. In a damaged track no tick is certain.
- **Place.** `bytes()` is the place in the file, delta time included. It is empty if the event was not read from a file.
- **Order.** Events keep the order of the file, also at the same tick.
- **Impossible events.** An event with a value that cannot be right (a data byte above 127, a system message, a tempo of 0, a key signature of 77 sharps) is `Damaged`, with its bytes and the reason. It is never given as a normal event with an invented value. In the view of the music, a note whose key or velocity is damaged has `None` in that field.
- **Comparing.** `==` compares everything, the place too. `same_content` compares only tick and content.
- **Copying.** Types that hold bytes or texts have no `Clone`, because a clone aborts the program when memory runs out. They have `try_clone()` instead, which returns an error.
- **Ranges.** Notes, controllers and values have types that cannot hold a value out of range. Channels are 0 to 15 as in the bytes; `Channel::number()` and `from_number()` count from 1, as people do.
- **Size.** Tick, certainty and level share 64 bits, so an event takes 48 bytes. A tick above 61 bits is refused when it is set; the ticks of a file stay below 59 bits.

### 2.4 Damage

**One damage makes the whole track Uncertain:** all its events and all its times. Damage is noticed only after the place where it happened, sometimes long after, and what lies between looks like music. Other tracks are not affected, with two exceptions in formats 0 and 1 when the division is in quarter notes (in format 2 each track is an independent piece; with frame division, tempos do not count): damage in the header or in the first track makes `Smf::timing_certain` false and all times in seconds uncertain; damage in a later track that contains a tempo makes `TempoMap::is_certain_at(tick)` false from that tempo's tick onward.

#### Header and chunks

- **The header ends** after its six known bytes if `MTrk` follows them directly, whatever its length says (`HeaderLengthWrong`, Repaired if length ≠ 6). Otherwise, if the stated length is > 6, another chunk begins at the stated end, and no readable `MTrk` lies inside the extra bytes, the header ends at that stated end (`HeaderLonger`, Exact). Otherwise, if any other valid chunk begins directly after the six known bytes, the header ends there (`HeaderLengthWrong`, Repaired if length ≠ 6).
- **No chunk confirms either end:** only the six known bytes count as header (`HeaderLengthWrong`, Uncertain, damage), and the division and all seconds are Uncertain.
- **A readable `MTrk` begins before the six known bytes are over:** bytes of the header are missing, unless its length is 6 and a chunk is where it ends. (A larger length that leads to a chunk leads past the track.) The header ends at that `MTrk`. This is damage (`HeaderLengthWrong`), and all seconds are Uncertain.
  - The two bytes directly before the track are taken as the division, Uncertain, because a gap before them leaves them in place. If they are not there, or belong to the length 6, the division is `Unknown([0, 0])`.
  - The format is `Other(0)`, Uncertain; `write` refuses it until the caller sets one.
  - The findings about both point at the bytes that were taken, or between two bytes where the value is missing: for the format, directly before the division.
  - The number of tracks is not known, so there is no finding about it, and no other chunk is tried as a track.
  - The events are not affected. The file is refused only if no track is found.
- **`MThd` twice at the start,** the second time with a length that fits the file: the first four letters are bytes before the header (`BytesBeforeHeader`, Repaired).
- **Bytes between chunks or after the last one** are Lost, unless all are 0 (Repaired) or the caller accepts them. They are in no track and make none uncertain.
- **Fewer tracks than the header says** is damage to the file, not to the tracks that are there.
- **More tracks in the header than in the file:** a piece that begins where a chunk must begin, but with other letters than `MTrk`, printable or not, is tried as a track. It is read only to its stated end. It counts as a track, Uncertain, if it reads plainly to an End of Track there.
- **Changed line ends** (fault A5): only here the file is changed back before it is read, and only with the proof that the catalogue demands (at least two `0D 0A` pairs, every `0A` preceded by `0D`, and all chunk lengths fit after removing those `0D` bytes). All places then count in the file as it was changed back, and the account ends with one `RemovedLineEnds` stretch for the removed `0D` bytes. If every track also reads plainly to its End of Track in the file as it came, only with other lengths, both readings are possible. The one changed back is given, as damage, and the whole file is Uncertain.
- **Whole tracks before the header** are Lost, and damage: they may be an earlier file with a broken header.
- **A second file after the first** is recognised by `MThd` with a length of at least 6 that fits the file. It is skipped (Repaired); the caller can read it separately. An `MThd` with another length where a chunk must begin also ends the file, but what follows is Lost, and damage.

#### Where a track ends

The first rule that applies:

1. **The stated end,** if it is confirmed (the file ends there, or another chunk begins: four printable letters and a length that fits the file), or if an End of Track ends exactly there. For what follows an earlier End of Track see fault B7.
2. **The end of the first End of Track** that the plain reading meets, if the file ends or another chunk begins there and no readable `MTrk` is before it.
3. **The next readable `MTrk`** or the header of a second file; else the end of the file.

If the stated end is not confirmed, the plain reading goes no further than the next readable `MTrk` or the header of a second file, and the rules apply to what is before it. So a file of many small broken chunks does not take time that grows with the square of its size.

In cases 2 and 3 the stated length is wrong:

| The stated length | Level |
|---|---|
| is 0 or `FFFFFFFF` | Repaired (`TrackLengthMiscounted`). But it is damage if the four bytes that begin one byte later state the right length |
| is any other wrong number | **damage**, unless accepted (`TrackLengthWrong`): a byte may be missing or added in the track, and nothing shows where |
| is wrong by the same number in every one of at least two tracks | as above, and one more finding about the whole file says so (`TrackLengthMiscounted`, Exact). This is most often a mistake in counting, but the same byte lost in each track looks alike |

#### The plain reading

A track is read once, from the first event on. What breaks a rule is of one of four kinds:

| Kind | Which faults | What the reader does |
|---|---|---|
| **Harmless:** the meaning is beyond doubt | a meta event of wrong length, an empty `FF 7F` too (C6); an impossible key or time signature (C7) or SMPTE offset (C8); a SysEx without end or in parts (C9 a, b); several ports (C10); faults of division and tempo (D3 to D8); zeros, one byte or a second End of Track after End of Track (B7 a, b); an End of Track at the confirmed end that lacks only its length byte (B6); a number padded with zeros; a meta type above `7F`, whose bytes are kept | reads on. The level is that of the catalogue, for this event alone. If tempo or division is concerned, the seconds from there on are Uncertain too |
| **Damage, unless the caller accepts it** | the ten habits of the next table | reads on, in the same way whether accepted or not |
| **Damage, readable** | an End of Track with contents, which may have swallowed events (it ends the track all the same); two or more consecutive events of nothing but 0 bytes (A6; the number two is an assumption) | reads on |
| **Damage, not readable** | data bytes without any status before them (C2); `F4`, `F5`; an event that goes past the end of the track (C9 d too), unless the file was cut off there; bytes after End of Track that do not read cleanly (B7 c) | stops; the rest of the track is Lost. Reading is not resumed further on |

#### Breaches that the caller may accept

Some programs always break a certain rule, and real damage can look the same. The bytes do not show which of the two it is; the caller may know. `Habits` is a set of such faults: `Habits::NONE`, `with(..)`, `without(..)`, `union(..)`.

| `Habit` | The fault, and how it is read | What stays unknown when it is accepted |
|---|---|---|
| `EndOfTrackMissing` | no End of Track, though the stated end is confirmed (B6). The track ends at its last event | how long the piece lasts after that event |
| `StatusLeftOutAfterMeta` | no status byte after a meta event (C1). The last channel status is used | – |
| `StatusLeftOutAfterSysEx` | the same after `F0` or `F7` (C1) | – |
| `TrackLengthWrong` | the stated length is wrong without a known cause (B4), but the track reads plainly to an End of Track after which a chunk or the end of the file follows | – |
| `StatusInSysEx` | a byte above 127 inside an `F0` event, or inside an `F7` event that continues an open one, before the closing `F7` (C9 c). A wrong length that swallows the events after it looks the same | – |
| `EventsAfterEndOfTrack` | events after End of Track that read cleanly up to a second End of Track at the stated end (B7 c). They are in `Track::after_end` | – |
| `DataByteAbove127` | a data byte above 127 in a channel message (C3, C5). The event has its normal length | the value: the event stays `Damaged` |
| `SystemMessageAsEvent` | `F1` to `F3`, `F6`, `F8` to `FE` as an event, with the length that they have in a live stream (C4) | the event stays `Damaged`, with its bytes |
| `DeltaTimeTooLarge` | a delta time above `0FFFFFFF` (D1). The tick does not advance | the ticks after it stay uncertain |
| `LooseBytes` | bytes that belong to no chunk (B5, A9) | what they were |

- **Not accepted,** a habit is damage and makes its whole track Uncertain. (Loose bytes are in no track: they are Lost.) **Accepted,** it is not damage, and its level is Repaired. It stays in the report, marked `expected`.
- Accepting changes the judgement, never the reading: events, values and places come out the same. It means that the caller vouches for the file, not that anything is proved.
- `Program::habits()` gives the set for one named program: its documented faults and no others. A program is in the list only with a source for its fault, which `Program::source()` names; the list is that of [features.md](research/features.md#7-programs-and-their-documented-faults).

#### Files that were cut off

A cut is no damage to what is there: every whole event stays certain. The missing part is Lost, or Repaired if no more than the End of Track is missing (open point F3).

A file counts as cut off only if all of this holds:

- the plain reading of the last track meets no End of Track;
- the file does not end with `FF 2F 00` (a file that has its end lost something in the middle);
- no whole chunk follows the last whole event of the track (what looks like a chunk inside an event is its content);
- more than three bytes are missing, or exactly those that the begun End of Track lacks: one after `FF 2F`, two after `FF`, three after its delta time.

Otherwise the byte may as well have been lost in the middle, and this is damage. It is also damage if the file ends with `00` or `2F 00` and its last whole event contains one of these bytes: a gap can have joined the last bytes of the End of Track to what was before it, as in `0A 90 3C [64 … FF 2F] 00`.

#### Finer rules that are not built

The rules above are safe and coarse. Two finer ones were considered: keeping some events of a damaged track as certain, and reading on after a place that cannot be read. **Neither is built.**

#### Clip Files

All packets have a fixed size, reserved ones included, so the reader always goes on. One damage makes the whole clip Uncertain. Reserved types and statuses are kept and are no fault.

**Damage is:**

- a break of the order that the standard sets ([clip-file.md](research/standard/clip-file.md), section 2), except the cases listed as Repaired below:
  - no ticks per quarter note, a second one, or one after other events;
  - no Start of Clip, or a second one;
  - a Set Profile On after the ticks per quarter note but before the start;
  - ticks per quarter note, tempo or time signature before the start at another tick than 0: a clockstamp is wrong then, and with it all times after it;
  - before the start: a tempo or time signature after other events, a time signature before the tempo of its group, two tempos or two time signatures of one group (open point C7 speaks of groups, so the limit holds for each).

  Of two ticks per quarter note and of two starts the first counts, of two tempos the last;
- no End of Clip;
- packets whose total size is no multiple of 4, if no proper End of Clip came. *Proper* means: with a clockstamp of its own and without reserved bits.

**Repaired, because the meaning is beyond doubt:**

- reserved bits that are set, in any packet. In a packet that is no event they are not kept;
- a clockstamp before a Set Profile On;
- a NOOP before the ticks per quarter note;
- before the start, a time signature whose group has no tempo there;
- End of Clip without a clockstamp of its own;
- channel messages of MIDI 1.0 and of MIDI 2.0 in one group, reported once for each group at the first message of the second kind;
- a Set Profile On that is not from all to all;
- a Property Exchange message.

**Uncertain, but only the message itself:**

- missing, duplicated, or out-of-order parts, or a message aborted by its sender (SysEx8 `count = 0xF` or Mixed Data Set chunk 0). In a Mixed Data Set, an unknown chunk count (`0`) is allowed until the last chunk states the total (M2-104 section 7.9.1), and a stated total must not change;
- an impossible value;
- a SysEx with 7 bits that is interrupted by another packet of its group other than System Real Time (M2-104 section 7.7.1). Its parts are joined all the same, and it is reported once for each message;
- ticks per quarter note of 0;
- a tempo, time signature, or metronome that is not addressed to its whole group (M2-104 sections 7.5.3, 7.5.4 and 7.5.5). It is not used as a tempo, time signature, or metronome (nor treated as one for header-order checks before Start of Clip).

**Other cases:**

- **Bytes before the header.** If the file begins with neither `SMF2CLIP` nor `MThd`, both are searched for, and the first one found counts. At least one whole packet must follow `SMF2CLIP`. The bytes before it are treated as those before `MThd`: Repaired; or Lost, and damage to the clip, if there are whole tracks among them. If neither is found, the file is refused: `NoHeader`.
- **Bytes after a proper End of Clip** do no harm, however many: a byte lost or added before it would have moved it from its place. Whole packets are kept separately; a rest that is no whole packet is skipped. Both Repaired (open point C10).
- **A clip that was cut off** is damaged as a whole. Unlike a track, a clip states no length, so nothing distinguishes a cut from any other loss. Every whole packet is given, Uncertain; the rest of the last one is Lost.
- **Without Start of Clip** all events except the profiles count as music, because nothing shows where it begins.
- **A long message with other packets between its parts:** the later parts have stretches of their own in the account.

### 2.5 Decisions on the open points of the standard

The numbers are those of [ambiguities.md](research/standard/ambiguities.md). "Accepted" means: the caller accepted the habit ([2.4](#24-damage)).

| Open point | How it is read | Level |
|---|---|---|
| F1 running status after `F0`, `F7`, `FF` | the last channel status is used | damage, the track Uncertain; accepted: Repaired |
| F2 no status at the start of a track | damage, not readable | Lost |
| F3 no End of Track | the track ends at its last event | if the stated end is confirmed: damage, the track Uncertain; accepted: Repaired. If the file was cut off and lacks at most the End of Track: Repaired. If the file was cut off earlier: Lost. Else Uncertain |
| F4 data after End of Track | as fault B7 | as fault B7 |
| F5 division 0, or 0 ticks in a frame | ticks only, no seconds | Uncertain |
| F6 `F1` to `F6`, `F8` to `FE` as an event | kept as bytes ([2.4](#24-damage)). `F1` to `F6` end running status, `F8` to `FE` do not | Uncertain, accepted: Repaired; `F4`, `F5`: Lost |
| F7 encoding of texts | see [section 5](#5-texts) | |
| F8 `\r`, `\n` in lyrics | as a byte and as two characters | Exact |
| F9 `FF 21`, port | read as a value, `Meta::Port`, though no official document has it; written again as it is | Exact |
| F10 channel prefix | holds until the next channel event or prefix. A SysEx does not end it, because the prefix is meant for it too. Above 15: `Damaged` | Exact; above 15 Repaired |
| F11 length of a meta event | too long: the known part is used, the surplus kept separately; an End of Track with contents is damage ([2.4](#24-damage)). Too short: `Damaged` | too long: Exact; too short: Repaired, for tempo and time signature Uncertain |
| F12 numbers padded with leading `80` | the padding is skipped, however long | Exact up to 4 bytes, else Repaired |
| F13, F14 number of tracks, chunk longer than the file | as faults B2, B4, A7 | as there |
| F15 tempo or time signature outside the first track | taken into the one tempo map. Of two at one tick the last in playing order counts. Key signatures may be in any track | Repaired; two different ones at one tick Uncertain |
| `FF 00`, `02`, `03`, `54`, `09` not at their position | the value is kept where it is. An `FF 54` outside the first track of format 1 has no meaning (F24) and is not used | Repaired |
| F16 events at one tick in several tracks | by tick, then track, then position in the track: the *playing order* | Exact |
| F17 new time signature inside a bar | kept; the bar is short | Exact |
| F18 more than 4 bytes in `FF 58` | as F11 | Exact |
| F19 tempo 0 | `Damaged`; the tempo before it stays in force | Uncertain |
| F20, F23 `F7` events | each part is an event of its own, `SysEx` or `Escape`; the caller joins them. A meta event between the parts is allowed and does not end the message. A channel event between them is kept where it is | Exact; with a channel event between, Repaired |
| F21 `F0` without an end | given as open | Repaired |
| F22 SMPTE offset that does not fit the division | both kept | Exact |
| R1 to R3 RMID | sizes are checked, not trusted; the padding byte may be there or missing; blocks are followed one level deep | Exact or Repaired |
| C1 long gaps in a clip | consecutive clockstamps, with or without NOOP, are added | Exact |
| C2, C5 clockstamps | shared, separate and missing ones are read. Tempo and time signature before the start may share that of the ticks per quarter note | Exact; missing before Start of Clip or End of Clip: Repaired, except before a Set Profile On |
| C4 clockstamps inside a long message | the message has the tick of its first part; the times of the others are in the finding | Repaired |
| C3 tempo after Start of Clip | at the time that its clockstamp gives. Exception: the clockstamp has the same value as that of the start, not 0, is a single one without NOOP, and comes before the first tempo or first time signature of its group. Then the event is at the start, and all times after it are uncertain, because it could be a step in time. M2-116 section 7.1.1 allows the repetition for the first Set Tempo only; so one that shares the clockstamp of the start, or has another, ends this, and the next with the same value is a step | Exact; with the repeated value Uncertain |
| C6 no tempo or time signature in a clip | "none stated". The view offers 120 and 4/4 only for Standard MIDI Files, where the standard sets them | Exact |
| C7 tempo in several groups | all kept. A group without a tempo is reported (`GroupWithoutTempo`). There is no tempo map for a clip; `Clip::to_smf` takes the tempo of the lowest group that states one for all groups, and lists where another group has a different one | Exact, with a finding |
| C8 JR messages (jitter reduction) | kept | Exact |
| C9 both protocols in one clip | kept; in one group it is against M2-104 section 7.4 ("shall not") | Exact; in one group Repaired |
| C10 data after End of Clip | whole packets are kept separately, a rest of 1 to 15 bytes is skipped | Repaired |
| C12 names, markers | a clip has none | – |
| U7 numerator 0; a denominator above 2 to the power of 16 | `Damaged` | Uncertain |
| U8 denominator 0 | "not a standard one", as the standard says | Exact |

The points about messages (M1 to M18, U1 to U18) are decided as the last column of their table says. In addition:

- A wrong checksum in a tuning dump is reported by `Universal::read` together with the contents, which are given all the same (`Checksum::Wrong`). The report of the file does not mention it.
- For U1 and U2, M2-115 counts. For U17 both forms are read, and the one that the standard demands with *shall* is written. U18 is converted.
- The "null message" of C1 is NOOP (M2-104 section 7.2.3.2).

## 3. The two models

**`Smf`** holds a Standard MIDI File, its faulty parts too:

```rust
#[non_exhaustive]
pub struct Smf {
    pub format: Format,                // Single, Together, Patterns, Other(u16): read as format 1
    pub division: Division,            // Quarter(ticks), Frames(rate, ticks), Unknown([u8; 2]): no seconds
    pub tracks: Vec<Track>,
    pub chunks: Vec<Chunk>,            // unknown ones, each with its place among the tracks
    pub header_surplus: Vec<u8>,
    pub timing_certain: bool,          // false: doubtful header, or (outside format 2, quarter division) damage in track 0
    pub riff: Option<Vec<Chunk>>,      // RMID: the other blocks
}
#[non_exhaustive]
pub struct Track { pub events: Vec<Event>, pub after_end: Vec<Event>, pub bytes: Range<u32>, pub found: Level }
```

`after_end` holds the events after End of Track. An impossible division has a type of its own, so nothing is ever divided by it.

**`Clip`** holds a MIDI Clip File:

```rust
#[non_exhaustive]
pub struct Clip {
    pub ticks_per_quarter: Option<NonZeroU16>, // None: not stated, or 0
    pub profiles: Vec<ClipEvent>,
    pub before: Vec<ClipEvent>,
    pub start: Option<Tick>,
    pub after: Vec<ClipEvent>,
    pub end: Option<Tick>,
    pub after_end: Vec<ClipEvent>,
    pub timing_certain: bool,                  // false: the clip is damaged
}
```

- `before` and `after` are the events before and after Start of Clip. Each has its tick and its message; the message has its group, if its type has one.
- Clockstamps, and the NOOP messages that bridge long gaps, are not events. The reader turns them into ticks, the writer makes them.
- A long message is one event at the tick of its first packet, and keeps its packets as they were.
- The names of clip, composition and project are texts among the events. `clip_name()` and similar functions find the first of each.

Both models can be built from nothing with functions that check. A value that the format cannot hold is an error when it is set, not only when it is written.

### 3.1 Building

| What is added | Rule |
|---|---|
| A note with start and length | becomes two events. At one tick the order is: ends of earlier notes, what was there, the new note. A note of length 0 ends after its start. The end goes to the port of the start. Refused if this or another note would then end at another time, or if an event would come between the parts of a SysEx. To check this, the whole track is gone through once for each `Adding`: so add many notes in one `Adding` |
| A program with its bank | controllers 0 and 32, then the program change, all at one tick |
| A whole parameter, registered or not | its number (controllers 101 and 100, or 99 and 98), its value (6; also 38 if it has 14 bits), and optionally the null (101 and 100 with 127) when `ended` is `true`. At most 6 messages, in an array of fixed size, so live programs can use it too |
| A tempo in beats per minute | `tempo(tick, quarters, minutes)` as an exact fraction, `tempo_bpm(tick, quarters_a_minute)` as a whole number. Rounded to whole µs per quarter note, in a clip to 10 ns. The function returns how much was rounded |
| A text | `text(tick, kind, text)`: UTF-8. A copyright with other characters than ASCII is refused. Lyrics without marks are handled as in the next row |
| A lyric | `lyric(tick, parts)`: the end of a line and the end of a paragraph become events of their own. The lyric is kept as characters with their marks, `What::NewLyric(String)`, even if it is ASCII |

**Why a new lyric has no bytes yet:** all lyrics of a file share one code set, and it can be chosen only when all of them are known. So the writer chooses it ([section 5](#5-texts)). Only building, `confirm_encoding`, the edits that keep lyrics as characters ([3.2](#32-editing)) and `Clip::to_smf` make a `NewLyric`, never reading. Two other ways were rejected: UTF-16 with its byte order mark in each new event would change the code set of the lyrics after it, already in the model; a code set kept beside the file could contradict the bytes. An `Event` stays at 48 bytes.

### 3.2 Editing

**Rules for every edit**

- What an edit changes beyond its task, or has to leave out, is returned as a list of `Change`, as in writing. No edit runs by itself.
- **If an edit fails, also for lack of memory, the file is as it was before.** The new state is built beside the old one and takes its place at the end.
- **Nothing that sounds changes without being listed.** Each sent event (channel, System Exclusive, escape) keeps its port, and each meta or System Exclusive event that heeds a channel prefix keeps its prefix; if that needs another `FF 21` or `FF 20`, it is written and listed.
- **Each note keeps its end.** A file says of an end only which key it is for. So an edit can separate a note from its end if that is in another track, or if a mode message ends the note. Such an edit is refused and names the notes; `Smf::end_notes` gives them ends of their own.
- Notes are paired by port and channel, not by device (`FF 09`). In a rare case this refuses an edit that would do no harm (`NotesWouldChange`): the edit writes a mode message at the start of a track, and it seems to end notes of a track on another device.

**What must be settled first.** Every edit (including `end_open_notes`) refuses a file in which something is Uncertain (including `timing_certain == false`), is after End of Track (`Unsettled`), or is out of order (`OutOfOrder`). The exceptions are `confirm_encoding` and the repair functions that remove those issues:

![Five-step repair lifecycle before editing or writing a damaged Standard MIDI File.](images/repair-lifecycle.svg)

| Function | Solves |
|---|---|
| `settle()` | what is Uncertain: takes it as it is |
| `leave_out_damaged()`, `replace(..)` | `Damaged` events |
| `take_in_after_end()`, `leave_out_after_end()` | events after End of Track |
| `end_note(..)`, `end_notes(..)` | open notes (also `end_open_notes(..)`, once settled and in order) |
| `leave_out_unwritable()` | the events that writing refuses for their content or position and that no function above solves: `Misplaced`, `StatusInSysEx` (the whole message with all its parts), `TooLong`, and `Impossible` in a model that a program has changed. The plan of the writer decides which these are |

`leave_out_unwritable()` does not touch what is wrong between two events (`SysExInterrupted`, `OutOfOrder`), lyrics and the encoding of texts, or what is wrong with the file, a track or a chunk.

**Lyrics keep their characters.** The code set that one lyric states holds for all lyrics after it, in other tracks too. Where none is stated, all texts of the file together decide which is the most likely. So joining, cutting, splitting, moving and rounding could give the same bytes another meaning:

- If all lyrics are read as before, every byte stays.
- If a lyric would be read in another code set, all lyrics that the edit takes over are kept as characters (`KeptAsCharacters`), the old statements of code sets are removed, and the writer chooses the code set (or refused with `NotInEncoding` if a lyric contains invalid bytes for its encoding).
- If the characters are only guessed, the edit is refused (`CodeSetUnknown`). It is also refused if the texts of a file that is appended would change the guess for this one (`LyricsWouldChange`).
- A ruby or a song fact can extend over several lyrics of one track. An edit is refused if it would put a lyric of another track or file into one, or cut one in two (`LyricsParted`; `NextLyricsParted` for lyrics of the appended file). It is also refused if it keeps lyrics as characters and a statement of a code set that is then removed ended an open bracket; and so is leaving out the events after End of Track, if only they close a bracket of the track.
- Texts that change their order at one tick are listed (`OrderChanged`).

| Edit | Rule |
|---|---|
| Comparing: `same_content` | compares everything except places in the file and levels, and gives the first difference. The two ways to write the end of a note count as different. A new lyric equals one with bytes if those bytes alone give the same characters: ASCII where neither UTF-16 nor an undefined code set holds, or UTF-16 with its mark |
| Confirming an encoding: `confirm_encoding(encoding)` | for all texts that are `Guessed` or `ByStandard`: lyrics become characters with their marks as they are (`NewLyric`), other texts UTF-8. Each is listed as `EncodingConfirmed`. Refused, with all places, if a text has bytes that are no character in that encoding |
| Format 0 to 1 | one track for everything without a channel, and one for each channel of each port. A text or key signature with a channel prefix goes with its channel. But the lyrics of one tick stay together, and all lyrics do if one has a bracket: in the track of the only channel that they name, else in the track without a channel. A SysEx and a channel message at one tick may change places, and so may two texts or key signatures: listed. Splitting one track by channel is the same function |
| Format 1 to 0 | all events in playing order, nothing else sorted. Names of tracks that no longer exist are listed. Refused for format 2; if an event would come between the parts of a SysEx of another track; and for tracks of several ports or devices, because nothing could tell them apart afterwards. Notes of one key that overlap in several tracks get other ends, first start with first end: listed |
| Appending another file | see below |
| Cutting out a passage | see below |
| Changing the division | exact if all times allow it. Otherwise refused; or, if the caller asks for it, rounded, and each rounding is listed with its size; any cross-track playing-order inversion caused by rounding to the same tick is listed (`OrderChanged`) |
| Moving notes in key or in time | pressure on a key, and the key from which a note glides (controller 84), move with the notes. All or nothing: if one note would leave the range, the edit is refused and names it. In time, all events move with the notes, except names, ports before the first sent event, and tempos, time signatures, and key signatures at tick 0, which stay at tick 0. Other events that cannot move so far to the front are put at tick 0 and listed (`HeldAtStart`); when all tracks move together (`track` is `None`) and events from different tracks land on tick 0 in reversed playing order, that is also listed (`OrderChanged`). Refused for a track whose notes end in another track that does not move. The caller names the channels of the drums. Key signatures are listed, not changed |
| Cleaning up | four separate functions: remove ends without a note, together with a controller 88 that is for such an end; remove events that set again what already holds; remove empty tracks; end all open notes by a rule that the caller names |

There are no functions for quantising, humanising or shortest lengths, because they change the music.

#### Appending another file

- The appended file begins at the last End of Track of the first. Both are brought to one division, by the rule for changing the division.
- If the appended file states no tempo or time signature at its start, 120 and 4/4 are written there, because the standard sets these for it: a `Change` (`StateWritten`). When the appended file has no time signature at tick 0 and its first time signature is 4/4 inside a bar (either adjusting the default at `start` if within the first bar, or inserting a bridge at the last bar line before it if later), or when the first file ends mid-bar in the same time signature as the appended file's start, the preceding incomplete bar gets another numerator (also listed as `StateWritten`) so the appended file's bars begin at their original ticks. Key signatures have no standard default, so a key signature from the first file stays in effect if the appended file sets none.
- Each file keeps its ports.
- Chunks of other kinds that are after all tracks of the first file are still after all tracks, and those of the appended file follow them. Its chunks before or between its tracks go after all tracks too: listed. In format 2 each chunk keeps its place among the tracks of its own file.
- Copyrights go to the start of the first track, names and device names of new tracks to the start of theirs.
- Refused if the formats or division kinds differ, or the track count exceeds 65,535, or times exceed `Tick::MAX`; if either file is not settled; if (outside format 2) the first file has open notes, joined tracks use different devices, or an event of the first file at the joining tick would come after something of the appended file in an earlier track that it must come before; or if a note of either file would end at another time.
- What the first file has set on a channel (a pedal, bend, volume, program, parameters …) stays set, and nothing is written against it. If something still holds that the appended file has not set itself before its first note on that port and channel, this note is listed (`StateStays`). A value that is the usual one counts too. So does a parameter that a step (controllers 96, 97) has left at an unknown value, until the appended file gives it a value. SysEx messages are not interpreted. The patterns of format 2 do not follow each other in time, so nothing is listed there.

#### Cutting out a passage

- **What holds at the start is written there:** the state of the channels (`state_at`), tempo, time signature, and the latest key signature of each track (separately for unprefixed and each channel prefix; unprefixed is written first, and `OrderChanged` is listed if that reverses the original order). Bar counting restarts at bar 1 at tick 0 of the passage. For the channels this is everything that differs from a channel on which nothing was set, for each device separately: modes, bank and program, controllers, parameters and which one is chosen, bend, pressure. It is written in the first track that sends something on that channel and port, before its first event there, and each message is listed (`StateWritten`). If a controller 121 came earlier, it is sent first. Refused if a note starting before `to` has no end (`OpenNotes`), or if a note would change its end.
- **What cannot be known is left out and listed:** what a SysEx has set, and steps (controllers 96, 97) of any parameter whose value is unknown. So each SysEx and each escape before the start is listed as left out, and so are those steps.
- **Notes that sound across an edge:** the caller chooses whether they are cut at the edge or left out. Each is listed. The ends at the end of the passage are, in each track, in the order of the old ones.
- **Notes held only by a pedal:** a note that has its end before the start, and sounds there only because controller 64, 66 or 69 holds it, is left out and listed. 66 holds the notes that were on when it was pressed. 120 silences all. 121 releases 64 and 66, but not 69.
- **A note across the start that began with another program or bank** gets that before it, and what holds now is written after it, all listed. If its own program or bank is not known, nothing can undo the later one, and the note is listed as `OrderChanged`. Pressure on its key is not written if an earlier track has a 121 exactly at the start.
- **`OrderChanged`** is also listed for a note across the start if an earlier track of the same device sends something on its port and channel exactly at the start (the note is after it now), or if the sostenuto pedal (controller 66) was pressed after the note started and is written before it at tick 0.
- **Controllers 84 and 88 hold for one note only.** A note across the start gets its own 88 again. One that waits for a later note is left out and listed
  - if a note across the start would take it;
  - if its note, or the note end that an 88 is for, is not in the passage;
  - if another note or end would take it now: an 84 or 88 that an earlier track sends exactly at the start, before a note across the start; and an 88 before the end of the passage if the first end there is not the one it is for.

### 3.3 Names

| What | Rule |
|---|---|
| Controllers, registered parameters | English names from the tables of the inventory, shortened where a list needs it |
| The 128 programs and the drums of General MIDI | tables that name their source. No GM2, GS or XG |
| Notes, from number to name and back | "C4", "F#3". Programs differ in which octave middle C has, so it is an argument in both directions; the crate assumes none |
| `Display` of an event | one line of plain English: tick, place, value. Keys are numbers, for the same reason |

## 4. The view of the music

`Smf::music()` works out notes, seconds, bars, texts and lyrics from the events. It returns a list of `Music`: one entry, or for format 2 one for each track.

- **Clips have no such view.** Convert the clip with `Clip::to_smf` first.
- It takes memory, so it can fail with `OutOfMemory`.
- `Smf::single_music()` gives the one `Music` itself. For format 2 without exactly one track it ends with `NoMusic::NotSingle`.
- `Smf::music_within(most_memory)` does the same with a limit in bytes. The limit counts like `most_memory` in [section 2](#2-reading): the result is included, the content of the `Smf` is not. Before it would hold more, it ends with `NoMusic::MemoryLimit`; if there is too little memory, with `NoMusic::Memory`. The limit is for this call only, not for later calls of a `Music` (`events`, `key_signatures`, `raw_texts`, `texts`, `lyrics`, `remarks`, `state_at`).

| Part | Rule |
|---|---|
| Notes | start, end, key, port, channel, velocity, release velocity, level. **No note is dropped or invented; an end that is not known is `None`.** Velocity 0 ends a note. First start is paired with first end (faults E1 to E7): first inside the track, then across the tracks of format 1 |
| – ended by a mode message | a note without an end of its own ends at the next controller 120 or 123 to 127 of its channel after its start, in any track of the piece, and says so (M1 pp. 20–26). An end of its own counts first. Exception: the same key starts again after the mode message, in the same track or in another one with a start that finds no end there. Then the older note ended at that message, and the end that follows belongs to the new note. An end in another track that comes before the mode message still belongs to the older note. An end that is left over in this way is reported like any other end without a note |
| Velocity with 14 bits | controller 88 before a note gives its low 7 bits (CA-031). The controller is still given as an event |
| Controllers, pitch bend, pressure, program | with 7 or 14 bits, as in the file. The state is kept for each port and channel over all tracks, in playing order, by the same `ChannelState` as for live messages ([7.2](#72-sending-and-what-must-be-remembered)). What was never set is `None`; no default is filled in |
| – fine controllers (1 to 31 with 33 to 63) | joined to 14 bits. A new high part sets the low part to 0 (M1 pp. 11–12) |
| – bank | takes effect with the next program change |
| – parameters | a value has the tick of its controller 6. A 38 after it at the same tick belongs to it; one before it does not count, because a new high part sets the low part to 0. A later 38 gives a second value at its own tick. Registered and other numbers are kept separately, and the one that came last is chosen (M1 p. 2.17-3 of the Japanese edition) |
| – parameter steps, 96 and 97 | change a registered parameter by one step (RP-018). For a manufacturer's parameter only the manufacturer knows the size of a step: its value is unknown afterwards, with a remark |
| – controller 121 | resets what RP-015 names and nothing else ([messages](research/standard/messages-midi1.md), section 5) |
| Tempo and time signature | one map from all tracks. The tempo is an exact fraction for each quarter note, so steps of 1 µs and of 10 ns are both exact |
| Time | from tick to time and back, in exact integers; seconds are formed only at the end. With a division in frames the tempo does not count |
| Bars and beats | from the time signatures. Without one 4/4, marked as the default of the standard |
| Key signatures | every valid one of all tracks, in playing order, with tick and place. Two different ones can be at one tick |
| Texts | `texts(prefer)`: kind, tick, place, port, level, bytes, text, how its encoding is known, and its channel if a channel prefix holds there (open point F10). `prefer` is the encoding that wins a tie ([section 5](#5-texts)). `raw_texts()` gives only the bytes |
| Lyrics | `lyrics(prefer)`: the parts of each event, with tick and time. An event without parts continues the syllable before it. Taken from `FF 05`. In a karaoke file (its first text is `@KMIDI KARAOKE FILE`) taken from `FF 01`, where `/` begins a line and `\` a paragraph, and texts that begin with `@` are left out because they are about the file. If a file has both, `FF 05` counts. A lyric that only states a `{@...}` code set is left out, and does not count as an `FF 05` here (a bare byte order mark is a UTF-16 empty syllable) |
| – marks over several events | looked for in the lyrics of one track in their order, because each track can have its own words |

Damper pedals are given as controllers. They do not lengthen notes in this view; a program that wants this does it itself.

### 4.1 Questions to the view

| Question | Answer |
|---|---|
| `events()`: all tracks as one stream | every event with tick, track and time, in playing order. One position is kept for each track, so the work does not grow with tracks times events |
| `state_at(tick)` | for each port and channel: controllers, program with bank, pitch bend, pressure, parameters, and the notes that sound. It is the state after all events of that tick; for a passage that begins at a tick, ask for the tick before. A cursor continues from there, so many questions do not each begin at tick 0 |
| Notes in a window of time | those that begin in it, and those that began before and still sound |
| Bars and beats | a list that is worked out step by step and takes no memory |
| Lengths and ends | for each track separately the stated end, the last event and the end of the last note; and the length of the piece. If a note is open, the end of the last note is `None` |
| Musical lengths | exact fractions of a quarter note, dotted and triplet too. From bar and beat back to the tick: `None` if there is no tick at that point |
| `silences(limit)` | silences longer than `limit` in seconds (fault D2) |
| Half-sent messages | a bank or parameter number of which only one half was sent; a value while no parameter is chosen. These are hints of the level Exact, because they are no faults of the file |

## 5. Texts

```rust
pub struct Text { pub bytes: Vec<u8>, pub text: String, pub known: Known }
#[non_exhaustive]
pub enum Known {
    Ascii, Declared(Encoding), ByStandard, Utf8, Guessed(Encoding), UndefinedCodeSet,
    Set,                               // a new lyric: it was set as characters
}

pub enum LyricPart {                   // what a lyric says, its marks resolved
    Text(String), LineEnd, ParagraphEnd, Tab,
    Ruby(String), Song { field: String, value: Vec<ValuePart> },
}
pub enum ValuePart { Text(String), Ruby(String) }
pub struct LyricPiece {                // a part, or what one event holds of it
    pub part: LyricPart, pub from_before: bool, pub goes_on: bool,
}
```

A MIDI file has no field for the encoding of its texts. Only lyrics can state one (RP-026):

| Term | Meaning |
|---|---|
| code set | the encoding of lyrics. A lyric *states* (declares) it with `{@LATIN}` for Windows-1252, `{@JP}` for Shift-JIS, or a byte order mark |
| marks | the characters `\ [ ] { }`, which have a special meaning in lyrics |
| ruby | small letters above the text before them, usually its pronunciation, written `[…]` |
| song fact | information about the song, such as its title, written `{#field=value}` |

### Reading

![Text encoding resolution cascade and how What::Text(Lyric) and What::NewLyric converge in Music::lyrics and Smf::write.](images/text-encoding.svg)

The first rule that applies:

1. **Lyrics after a declaration** (`{@LATIN}`, `{@Latin}`, `{@latin}`, the same three forms of `JP`, or a byte order mark): that code set, over all tracks in playing order, until the next declaration. In format 2 the tracks are taken one after the other, because their ticks share no time, and a declaration continues into the next track. After a code set that is not defined, the lyrics are bytes only: `UndefinedCodeSet`.
2. **A byte order mark** in another text: that encoding.
3. **All bytes ASCII.**
4. **Valid UTF-8.** Exception: the only letter beyond ASCII is one of U+0250 to U+07FF (Greek, Cyrillic and others, but not the marks U+0300 to U+033F) next to a Latin letter, and at least one Windows encoding decodes the bytes with no breaks. Two letters of another encoding give this by chance, so such a text goes to step 5. Undeclared lyrics have another default in the standard, but valid UTF-8 counts first for them too.
5. **All remaining texts of the file together,** in format 2 too, those of all tracks:
   - Shift-JIS, if all bytes decode and there is one of these: a kana, even next to a Latin letter; or a kanji whose first byte is 81 to 9F, without a letter of another script next to it — except a kanji whose first byte is 91–93 or 95–97 (Windows quotes, bullet, dashes) and whose second byte is an ASCII letter, which counts only next to a Japanese character. (In Western and Central European texts, a word such as *és* or *ça* has the bytes of a rarer kanji, and *80’s* or *’O* has the bytes of a common one.) Half-width katakana prove nothing.
   - Else the one of Windows-1252, -1250, -1251, -1253 with the fewest *breaks*. A break is
     - an undefined code or a control character;
     - two letters of different scripts next to each other;
     - a capital directly after a small letter;
     - a sign that no word has, directly next to a letter: a raised 1 or 3, a fraction, £, ¥, an accent alone (`¨`, `¸`, `´`, `΅`, `¯`, `ˇ`, `˘`, `˛`, `˝`, `˙`); `¿` only after a letter; Greek `΄` before any letter or after a non-Greek letter (after a Greek letter it is the normal ordinal mark, e.g. *Α΄*, *Γ΄*). So `¯ó³ty` is *Żółty*;
     - in a Latin encoding, a word of two or more letters without any ASCII letter.
   - At a tie: the encoding that the caller prefers, if it is among the best; else the first in the order above. The preference is an argument of the functions that decode texts, not of `read`.
   - Lyrics for which this gives Windows-1252 are `ByStandard`, because it is the default of the standard. Every other result is `Guessed`.

**How sure the characters are** is in `Text::known`, not in the report, which is about bytes. `PlacedText::level` is the level of the event. `MarkFault` says what is wrong with the marks.

**Step 5 can be wrong.** It fails if a Japanese text has only rarer kanji or half-width katakana, and if a word of two letters has the bytes of a common kanji (the Czech *Že*). Greek and Cyrillic can tie. Hungarian *ő*, *ű* and most Czech letters need the preference, because `õ`, `û`, `è` fit a word as well. Such a result is always marked as a guess, and the bytes stay.

**Tests of step 5:** the titles in `tests/texts.rs`, worked through by hand, among them Вечер, Чайковский, Ελληνικά τραγούδια, さくら, 月の光, メロディ, Prélude à l'après-midi, Größe, Őszi dal (right only if the caller prefers Windows-1250), Łódź; and `tests/titles.tsv`, 400 titles in 14 languages, each marked as right, right only with the preference, or wrong.

**Marks**

- `Text::text` has the decoded characters with all marks; `parts()` resolves the marks.
- Marks are looked for after decoding, because the second byte of a Japanese letter can be `5C`, the code of `\`.
- An undefined mark, or a bracket that is never closed, stays as text, and `parts()` reports it.
- A ruby ends at a tab, line end, paragraph end, or `{`, and a song fact at the next `{#`, even if they are not closed. This is reported (AMEI's guide to RP-026, 6.3).
- A ruby or a song fact can extend over several events (the same guide). `pieces()` finds the parts of a row of lyrics together, and each piece says whether it continues in the next event. The name of a song fact is in its first piece only. `escaped_pieces()` writes the pieces back, so that the same text results. `parts()` is for a single text.
- The value of a song fact has text and rubies (the guide, 3-3-1). Such a ruby is closed in its own event: by `]`, else by the end of the fact or of a line.

**Bytes**

- A declaration that was read stays in the bytes of its lyric. For new lyrics nobody sets one: the writer adds it.
- Encodings in the crate: UTF-8, UTF-16 in both byte orders, Windows-1250, -1251, -1252, -1253, Shift-JIS (Windows-31J). Each single-byte and Japanese table is from the index file of the WHATWG Encoding Standard of 19 December 2014, which is dedicated to the public domain (CC0 1.0).
- `Text::as_encoding(encoding)` decodes the same bytes in another encoding.
- A zero at the end (in UTF-16 a zero of two bytes) belongs to the bytes, not to the text. It is left out only if the text is encoded anew.
- A code without a character becomes U+FFFD in the text; the bytes stay.
- Where UTF-16 holds, a lyric of the single byte `0D` or `0A` is not valid UTF-16. RP-026 does not mention it. It is read as in RP-017, as the end of a line or a paragraph, and the parts report it (`OneByteLineEnd`), Repaired. A `{@LATIN}` written in UTF-16 is text, because the guide (3-1) wants a code set stated in letters of one byte.

### Writing

| Text | Written as |
|---|---|
| Lyrics that have bytes, as long as no new lyric needs another code set | as they are: ASCII, declared, by the default of the standard, or UTF-8 |
| New lyrics whose characters the code set at their place has (without a declaration: ASCII) | in that code set; in UTF-16 with its byte order mark in each event |
| Otherwise all lyrics together, if Windows-1252 has all their characters | `{@LATIN}`, then Windows-1252 |
| – if Shift-JIS has them all and Windows-1252 has not | `{@JP}`, then Shift-JIS |
| – else | UTF-16 with the byte order mark `FE FF` in each event |
| Copyright | ASCII, as the standard defines it. Anything else is refused, when it is set and when a file that was read is written, unless `WriteOptions::texts` allows it. That it has `(C)`, year and owner is advice of the standard and not checked |
| Other texts, ASCII | as they are |
| Other texts that are set | UTF-8 without a byte order mark (except a UTF-8 byte order mark when bare bytes would otherwise trigger the step-4 chance rule or begin with U+FEFF) |
| Other texts that were read | as they are |
| Clip Files | UTF-8 without a byte order mark, normalised (NFC) for the scripts listed below. A text that had to be normalised is a `Change`; unsupported scripts and marks outside U+0300–U+036F stay as they are without a `Change` or refusal |

- **One code set for all lyrics that are set.** It is stated in a lyric event of its own at tick 0 of the first track, after the copyright and before all other lyrics: `CodeSetStated`. A declaration that is already there is used. A file that was read may have several declarations; they stay as long as no lyric has to change.
- **Bytes that are no character** in their stated code set can only stay in that code set. It is then chosen for all lyrics, if it has the characters of the new ones.
- **If the code set changes,** the old declarations are removed (`LeftOut::OldCodeSet`), and each lyric that gets other bytes is listed (`Encoded`). The first bytes of a new lyric are no change. Refused are lyrics after an undefined code set (`LyricCodeSetUndefined`), and lyrics whose marks would mean something else because an old declaration ended an open bracket (`LyricMarksChange`, each lyric concerned).
- Lyrics that would begin like a byte order mark or a declaration in an encoding of one or two bytes per letter are written in UTF-16.
- **Marks:** the characters `\ [ ] { }` of a text are written as the standard demands (`\\`, `\[`, …). The end of a line is an event of its own with `0D`, the end of a paragraph one with `0A`, a tab one with `09`, also inside a text or a song fact; in UTF-16 with the byte order mark before it.
- New lyrics are written from their parts. Lyrics that were read are encoded again only if the code set has to change, and then with their marks as they are, never from their parts. So a ruby stays a ruby, also one that extends over several events.
- **`WriteOptions::texts`** has three values:
  - `ByTheStandard`: the table above.
  - `AsTheyAre`: also writes a copyright beyond ASCII and guessed lyrics, byte for byte.
  - `In(encoding)`: one encoding for all texts, copyright included; UTF-16 has its byte order mark in each, and UTF-8 gets a byte order mark only when bare bytes would otherwise trigger the step-4 chance rule (or, for non-lyrics, begin with U+FEFF). Refused, with the place: a letter that the encoding does not have (it never becomes a question mark), bytes that were no character when read, and a text that would begin like a declaration. Only Windows-1252, Shift-JIS and UTF-16 can be stated for lyrics. Other encodings can be demanded, but the file does not say so, which is a `Change` (`CodeSetNotStated`).
- **Guessed texts** keep their bytes; if another encoding is demanded, they are refused (`TextGuessed`).
- **Guessed lyrics are refused** (`LyricUndeclared`) until the caller has confirmed the encoding, because without a declaration a reader would take them for Western. `confirm_encoding` ([3.2](#32-editing)) does this, and also overrules the default of the standard. It is an edit and no option of writing, so that the file in memory then says what was decided, and the list names the texts concerned.
- **NFC:** the crate has a list of its own of letters with accents (`check/src/accents.txt`): all of Latin, Cyrillic, kana, the compatibility kanji producible from Shift-JIS, combining marks U+0300–U+036F, and modern Greek; Korean is computed. For these scripts the result is NFC. Marks of other scripts and of ancient Greek stay as they are, without a report: normalise such texts before you set them. The crate has no data of the Unicode Consortium, so its licence needs no addition; crates that have them are under `AND Unicode-3.0` (`unicode-normalization` since 0.1.26).

## 6. Writing

```rust
impl Smf  { pub fn write(&self, options: &WriteOptions) -> Result<Written, WriteError>; }
impl Clip { pub fn write(&self) -> Result<Written, WriteError>; }
#[non_exhaustive]
pub struct Written { pub bytes: Vec<u8>, pub changes: Vec<Change> }
```

### Standard MIDI Files

| What | How it is written |
|---|---|
| Lengths, number of tracks | counted |
| Numbers of variable length | in the shortest form |
| Status byte | in every event; running status is never used |
| End of Track | exactly one in each track, as the last event |
| Tempo and time signature outside the first track of format 1 | moved there at the same tick. Of two at one tick only the one that counts (open point F15) is kept. Each is a `Change` |
| Sequence number (`FF 00`), copyright (`FF 02`), name (`FF 03`), SMPTE offset (`FF 54`) | at tick 0, before any channel or SysEx event; the copyright first of all. The copyright, and in formats 0 and 1 the sequence number and the SMPTE offset, in the first track |
| Device name (`FF 09`) | at tick 0, before any channel or SysEx event of its track. Only one in a track; a second one is refused (`Misplaced`; when it is set, `DeviceNamedAlready`), and `Smf::leave_out_unwritable()` removes it |
| – one of these five at another place | refused when it is set. In a file that was read it is moved, a `Change`, if no other of its kind is there; else refused (`Misplaced`) until `Smf::leave_out_unwritable()` removes it |
| Instrument (`FF 04`), program (`FF 08`) and all others | stay where they are |
| Patch type (`FF 60`) | is only for XMF files: refused when it is set, kept from a file that was read |
| Surplus bytes of known meta events and of the header | not written, because the standard does not let a program add any; a `Change` |
| Format 0 with several tracks | becomes format 1; a `Change` |
| `Damaged` events | refused, all of them named. `Smf::leave_out_damaged()` removes and lists them; `Smf::replace(..)` sets a value |
| Notes without an end | refused, all of them named; `Smf::end_note(..)`, `Smf::end_notes(..)`, or `Smf::end_open_notes(..)` sets the end |
| Uncertain events and times | refused until `Smf::settle()` takes them as they are |
| SysEx | closed with `F7`. Parts stay parts with their times. Refused, with the place: a channel event between the parts of one message; a byte above 127 inside a message (`StatusInSysEx`), which `Smf::leave_out_unwritable()` removes with all parts of the message |
| Port (`FF 21`) | written as it is |
| Division 0, a format above 2 | refused until the caller sets one |
| Events after End of Track | refused until the caller takes them in or leaves them out |
| Unknown meta events and chunks | byte for byte |
| End of a note | with a known release velocity as Note Off. Without one, in MIDI 1.0 as Note On with velocity 0, in MIDI 2.0 as Note Off with 8000. The Piano Profile demands a Note Off always (§6.2). The crate does not check for it: if you write for that profile, state the release velocity, 64 if none is known |
| Notes from files that were read | their events stay as they are; the end of a note is not rewritten from one form to the other |
| Too large | refused: an event payload above 268,435,455 bytes (`0FFFFFFF`), a chunk length above 32 bits, a whole file above 32 bits (this crate could not read it), more than 65,535 tracks, a gap above `0FFFFFFF` ticks. Such a gap is bridged by empty text events only if the caller asks for it |

### RMID files

`data` is first, `vers` second if there is one, then the other blocks. After a block of odd length there is a zero byte, which counts in the size of the RIFF but not in the size of the block.

### Clip Files

![Layout of a MIDI Clip File (.midi2) and how settle_places() snaps off-grid tempo and time signature changes.](images/clip-timeline.svg)

The order is that of [clip-file.md](research/standard/clip-file.md), section 2. The standard wants the file name to end in `.midi2`; the crate only gives the bytes.

- **Clockstamps:** every message has one before it, 0 included, except where the standard forbids it; a long message has one before its first packet. A tempo and a time signature *at the tick of* Start of Clip follow it directly and share its clockstamp. Gaps are bridged by clockstamp and NOOP. Nothing is written after End of Clip.
- **Before Start of Clip** each tempo and time signature has a clockstamp of 0 of its own. (The standard also allows them to share that of the ticks per quarter note.)
- **A clockstamp that could be taken for a repetition** (open point C3): if no tempo or time signature shares the clockstamp of Start of Clip, and the next clockstamp has the same value and a tempo or time signature after it, a clockstamp of 0 and a NOOP are written before that next clockstamp.
- **As in Standard MIDI Files,** events that are Uncertain, damaged or out of order, and notes without an end, are refused. Reserved bits are not written. A long message without its last part gets an end, and a missing Start or End of Clip is added: each is a `Change`. A Mixed Data Set without its end is refused, because data would be missing.
- **Of two tempos or two time signatures** of one group at one tick only the last is written; a `Change`.
- **Refused, with the place:**
  - a tempo that is not on a clock. A clock is 1/24 of a quarter note, counted from Start of Clip. If the ticks do not fall on every clock, only the clocks that are on a tick are allowed;
  - a time signature that is not at the start of a bar, counted from the last time signature of the group, by the same rule. If the group has none yet, or one without a length (its denominator or number of 1/32 is 0), every place is allowed;
  - Property Exchange messages;
  - a time signature before Start of Clip whose group has no tempo there;
  - a tempo, time signature, or metronome that is not for its whole group;
  - a System Exclusive message without a complete manufacturer number, or a malformed Set Profile On;
  - channel messages of both protocols in one group. The error names the group and the first message of the second kind; `translate` brings them to one protocol.
- A text is refused if it is not UTF-8, begins with a byte order mark, has a zero in it, or needs more packets than the standard allows.
- `Clip::settle_places()` moves a tempo to the clock and a time signature to the bar before it. It returns the shift in time as a whole number of 10 ns divided by the ticks in a quarter note, which is exact (`later` is `None` for the first tempo of a group, where no earlier tempo defines a shift).

### `.syx` files

The messages one after the other, each from `F0` to `F7`, nothing between them. They are read like a live stream ([7.1](#71-live-messages)): every fault is reported with its place, and all bytes are accounted for. This is a separate function, because the format has no header by which `read` could recognise it.

### Reading what was written

`read(write(x))` has the same content ([3.2](#32-editing)) as `x` after the listed changes. Its report has nothing above Exact, and writing it once more gives the same bytes.

## 7. From one kind to the other

`Smf::to_clip(..)` and `Clip::to_smf(..)` convert between the two file formats, by the Default Translation and M2-115.

```rust
impl Smf { pub fn to_clip(&self, options: &ToClip<'_>) -> Result<(Clip, Vec<Change>), WriteError>; }
impl Clip { pub fn to_smf(&self, options: &ToSmf) -> Result<(Smf, Vec<Change>), WriteError>; }
#[non_exhaustive]
pub struct ToClip<'a> { pub groups: Groups<'a>, pub pattern: Option<usize>, pub prefer: Option<Encoding> }  // ToClip::new() + with_*
#[non_exhaustive]
pub enum Groups<'a> { ByPort, Ports(&'a [Group]), Tracks(&'a [Group]) }  // ByPort: port 0 is group 0; above 15 refused
#[non_exhaustive]
pub struct ToSmf { pub fine_velocity: bool }                             // ToSmf::new().with_fine_velocity(..); controller 88 before each note
```

- **The list** has an entry for everything that could not be carried over. Its places are those of the old file. Only what has no meaning of its own is not listed: a port, a channel prefix, the end of each single track, and the null `7F 7F` as the number of a parameter.
- **Groups:** the caller chooses which track goes to which group (16 channels in each). In format 2 it also names the pattern: each becomes a clip of its own.
- **Refused** is what `write` refuses because it is not settled, texts that are not UTF-8 among it; but not what only the form of a clip forbids.
- **The results** differ in one point. A file made from a clip can be written, unless it has a gap above `0FFFFFFF` ticks, which needs `bridge_gaps`. A clip may first need `Clip::settle_places()` (see "Tempo not on a clock").
- **A file from a clip** has format 1: a first track with tempo, time signature, name and copyright, then one track for each group that has events, with its number as port (`FF 21`) above group 0.

| What | To a clip | To a Standard MIDI File |
|---|---|---|
| Markers, cue points, names of tracks, instruments, programs, devices, sequence number | listed. The description of a piano in the Piano Profile (Flex Data `01 0D`) is not used for the name of an instrument | that description: listed |
| Per-note messages, relative controllers | – | listed |
| Values | scaled by M2-115 | cut to 7 or 14 bits, listed once for each kind |
| Velocity with controller 88 | 14 to 16 bits. The controller itself is not carried over, because it is forbidden there | with 88 only if the caller asks for it |
| Fine controllers | stay two messages, as the Default Translation says | the same |
| 96, 97 | stay controllers. They change nothing in a clip, so the new value of a registered parameter is sent too, if it is known, and listed (`Stepped`) | stay |
| Key signature | major and minor become the tonic | the tonic becomes major or minor if it is one of the two for these sharps or flats, else listed |
| Time signature with denominator 1 | listed; a clip cannot state it | – |
| Ticks in a quarter note | the same | above 32,767: divided if all times allow it exactly, else refused |
| Division in frames | a constant tempo and ticks that give exactly the same times. Tempo events, which have no effect in such a file, and time signatures are listed | – |
| Tempo | exact | rounded to whole µs per quarter note, each rounding listed with its size. Values that round to 0 µs (under 0.5 µs) or above 16,777,215 µs (at least 16.7772155 s) per quarter note: refused (`Why::Impossible`), with the place |
| Name of the sequence | becomes the name of the clip | the name of the clip becomes that of the sequence; the name of the composition becomes the song fact `Title`; the name of the project is listed |
| Tempo not on a clock, time signature not at the start of a bar | listed. The clip cannot be written until `Clip::settle_places()` moves them to the clock or bar before and returns the shift in time | – |
| Tempo, time signature, unprefixed key signatures of the first track | go to every group that plays something, because each group of a clip has its own (open point C7) | tempo and time signature: those of the lowest group that states one; listed where another group has a different one. Key signatures: to the track of their group |
| Key signatures of the other tracks (and channel-prefixed ones) | go to their group or channel, where one then holds for all tracks. At the end of each tick the one that holds is listed if another track there has a different one (`KeySignatureForAll`) | to the track of the group |
| Start of Clip after tick 0 | – | a bar must begin there (open point F17). If by the bars from tick 0 none does, the time signature is written there again, with one of another number of beats before it, as a single bar if possible; listed (`StateWritten`) |
| No tempo or time signature at the start, or mid-bar repeat | 120 per minute and 4/4 are written and listed, because a clip has no default (open point C6) | the same; if any time signature in the clip has the same numbers as the preceding one (default or explicit) and falls mid-bar, the final incomplete bar before it gets another number of beats (listed as `StateWritten`) so a bar begins there |
| Click of the time signature | becomes a Set Metronome Message whose bar is not divided | from that message, but only together with a time signature or at the start of a bar, because `FF 58` begins one (open point F17). Inside a bar or before any time signature it is listed, and counts from the next time signature on. Without such a message a click on each quarter note, in 6/8 too, listed. Other parts of a bar, and clicks between, are listed |
| Texts | text, copyright, lyrics with their lines, ruby, and the four standard song facts (`{#}` end-of-facts markers are skipped). A ruby over several lyrics is one message if they share a tick, else one for each, listed (`RubyParted`). A guessed encoding is refused; if the caller names a preference, the guessed encoding (with the preference breaking ties) is taken and listed. Too long for a clip: listed | the same back, also a text that is too long for a clip or has a zero in it; non-ASCII clip copyrights are listed (`NotCarried`), because SMF copyrights are ASCII-only. A byte order mark is left out and listed. What has no meta event is listed |
| SysEx in timed parts | one message at the tick of the first part; later parts at another tick are listed | one event |
| Escapes (`F7`) | those that are one system message; others are listed | system messages become escapes |
| System messages, SysEx too, if each track has its own group | are for all channels of their port: they go to the group of their track and to each group that plays something of this port | – |
| Notes of several tracks or ports in one group | a note that now ends with the end of another one, at another tick or with another release velocity, is listed with its new end | – |
| A channel whose tracks go to several groups | listed for each further group, because what was set in the others does not hold there (`ChannelParted`). Refused, with the note: a note that begins in one group and ends in another | – |
| Channels of several ports that go to one group | listed for each further port, because they now share what is set (`ChannelJoined`) | – |
| A bank, a parameter number or a controller 88 that nothing uses | listed; the null `7F 7F` only ends a choice and is not | – |
| SMPTE offset, sequencer-specific and unknown meta events, chunks, profiles, System Exclusive 8, Mixed Data Sets, messages without a group | listed | listed |
| Events after the end | listed | listed |

### 7.1 Live messages

The message types are the same as in files; only the way to cut the bytes into messages differs.

```rust
pub struct ByteStream { .. }           // one for each connection and direction; a few bytes, no memory
impl ByteStream {
    pub const fn new() -> Self;
    /// Takes the bytes that have come, in pieces of any size.
    pub fn read(&mut self, bytes: &[u8], each: impl FnMut(Live<'_>));
    /// Says that a message ends here, where the system hands over whole messages.
    pub fn end_of_message(&mut self, each: impl FnMut(Live<'static>));
    pub fn reset(&mut self);           // after an interruption of the connection
}

pub enum Live<'a> {
    Channel(ChannelMessage),
    System(SystemMessage),
    SysEx(SysExPart<'a>),
    Raw(u8),
    Fault(StreamFault),
}
/// `bytes` lie in what the caller gave, without F0 and F7.
pub struct SysExPart<'a> { pub bytes: &'a [u8], pub first: bool, pub end: SysExEnd }
pub enum SysExEnd { GoesOn, Complete, Cut }

pub struct SysExBuffer { .. }          // joins the parts, for those who want the whole
pub struct PacketStream { .. }         // cuts 32-bit words into packets: read(&[u32], impl FnMut(Packet)), end_of_transfer() -> Result<(), CutPacket>, reset()
```

**What is given, and when**

| Case | Rule | Source |
|---|---|---|
| Pieces of any size | a message can come in several pieces, and several messages in one | – |
| When a message is given | in the call that brings its last byte, before any later byte is looked at. Nothing waits for the next status byte, the end of the piece or another call | own rule |
| Real-time bytes (`F8` to `FF`) | can be between any two bytes, also inside a SysEx. They are given at once and change nothing else | M1, [messages](research/standard/messages-midi1.md) section 1 |
| Running status | holds for channel messages. `F0` to `F7` end it, real-time bytes do not | the same |
| Data bytes without a status; a status in the middle of a message | the unfinished message is dropped. One `Fault` for a whole run of such bytes, given at the first. Reading continues with the next status byte | own rule |
| Any status byte except real-time ones, while a SysEx is open | ends the SysEx. If it is not `F7`, the SysEx is given as unfinished, with a `Fault` | the same section of M1 |
| SysEx | **always comes in parts.** Each is a piece of the caller's own bytes: one for each stretch between real-time bytes and ends of pieces. An `F0` or `F7` that is alone gives an empty part. So a program can pass on a long message from its first byte: 1,024 bytes take 328 ms on a DIN cable | own rule |
| `SysExBuffer` | joins the parts. It takes its memory when it is made, up to the size stated; only this can fail. A longer message is reported, never shortened without a report, and the next one is read again | own rule |
| `end_of_message()` while a message is unfinished | the same as a status in its middle, and running status ends. So a message that the system cut short does not take its missing byte from the next one. Between two messages running status stays | own rule |
| `F4`, `F5`, `F9`, `FD`; an `F7` while no SysEx is open | given as `Raw`, no fault. `F4`, `F5` and `F7` end running status | the standard does not define `F4`, `F5`, `F9`, `FD`; for `F7` own rule |
| Note On with velocity 0 | given as it came; `is_note_end()` answers for both forms | – |
| Active Sensing (`FE`) | given. Noticing that it stops is up to the caller, who has the clock | – |
| Packets | the size follows from the type; reserved packets are given whole. **Each packet is given as it is, with its own fields; the parts of long messages are not joined.** Thousands of messages can be open at once, so joining would need a buffer, a limit and a way to fail | [ump.md](research/standard/ump.md) |

- **One whole message from bytes,** as systems and plug-in hosts give it: `from_bytes`, without a stream. Zeros after the message are skipped. Anything else that is too much or too little is an error, also a single `F7`. `F4`, `F5`, `F9` and `FD` are given as undefined messages.
- `ChannelMessage` and `SystemMessage` are `Copy`, can be made in constants, and have a size that a test checks.
- There is no clock and no thread. If the system gives a time with the bytes, the caller keeps it.
- Bluetooth packets have a frame of their own with time stamps (RP-052). The program that holds the connection has to remove it.

**Delay.** The crate adds no waiting: a message takes the time that its bytes need on the way. The measure is the fastest connection: a MIDI 2.0 note (8 bytes) takes 1.05 µs on high-speed USB; a MIDI 1.0 note takes 960 µs on a DIN cable. The crate's own share is 2 to 16 ns for a note ([delay.md](research/delay.md)).

`check/src/bin/speed.rs` measures the reader. No test holds these times, because a busy machine moves them by a quarter. `docs/research/live-bench` compares other crates.

**Tests**

| Rule | Test |
|---|---|
| Every message is given with its last byte | every message of the tables, one byte at a time: the number of the byte at which it is given is stated |
| Reading takes no memory, no lock and no clock | a counting allocator over every live test: 0 |
| The steps for each byte are bounded, whatever came before; one byte gives at most three results | counted, on random streams |
| `ChannelMessage` and `SystemMessage` borrow nothing, so they can be handed to another thread | compile test |
| Pieces and real-time bytes change nothing | every message of the tables, cut at every place; real-time bytes put at every place; a million random streams |
| Stream and file agree | the same messages through both are equal |

### 7.2 Sending, and what must be remembered

Five small types (`ByteWriter`, `Sounding`, `ToMidi2`, `ToMidi1`, `ChannelState`). None has a clock. Four have a fixed size and take no memory. The fifth, `ChannelState`, can take memory in `apply`, and so can fail: when a parameter is set whose number has a high byte that is new to it. That is at most 256 times: 512 bytes for each, in a list that doubles its room, so 128 KB in the end, and 192 KB while it grows for the last time.

| Task | Rule |
|---|---|
| **Writing** a message | a short message becomes a small array, a long one goes into the caller's buffer. If that is too small, `DoesNotFit` says how many bytes are needed. `SysEx::write` and `Universal::write` append to a `Vec` instead, and can fail |
| **Writing for a cable:** `ByteWriter` | see below |
| **State of the channels:** `ChannelState` | the rules of [section 4](#4-the-view-of-the-music), by the same code, so file and cable cannot differ. A controller 6 counts at once; a later 38 gives a second value. So no waiting time is needed |
| **Translation of a running stream,** 1.0 to 2.0 and back: `ToMidi2`, `ToMidi1` | see [below](#translation-of-a-running-stream) |
| **What still sounds:** `Sounding` | remembers the notes and pedals that were sent, equal notes counted, and gives the messages that end each of them: after a stop, a jump or a lost connection. All Notes Off alone is not enough, because the pedal still holds the notes. Controllers 120 to 127 end nothing here, because not every receiver obeys them. The pedals are 64, 66, 67 and 69, down at any value above 0. Use one for each cable, or for each group of packets |

**`ByteWriter`** writes the status byte with every message. Its other rules:

- **Running status** is off by default. The caller can turn it on for a DIN cable, and only there: it saves 320 µs a message. The caller then states after how many messages at most the status is written again. It also calls `refresh()` every few seconds (M1 A-2) and after an interruption, because a receiver that is plugged in later knows no status, and a lost byte would shift all that follows. System Common messages and SysEx end running status, real-time bytes do not. After a System Reset (`FF`) the status is written again.
- **A Note Off never becomes a Note On with velocity 0,** which would lose its release velocity.
- **Refused:** any message inside an open SysEx, except real-time messages; a data byte above 127 in a SysEx; a part of a SysEx that was never begun.

**In which order a program should send** (the crate has no queue, because sending at the right time is the program's task):

- real-time bytes first, between any two bytes; everything else in the order given;
- nothing else into an open SysEx; in packets, nothing of the same group;
- long dumps as several short messages;
- little in the queues of driver and hardware.

#### Translation of a running stream

This is the Default Translation. Bank and parameter messages are held back and joined as M2-104 D.3.3 demands ([translation.md](research/standard/translation.md), section 5).

- **Connections:** `ToMidi2` is for one connection of MIDI 1.0: 16 channels, which become one group. `ToMidi1` takes the packets of all 16 groups; its results belong to the group of the packet, and each group needs a connection of its own.
- **Every message gives at least one result:** what it became, that it is kept for a later one, or a named `Loss`. A bank, a number or a controller 88 that was kept and that no later message uses is not reported again; in 1.0 it has no effect either.
- **Time of a result:** that of the message just given. The one exception is marked `Held` and belongs to the last controller 6 before it on its channel.
- **Number of results:** a channel or system message gives at most 17 (`ToMidi2::MOST`): what waits on each channel, and itself. A part of a SysEx gives a packet for each six bytes begun, and before them what waits. A packet of 2.0 gives at most 7 (`ToMidi1::MOST`).
- **`flush`** sends a value that is still held. The caller decides when, because it has the clock.
- **For a file,** call `flush` before each change of tick and at the end of the piece, so that a `Held` has the tick of its 6. Within a tick the translation itself sends it before everything that needs it. A 38 at a later tick sends the whole value again, at its own tick.
- **A single message without this state** can only be wrapped as a 1.0 message in a packet (`Voice1`).

Where the Default Translation leaves something open:

| Case | Rule |
|---|---|
| When a 6 without 38 is sent | at the triggers of D.3.3, and also: before every other message on its channel except 0, 32 and 88; before a note or pitch bend on any channel, because in MPE one channel sets what holds for the others (`64 06, 06 0F`); before a SysEx. D.3.3 allows a waiting time, so any earlier moment too. If it came later, a note would sound with the old value |
| The halves of the number | D.3.3 holds the latest of 98, 99, 100 and 101: four halves, of which the last one says which kind is meant, as in the state of the channels. A half of 127 that a null has left counts like any other |
| 38 before any 6 of its parameter, or a value without a whole number | nothing can be sent; reported |
| A further 38, also after the same parameter was chosen again | the 6 still holds, and the whole value is sent again. The 6 of another parameter is never used for it, although D.3.3 speaks only of "the latest values" |
| 96, 97 | stay controllers. If the last parameter set is a registered one, the new value follows **after** them, as a result of its own, `Stepped` (before them, a way back would step twice). The strict Default Translation does not have it: leave it out if you want exactly that. For all other parameters it is reported that the value is not known; that of a manufacturer's parameter is unknown from then on (RP-018 p. 2) |
| Only one half of the bank known | a program change must state both: the other is sent as 0, and reported |
| 121 | also ends the choice of a parameter (RP-015), as in the state of the channels |
| System Reset | sends what waits, then forgets bank, parameters and controller 88 |
| Controller 88 | joined into 16 bits, for a Note Off too. On the way back it is sent only if the caller asks for it: then before every note |
| SysEx | what waits for a 38 is sent before it, because it would end the message. Any other message of the group except real-time ones ends it (M2-104 §7.7.1): reported, and so is every part that follows. An `F0` without a byte waits for the first one. `F0 F7` is reported, because such packets are not valid (App. E.1) |
| Registered parameters with index 0–31, to 1.0 | rounded (M2-115 §4.1), but cut where the low bits are undefined and shall be ignored: 0/0, 0/2, 0/3, 0/4, 0/6 (M2-104 §7.4.7.1) |
| Registered or assignable parameter `7F/7F`, to 1.0 | reported as `Loss::NoParameter` and sends nothing, because `7F/7F` is the Null parameter in MIDI 1.0 (deselects any parameter) |
| Low bits that 1.0 cannot hold | reported as `Precision` whenever the way back would give another value, so also for a velocity raised from 0 to 1 |
| Controllers 0, 6, 32, 38, 88, 96–101 in a packet of 2.0 | carried over like all others, as D.2.1 says, although receivers of 2.0 should not obey them and those of 1.0 will |
| Undefined system messages | reserved in packets: reported, both ways |

**There and back** (1.0 to 2.0 to 1.0), these come back the same: every message that is complete in itself; whole sequences of bank and program, or of number, 6 and 38; and velocities with 88 if asked for. These come back with only the same effect: a Note On with velocity 0, which becomes a Note Off with 64; a 6 without 38, which gets a 38 with 0; bank and number, which are repeated before each program and value; a step, which is followed by its value. What is reported as `Loss` can differ.

## 8. Safety

1. **Dependencies:** `#![forbid(unsafe_code)]`; zero dependencies in the crate (no dev-dependencies either; the checking tools live in the separate workspace member `check/`). `no_std`, with a default-on `alloc` feature for file reading, editing, writing, and `Music` (with `default-features = false`, live MIDI 1.0/2.0, translation, scaling, and names run with zero heap allocation). The oldest Rust is 1.88.
2. **Forbidden by lint** for the whole crate, tests excepted: `unwrap`, `expect`, `panic`, `unreachable`, `todo`, indexing and slicing, unchecked arithmetic, `as` between numbers, `exit`. A list in `clippy.toml` forbids the calls that can panic, abort or take memory unnoticed and that no lint names. Every division is by a `NonZero` type or checked.
3. **Stack:** no recursion, except through a closure of the user that calls the crate again. The crate's own stack frames are bounded: `check` adds up the frames of the deepest chain of crate calls, unoptimised (`-C panic=abort`), on Linux x86-64/i686 and Android ARM64, and requires that they stay below 16 KiB.

   | Machine | Bytes needed |
   |---|---|
   | x86-64 | 14,400 |
   | 64-bit ARM | 15,968 |
   | i686 | 8,848 |

   Debug assertions add up to 80 bytes. The frames of the standard library below the crate (such as `core::fmt::write` or `RawVec::try_reserve`), `panic=unwind` tables, other OS ABIs, and the caller's own code are not included, so real peak stack usage can exceed 16 KiB on ARM64 when calling into the standard library.
4. **Memory for reading:** at most 72 times the size of the file and 4 KB at one time, on a 64-bit machine. For a clip up to 76 KB more, for the table of messages whose end has not come.
   - An `Event` takes at most 48 bytes, which a test checks. Larger contents are in a `Vec`, because a `Box` cannot report too little memory. The smallest event has 2 bytes in the file, so the events take at most 24 times its size. They are counted before memory for them is reserved.
   - The report keeps every place, and also stays within a fixed multiple of the file.
   - The most is held when the findings of all tracks become one list. Then a finding of a track takes 120 bytes (48 in the old list, 48 in the new one, 24 for its place), an event 48 and a copy of its content, and a track without either 170 for its 8 bytes. A wrong length and a missing End of Track are two findings that take no byte of the file. Another event raises the multiple only if it has a finding in two bytes, or more than one in few. The findings become one list only when their number is known, because a list that grows holds everything twice.
   - The worst file found has all of this: tracks of 29 bytes, `00 C0 FF 00 F0 01 FF 00 FF 51 04 01 01 xx 00 00 00 00 00 00 F8`, with a length that is one too small and an `xx` that changes from track to track, so that each has six events, twelve findings and a place in a thirteenth. By this count they take 68.2 times the size; 67.9 were measured. Tracks of 15 bytes with six findings, `00 F1 FF 00 F0 01 FF`, take 65.7 times. The rest up to 72 is a margin.
   - `tests/bounds.rs` measures patterns that were thought of. In release builds it also exhaustively checks small tracks of up to three bytes and four-byte tracks starting with delta 0 and a status (up to two bytes in debug builds), from the 16 bytes that begin or end something, each with five lengths. That is a search, not a proof.
   - For clips the worst found took 37 times the size, besides the table. A `ClipEvent` takes at most 40 bytes, for a packet of at least 4.
5. **A budget of steps:** the reader of Standard MIDI Files counts its steps and ends with `RefusedKind::Steps` when they are used up, so even a bug in the crate cannot make it hang. The budget is 32 steps for each byte of the file; the code makes at most 13 passes over a byte, listed at `STEPS_A_BYTE`. The reader of clips and the search in a RIFF frame have no budget; a comment above each of their loops says why it ends.
6. **Too little memory is an error, never an abort.** All memory is taken through one small file, `src/mem.rs`; the errors are `OutOfMemory`, `RefusedKind::Memory`, `WriteError::Memory`, `EditError::Memory`, `BuildError::Memory`, `NoMusic::Memory`, and the `Memory` variants of the smaller format-specific errors.
   - The multiple of item 4 is in the documentation of `read`, and a test with a counting allocator holds it.
   - `ReadOptions::most_memory` limits what the reader holds. It is counted in `mem::Limit`, which is handed on from call to call, without global state. A test compares the count with the allocator to the byte, for the worst files known and for real ones, with limits from 0 upwards.
   - `Smf::music` takes at most 150 times the size of the file and 150 KB for each port; how this follows from the types is explained at the test. `most_memory` does not hold for it. `Smf::music_within` counts in the same way with a limit of its own, and the same test holds that to the byte. Later calls of a `Music`, editing, writing, and conversion have no memory limit (though they still return `OutOfMemory` if the allocator fails).
7. **What the crate cannot prevent:** the system can end a program to which it promised memory that it does not have; and code of the caller that the crate runs (closures, `Display`, `Write`, `Hash`) can panic. The documentation says both.
8. **The check of the compiled code** (`check`) verifies that no reachable crate function calls a panic or abort symbol in the compiled `-O3` (`-C panic=abort`) binary for x86-64 and i686 on Linux and 64-bit ARM on Android, with and without `debug_assertions` (apart from two unreachable library guards retained under `debug_assertions`: `GUARDS` and `STAYS`, see [building.md](building.md), section 4), on the audited compiler versions it names (`1.100`, `1.101`). Debug/unoptimised builds, `panic=unwind`, and MSRV 1.88 are covered by clippy lints, `check lints`, `check memory`, and tests rather than binary reachability.
   - It covers every function of the crate, and the default methods that its types take over. Of generic methods and types it covers only what `check/reach` calls. So a generic function is written so that its types and numbers decide nothing about safety, or its parameters are closed.
   - `src/` has no `cfg` except `#[cfg(test)]` before a unit-test file and standalone module-top-level `#[cfg(feature = "alloc")]` (never nested, never `not(...)`, never on a glob `use` or trait `impl`), so `check` (compiled with `alloc` enabled) inspects every line of code in the crate and `--no-default-features` compiles a strict subset of that audited code.
   - What it cannot show is in [building.md](building.md), section 4. It cannot show that loops end. For that there is a comment at each `while` and `loop`, which the tool demands, the budget of steps, and tests with a time limit.
9. **Methods of the standard library on the crate's types:** where the crate can write such a method itself, none that panics is left. `Ord::clamp` computes `self.max(lower).min(upper)` without panicking (note: if `lower > upper`, this returns `upper` rather than swapping bounds or panicking), and `count` of the crate's iterators cannot overflow. What belongs to the library and to the caller behaves as the library describes it: `step_by(0)` of any iterator panics, `sum` and `product` can overflow on an iterator of numbers, and `to_string()` and `collect()` end the program if there is no memory.

## 9. Proof

| What is tested | How |
|---|---|
| The standard | one test for every row of the tables in the inventory: status, meta event, universal number, packet status; reserved ones carried through whole |
| Its own examples | variable-length numbers, the files of RP-001, the values of M2-115, the smallest clip byte for byte |
| Scaling of values | over all 7- and 14-bit values |
| Open points | one test for each row of [2.5](#25-decisions-on-the-open-points-of-the-standard) |
| Faults | one file for each entry of the catalogue, with content, level and finding stated; for each `Habit` once not accepted and once accepted |
| Account | on every input of every test the stretches add up to the file, and each note start is in exactly one note |
| No crash | the damage trial; a million files changed by chance before each release, twenty thousand in the usual run; built with overflow checks; a test in which one allocation after the other fails; the check of the compiled code, which may reach no panic or abort (apart from the two unreachable debug-assertion guards noted in section 8) and has no recursion |
| Level "certain" is right | the damage trial, [section 11](#11-the-damage-trial) |
| Texts | the titles of [section 5](#5-texts); all codes both ways; a million combining marks in nearly linear time |
| View of the music, conversion | one test for each row of the tables in sections [4](#4-the-view-of-the-music) and [7](#7-from-one-kind-to-the-other) |
| Writing | the round trip of [section 6](#reading-what-was-written) on every file, in a RIFF frame too |
| Real files | the free [test-midi-files](https://github.com/jazz-soft/test-midi-files). Collections that must not be passed on are read by a separate check that takes a folder as its argument; neither the files nor anything about single files is put into the repository |

## 10. Who uses it

Programs that import and export MIDI files, and programs that listen to or play a connected instrument. The crate contains no type, dependency, wording or test file of any of them. The one exception is the names in `Program`, each with the source for its fault. Limits, sentences and languages are up to the user.

## 11. The damage trial

The trial tests the rules of [2.4](#24-damage): sound files are damaged in every possible place, and what the reader then calls certain is compared with the original. Its results are in [unseen-damage.md](unseen-damage.md).

**How the files are damaged.** Whole files whose content is known, with and without running status, in one track and several, are damaged at every byte in turn:

- the byte changed to each of the 255 other values;
- the byte removed;
- a byte added before it, with the values 00, 40, 7F, 80, 90 and FF;
- 16 bytes zeroed;
- the file cut off there;
- 2 to 8 bytes taken out.

The first four are also done at two places at once, at the same place of two different tracks. In addition there are sound files with 1, 3 and 10 harmless breaches, and files with several values above 127.

**It runs twice:** first with `Habits::NONE`, where the demands must hold in full; then once more with `Habits::ALL` to measure the worst-case cost per accepted habit (written into [unseen-damage.md](unseen-damage.md#what-an-accepted-habit-costs)).

**What *noticed* means:** the file is refused, or the report has a finding that is *damage* or *Lost* and that the undamaged file does not have in the same track. If two tracks are damaged, the demands hold for each whose damage would be noticed if it were the only one; of the other no reader can know. Whether a file is sound is decided by the reference reader `tests/survey/refsmf.rs`.

| What is counted | Demand |
|---|---|
| Noticed: events given as certain that differ from the original in kind, key, value or time; a division given as certain that differs | **none** |
| Noticed: events of the original that are missing without being in a damaged track, a lost stretch or a chunk reported as unknown, or after a cut | **none** |
| Not noticed and without any finding, though the reference reader finds a fault in the file | **none** |
| Sound files, and those with only harmless breaches: events that are not certain, except those that have the breach. Two all-zero events in a sound file are counted separately: they mean nothing in music | **none** |
| Right events given as certain; wrong events given as Uncertain | reported |
| Damage that leaves a sound file, or one with only harmless breaches: wrong events given as certain | reported, because no reader can see them |

**Files in a RIFF frame,** of odd and of even length, with blocks before and after, are damaged in the same ways at every byte, the frame included. One more demand holds: if the MIDI file inside is still whole, it is read, and all its events and seconds are certain. Only a frame whose form is no longer RMID may be refused.

**For clips** the trial is `tests/trial_clip.rs`, with a reference reader of its own, written from the two standards.

- **The clips** have one group and several, SysEx in parts, also side by side, long gaps, and times that repeat the clockstamp of the start; one has harmless breaches.
- **The damage:** every byte after the header is changed to all other values, removed, one added before it, or zeroed with the 15 after it; the file is cut off there; 4 to 16 bytes are taken out; and one to six whole packets.
- **The demands** are the same, also for the ticks of Start and End of Clip and for the ticks per quarter note. All are met.
- **A finer rule that the trial refuted:** ticks per quarter note, tempo or time signature before the start at another tick than 0 were Repaired. Where a byte was changed, this gave 70,384 wrong events as certain and saved only 3,729 right ones. Now they are damage.
- **A finer rule that stays,** though it gives more wrong events as certain than it saves (1,434 against 1,212 where a byte was changed): two different tempos or time signatures of a group at one tick after the start are Uncertain only themselves. No *shall* forbids them, and a sound file must not be called damaged.
- **A repeated clockstamp of the start** (open point C3) is counted separately, because the standard itself leaves the time open.
- **Damage that is not noticed** gave 528,534 wrong events as certain, and 4,290,730 right ones, in the 325,380 clips with a changed byte.
