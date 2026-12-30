# Standard MIDI Files, byte by byte

Part of [the reference tables of the MIDI standard](README.md), which also explain the abbreviations.

**What was read.** The Standard MIDI Files specification itself (**RP-001, version 1.0**, "Revised February 1996", document date 96-1-4, 14 numbered pages) was read **in the original in English** ([page of the Association, free account](https://midi.org/standard-midi-files-specification)). "p. n" below is one of its printed pages. It was compared line by line with the Japanese edition, which AMEI publishes openly: [MIDI 1.0 規格書, edition 98.1](https://amei.or.jp/midistandardcommittee/MIDI1.0.pdf), part 4, whose page 4-n has the content of page n. The additions RP-017, 019A, 026, 029, 030–032, 039–047 were read in the original in English ([list of AMEI](https://amei.or.jp/midistandardcommittee/RP&CAj.html)); the links are at each statement. What we know only from others is marked **second-hand**.

**English against Japanese.** All bytes are the same. These points differ:

| Place | English (used here) | Japanese |
|---|---|---|
| Extra bytes of a known meta event (p. 7) | *must* be ignored | *should* be ignored |
| Longer header (p. 5) | parameters may be added to `MThd` | prints `MTrk` there, a misprint |
| "Calculating Delta Times" (p. 14) | present | missing |
| Why messages are cut into packets (p. 6): CZ patch dump, FB-01 | present | missing |
| Channel prefix (p. 9): "also present in Yamaha's ESEQ file format" | present | missing |

RP-001 does not define its words for rules. Below, "must" means that the text requires it, "should" that it recommends it, "normally" that it describes what is usual.

## 1. Basics

| Fact | Where |
|---|---|
| All numbers of more than one byte are big endian (highest byte first), except inside RIFF (section 9) | p. 3 |
| A file is a row of chunks: 4 ASCII letters, a 32-bit length, then as many bytes. The length does not count the 8 bytes before | p. 3 |
| Chunks are not IFF chunks: they are not nested and **not** padded to an even length | p. 3 |
| The first chunk is always `MThd`; one or more `MTrk` follow | p. 3 |
| Programs should expect unknown chunk types and treat them "as if they weren't there" | p. 3 |
| Two chunk types exist: `MThd`, `MTrk`. All others are free for the future | p. 3 |
| The file type on a Macintosh is `Midi`; names on other computers "will be defined as required". The DOS ending `.MID` is named in the File Dump types | p. 2; M1 p. 41 |

**Variable-length quantity** (p. 2): 7 bits a byte, highest first, the top bit set in all but the last. The largest allowed is `0FFFFFFF`, so at most **4 bytes**. Test values of the document:

| Number | Bytes | Number | Bytes |
|---|---|---|---|
| 00000000 | 00 | 00100000 | C0 80 00 |
| 00000040 | 40 | 001FFFFF | FF FF 7F |
| 0000007F | 7F | 00200000 | 81 80 80 00 |
| 00000080 | 81 00 | 08000000 | C0 80 80 00 |
| 00002000 | C0 00 | 0FFFFFFF | FF FF FF 7F |
| 00003FFF | FF 7F | | |
| 00004000 | 81 80 00 | | |

It is not said whether leading `80` bytes are allowed. The document's own reading routine (p. 11) takes them, and any number of bytes (see [ambiguities](ambiguities.md), F12).

**Ticks to milliseconds** (p. 14): ticks × (microseconds in a quarter ÷ ticks in a quarter) ÷ 1000. Example: 6144 ticks, with 96 ticks and 500,000 microseconds in a quarter note, are 32,000 ms. If the tempo changes, each section must be calculated separately and the results added.

## 2. Header chunk (pp. 4, 5)

`4D 54 68 64` · length `00 00 00 06` · format (16) · number of tracks (16) · division (16)

| Field | Values |
|---|---|
| Length | 6 today. "It is important to read and honor the length, even if it is longer than 6" (p. 5) |
| Format 0 | one track with everything |
| Format 1 | one or more tracks played together |
| Format 2 | one or more tracks that are independent patterns |
| Other formats | may be added in the future. A program "may still read" the tracks of an unknown one as format 1 or 2, if its user can make sense of them (p. 5) |
| Number of tracks | "the number of track chunks in the file". Always 1 in format 0 |
| Division, bit 15 = 0 | bits 14–0: ticks in a quarter note |
| Division, bit 15 = 1 | bits 14–8: minus the frames per second, so that with bit 15 the byte is a two's complement: −24, −25, −29 (= 30 drop frame), −30. Bits 7–0: ticks in a frame; usual values 4 (as MIDI Time Code), 8, 10, 80 (bit), 100 |

- With 25 frames and 40 ticks, a tick is one millisecond: division `E7 28`. (The document's example with 30 frames and 80 ticks is `E2 50`.)
- Division 0 is not mentioned.

**Tempo and time signature** (p. 5):

| Format | Rule | Force |
|---|---|---|
| all | A file states its tempo and time signature | should |
| all | If it does not, the time signature **is assumed to be** 4/4 and the tempo 120 quarter notes a minute (p. 14 repeats this for the tempo) | default |
| all | The tempo is in the first `MTrk` chunk | "should always" |
| 0 | Tempo and time signature are at least at the start of the only track | should |
| 1 | The tempo map is the first track | **must** |
| 1 | Tempo and time signature events are contained in the first track | should |
| 2 | Each pattern has at least its first tempo and time signature | should |

The tempo map "may also include time signature information". So in format 1 the "must" is for the tempo; for the time signature it is a "should".

**Which formats a program supports** (p. 5): to be able to write format 0 is "very desirable", since simple players read only that. Programs whose tracks play together should be able to save and read format 1, those with independent patterns format 2. RP-001 does not say which formats a reader must accept. General MIDI Lite requires only format 0 from a player ([RP-033](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/gml-v1.pdf)).

## 3. Track chunk and events (pp. 5 to 7)

`4D 54 72 6B` · length (32) · one or more of: *delta time* · *event*

- At least one event must be there (p. 5).
- The delta time is a variable-length quantity. It is always present, even if it is `00`.
- Its unit is the tick of the division.
- An event is a MIDI event, a system exclusive event or a meta event.

| Event | Form | Running status |
|---|---|---|
| MIDI event | a **channel** message (status 80–EF) | the status "may be omitted if the preceding event is a MIDI channel message with the same status" (p. 6). The first event of each track must have its status byte. Running status continues over delta times |
| System exclusive, form 1 | `F0` length bytes | may not be used, and cancels it (p. 7) |
| System exclusive, form 2 | `F7` length bytes | may not be used, and cancels it |
| Meta event | `FF` type length bytes | may not be used, and cancels it |

System Common and System Real Time messages are not events of their own; they can only be inside an `F7` event. Bytes F1–F6 and F8–FE as an event status are not defined.

**System exclusive events** (pp. 6, 7):

| Case | Form |
|---|---|
| Whole message | `F0` length, the bytes after F0, **including the last `F7`**, which is required. F0 itself is not counted |
| Message in packets, with time between them | `F0` length, first part without F7; then for each next part a delta time and `F7` length bytes; the last byte of the last packet must be F7, "even if the real-life device didn't send one" |
| Escape | An `F7` event without a preceding `F0` event that opened a message "should be presumed" to be an escape: any bytes to be sent as they are, for example real time messages, Song Position, Song Select, Time Code. It need not end with F7, except if F7 itself is to be sent |

- Between the packets of an open message there must not be "any transmittable MIDI events". Meta events there are not mentioned.
- Several messages in one escape event: not forbidden ("arbitrary bytes").
- The length is a variable-length quantity.

Examples of the document: whole `F0 05 43 12 00 07 F7`; in packets `F0 03 43 12 00` · `81 48` · `F7 06 43 12 00 43 12 00` · `64` · `F7 04 43 12 00 F7`.

## 4. Meta events: general rules (pp. 7, 8)

- `FF`, type (00–7F), length (variable), data.
- Unknown types must be expected and ignored (by their length). No program needs to support every meta event (p. 8).
- The length must never be ignored, not even where it is fixed: if it is longer than expected, everything past the known part **must** be ignored, because later editions may add bytes. Writers **must not** add bytes.
- Events at the same time in a track may usually be in any order. The copyright should be as early as possible. Sequence number and sequence/track name, if present, **must** be at time 0.
- The end of track **must** be the last event of its track. What bytes after it mean is not mentioned.

## 5. All meta events

"Must stand first" means: before any delta time other than zero, and before any event that can be sent to a device.

| Type | Length | Name | Data | Place and rules | Source | Force |
|---|---|---|---|---|---|---|
| 00 | 2 | Sequence number | 16 bits | must stand first (see above). Format 2: number of each pattern; without it the patterns count in order. Formats 0 and 1: should be in the first (or only) track. Several sequences of several tracks: must be several format 1 files, each with its number | p. 8 | optional |
| 01 | var | Text | any text; "a good idea" at the start of a track: its name, instruments, comments | anywhere | p. 8 | optional |
| 02 | var | Copyright | printable ASCII. Should hold the characters (C), the year and the owner. The notices of several pieces should all stand in this one event | should be the first event of the first track, at time 0 | p. 8 | optional |
| 03 | var | Sequence or track name | Format 0 and first track of format 1: name of the sequence. Else the track | must be at time 0 | p. 9 | optional |
| 04 | var | Instrument name | kind of instruments in the track; may be used with FF 20, or name the channel in its text | no rule | p. 9 | optional |
| 05 | var | Lyric, since RP-026 "Lyric/Display" | "generally" one syllable; rules in section 6 | at the time it is sung | p. 9; RP-017, RP-026 | optional |
| 06 | var | Marker | name of a place ("First Verse") | **normally** in format 0, or the first track of format 1 | p. 9 | optional |
| 07 | var | Cue point | something that happens in a film or on stage at that place | no rule | p. 9 | optional |
| 08 | var | Program name | name of the program that the next bank/program change calls; for devices that find it by its name | anywhere, before the bank select or program change; several in a track | [RP-019A](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp19a.pdf) | optional |
| 09 | var | Device name | name of the device (port) for the track | one in each track, before any event that can be sent, like FF 03 | RP-019A | optional |
| 0A–0F | var | not defined | **reserved for text events** | no rule | p. 8 | reserved |
| 20 | 1 | Channel prefix | channel "(0-15)" for all events that follow, "including System Exclusive and meta-events" | holds until the next MIDI event "which contains a channel", or the next prefix. Meant for format 0 | p. 9 | optional |
| 2F | 0 | End of track | none | **last event of each track, "not optional"** | pp. 8, 9 | mandatory |
| 51 | 3 | Set tempo | microseconds in a quarter note, 24 bits | "ideally" only where a MIDI clock would be. In which track: section 2 | p. 9 | optional, advised |
| 54 | 5 | SMPTE offset | `hh mm ss fr ff` | the time at which the track shall start. Should stand first. Format 1: **must** be stored with the tempo map "and has no meaning in any of the other tracks" | pp. 9, 10 | optional |
| 58 | 4 | Time signature | `nn dd cc bb` | section 2 | p. 10 | optional, advised |
| 59 | 2 | Key signature | `sf mi` | no rule | p. 10 | optional |
| 60 | 1 | XMF patch type prefix | 1 = General MIDI 1, 2 = General MIDI 2, 3 = DLS | **only inside XMF files of type 0 and 1**, as the first message of a track; default 1 | [RP-032](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp32a.pdf) | optional |
| 7F | var | Sequencer specific | begins with a manufacturer number of 1 or 3 bytes (three if the first is 00), then data that this manufacturer defines; he should publish the format | no rule | p. 10 | optional |
| all other 10–7E | not defined | not defined | not defined; must be ignored | no rule | p. 7 | reserved |
| 80–FF | none | none | not possible: types are below 128 | not possible | p. 7 | not possible |

Details:

- **51.** Slowest value `FFFFFF` = 3.5763 quarters a minute (computed). Value 0 is not mentioned.
- **54.** The byte `hh` must hold the frame rate as in MIDI Time Code: `0rrhhhhh`, rr 0 = 24, 1 = 25, 2 = 30 drop frame, 3 = 30. `ff` counts hundredths of a frame, always, also when the division has another number of ticks.
- **58.** `nn` numerator. `dd` denominator as a power of two (2 = quarter, 3 = eighth). `cc` MIDI clocks in a click of the metronome. `bb` number of notated 1/32 in 24 MIDI clocks, 8 as a rule. Example 6/8 with a click each dotted quarter: `FF 58 04 06 03 24 08`: the bytes are in hexadecimal, so `24` means 36 clocks, a dotted quarter.
- **59.** `sf` −7 (seven flats) to 7 (seven sharps), 0 = C. `mi` 0 major, 1 minor.

**Not in any document read** (nor in the English RP-001):

| Type | What is known about it | Source |
|---|---|---|
| 21 | "MIDI port", one byte. Written by several sequencers. A description of an [older file format guide](https://www.blitter.com/~russtopia/MIDI/~jglatt/tech/midifile/obsolete.htm) calls it obsolete; people on the Association's [forum](https://midi.org/community/midi-specifications/port-255-midi-1-0) say that no official document exists and that Cakewalk reads all 8 bits (FF = port 256). Rust crate [midly](https://github.com/kovaxis/midly/blob/master/src/event.rs) and Python [mido](https://github.com/mido/mido/blob/main/mido/midifiles/meta.py) read it | second-hand |

The official counterpart is FF 09.

## 6. Text (p. 8; RP-017; RP-026)

| Question | Answer | Source |
|---|---|---|
| Encoding of FF 01, 03–04, 06–0F | **should** be printable ASCII "for maximum interchange". Other codes with the top bit set may be used between programs on the same computer; which encoding is not said. Programs on a computer without such characters should ignore them | p. 8 |
| Encoding of FF 02 | "printable ASCII text", by definition | p. 8 |
| Encoding of FF 05 | before RP-026 as FF 01. Since then ANSI (Latin) by default; can be set, see below | [RP-026](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp26.pdf) |
| UTF-8 | in no document for `.mid` files | our search in the documents |

The types 01 to 0F all follow the rule of the text event (p. 8).

**Lyrics after RP-017** ([1997](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp17.pdf)), a recommendation:

- One event for each syllable, at the time of its note.
- A space ends a word and stands at its end; punctuation stands before that space.
- A carriage return (0D) alone in an event ends a line, a line feed (0A) alone a paragraph.
- A hyphen is written only where the spelling has one; if a syllable has no space at its end, the word continues.
- An empty event means that the previous syllable is still sung (melisma).
- Lines of at most 40 characters are advised. `\ [ ] { }` should not be used.

**Lyrics and display after RP-026** (1999) adds:

| Mark | Meaning |
|---|---|
| `{@LATIN}` | code set ANSI Latin, the default |
| `{@JP}` | code set Shift-JIS |
| bytes `FF FE` or `FE FF` | Unicode with that byte order |
| `\r` `\n` `\t` | end of line, end of paragraph, tab |
| `\\ \[ \] \{ \}` | the character itself |
| `[ ]` | ruby (small reading aid) over the text before |
| `{#Title=…}` `{#Composer=…}` `{#Lyrics=…}` `{#Artist=…}` `{#…}` | information about the song, at the start after the code set |

- The code set must come before any other lyric event, and is valid until the next code set.
- Unknown code set: the lyrics should not be shown.
- It is valid only for FF 05, not for the other text events.
- AMEI's two guides add advice for [writing files](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/SMFlyricsDataCreation.pdf) and for [programs](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/SMFlyricsApplCreation.pdf): a ruby bracket is closed at the end of a line, there are no tags inside a ruby, and each event has only one piece of song information.

Karaoke files with the ending `.kar`, which put their words into FF 01 with `@` marks, are in no document that we read (**second-hand**; see the [catalogue of faults](../faults.md#f2-karaoke-files-kar)).

## 7. Rules for playing in General MIDI Lite (RP-033)

[General MIDI Lite](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/gml-v1.pdf) is the only document with strict rules for files (§4.1.6, 4.1.7, 5.1):

- Time signature, tempo and end of track are required.
- The first bar is for settings: 1/4 at 240 quarter notes a minute, GM1 System On at its start, everything else at least 125 ms later.
- A player accepts foreign bytes before, between and after the chunks. Data after the end of track is not valid.
- At the end of track the player silences all notes.

Scalable Polyphony MIDI ([RP-034/035](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/sp-midi_all_v1a.pdf)) embeds the Maximum Instantaneous Polyphony message in the song data (§2.2) and defines no meta event of its own.

## 8. Test files in RP-001 (pp. 12 to 14)

The document gives one short piece in format 0 and in format 1, with every byte. Both are good test data. Format 0 (bytes checked: the track length 0x3B = 59 is right):

```
4D 54 68 64 00 00 00 06 00 00 00 01 00 60
4D 54 72 6B 00 00 00 3B
00 FF 58 04 04 02 18 08    00 FF 51 03 07 A1 20
00 C0 05   00 C1 2E   00 C2 46
00 92 30 60   00 3C 60   60 91 43 40   60 90 4C 20
81 40 82 30 40   00 3C 40   00 81 43 40   00 80 4C 40
00 FF 2F 00
```

Format 1 has four tracks of 0x14, 0x10, 0x0F and 0x15 bytes, whose lengths were checked too.

## 9. Files that contain a MIDI file

**RMID** ([RP-029](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp29spec(rmid)4.pdf), ending `.RMI`): a RIFF file, sizes **little endian**.

| Place | Content |
|---|---|
| 0 | `RIFF` · size of all that follows (32) · `RMID` |
| 12 | `data` · size (32) · the whole Standard MIDI File from byte 20 on. Must be the first chunk |
| next | optional `vers`, which should come second |
| next | optional `LIST` of type `INFO`: IARL IART ICMS ICMT ICOP ICRD IENG IGNR IKEY IMED INAM IPRD ISBJ ISFT ISRC ISRF ITCH |
| last | optional `RIFF … DLS ` with sounds |

One MIDI file and at most one DLS collection. Unknown chunks are skipped. Padding of an odd MIDI file is not mentioned; RIFF itself pads to even. The size printed in the extended example is wrong by 8 (see [ambiguities](ambiguities.md)).

**XMF**, a tree of files with metadata: [RP-030](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/xmf-v1a.pdf) version 1.00 (2001), [RP-039](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp39spec(xmf).pdf) 1.01 (2003), [RP-043](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp43.pdf) 2.00 (2004). What concerns MIDI files in it:

| Fact | Source |
|---|---|
| Begins with `XMF_`, then the version as text | RP-030 |
| Version 2.00 puts two 32-bit numbers after the version: file type and its revision | RP-043 |
| Kinds of content: 0 = MIDI file format 0, 1 = format 1, 2 = DLS 1, 3 = DLS 2, 4 = DLS 2.1, 5 = Mobile DLS | RP-030, RP-039, RP-042 |
| File types 0 and 1: MIDI file of format 0 or 1 with DLS; there FF 60 may be used | [RP-031](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp31a.pdf), RP-032 |
| File type 2: Mobile XMF; format 0 or 1, follows Scalable Polyphony MIDI | [RP-042](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp42.pdf) |
| Content may be packed with zlib (unpacker 1) | [RP-040](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp40.pdf) |
| Audio clips; ID3 data | [RP-045](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp45.pdf), [RP-047](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp47.pdf) |

The bytes of the XMF tree (nodes, node metadata, unpackers) are not repeated here: XMF is a container format of its own, not MIDI.

**DLS** ([level 1](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/dls1v11b.pdf), [level 2.2](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/dls2amd2(all)a(pub).pdf)) holds sounds and no MIDI file. It may be appended to an RMID file or be inside an XMF file.

## 10. What a reader must do and what a writer must do

| Reader | Writer |
|---|---|
| skip unknown chunks | one `MThd` first |
| accept a longer header | state the right length for each chunk |
| ignore unknown meta events, by their length | end each track with FF 2F 00, exactly once |
| ignore extra bytes of known meta events | add no bytes to defined events |
| continue running status over delta times | write a status after each F0, F7 and FF event and at the start of a track |
| treat an `F7` event as a continuation if a message is open, otherwise as an escape | close each system exclusive message with F7 |
| assume 4/4 and 120 if a file states no time signature or tempo | put the tempo map in the first track; time signatures should be there too |
| no rule for this | put FF 00 and FF 03 at time 0, FF 54 with the tempo map |

In the left column, only the two rows on meta events are a "must" in the text. Unknown chunks are a "should", the longer header is "important", and the others follow from the format.
