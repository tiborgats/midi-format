# What the documents leave open, and where they contradict each other

Part of [the reference tables of the MIDI standard](README.md), which also explain the abbreviations.

Each entry says what the document leaves open or contradicts, and what other programs do. **What this crate does** is in [section 2.5 of the specification](../../specification.md#25-decisions-on-the-open-points-of-the-standard), under the same numbers (F1, C1 and so on). The column "Choices" lists what a program could do.

The documents were **read in the original**, RP-001 (Standard MIDI Files) in English and Japanese; "p. n" in section 1 is a page of the English edition. What other programs do is **second-hand**, with its source. "No source found" means that we searched and found none, not that none exists.

Programs whose source code was read, each in the newest state of its repository at that time; the exact versions were not recorded: [JUCE](https://github.com/juce-framework/JUCE/blob/master/modules/juce_audio_basics/midi/juce_MidiFile.cpp) (C++), [midly](https://github.com/kovaxis/midly/blob/master/src/event.rs) (Rust), [mido](https://github.com/mido/mido/blob/main/mido/midifiles/midifiles.py) (Python).

## 1. Standard MIDI Files

| No. | Open point | What others do | Choices |
|---|---|---|---|
| F1 | **Running status after F0, F7 and meta events.** RP-001 p. 7: they cancel it, and it "may not be used" for them. There are files that use it all the same | JUCE and mido accept it. In JUCE only channel messages change the stored status; in mido every status except FF does, so F0 becomes the status. midly gives an error | error, or accept and report |
| F2 | **Running status at the start of a track.** The first event must have a status byte (p. 6) | mido, midly: error. JUCE: starts with status 0 | error |
| F3 | **Missing End of Track.** It is mandatory (pp. 8, 9). What a reader should do if it is missing is not said | mido and JUCE read to the end of the chunk. JUCE adds the event when it writes | accept and report |
| F4 | **Data after End of Track, inside the chunk.** Only General MIDI Lite calls it invalid | mido reads on to the end of the chunk; JUCE too | keep and report |
| F5 | **Division 0**, and a division in SMPTE frames with 0 ticks: not mentioned | JUCE divides without a check, so times become infinite | error |
| F6 | **Status bytes F1–F6, F8–FE as an event.** The format has no place for them: a MIDI event is "any MIDI channel message" (p. 6) | midly: error. mido: tries to read them as messages | error, or accept and report |
| F7 | **Text encoding** of all texts but FF 05: *should* be printable ASCII, others possible on the same computer; FF 02 is ASCII by definition (p. 8) | mido: Latin-1, can be set by the caller | keep the bytes; decode separately, with an encoding that the caller names |
| F8 | **Lyric event with only `\r` or `\n`.** RP-017 uses the bytes 0D, 0A; RP-026 adds the two-character form `\r`, `\n` | no source found | accept both |
| F9 | **FF 21, MIDI port.** In no official document | midly and mido read it as "MIDI port", one byte; a user reports that Cakewalk uses all 8 bits | keep, marked as not standard |
| F10 | **Channel prefix**: "until the next MIDI event". It ends with the next event "which contains a channel" (p. 9), so F0 events do not end it. The channel is given as "(0-15)"; what a larger number means is not said | no source found | keep the event, interpret it separately |
| F11 | **Length larger than expected**: the extra bytes must be ignored (p. 7). **Shorter than expected**: not mentioned | midly: most known events that are too short become "unknown" ones | keep raw and report |
| F12 | **Variable-length quantities** with leading 80 bytes or more than 4 bytes: only the maximum is given (p. 2). The document's own reading routine (p. 11) takes any number of bytes, leading 80 too | mido reads any number of bytes | accept up to 4; report padding |
| F13 | **The number of tracks in the header differs from the number of track chunks.** It "is the number of track chunks in the file" (p. 4); a mismatch is not mentioned | midly: tolerated unless its "strict" feature is on | use the chunks and report |
| F14 | **Chunk longer than the file.** Not mentioned | midly: cut at the end of the file unless "strict" | report |
| F15 | **Tempo or time signature outside the first track** in format 1. The tempo map *must* be the first track; the same page says of tempo and time signature events only that they *should* be there (p. 5). What a reader must do is not said | JUCE collects tempo from all tracks | caller's choice; report |
| F16 | **Order of simultaneous events over several tracks**, for example a program change in one track and a note in another. Not mentioned; the free order of p. 8 is only for meta events in one track | no source found | by track number, as read |
| F17 | **Time signature change inside a bar.** Not forbidden | a forum answer says programs differ: a short bar, or delayed to the next bar | keep |
| F18 | **FF 58, compound time signatures.** M1 p. 55 foresees more bytes at the end of FF 58; RP-001 has 4 only. By the rule for extra bytes they would be skipped | no source found | keep the extra bytes |
| F19 | **Tempo 0** (FF 51 with 00 00 00). Not mentioned | no source found | report |
| F20 | **F7 event**: continuation or escape is known only from what came before (p. 7); a file with a lost F7 makes later escapes look like continuations | midly hands over F0 and F7 events separately | give both forms; join them in a second step |
| F21 | **F0 event without F7 at the end** with no continuation. The F7 is required (p. 6) | mido removes the F7 if there is one, and does not complain if there is none | report |
| F22 | **SMPTE offset type and division** may differ: hundredths of a frame hold "even in" tracks with another division (p. 10); two different frame rates are not mentioned | no source found | keep both |
| F23 | **Meta events between the packets** of an open exclusive message. Only "transmittable MIDI events" are forbidden there (p. 6), so they seem allowed; not said | no source found | accept; writer: write none there |
| F24 | **FF 54 outside the first track** of format 1. It "has no meaning" there (p. 9) | no source found | keep, without effect; writer: refuse |

## 2. RMID and XMF

| No. | Contradiction or gap | Note |
|---|---|---|
| R1 | RP-029, extended example: the RIFF size is printed as `1A 69 08 00` (551,194). The parts add up to 551,202: the 8 bytes of the inner DLS header are missing | recomputed. Do not use the example as a test for sizes |
| R2 | Padding after an odd `data` chunk is not mentioned in RP-029, though RIFF pads | reader: accept both |
| R3 | JUCE looks for `MThd` in the first 32 bytes after `RIFF` instead of going from chunk to chunk | second-hand |
| X1 | The metadata field "ResourceFormat" has number 3 in RP-030 §5.3 and number 2 in RP-031 §2.3 | not settled by the documents that we read; look for both |

## 3. MIDI 1.0 messages

| No. | Contradiction or gap | What settles it |
|---|---|---|
| M1 | Tuning example in the English 4.2.1 (p. 48): `43 00 00` = 440 Hz, and `42 7F 7F`, `43 00 01`. 43H is G, 392 Hz | The Japanese edition prints `44 7F 7F`, `45 00 00`, `45 00 01`; so does the formula |
| M2 | Same table: `00 00 01` = 8.2104 Hz. The updated tuning text ([sysex.md](sysex.md), 08) has the notes of M1 right, but keeps this value and has three more that are wrong | Japanese edition and formula: 8.17583 Hz. The others, computed: `78 00 01` 8372.0476 (printed .0630), `7F 00 01` 12543.8982 (.9200), `7F 7F 7E` 13289.657 (13289.73) |
| M3 | Bulk tuning dump: the checksum is said to cover "<388 bytes>", but name and data are 16 + 384 = 400 bytes; the English text also leaves out the byte 08 | CA-020: XOR of all bytes except F0, F7 and the checksum itself, then AND 7F. The updated tuning text says that manufacturers did it differently for `08 01` and that "receivers may ignore the checksum in that message". This is not said of the later dumps |
| M4 | Tuning program and bank "1–128" in the RPN (p. 50), "0–127" in the messages | CA-020 says 0–127, "described as 1–128". The updated tuning text still prints 1–128 for the RPN |
| M5 | Time signature message (p. 55): the line of bytes reads `ln nn dd bb cc bb`, the list `nn dd cc bb` | the text says it equals FF 58: `nn dd cc bb`. Both editions have this mistake |
| M6 | Appendix: mode messages "greater than 124" act as all notes off; 124 (omni off) does so too | T-5 and p. 20: 124–127 |
| M7 | Sound controllers 75–79 without a name in M1, named in RP-021 | RP-021 is newer |
| M8 | RPN null `7F 7F` is missing in T-4 of the English 4.2.1 | in the Japanese edition, GM2 §3.4.5, web table |
| M9 | All notes off must be ignored while omni is on (p. 24), but many devices react to it | not settled; no source looked up for the devices |
| M10 | Bank numbers: the document counts banks from 1 to 16,384, bytes from 0; manufacturers differ in which of the two bytes they use | not settled; keep both bytes |
| M11 | Manufacturer numbers from 60: "other" in M1, "reserved for other uses" on the web page; 7D–7F are in that range | M1 p. 34 |
| M12 | CA-021 amendment 1: page 2 is headed "CA# 028" | a misprint; the box below says 021 |
| M13 | GM2 1.2a names RP-045 as the source for the modulation range; the document itself has the number RP-044 | the documents RP-044 and RP-045 |
| M14 | MTC quarter frames: a full time is two frames old when complete; whether the receiver adds two frames is advised, not part of the message | the MIDI Time Code document |
| M15 | Undefined system messages: M1 lets receivers ignore them; [RFC 6295](https://www.rfc-editor.org/rfc/rfc6295) must carry them, since existing devices misuse F4 and F5 | second-hand |
| M16 | Single F7 bytes outside a message: allowed by M1; RFC 6295 says that they have no meaning except that they end running status | second-hand |
| M17 | MPE, 1.0 and 1.1: example "one quarter tone" `E2 2B 41` at a range of 48 semitones | computed: it is one semitone (1.002); a quarter tone is `E2 55 40` |
| M18 | MPE 1.0 forbids receivers to obey zone messages on a member channel, 1.1 lists this as optional | 1.1 is newer |

## 4. UMP and MIDI 2.0

| No. | Contradiction or gap | Note |
|---|---|---|
| U1 | **Which document takes precedence.** M2-104 D.1: M2-115. M2-115 §1.3: the special rules of M2-104 | they speak of different things (scaling, special controllers), but each refers to the other |
| U2 | **Scaling of RPN.** M2-104 D.1.2: the maximum stays the maximum. M2-115 §4: RPN with index 0–31 are only filled up with zeros | by U1 M2-115 takes precedence for scaling |
| U3 | JUCE scales all controllers with Min-Center-Max, RPN too ([source](https://github.com/juce-framework/JUCE/blob/master/modules/juce_audio_basics/midi/ump/juce_UMPConversion.h)) | second-hand. Only the low bits differ, and only above the centre |
| U4 | M2-115 Tab. 9: 7-bit 127 becomes "0xF8E00 / 1019392". §4.2 says 65024 = FE00 | FE00, by the formula; version 1.0.2 has corrected it |
| U5 | Both texts say that "the top 2 bits" are removed for the repeat; the code removes one | the code gives the printed values |
| U6 | M2-115 §4: binary of FE01F803 is printed wrongly in its first byte | the hex is right |
| U7 | Time signature numerator "1 to 256" in 8 bits | that 0 means 256 is a guess; the document does not say it |
| U8 | Denominator 0 = "not a standard one" collides with a whole note as 2^0, which FF 58 can write | a file in x/1 cannot be carried over exactly |
| U9 | Flex Data bank 0: status 3 and 4 are missing in the list, without an explanation. M2-116 App. B lists "Extended MIDI Time Code" and "SMPTE Offset", which M2-104 does not define | probably these two; not said |
| U10 | Lyrics: "Continue (Format = 0x1)"; elsewhere 1 is start, 2 continue | §7.5.1 has the right values |
| U11 | The version number in endpoint messages is still 1.1 in all documents M2-104 1.1.x | nothing to do |
| U12 | The example in Tab. 21 writes a manufacturer as `80 3B`, but the rule gives another number | the rule in §7.10 |
| U13 | References to wrong sections ("Table 6", "Section 5.4") | no effect |
| U14 | MIDI-CI 1.2.1: sub-id 45 is in no list, neither defined nor reserved; "Notify" is listed though ACK/NAK replace it; the document prints two different dates of publication | App. E |
| U15 | The Default Translation does not mention Flex Data and UMP Stream | they have no counterpart in MIDI 1.0 |
| U16 | Data Entry without LSB: "a short timeout" without a length | a live translator must choose one; in a file it is not needed |
| U17 | In a file, tempo changes only at a MIDI clock, time signature changes only at a bar line: M2-104 §7.5.3, §7.5.4 say *shall*, M2-116 §7.1 says *should* | reader: accept; writer: keep to *shall* |
| U18 | End of a paragraph in lyrics: M2-104 §7.5.10 wants a line feed after a carriage return, RP-017 a line feed alone | convert it when translating |
| U19 | **Form of Function Block Discovery.** M2-104 1.1.2 Appendix G prints 1, figure 20 (§7.1.7) and table 33 (App. F) print 0 | 0 is right: the message is a single packet |

## 5. MIDI Clip File

| No. | Gap | What is known | Choices |
|---|---|---|---|
| C1 | **"Null message"** to bridge long gaps is not defined | M2-104 §7.2.3.2 says it: "a Delta Clockstamp followed by a NOOP message" | write NOOP; accept clockstamps in a row |
| C2 | **Must every packet have a clockstamp of its own, or may packets share one?** §3 "precedes every UMP", §3.2.2 "may share", §6 "all shall have a prepended" one | [Microsoft](https://microsoft.github.io/MIDI/kb/midi-clipboard-formats/) writes one before each message, also 0 | write one before each; read both |
| C3 | **Set Tempo after Start of Clip** may "have its own clockstamp with the same value" as the one before Start of Clip (§7.1.1). A clockstamp is a difference, so an equal value other than 0 would move the tempo | surely 0 is meant; not said | write 0 |
| C4 | **Packets of one long message** (SysEx 7, text): one clockstamp for all, or one each? May time pass between them? M2-104 allows only certain messages inside, and Utility messages have no group | not said | write one before the first; accept others |
| C5 | **Set Profile On** has no clockstamp, though "all" must have one | §6 makes it an exception by name. In files of format 0 and 1 "the exact implementation is undefined" (M2-126 App. B) | as §6 |
| C6 | **Default tempo and time signature** if none is stated | not said; a `.mid` has 120 and 4/4 | report "none" and let the caller choose |
| C7 | **Tempo in several groups.** It holds for a group; clockstamps have no group | the chair of the working group: one Set Tempo for each group used. What happens if they differ was asked there, but not answered | keep all; report if they differ |
| C8 | **JR Clock, JR Timestamp** in a file | not said | keep |
| C9 | **Both protocols in one file** in different groups | allowed by M2-104 as read | keep |
| C10 | **Data after End of Clip**: a writer shall not. A reader? | Microsoft: ignore it, because the clipboard can add bytes | ignore and report |
| C11 | **No version number** in the header | the name "SMF2" has a 2 in it | nothing to choose |
| C12 | **Markers, cue points, track, instrument, program and device names** have no message | none known. One exception: the description of a piano, Flex Data `01 0D` ([Piano Profile](piano-profile.md), section 7) | outside the format |
| C13 | **No sample files** from the Association | asked for in 2024 and 2026 in the [forum](https://midi.org/community/midi-specifications/sample-smf2-files) | own test files |
| C14 | "DCS" in M2-116, "DC" in M2-104 for the same message | the chair called it an error to be corrected | nothing to choose |

## 6. Piano Profile

Its misprints, P1 to P13, are in [piano-profile.md](piano-profile.md) section 13. Two more points are open: how Set Profile On is written in files of format 0 and 1 (C5), and what it means under this profile if a note is ended by a Note On with velocity 0, since a sender "shall send a Note Off message" (§6.2).
