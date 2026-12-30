# MIDI Clip File and MIDI Project Container File

Part of [the reference tables of the MIDI standard](README.md), which also explain the abbreviations. The messages themselves are in [ump.md](ump.md).

**Read in the original:** M2-116-U, *MIDI Clip File (SMF2) Specification*, version 1.0 ([AMEI copy](https://amei-music.github.io/midi2.0-docs/amei-pdf/M2-116-U_v1-0_MIDI_Clip_File_Specification.pdf), [page of the MIDI Association](https://midi.org/midi-clip-file-specification-smf-midi-2-0)). "§" is a section of that document.

**Second-hand** (from others, not from the document): answers of the chair of the MIDI 2.0 working group in the Association's [forum](https://midi.org/community/midi-specifications/midi2-clip-file-specification-questions), marked "forum"; and everything on the container file, which is not published.

## 1. What it is

| Fact | Where |
|---|---|
| One sequence of Universal MIDI Packets; the counterpart of format 0 | §2 |
| No chunks, no lengths. The file ends with a message | §2 |
| There are no meta events: tempo, time signature, names and lyrics have their own messages | §2, §3.3 |
| All data are big endian (highest byte first) | §3 |
| File ending `.midi2` (shall) | §4.1 |

## 2. Structure

| Part | Content | Rule |
|---|---|---|
| File header | the 8 bytes `53 4D 46 32 43 4C 49 50` = "SMF2CLIP". No version number, no length. Byte 9 is the first byte of the first packet | mandatory, §5 |
| Clip Configuration Header | settings for the receiver before the music | mandatory, §6 |
| Clip Sequence Data | the music | mandatory, §7 |

**Order in full:**

| No. | Item | Clockstamp before it | Rule | Where |
|---|---|---|---|---|
| 1 | File header | none | shall | §5 |
| 2 | Set Profile On messages of MIDI-CI (as SysEx 7 packets), source and destination MUID both "broadcast" | **no** Delta Clockstamp | may; if present, it shall come first; should be present if data are meant for a profile | §6, §6.2 |
| 3 | Delta Clockstamp Ticks Per Quarter Note (DCTPQ) | Delta Clockstamp 0 | shall, exactly one | §3.2.1, §6 |
| 4 | Set Tempo | shares the clockstamp of 3, or its own 0 | may; at most one in this part | §6.1.1 |
| 5 | Set Time Signature | shares the clockstamp of 3, or its own 0 | may; at most one in this part; directly after Set Tempo | §6.1, §6.1.2 |
| 6 | Other packets that prepare the receiver: bank and program, volume, pan, exclusive messages, those of a profile | own Delta Clockstamp | may | §6, §6.3 |
| 7 | **Start of Clip** | Delta Clockstamp | shall, exactly one. For music at the start of the first bar | §7, §7.1 |
| 8 | Set Tempo | shares the clockstamp of 7 (should) | should | §7.1.1 |
| 9 | Set Time Signature | shares the clockstamp of 7 (should) | should | §7.1.2 |
| 10 | The data | Delta Clockstamp | may be any packet except Property Exchange | §7.2 |
| 11 | **End of Clip** | Delta Clockstamp | shall, exactly one, and nothing after it | §7.3 |

The configuration part reaches up to, but not including, the clockstamp of Start of Clip (§6). Its length in time is the sum of all its clockstamps including that one (§6.1).

## 3. Time

| Fact | Where |
|---|---|
| DCTPQ: ticks in a quarter note, 16 bits, 1–65,535; 0 reserved | M2-104 §7.2.3.1 |
| Delta Clockstamp (DCS): ticks since the last event, 20 bits, 0–1,048,575 | M2-104 §7.2.3.2 |
| A clockstamp sets the time of all that follows, until the next one. Events at one time may share one | §3.2.2 |
| Events shall be stored in the order in which they are to be presented | §3.2.2 |
| A longer gap shall be bridged by clockstamp and "Null message", as often as needed. The Null message is NOOP | §3.2.2; that it is NOOP: M2-104 §7.2.3.2 |
| There is no division by frames per second | §3.2.1 |
| Without Set Tempo no default is given in M2-116 | not addressed |

Longest gap in one clockstamp (computed, agrees with §3.2.2 Tab. 4):

| Ticks a quarter | Quarters | At 120 a minute |
|---|---|---|
| 24 | 43,690.6 | 6 h 4 min |
| 96 | 10,922.7 | 1 h 31 min |
| 480 | 2,184.5 | 18 min 12 s |
| 960 | 1,092.3 | 9 min 6 s |
| 65,535 | 16.0 | 8.0 s |

## 4. Rules for tempo, time signature, text

| Rule | Force | Where |
|---|---|---|
| A later Set Tempo only where a MIDI clock would be (every 1/24 of a quarter note) | should in §7.1.1, **shall** in M2-104 §7.5.3 | |
| A later Set Time Signature only at the start of a bar | should in §7.1.2, **shall** in M2-104 §7.5.4 | |
| A pickup bar has a time signature that states its length; the next bar has a new one | should | §7.1.3 |
| Sequencers may limit the range and the precision of tempo | may | §7.1.1 |
| Set Tempo, Set Time Signature and so on apply to one group. For several groups there must be one Set Tempo for each | address = group: **shall** in M2-104 §7.5.3. One for each group: answer in the forum | |

What replaces each meta event:

| Meta event of a `.mid` | Message in a Clip File |
|---|---|
| 00 sequence number | none |
| 01 text | metadata text, status 00 |
| 02 copyright | metadata text 04 |
| 03 sequence name | metadata text 02 (composition), 03 (clip), 01 (project) |
| 03 track name, 04 instrument name | none of its own; for a piano since 2026 metadata text 0D, "Instrument Used" ([piano-profile.md](piano-profile.md) section 7) |
| 05 lyric | performance text 01, language 02, ruby 03, its language 04 |
| 06 marker, 07 cue point | none |
| 08 program name, 09 device name | none |
| 20 channel prefix | not needed: messages carry group and channel |
| 2F end of track | End of Clip |
| 51 tempo | Set Tempo (10 ns instead of 1 µs) |
| 54 SMPTE offset | named in App. B, but not defined anywhere |
| 58 time signature | Set Time Signature and Set Metronome |
| 59 key signature | Set Key Signature (with tonic instead of major/minor) |
| 7F sequencer specific | none; SysEx messages have a manufacturer number |

This table is our own comparison of M2-116 §3.3 and App. B with M2-104 §7.5; the documents have no such table.

## 5. What must not or need not be in it

| Item | Rule | Where |
|---|---|---|
| Property Exchange messages | shall not | §6.4, §7.2 |
| Other MIDI-CI dialogues between two devices | allowed, but the result is not predictable | §7.2 |
| Data after End of Clip | shall not | §7.3 |
| Timing Clock messages | not forbidden, but usually better left out | forum |
| JR Clock, JR Timestamp | not addressed | nowhere |
| Several groups in one file | allowed; channel 1 of group 1 and channel 1 of group 2 are different addresses | forum |
| MIDI 1.0 (type 2) and MIDI 2.0 (type 4) channel voice | both allowed, within one group only one of them | §3.1; M2-104 §7.4 |

## 6. Smallest legal file

Made by us from the rules above, not taken from a document. 480 ticks a quarter, 120 a minute, 4/4, one bar:

```
53 4D 46 32 43 4C 49 50                          SMF2CLIP
00 40 00 00                                      DCS 0
00 30 01 E0                                      DCTPQ 480
00 40 00 00                                      DCS 0
F0 20 00 00 00 00 00 00 00 00 00 00 00 00 00 00  Start of Clip
D0 10 00 00 02 FA F0 80 00 00 00 00 00 00 00 00  Set Tempo 50,000,000 × 10 ns
D0 10 00 01 04 02 08 00 00 00 00 00 00 00 00 00  Set Time Signature 4/4, 8
00 40 07 80                                      DCS 1920
F0 21 00 00 00 00 00 00 00 00 00 00 00 00 00 00  End of Clip
```

The Association publishes no sample files; people ask for them in the [forum](https://midi.org/community/midi-specifications/sample-smf2-files), where the collection [test-midi-files](https://github.com/jazz-soft/test-midi-files) is named (second-hand; how this crate reads its clips is tested in the repository at `tests/clip.rs`).

## 7. MIDI Project Container File: not published

| Fact | Source |
|---|---|
| M2-116 calls it the "MIDI Container File": it holds clip files for one or more tracks and fills the role of format 1; Property Exchange data belong there | M2-116 §2, §6.4 (original) |
| Shown at NAMM 2026 as "MIDI Project Container File": several tracks of clip files, audio, video, notation (MusicXML, PDF), lyrics; a manifest in XML; free software is planned | [page of the Association](https://midi.org/smf2-container-format-for-data-exchange) (second-hand) |
| Not published. We found no specification, number or date | second-hand; drafts only for corporate members |

So no program can support it today.
