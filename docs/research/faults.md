# Catalogue of faults in MIDI files

What is wrong with real MIDI files, which programs cause it, how other programs read such files, and what `midi-format` does with them.

The entries are named A1 to H12. The [specification](../specification.md) refers to these names. Under "This crate" each entry names the [`FindingKind`](../../src/report.rs) or [`Habit`](../../src/habit.rs).

## Contents

1. [How to read this](#1-how-to-read-this)
2. [The answer in short](#2-the-answer-in-short)
3. [What existing readers do](#3-what-existing-readers-do)
4. [The catalogue](#4-the-catalogue): [A](#a-the-file-around-the-midi-data) the file, [B](#b-header-and-chunks) header and chunks, [C](#c-events) events, [D](#d-time) time, [E](#e-notes) notes, [F](#f-text-and-makers-extensions) text and private data, [G](#g-size-and-attacks) size and attacks, [H](#h-midi-20-clip-files) Clip Files
5. [After an event that cannot be read](#5-after-an-event-that-cannot-be-read)
6. [How a reader tells what it found](#6-how-a-reader-tells-what-it-found)
7. [Strict or tolerant](#7-strict-or-tolerant)
8. [Writing a repaired file back](#8-writing-a-repaired-file-back)
9. [Limits](#9-limits)
10. [What is not known](#10-what-is-not-known)

## 1. How to read this

**Words**

| Word | Meaning |
|---|---|
| Chunk | A block of the file: four letters, a length of four bytes, the content. `MThd` is the header, `MTrk` a track |
| Tick | The unit of time in a file, usually a fraction of a quarter note |
| Division | The last two bytes of the header, which say how long a tick is |
| Delta time | The ticks since the event before. Every event of a track begins with it |
| Variable-length number | A number of one to four bytes, used for delta times and lengths. Every byte except the last has the top bit set. The largest value is `0FFFFFFF` |
| Status byte | The byte, 80 to FF, that says what kind of event it is. The data bytes after it are 0 to 127 |
| Running status | A channel message may leave out its status byte if it is the same as in the channel message before |
| Meta event | An event for programs, not for instruments: tempo, texts and so on. It begins with `FF` |
| SysEx | A System Exclusive message: `F0`, any number of data bytes, `F7` |
| End of Track | The meta event `FF 2F 00`, which must close every track |

Bytes are hexadecimal.

**The levels.** The crate gives one of these to every finding, event, note and track:

| Level | Meaning |
|---|---|
| **Exact** | Read as written. Nothing is wrong |
| **Repaired** | A rule of the standard was broken, but only one reading makes sense |
| **Uncertain** | May be wrong: several readings were possible, or there is damage in the same track |
| **Lost** | Bytes that could not be read, or that are missing |

*Refused* means that `read` returns an error and no content.

**Damage.** Where an entry says *damage*, everything in the track becomes Uncertain, its times included, because a broken place is often noticed only some bytes later. The other tracks stay as they are; only the times in seconds become uncertain in all of them, if the damaged track is the first one or has a tempo.

**Habits.** Some breaches are damage in one file and the normal way of writing in the files of some program. These are the ten [`Habit`](../../src/habit.rs)s. If you know where a file comes from, name the habit, or the [`Program`](../../src/program.rs), in `ReadOptions::accept`. The finding is then Repaired and no damage. The content is read in the same way with and without it.

**Where the facts come from.** What a program does was read in its source code at one fixed commit; the links lead to the lines. The programs were not run. What users met comes from public issue lists and forums. *Second-hand* marks a page that we could not open and know only from the text in a search engine. *Not verified* marks what we only suppose. Quotations of the standard are from [a text copy of the Standard MIDI Files specification 1.0][spec]; the official document needs a login at midi.org.

## 2. The answer in short

**How many files are bad.** We found two counts, both for the Lakh collection of 178,561 files from the internet. One could not read [5,602 files][thesis] (3.1 %) with pretty_midi. The other [read 174,046][amt], so 4,515 (2.5 %) failed. The collection itself says that it [contains "a few thousand files which are likely corrupt"][lmd]. So a common reader fails on about 3 of 100 files from the internet. The counts do not give reasons. They include files that failed because of the reading program, and do not include files from which something was lost without a warning.

**The ten faults that matter most.** The order is our judgement from the reports that we found, not a count.

| | Fault | Why it matters |
|---|---|---|
| 1 | [The track length is wrong](#b4-the-track-length-is-wrong) | Several authors met it in real files; readers that trust the length lose tracks |
| 2 | [Running status after a meta event or SysEx](#c1-running-status-after-a-meta-event-or-sysex) | Forbidden, but common, and most players accept it; a strict reader loses the rest of the track |
| 3 | [End of Track missing](#b6-end-of-track-missing-or-incomplete), [file cut off](#a7-the-file-ends-too-early) | Some programs then refuse the whole file, although its notes are there |
| 4 | [Bytes or events after End of Track](#b7-something-after-end-of-track) | Several programs write them; some readers then fail at the next track |
| 5 | [Data bytes over 127](#c3-data-bytes-over-127) | One bad volume value makes some readers refuse the file |
| 6 | [Notes that never end, or end at the wrong note-off](#e-notes) | Several libraries drop such notes without a warning |
| 7 | [Meta events of wrong length](#c6-meta-events-of-wrong-length) or [with impossible values](#c7-impossible-key-and-time-signatures) | An impossible key signature makes readers refuse a file whose notes are perfect |
| 8 | [Delta times that are too large](#d1-delta-times-of-five-bytes-and-more) | A recording made in a well-known program had one; it turns seconds into thousands of years |
| 9 | [Header and content disagree](#b2-the-number-of-tracks-is-wrong) | Format 0 with several tracks: MuseScore shows only the first, others refuse the file |
| 10 | [Tempo in other tracks, tempo 0, division 0](#d-time) | All notes are there, but their times are wrong |

## 3. What existing readers do

Read from the source code at the commits linked in the catalogue.

| Reader | Wrong track length | End of Track missing | Running status after a meta event | Data byte over 127 | Unknown chunk | After a fault |
|---|---|---|---|---|---|---|
| FluidSynth | refuses if longer than the file | accepts | accepts | keeps it unchecked in notes | skips | refuses the file |
| WildMIDI | refuses if longer than the file | refuses, except in format 0 | accepts | not looked at | refuses | refuses the file |
| libsmf (Ardour) | cuts to the end of the file | accepts | accepts | cuts the track | not looked at | keeps what was read |
| midifile (C++) | ignores the length | reads on until it finds one | refuses | refuses | refuses | refuses the file |
| aplaymidi | reads to the stated end | refuses | accepts | cuts the top bit off without a warning | skips | refuses the file, names the byte |
| TiMidity++ | ignores the length | not looked at | accepts | cuts the top bit off without a warning | refuses | keeps what was read, if set so |
| MuseScore | ignores the length, logs it | refuses | accepts | takes the byte for a new event | refuses | refuses the file |
| JUCE | refuses if longer than the file | accepts | accepts | not looked at | skips | ends the track without a warning |
| mido (Python) | trusts it exactly | accepts | accepts | refuses, or sets 127 if asked | refuses | refuses the file |
| music21 (Python) | trusts it | not looked at | accepts | not looked at | refuses | tries again at the next byte |
| Sonivox (Android) | ignores the length | accepts | accepts | not looked at | skips | not looked at |
| Rosegarden | refuses if a track runs over it | not looked at | accepts | not looked at | skips | refuses the file |
| midly (Rust) | uses the rest of the file | accepts | loses the rest of the track | loses the rest of the track | skips | ends the track without a warning, unless `strict` |
| midi_file (Rust) | not looked at | refuses | not looked at | not looked at | not looked at | refuses the file |
| JZZ.midi.SMF (JavaScript) | uses the rest if it is 0 or negative | not looked at | accepts and reports | sets 0 and reports | keeps | continues and reports |

- **Tolerant readers usually do not tell what they dropped.** midly drops the rest of a damaged track [without a warning][midly-762-771] unless its feature `strict` is on; its documentation says that it is ["throwing away any unreadable data, or even entire tracks"][midly-lib-160-161]. JUCE [does the same][juce-230-259].
- **Strict readers usually give you nothing.** One bad byte, and thousands of good notes cannot be used.
- **One reader is tolerant and tells everything.** [JZZ.midi.SMF][jzz-141-151] (MIT licence) reads on and lists every fault [with byte, track and tick][jzz-217-230]. Its [collection of test files][jazztest] (MIT) covers running status after meta events and SysEx, illegal messages, missing and extra bytes, tempo in wrong tracks, and faulty Clip Files.

## 4. The catalogue

Each entry has up to four parts: what the fault looks like in the file, who writes it, what other programs do with it, and what this crate does. The names in `code` are those of the finding in the report.

### A. The file around the MIDI data

#### A1. Something before the header

- **In the file.** `MThd` is not at byte 0.
- **Who writes it.** RMID ([A2](#a2-rmid-the-midi-file-inside-a-riff-file)) and MacBinary ([A3](#a3-macbinary-and-packed-files)) are the known harmless cases. We found no report of a real file with anything else before the header.
- **Other programs.** [JZZ][jzz-160-170] searches for `MThd 00 00 00 06` and reports the extra bytes. [JUCE][juce-110-125] looks at the next eight words after `RIFF`. [portsmf][portsmf-87-119] has an option to skip to the header. Most others refuse the file.
- **This crate.** Searches for `MThd` with a length of 6 or more, followed by a chunk; the four letters alone are not enough, because they can be part of a text. The bytes before it are skipped: `BytesBeforeHeader`, Repaired. If there are whole tracks among them, they are probably an earlier file whose header is broken: Lost, and damage.

#### A2. RMID: the MIDI file inside a RIFF file

- **In the file.** `RIFF`, length, `RMID`, `data`, length, then a normal MIDI file. The lengths have the lowest byte first, and blocks are filled up to an even length.
- **Who writes it.** Files with the ending `.rmi`. Some also [contain a sound font][fluidsynth-i1356].
- **Other programs.** [aplaymidi][alsa-560-592] and [midly][midly-riff-1-52] go from block to block. [WildMIDI][wild-72-79] skips 20 bytes without looking, so it fails if another block comes before `data`. mido [does not read them][mido-i43].
- **This crate.** Not a fault: `Wrapped`, Exact. The other blocks are kept in `Smf::riff`. Faults of the RIFF file that leave the music intact are Repaired (`RiffSizeWrong`, `RiffDataMissing`, `RiffDataNotFirst`, `RiffSecondData`, `RiffPaddingWrong`, or an overrunning block that holds the MIDI file cleanly); if another block runs over the end of the file or into the MIDI file, Uncertain. A RIFF file without a MIDI file inside is refused.

#### A3. MacBinary and packed files

- **In the file.** MacBinary puts 128 bytes before the file, the first of them 0. Packed files begin with their own marks, for example `50 4B 03 04` (zip) or `1F 8B` (gzip).
- **Who writes it.** Old Macintosh transfers. A user met a [`.mid.xz.xz`][wildmidi-i249].
- **Other programs.** [TiMidity++][timidity-7433-7439] skips 128 bytes if the first byte is 0, and reads several kinds of archives.
- **This crate.** MacBinary is read as in A1: Repaired. Zip and gzip files are refused by name (`OtherFormat::Zip`, `OtherFormat::Gzip`). They are not unpacked, because a tiny file can unpack to gigabytes.

#### A4. Another format with a MIDI ending

- **In the file.** Known marks: `SMF2CLIP` at byte 0 (Clip File, [H](#h-midi-20-clip-files)); [`COM-ESEQ` at byte 7][pronom] (Yamaha E-SEQ, the old format of the Disklavier, ending `.FIL`); `FORM…XMID` (game music); text or a web page.
- **Who writes it.** Old Disklavier disks. Collections have such files too: a scan of a large one met ["File header is not MThd"][symusic-i104].
- **Other programs.** midifile takes a file that does not begin with `M` [for a text form of MIDI][midifile-218-233]; a file of 1,025 zeros once sent it [into an endless loop][midifile-i79].
- **This crate.** Reads Clip Files. The others are refused with their name, so that you can tell the user what he has: `OtherFormat` has `Riff`, `Xmid`, `Eseq`, `Zip`, `Gzip`, `WebPage` and `Text`. Anything else is refused as `NoHeader`.

#### A5. Text line ends changed

- **In the file.** Every `0A` became `0D 0A`, or the other way round, because the file was transferred as text. In a second form the top bit of every byte was cut off as well.
- **Who writes it.** Known for [binary files in general][ftpascii] from FTP in text mode. We found no report about a MIDI file: *not verified* how often it happens.
- **Other programs.** We found none that looks for it.
- **This crate.** Undoes the first form, if there are at least two `0D 0A` pairs, every `0A` is preceded by `0D`, and all chunk lengths fit after the removal: `LineEndsChanged`, Repaired. All byte positions in the report then count without the removed bytes. If the file can be read plainly as it is too, the change is only likely: Uncertain, and damage to all tracks. If the lengths do not fit after the removal either, the file is read as it is: `LineEndsSuspected`, Uncertain. The proof is needed because `0D 0A` is also normal music (velocity 13, the next event 10 ticks later). The other direction cannot be undone, because removed bytes leave no trace. Inside a RIFF file the crate does not look for changed line ends.

#### A6. Blocks of `00` or `FF` in the file

- **In the file.** A part of the file is overwritten by one value; the length of the file is right.
- **Who writes it.** *Not verified:* we suppose failed writes to a stick or a disk. We found no report about a MIDI file.
- **Other programs.** We found none that looks for it.
- **What makes it dangerous.** `00` bytes are valid MIDI: after a note-on, `00 00 00` means "no time, key 0, velocity 0" by running status, which is a note-off. A reader can go through a whole block without noticing, and be out of step after it.
- **This crate.** Two or more events in a row that consist only of zeros are damage: `Zeros`, Uncertain. The reader continues, and the note-offs for key 0 stay in the track. A single such event is Exact. A block of `FF` reads as a delta time that is too large ([D1](#d1-delta-times-of-five-bytes-and-more)).

#### A7. The file ends too early

- **In the file.** The last chunk states more bytes than there are; the last event may be cut in the middle; later tracks are missing.
- **Who writes it.** [Files from the internet that lacked only the last `00`][partly]. Reports of "unexpected EOF" in [MuseScore's forum][ms298054] (*second-hand*). Pianos can lose data when the USB stick is pulled out: Casio lists a stick ["removed or inserted during operation"][casioerr] and "Data on the USB flash drive is corrupted" as errors. Whether a cut MIDI file remains then is *not verified*.
- **Other programs.** libsmf [shortens the chunk with a warning][libsmf-79-82], midly [uses the rest][midly-451-460]. [WildMIDI][wild-174] and [libADLMIDI][adl-280] refuse the file. A JavaScript player [hung][pocket-synth-i4] on such files. [JUCE][juce-juce_midimessage-280-283] completes a cut note-on with zeros. Microsoft's advice for MIDI from the clipboard: ["Keep what you read when the data ends early … and tell the person it was cut short"][msclip].
- **This crate.** Keeps every whole event, and they stay certain: `FileCut`, Lost. If only the End of Track or a part of it is missing: Repaired. Tracks of which nothing is left are `FewerTracks`, Lost. Notes that still sound at the cut have no end ([E3](#e3-notes-never-ended)). Where the end of the file does not show whether it was cut or lost bytes in the middle, it is damage.

#### A8. Two files one after the other

- **In the file.** A second `MThd` after the last track.
- **Who writes it.** We found no report of a real file.
- **Other programs.** midly [ignores the second header][midly-689-694], so the tracks of both pieces play at once. JZZ [reports it][jzz-204].
- **This crate.** Reads the first file only: `SecondHeader`, Repaired. The finding has the byte position of the second header; give the bytes from there to `read` to get the second file.

#### A9. Bytes after the last chunk

- **In the file.** Bytes that are no chunk. Whole chunks with other names are [F3](#f3-makers-chunks-xf-styles).
- **Other programs.** JUCE [reports failure][juce-409], although it has read every track. Microsoft's advice is to [use the lengths inside the file and ignore the bytes after them][msclip]. JZZ [reports the number][jzz-213].
- **This crate.** Only zeros: `Padding`, Repaired. Other bytes: habit `LooseBytes`, Lost, or Repaired if you accept the habit. No track becomes uncertain by them.

### B. Header and chunks

#### B1. The header length is not 6

- **In the file.** `MThd 00 00 00 nn` with another value than 6. A longer header is allowed: "it is important to read and honour the length, even if it is longer than 6".
- **Who writes it.** Unknown. "Incorrect header length" is in a [list of repairable faults][wildmidi-i92] taken from a repair tool.
- **Other programs.** [FluidSynth][fs-352], [WildMIDI][wild-96], [libsmf][libsmf-137], [midifile][midifile-358], [MuseScore][muse-229-235] and [music21][m21-1780-1782] refuse everything except 6. [Rosegarden][rose-335-341], [mido][mido-108-113] and [TiMidity++][timidity-6994-7098] accept longer headers.
- **This crate.** Longer: `HeaderLonger`, Exact; the extra bytes are kept in `Smf::header_surplus`, but not written again. If the first `MTrk` comes directly after six bytes, the length is wrong: `HeaderLengthWrong`, Repaired. If bytes of the header are missing: Uncertain, the format is unknown, and the times in seconds are uncertain.

#### B2. The number of tracks is wrong

- **In the file.** The header states more or fewer tracks than there are.
- **Who writes it.** One reported file [states 8 and has 7][midifile-i31]; it is damaged in other ways too.
- **Other programs.** [FluidSynth][fs-395-400] refuses the file if a track is missing. [libsmf][libsmf-968] warns and goes on. [JZZ][jzz-207-210] reports and corrects the number.
- **This crate.** Reads all tracks that are there. More than stated: `MoreTracks`, Repaired. Fewer: `FewerTracks`, Uncertain, because tracks may be missing; Lost if the file was also cut off.

#### B3. Format and tracks do not fit

- **In the file.** Format 0, which must have a single track, with several; or a format above 2. Format 2 and format 1 with a single track are allowed.
- **Who writes it.** We found no program for the forbidden forms. A converter for game music [writes format 2][wildmidi-i301].
- **Other programs.** Format 0 with several tracks: [MuseScore][muse-274-278] reads only the first without a warning; [WildMIDI][wild-128], [midifile][midifile-387], [JUCE][juce-143] and [SDL_mixer][sdl-626] refuse; [JZZ][jzz-212] makes it format 1. Many refuse format 2; the author of midifile has ["never seen one in the wild"][midifile-375-381].
- **This crate.** Format 0 with several tracks: read as format 1, `FormatZeroManyTracks`, Repaired. Format 2: Exact; each track is a piece of its own. A format above 2: read as format 1, `FormatUnknown`, Uncertain; the file can be written only after you have set a format. No track at all: refused as `NoTrack`.

#### B4. The track length is wrong

- **In the file.** The four length bytes of an `MTrk` are too small, too large, or 0.
- **Who writes it.** `XMI2MID.exe`: [the tracks are "just a few bytes shorter"][mido-i480] than stated. midifile ignores the length because ["many MIDI files found in the wild do not correctly give the track size"][midifile-498-502]. A scan of a large collection met ["Invalid chunk length"][symusic-i104]. Editors cause it when they insert events and [do not correct the length][verifying].
- **Other programs.** [midifile][midifile-498-502], [MuseScore][muse-318-336], [TiMidity++][timidity-5076-5104] and Sonivox read until End of Track. [mido][mido-170-226] stops only when the position equals the stated end exactly, so it can run into the next track. [Rosegarden][rose-124-128] and [libADLMIDI][adl-280] refuse. The Ardour copy of libsmf reserves memory by the [stated length][libsmf-749]; by its code this may read past the end, *not tested*.
- **This crate.** Compares the stated end, the End of Track and the next chunk:

  | What it finds | Result |
  |---|---|
  | End of Track at the stated end | Exact |
  | The stated length is 0 or `FFFFFFFF` | the track ends at its End of Track; `TrackLengthMiscounted`, Repaired |
  | Another wrong length; a chunk or the end of the file follows directly after the End of Track | the track ends there; habit `TrackLengthWrong`, damage unless accepted |
  | End of Track before the stated end, other bytes between | [B7](#b7-something-after-end-of-track) |
  | A chunk or the end of the file at the stated end, but no End of Track | [B6](#b6-end-of-track-missing-or-incomplete) |

  If the lengths of all tracks (at least two) are wrong by the same number of bytes, an extra finding says so (`TrackLengthMiscounted`, Exact): probably the program that wrote the file counts wrongly, and you can accept the habit.

#### B5. Unknown chunks, or bytes between chunks

- **In the file.** Chunks with other names than `MThd` and `MTrk` are allowed: "Your programs should EXPECT alien chunks and treat them as if they weren't there." Loose bytes between two chunks are not allowed.
- **Who writes it.** Chunks of manufacturers: [F3](#f3-makers-chunks-xf-styles). Loose bytes: [Samplitude][ms314124] (*second-hand*).
- **Other programs.** Because of an unknown chunk [WildMIDI][wild-161], [midifile][midifile-452-496], [MuseScore][muse-304], [TiMidity++][timidity-5076-5104] and [music21][m21-1422-1423] refuse the file, although the standard forbids that. [Rosegarden][rose-209-241], [aplaymidi][alsa-552] and [FluidSynth][fs-557-578] skip them. [JUCE][juce-402] skips them, but counts them as tracks.
- **This crate.** An unknown chunk is kept in `Smf::chunks`, with its place: `UnknownChunk`, Exact. If the header states more tracks than there are and the content of such a chunk reads as a track, it is taken as one: `TrackNameWrong`, Uncertain, damage. Loose bytes: as in [A9](#a9-bytes-after-the-last-chunk).

#### B6. End of Track missing or incomplete

- **In the file.** The track ends without `FF 2F 00`, or with only `FF 2F`. The standard: "This event is not optional."
- **Who writes it.** [An unnamed score program][noload] left it out of all tracks; two of seven programs then refused the file. Liquidsoap, through [ocaml-mm][ocaml-mm-i22], leaves it out too. [Files from the internet][partly] lacked the last `00`.
- **Other programs.** [MuseScore][muse-349], [aplaymidi][alsa-448-450], [WildMIDI][wild-182-201] (except in format 0) and [midi_file][midifilers-232-233] refuse the file. [FluidSynth][fs-482], [libsmf][libsmf-603-609] and midly accept it. [libADLMIDI][adl-190-196] adds one.
- **This crate.** Missing, though the stated end is confirmed by the next chunk or the end of the file: habit `EndOfTrackMissing`, damage unless accepted, because the end of the track may be lost. Only the last `00` is missing: `EndOfTrackIncomplete`, Repaired. An End of Track with content: `EndOfTrackLonger`, Uncertain, damage.

#### B7. Something after End of Track

- **In the file.** (a) One byte, or some zeros; (b) a second End of Track; (c) real events.
- **Who writes it.** (a) Rosegarden's code knows [files with one padding byte][rose-392-397]: "obscure and non-standard, but such files do exist". (b) [Impro-Visor][ms292207] (*second-hand*). (c) opends, a converter for game music, could write [an End of Track first and the note-offs after it][opends-i40], and then a second End of Track. In [another file][midifile-i31] there were tempo events, probably the rest of an older, longer track.
- **Other programs.** [FluidSynth][fs-540-548], [aplaymidi][alsa-410-413] and MuseScore skip the rest up to the stated end without a warning. [WildMIDI][wild-182-201] allows one extra byte. midifile and [midi_file][midifilers-238-240] fail.
- **This crate.** (a) and (b): `PaddingAfterEndOfTrack`, Repaired. (c): if the events can be read up to a second End of Track at the stated end, they are kept separately in `Track::after_end`; habit `EventsAfterEndOfTrack`, damage unless accepted. `Smf::take_in_after_end` puts them into the track. If they cannot be read: `BytesAfterEndOfTrack`, Lost, damage.

### C. Events

#### C1. Running status after a meta event or SysEx

- **In the file.** For example `90 3C 40`, a text event, then `00 3E 40` without a new `90`. The standard: "Sysex events and meta events cancel any running status which was in effect."
- **Who writes it.** EZdrummer, after meta events ([issue of libsmf][libsmf-i8]). Files of [the Lakh collection][music21-i1574]. A [test file][running] that has a single note-on byte. After SysEx: [a file with GS drums][fluidsynth-i1351] and [another][drumstick-i23]; readers that had stored the SysEx byte as the running status went out of step in them.
- **How often.** Not counted. A forum member tried twelve programs with running status after a meta event: [eleven read it, one crashed][running].
- **Other programs.** Accepted by [FluidSynth][fs-976-977], [aplaymidi][alsa-322-334], [MuseScore][muse-559-571], [Rosegarden][rose-420], [JUCE][juce-juce_midimessage-202-294], [abcMIDI][abc-296-314], [midi-file][jsmidi-185-196] and others. midifile [refuses the file][midifile-2846-2861]. midly [cancels the status][midly-event-120-137] and so loses the rest of the track without a warning. mido and libsmf keep it over meta events, but take the SysEx byte itself as running status.
- **This crate.** Uses the status byte of the last channel message. Habit `StatusLeftOutAfterMeta` or `StatusLeftOutAfterSysEx`, damage unless accepted, because a lost byte can look the same. There is one finding for each track, with all places. The writer always writes the status byte.

#### C2. Data bytes with no status at all

- **In the file.** The first event of a track, after its delta time, begins with a byte below 80.
- **Who writes it.** Ten files of a public Bach collection fail in mido, six of them with ["running status without last_status"][mido-i476]; the reporter says that TiMidity++ plays all of them. Their bytes were not looked at. A track that is read from a wrong place looks the same.
- **Other programs.** [FluidSynth][fs-670-680], [Rosegarden][rose-420] and [aplaymidi][alsa-322-334] refuse the file. [music21][m21-920-930] assumes note-on, channel 1, and so invents notes.
- **This crate.** Stops reading the track there: `NoStatus`, the rest is Lost, damage.

#### C3. Data bytes over 127

- **In the file.** For example `B0 0B FF`: a controller with the value 255.
- **Who writes it.** [A file with expression 255][midifile-i87]; [program 255][symusic-i104] was met in a scan of a large collection.
- **Other programs.** [aplaymidi][alsa-358-369] and TiMidity++ keep the lower seven bits; then 255 becomes 127, but 128 becomes 0, and a note-on with velocity 128 becomes a note-off. mido [refuses, or sets 127][mido-126-131] if asked. [midifile][midifile-2876] refuses the file. [JZZ][jzz-571-585] sets 0 and reports it. [MuseScore][muse-585-634] takes a second data byte over 127 for the next event. midly [gives up the track][midly-event-298-299]. In Ardour the event counts as [the end of the track][ardour-398-401].
- **This crate.** Reads the event with its normal length and keeps its bytes as `What::Damaged`, without a value. Habit `DataByteAbove127`, damage unless accepted, because a missing byte looks the same. Accepting it does not give the event a value. In the list of notes such a note is there, with `None` for its key or velocity.

#### C4. System messages that do not belong in a file

- **In the file.** `F1` to `F6` or `F8` to `FE` where an event begins. A file may have them only inside an `F7` event.
- **Who writes it.** Programs that write a live stream as it came. mido [writes `FE` and `FF`][mido-i685] (Active Sensing and System Reset); `FF` then reads as the start of a meta event, and the file cannot be read back.
- **Other programs.** [FluidSynth][fs-1045], [WildMIDI][wild-internal_midi-2730], [aplaymidi][alsa-439], [midi-file][jsmidi-180] and [midly][midly-event-138-143] stop. [MuseScore][muse-505-512] skips single bytes. [midi_file][midifilers-message-434-470] reads each with the length it has on a cable, but [not `F4` and `F5`][midifilers-message-472-474], whose length nobody defined. The answer in the [MIDI Association's forum][reader]: at `F4` "the best you can do is to abort parsing".
- **This crate.** Reads `F1` and `F3` with one data byte, `F2` with two, `F6` and `F8` to `FE` with none, and keeps them as `What::Damaged`. Habit `SystemMessageAsEvent`, damage unless accepted. Running status continues after `F8` to `FE` and ends at the others. At `F4` and `F5` it stops: `Unreadable`, the rest of the track is Lost, damage.

#### C5. Real-time bytes in the middle of an event

- **In the file.** `90 3C F8 40`: a clock byte between key and velocity. Correct on a cable, wrong in a file.
- **Who writes it.** *Not verified:* we suppose recorders that store the stream as it comes. We found no report of a real file.
- **This crate.** Has no special rule: it reads the event with its normal length, as in [C3](#c3-data-bytes-over-127), so what follows is out of step. The track is Uncertain, and more findings may follow.

#### C6. Meta events of wrong length

- **In the file.** `FF 59 00` (a key signature without content), `FF 51 02 …`, `FF 00 00`.
- **Who writes it.** Users of [midly][midly-i32], [mido][mido-i358] and [midi-file][midi-file-i4] met such files.
- **Other programs.** FluidSynth refuses the whole file, for example for [a key signature][fs-945]. midi-file [throws][jsmidi-155]. midly [loses the rest of the track][midly-event-575-577]. WildMIDI [skips the event by its length][wild-internal_midi-2625-2643].
- **This crate.** Longer than defined: the known part is used, as the standard asks, and the rest is kept in `What::MetaLonger`, but not written again: `MetaLonger`, Exact. Shorter: the event has no effect and is kept as `What::Damaged`: `MetaTooShort`, Repaired; Uncertain for a tempo or a time signature, because the times or bars after it depend on it. Longer than the rest of the track: `EventOverEnd`, the rest is Lost, damage.

#### C7. Impossible key and time signatures

- **In the file.** A key signature allows −7 to 7 (flats are negative), and 0 or 1 for major or minor. Real files had ["128 flats and mode 0"][mido-i187] and ["18 flats and mode 1"][pretty-midi-i165]. A time signature can have a numerator of 0, or a denominator of 2 to the power of 255.
- **Other programs.** mido and pretty_midi refuse the file. TiMidity++ [warns and ignores it][timidity-4962-5037]. JUCE [uses the value unchecked][juce-juce_midimessage-873].
- **This crate.** The event has no effect, so the signature before it still applies; its bytes are kept as `What::Damaged`. `KeySignatureImpossible`: Repaired. `TimeSignatureImpossible` (numerator 0, or denominator above 65,536): Uncertain, because the bar numbers may be wrong.

#### C8. SMPTE offset with impossible values

- **In the file.** `FF 54 05`, the start time of a track in hours, minutes, seconds and frames, with a value that does not exist, for example an undefined frame rate.
- **Who writes it.** Only a file made for the report linked below.
- **Other programs.** mido [fails with an internal error][mido-i678].
- **This crate.** Kept as `What::Damaged` without effect; the notes do not depend on it: `SmpteOffsetImpossible`, Repaired.

#### C9. SysEx without end, or in parts

- **In the file.** (a) An `F0` event whose last byte is not `F7`; (b) a message in parts, `F0 …` and later `F7 …`, which is allowed; (c) a byte over 127 inside the message, for example because the length was left out when the message was copied from the cable; (d) a length that is larger than the rest of the track.
- **Who writes it.** (b) Yamaha and Casio devices of the time of the standard, which names them. (c) opends, a [converter for game music][opends-i40], left out the length.
- **Other programs.** mido [turns the parts into whole messages][mido-i682] and refuses valid `F7` events. [abcMIDI][abc-293-294] stops when the next part is missing. [Rosegarden][rose-551-555] drops a SysEx without `F7`. [JUCE][juce-juce_midimessage-202-294] ends it at the first byte over 127, whatever the length says.
- **This crate.** Uses the stated length. (a) `SysExOpen`, Repaired. (b) Exact; the parts stay separate events with their own times. A channel message between two parts: `SysExInterrupted`, Repaired. (c) Habit `StatusInSysEx`, damage unless accepted. (d) `EventOverEnd`, the rest of the track is Lost, damage.

#### C10. Two ports in one file

- **In the file.** `FF 21 01 pp` at the start of a track: the track belongs to port `pp`. Each port has 16 channels of its own.
- **Who writes it.** Files for several sound modules; [one uses six ports][foo_midi-i77].
- **Other programs.** [FluidSynth][fluidsynth-i1361] ignores the port.
- **This crate.** Not a fault: Exact. Notes are paired by port, channel and key, so that a note-off for one port does not end a note of another.

### D. Time

#### D1. Delta times of five bytes and more

- **In the file.** A number whose first four bytes all have the top bit set.
- **Who writes it.** A recording made in [Ardour][pretty-midi-i263]: the library read tick 144,115,188,075,998,575; TiMidity++ warned and played its seven seconds. That number is 2^57 + 142,703, so the lower part looks like a sensible time and the upper part like the overflow of a negative number (our calculation and reading). Two libraries wrote such numbers themselves: midifile [before October 2016][midifile-i27], and old versions of pretty_midi, [a time of 268,435,458][pretty-midi-i49], three more than the largest allowed.
- **Other programs.** Four bytes at most: [FluidSynth][fs-603], [aplaymidi][alsa-251-272], [TiMidity++][timidity-384-431]. midly [takes the first four][midly-primitive-385-414] and reads the fifth as an event. Five: [midifile][midifile-3005-3051], [libsmf][libsmf-209-246]. Any number: [mido][mido-153-160], [MuseScore][muse-428-441] (up to 16), Sonivox.
- **This crate.** Reads to the end of the number. If the bytes in front only add zeros (`80 80 80 80 05`), the value is clear: `NumberPadded`, Repaired. If the value is above `0FFFFFFF`, it counts as 0, so the event has the same tick as the one before: habit `DeltaTimeTooLarge`, damage unless accepted. The ticks after it stay uncertain even if you accept it.

#### D2. Giant delta times

- **In the file.** Delta times of four bytes, which are allowed, but hours or years long.
- **Who writes it.** Files with ["huge gaps in onsets"][symusic-i104]. The [Lakh reader][amt] left out 40 files longer than one hour, because "many of these sequences are corrupt".
- **Other programs.** pretty_midi refuses files over [10,000,000 ticks][pretty-26]. That limit hit [good files][pretty-midi-i112]: the piano collection MAPS has [32,767 ticks per beat][pretty-midi-i175]. The authors of symusic refuse to cut such values, because it ["can silently change the meaning of the file"][symusic-i104]. Programs that make a table with one entry per tick, or a loop over all ticks, run out of memory ([pretty_midi][pretty-101-107]) or time ([CVE-2017-11549][cve-2017-11549]).
- **This crate.** Exact, without a finding. `Music::silences(limit)` gives the silences that are longer than your limit in seconds.

#### D3. Division 0

- **In the file.** Header bytes 12 and 13, counted from 0, are `00 00`.
- **Who writes it.** Unknown. Reported from [a test][mido-i675].
- **Other programs.** mido [divides by zero later][mido-i675]. [FluidSynth][fs-380] does not check it at this place. [Rosegarden][rose-672] takes 96, [Sonivox][sonivox-1137-1140] 192. [libsmf][libsmf-194] and midi_file refuse the file.
- **This crate.** Gives the times in ticks, but none in seconds: `DivisionImpossible`, Uncertain; `Smf::division` is `Division::Unknown`. If you know the right division, set it there.

#### D4. SMPTE divisions, and 29.97

- **In the file.** The top bit of the division is set. A tick is then a part of a second and does not depend on the tempo: `E7 28` means 25 frames a second with 40 ticks each, so a tick is 1 millisecond. Allowed are 24, 25, 29 and 30 frames.
- **What 29 means.** The standard: "−29 corresponds to 30 drop frame". Drop frame leaves out *numbers* of frames, not time; the speed is 30000/1001 frames a second, about 29.97. A reader that calculates with 29 is 3.3 % too slow.
- **Who writes it.** Rare. The comment ["totally untested. Got a MIDI file that uses this?"][sdl-601-605] is in SDL_mixer and TiMidity++; music21 says ["very few midi files"][m21-1792].
- **Other programs.** [FluidSynth][fs-369-376], [WildMIDI][wild-139] and [libsmf][libsmf-194] refuse the file. [aplaymidi][alsa-492-524] and [MuseScore][muse-256-269] take 29.97. [midifile][midifile-407-419] calculates with 29. [music21][m21-1792-1800] checks the ticks per frame where it should check the frames. [mido][mido-i675] gives negative times. midly [crashed][midly-i34] on the byte `80`, where changing the sign overflows.
- **This crate.** 24, 25, 29 (as 30000/1001) and 30: Exact. Another number of frames, or 0 ticks per frame: as D3.

#### D5. Tempo 0

- **In the file.** `FF 51 03 00 00 00`. For a tempo event of wrong length see [C6](#c6-meta-events-of-wrong-length).
- **Who writes it.** Attacks and hand-made examples; we found no real file.
- **Other programs.** mido [puts every later event at the same time][mido-i690]. [FluidSynth][fs-889] refuses the file. [WildMIDI][wild-312-314] takes 120 beats per minute, [Rosegarden][rose-648] ignores the event. TiMidity++ divided by zero in [CVE-2017-11546][cve-2017-11546].
- **This crate.** The event has no effect, and the tempo before it still applies: `TempoZero`, Uncertain, because the times after it may be wrong.

#### D6. No tempo

- **In the file.** No `FF 51` anywhere. This is allowed; the standard then sets 120 beats per minute and 4/4.
- **Other programs.** Cakewalk [takes 100][noload], so the author of a file may have heard it slower.
- **This crate.** `NoTempo`, Exact; 120 applies. The finding is there so that you know that the tempo is not from the file.

#### D7. Tempo in other tracks than the first

- **In the file.** Format 1, with `FF 51` in the second track or later. The standard: "The tempo map must be stored as the first track."
- **Who writes it.** Users of pretty_midi met it ([#25][pretty-midi-i25]), and it has [a warning for it][pretty-118-126].
- **Other programs.** pretty_midi [reads the tempo only from the first track][pretty-169-185]: the notes stay, their times in seconds are wrong.
- **This crate.** Uses the tempos and time signatures of all tracks: `TempoOutsideFirstTrack`, Repaired. Two different ones at the same tick: `TempoTwice`, Uncertain; the last one, by track and then by place in the track, applies. In format 2 each track has its own tempos.

#### D8. Notes in the first track of format 1

- **In the file.** The first track of format 1 is meant for tempos and time signatures, but has notes too.
- **Who writes it.** [One file][noload] and [another][midifile-i31]. Most programs play them.
- **This crate.** Reads them as in any track: `NotesInFirstTrack`, Exact.

### E. Notes

A file has no notes, only their starts and ends; the crate pairs these in `Music::notes`. The faults of this section do not change the level of the file. They are in `Notes::findings`, and their levels are for the single note.

#### E1. Note-on with velocity 0

- **In the file.** `90 3C 00` is a note-off ([by the MIDI standard][somascape]). It has no release velocity.
- **Who writes it.** Most programs that use running status. The [score program of B6][noload] also used it by mistake for real notes, with a note-off after each.
- **Other programs.** [Ardour][ardour-388-392] sets a release velocity of 64.
- **This crate.** Ends the note; its release velocity is `None`. If there is no note to end and a real note-off for the same key follows, it is reported as `PerhapsNote`, Uncertain. It stays an unmatched end (E5), not a note.

#### E2. Zero length

- **In the file.** Note-on and note-off at the same tick.
- **Who writes it.** Rosegarden's code: ["some MIDI files floating around in the real world"][rose-1634-1642] do it on drum tracks.
- **Other programs.** Rosegarden makes the length 1. [libADLMIDI][adl-113-117] makes sure that the note-off is not moved before its note-on, because the note would then sound forever. JUCE [moves note-offs in front][juce-417-447].
- **This crate.** Length 0, Exact. Events of one tick stay in the order of the file.

#### E3. Notes never ended

- **In the file.** A note-on without a note-off for its key before the track ends.
- **Who writes it.** An app that turns plant signals into music wrote [one in three recordings][corrupt1102] so: 185 note-ons at one time, no note-off. The makers of a data set ["found multiple files that had never-ending notes"][midicaps]. Every file that was cut off ([A7](#a7-the-file-ends-too-early)) can have them.
- **Other programs.** Dropped without a warning: [pretty_midi][pretty-365-412], [Tone.js Midi][tone-82-116], [music21][m21-translate-1943-1957]. Length 1 tick: [MuseScore][muse-810-813]. Length 0: [portsmf][portsmf-allegrosmfrd-204-222]. Until the end of the track: [Rosegarden][rose-1654-1660].
- **This crate.** Gives the note with `end: None`: `NoEnd`, Uncertain. Its start, key and velocity are known. You decide how long it sounds; `Music::track_ends` has the last tick of each track. A channel mode message (controllers 120 and 123 to 127) ends the open notes of its channel: `EndedByMode`, Repaired.

#### E4. Overlapping notes on one key

- **In the file.** On, on, off, off for the same key and channel. Which end belongs to which start is not in the file.
- **Who writes it.** [A report with four such events][wildmidi-i259]. It also happens when several voices or hands share one channel.
- **Other programs.** First start with first end: [midifile][midifile-midieventlist-306-373], [MuseScore][muse-792-809], and [Microsoft's advice][msclip] for the clipboard. Last start with first end: [WildMIDI][wildmidi-i259] (reported there as a fault, open). One end for all: [pretty_midi][pretty-365-412], [portsmf][portsmf-allegrosmfrd-225-243].
- **This crate.** First start with first end; both notes are reported as `Overlap`, Uncertain. If there are fewer ends than starts, the remaining notes have no end (E3).

#### E5. An end without a start

- **In the file.** A note-off for a key that does not sound.
- **Other programs.** [MuseScore][muse-785-789] drops it.
- **This crate.** Changes no note, and keeps the event in `Notes::unmatched_ends`: `NoStart`, Repaired. Many of them can mean that note-ons before them were lost.

#### E6. Note-off on another channel or in another track

- **In the file.** On in channel 1, off in channel 2; or on in track 2, off in track 3. We found no real file of this kind.
- **Other programs.** [Tone.js Midi][tone-98-104] pairs by key only, so it pairs across channels.
- **This crate.** Pairs by port, channel and key, first within the track. In format 1 a note that is still open then takes an unmatched end from another track, if it comes after the start: `EndInOtherTrack`, Uncertain. It never pairs across channels; that gives E3 and E5.

#### E7. Events at the same tick in different tracks

- **In the file.** For example a pedal in one track and a note-off in another, at the same tick. The file does not say which comes first.
- **Other programs.** [FluidSynth][fluidsynth-i1866] sent events of nearby ticks track by track, and the pedal came too late.
- **This crate.** Orders by tick, then by track, then by place in the track: Exact.

### F. Text and makers' extensions

#### F1. Text in unknown encoding

- **In the file.** The standard wants ASCII, and allows other bytes only between programs on the same computer. Real files have Shift-JIS, Latin-1 and others.
- **Who writes it.** [Japanese files with Shift-JIS track names][lmms-i6056]. A later recommendation [defines marks for other character sets][rp026] in lyrics; according to a [forum member][kardisc] it allows Latin-1 and Shift-JIS, and "nobody seems to care about it". MuseScore wrote track names [that end with a zero byte][ms310158] (*second-hand*). A byte order mark in a MIDI file: we found no report, *not verified*.
- **Other programs.** mido assumes [Latin-1][mido-292-296], music21 UTF-8, and [loses lyrics][m21-translate-1960-1985] that are not. [MuseScore][muse-importmidi_inner-246-261] lets the user choose. Guessing can fail: [one bad byte][songmachine-lib-i3] made a tool give up the right guess for a whole file.
- **This crate.** Always keeps the bytes. `Music::texts` gives the characters, and `Text::known` says how the encoding was found: plain ASCII, stated in the file, valid UTF-8, or guessed from all unclear texts of the file together. It knows UTF-8, UTF-16, Shift-JIS and the Windows code pages 1250 to 1253. A zero byte at the end is not part of the text. The encoding of a text never changes the level of the file.

#### F2. Karaoke files (`.kar`)

- **In the file.** Normal MIDI files with the words in text events (`FF 01`) instead of lyric events (`FF 05`). They [start with `@KMIDI KARAOKE FILE`][kardisc], and use `/` for a new line and `\` for a new screen. "Sometimes there are even different karaoke formats in the same file."
- **This crate.** Not a fault: Exact. `Music::lyrics` gives these words too. If a file has both kinds of events, it gives only those of `FF 05`, because every syllable would appear twice.

#### F3. Makers' chunks: XF, styles

- **In the file.** Yamaha's XF adds [the chunks `XFIH` and `XFKM`][mido-i599] for song data and words. Yamaha style files begin as a normal format 0 file, followed by chunks such as [`CASM` and `OTS`][psr] (*second-hand*).
- **Who writes it.** Yamaha's song shop and keyboards.
- **Other programs.** Readers that refuse unknown chunks ([B5](#b5-unknown-chunks-or-bytes-between-chunks)) can fail on them, or report failure after the last track ([A9](#a9-bytes-after-the-last-chunk)).
- **This crate.** Exact; the chunks are kept as bytes in `Smf::chunks`.

#### F4. GS, XG and what the pianos write

- **In the file.** SysEx messages of Roland (GS) and Yamaha (XG) that change the meaning of channels, for example a second drum channel. All are valid.
- **Pianos.** Casio saves [format 0][casiousb] and reads [formats 0 and 1 up to about 320 KB][casioerr]. Roland's FP-40 plays [formats 0 and 1][rolandfp40]. Kawai's CA501 saves standard files that [it cannot load back into its own memory][kawai]. A Disklavier recorded the position of the pedal rod [as pedal events on channel 3][eseqmm], in addition to the on/off pedal on channel 1, and often late (a user's observation, 1997).
- **How good these files are.** We found no report of a faulty MIDI file written by a digital piano. That does not prove that there are none.
- **This crate.** Exact; SysEx is kept as it is, and pedal events of different channels stay separate.

#### F5. Very many copyright and text events

- **In the file.** One file had [about 21,890 invalid copyright events][broken] after several edits; one program refused it as "Track too long".
- **This crate.** Reads them all. Faults of the same kind in one track are a single finding with all their places. Events at a forbidden place are `MetaMisplaced`, Repaired.

### G. Size and attacks

#### G1. Lengths that lie

- **In the file.** The length of a chunk, text or SysEx is far larger than the file, up to `FF FF FF FF`.
- **Who writes it.** Attacks: Windows [CVE-2003-0346][cve-2003-0346] (text length, number of tracks), Winamp [CVE-2003-0765][cve-2003-0765] (track size) and [CVE-2010-4370][cve-2010-4370], a player for the MT-32 [CVE-2026-121941][cve-2026-121941] (SysEx over 32,768 bytes). The [WildMIDI advisory][ghsa]: a number without end read past the buffer.
- **Other programs.** midifile [reserves memory by the stated length][midifile-506] before it checks it.
- **This crate.** Compares every length with the bytes that are left before using it, and never reserves memory by a number from the file. For limits see [section 9](#9-limits).

#### G2. Values used as an index

- **In the file.** `9F 7F 40`: channel 16, key 127, both allowed.
- **Who writes it.** Any file can have it. libADLMIDI wrote [one place past its table][cve-2026-111161] because of it. MuseScore had [a stack buffer overflow][cve-2023-26923] on faulty files.
- **This crate.** Has types that can only hold 0 to 15 and 0 to 127 (`Channel`, `U7`), so an impossible value cannot reach your code.

#### G3. Very many notes ("black MIDI")

- **In the file.** Valid files with [millions of notes][blackmidi].
- **Other programs.** WildMIDI [refused one][wildmidi-i249] for its size (limit [512 MiB][wild-file_io-28]). LMMS [died on some files][lmms-i6160], and [used up all memory][lmms-i4702] on others.
- **This crate.** Time and memory grow only with the size of the file; the smallest event takes two bytes. See [section 9](#9-limits).

#### G4. Nesting

- **In the file.** MIDI chunks cannot be nested ("it contains no nested chunks"). RMID is one level.
- **This crate.** Reads this one level and never calls itself, so deep nesting cannot exhaust the stack.

### H. MIDI 2.0 Clip Files

A Clip File (`.midi2`) begins with `SMF2CLIP`. After that it has only packets of 4, 8, 12 or 16 bytes; the first four bits of a packet give its size ([specification][clipspec]). Ticks are counted by *clockstamps*, packets that say how many ticks to wait. The settings come before the packet *Start of Clip*, the music after it, and *End of Clip* is the last packet. There are few such files yet, so few faults are known from practice. This list is from the rules of the specification, from [the checks of JZZ][jzz-1450-1532] and from its [test files][jazztest].

*Damage* makes the whole clip Uncertain. Because every packet has a known size, the crate always reads to the end. The names of the findings are those of [`ClipFault`](../../src/report.rs).

| | Fault | This crate |
|---|---|---|
| H1 | No `SMF2CLIP`, or bytes before it | Without it the file is refused. Bytes before it are skipped: `BytesBeforeHeader`, Repaired; Lost and damage if there are whole tracks among them |
| H2 | Ticks per quarter note missing, 0, or stated twice | Missing: `TicksMissing`, damage; 0: the same finding, Uncertain. In both cases there are times in ticks, but none in seconds (JZZ takes 96). Twice: `TicksTwice`, damage; the first counts |
| H3 | Start of Clip missing, or there twice | `StartOfClip`, damage. If it is missing, profiles at the beginning stay separate and all other settings move into `Clip::after`; a second one is skipped |
| H4 | End of Clip missing | `EndOfClipMissing`, damage, because a file that was cut off looks the same. All whole packets are kept. Microsoft: ["Treat the end of the data as End of Clip"][msclip] |
| H5 | Data after End of Clip. Forbidden ("shall not have any data following") | `AfterEndOfClip`, Repaired; the messages are kept in `Clip::after_end` |
| H6 | A message without a clockstamp before it | It has the time of the message before. This is allowed, so Exact, though JZZ reports it. Only settings (other than profiles, which must not have one), Start of Clip and End of Clip need a clockstamp of their own: `ClockstampMissing`, Repaired |
| H7 | A SysEx or a text in several packets, of which one is missing | The packets that are there are kept: `PartsBroken`, Uncertain for this message only |
| H8 | Packets of a reserved kind | Kept as bytes, Exact |
| H9 | Tempo only for one group (a set of 16 channels) | [Set Tempo counts per group][clipforum], according to the chair of the working group. Groups without a tempo are reported: `GroupWithoutTempo`, Exact |
| H10 | More than one tempo or time signature of a group before Start of Clip. Forbidden ("shall not") | `TempoTwice`, damage; the last one counts |
| H11 | More than 1,048,575 ticks without an event, which is more than a clockstamp can hold. [Developers were not sure][clipforum] how to write it | Several clockstamps in a row are added up, Exact |
| H12 | Reserved bits that are not 0. For example a SysEx packet with 8-bit data that counts its bytes without the stream id (`501D` before 13 bytes; by M2-104 §7.8 the count is 14), so that the last byte is outside of the count. Seen in `test-data.midi2` of the collection test-midi-files | `ReservedBits`, Repaired; the bits are kept |

## 5. After an event that cannot be read

The events of a track have no marks between them. If the length of one event is unknown, so is the place of the next, and a reader that is out of step finds events that may look like music. The MIDI Association's forum therefore advises [to stop at the first unknown event][reader]. music21 [tries again at the next byte][m21-1460-1470] and takes what comes, without saying so.

**This crate stops.** The rest of the track is one stretch of lost bytes in the report, and the other tracks are read as usual. Most faults of section 4 do not lead here, because the length of the event is known. These do: a missing status byte ([C2](#c2-data-bytes-with-no-status-at-all)), `F4` and `F5` ([C4](#c4-system-messages-that-do-not-belong-in-a-file)), and a length that is larger than the rest of the track ([C6](#c6-meta-events-of-wrong-length), [C9](#c9-sysex-without-end-or-in-parts)).

Methods to continue after such a place were considered and not built: the [rationale](../rationale.md#the-way-back-in) compares them.

## 6. How a reader tells what it found

Each level leads to a different action:

| Level | What your program can do |
|---|---|
| Exact | Use it. There can still be a finding that is worth knowing, for example "the file states no tempo" |
| Repaired | Use it. No need to tell the user |
| Uncertain | Use it, and tell the user what may be wrong. Do not base a judgement on it, for example on the length of a note without an end |
| Lost | Tell the user before you use the rest: a part of the music is missing |
| *Refused* | Show the reason. There is no content |

Each finding, event, note and track has its own level; `Report::worst` gives the worst one of all findings. So a program can use the certain right hand of a file whose left hand is damaged.

**What a finding contains**

| Field of `Finding` | Meaning |
|---|---|
| `kind` | what was found, as a value that your program can match |
| `level` | see above |
| `track` | the track; `None` if it is about the whole file |
| `places` | every place where it was found: the bytes, and the tick if it has one |
| `done` | what the reader did |
| `also` | what else it could have done; `None` if there was no choice |
| `damage` | whether it makes the rest of its track uncertain |
| `expected` | whether you had accepted it as a habit |

**Nothing is lost without a word.** `Report::account` lists what every byte of the file was read as: header, track, chunk, skipped or lost. The tests check for each file that the list covers the file without a gap.

## 7. Strict or tolerant

| Way | For | Against |
|---|---|---|
| Strict only (midifile, mido without options) | Simple. The author of a faulty program notices the fault | The owner of the file cannot change that program. 2.5 to 3.1 % of the Lakh files could not be read by the two programs of [section 2](#2-the-answer-in-short) |
| Tolerant without a warning (midly by default, JUCE) | Nearly every file "works" | Notes are missing and nobody knows. Whatever is done with them is then wrong without a sign |
| Two readers or a switch (`strict` of midly) | Each user gets what he wants | Two ways to be tested; the same file gives different notes. As a build option it cannot even be chosen for each file |
| **Tolerant with a full report** | One way of reading, one result. The caller decides afterwards | The report must be complete. `Report::account` makes that testable |

**This crate does the last.** To be strict, ask the report: `report.accepts(Level::Repaired)` is `false` if anything is uncertain or lost; `Level::Exact` refuses repaired files too. Only the habits are chosen before reading.

Tolerant does not mean that values are invented. The crate sets no tempo of 120 for a tempo of 0, no 96 for a division of 0, no length for a note without an end, and no note-on for a missing status byte. Only where the standard itself gives a value (120 if the file has no tempo at all) is it used, and the report says so.

## 8. Writing a repaired file back

- **Keep the original.** It is the only evidence, and a better reader may later save more of it. Write a new file beside it.
- **What the crate writes.** `Smf::write` returns the bytes of a new file; it does not touch the disk. It writes correct lengths and the correct number of tracks, one End of Track for each track, and the status byte of every event, because readers disagree about running status. Unknown chunks and unknown meta events are written byte for byte. Everything that differs from the content that you gave is in the list `Written::changes`.
- **What it refuses.** Content that is uncertain or damaged, and notes without an end, because somebody must decide about them first:

| What was found | What you can call before writing |
|---|---|
| Uncertain events | `Smf::settle`: you confirm that they are right |
| Damaged events | `Smf::leave_out_damaged` removes them; `Smf::replace` puts another event in their place |
| Notes without an end | `Smf::end_note` and `Smf::end_notes` for single ones, `Smf::end_open_notes` for all by one rule |
| Events after End of Track | `Smf::take_in_after_end` or `Smf::leave_out_after_end` |
| Events that a `.mid` cannot have | `Smf::leave_out_unwritable` |

- **If something was lost,** the new file is only "what could be saved". Tell the user, and choose a name that says so.
- **Write safely.** Write to a new name first and rename at the end, so that a power cut leaves the old file whole. mido wrote files [that it could not read][mido-i685], pretty_midi [too][pretty-midi-i49]; to be sure, read the new bytes and compare them with `Smf::same_content`.

## 9. Limits

**What real music needs.** The largest ordinary file named in a [forum question about large files][largest] has 1,513,074 bytes and plays for about 2.5 hours; a movement by Mahler has about 650 KB. A Casio piano stops at [about 320 KB][casioerr]. "Black MIDI" has [millions of notes][blackmidi]; with six to eight bytes for a note, a million notes are 6 to 8 MB (our calculation: start and end, each with a delta time, with and without running status).

**What other programs allow.** Size of the file: JUCE [200 MB][juce-365-369], WildMIDI [512 MiB][wild-file_io-28], FluidSynth [2 GiB][fs-128]. Tracks: aplaymidi [1,000][alsa-474], Sonivox [128][sonivox-eas_smfdata-36]. One message: mido [1,000,000 bytes][mido-38]. Length: pretty_midi [10,000,000 ticks][pretty-26]. Microsoft's advice for MIDI from the clipboard is to [limit the size first, check every length against the bytes that are there, limit counts, use 64-bit times, and skip what you do not know][msclip].

**This crate**

| What | Limit |
|---|---|
| Size of the file | You state it: `ReadOptions::largest`, below 4 GiB. There is no default |
| Memory | At most 72 times the size of the file and 4 KB (76 KB more for a Clip File). `ReadOptions::most_memory` sets a lower limit |
| Events, tracks, length of a text or SysEx | No limit of their own; the size of the file limits them |
| Ticks | 64 bits, which the ticks of a file below 4 GiB cannot overflow |
| Length of a piece | None. `Music::duration` gives it |
| Findings | Every place is kept, one finding for each kind and track |
| Nesting | One level (RMID) |

## 10. What is not known

- **How often each fault occurs.** We found no published count by kind. A set of [more than 25,000 bad files][badmidi] exists, described as a random sample "of all bad MIDI types found in the wild". We did not download it, because the rights to the single files are unclear. A count over it would replace our order in [section 2](#2-the-answer-in-short) by numbers.
- **What a digital piano leaves when the stick is pulled out or the power fails.** We found no source.
- **Which damage no reader can notice.** A changed byte can give another valid file. [How reliable the report is](../unseen-damage.md) gives the numbers for files that we damaged on purpose, at every byte in turn; they do not show how real files are damaged.
- **Pages that we could not open.** The MuseScore forum, Yamaha's XF specification, and the usual description of style files. What is cited from them is marked *second-hand* or taken from another page that describes it.
- **The programs were read, not run.** Try a program before you depend on a statement about it.

<!-- Link targets -->

[abc-293-294]: https://github.com/sshlien/abcmidi/blob/6ca89323dcd2ec4f8ac9c1cbd1aeca7e066ea234/midifile.c#L293-L294
[abc-296-314]: https://github.com/sshlien/abcmidi/blob/6ca89323dcd2ec4f8ac9c1cbd1aeca7e066ea234/midifile.c#L296-L314
[adl-113-117]: https://github.com/Wohlstand/libADLMIDI/blob/4c67b2cf4ca9752d4fd3c4a7b451b02b1c43192f/src/midiseq/impl/read_smf_impl.hpp#L113-L117
[adl-190-196]: https://github.com/Wohlstand/libADLMIDI/blob/4c67b2cf4ca9752d4fd3c4a7b451b02b1c43192f/src/midiseq/impl/read_smf_impl.hpp#L190-L196
[adl-280]: https://github.com/Wohlstand/libADLMIDI/blob/4c67b2cf4ca9752d4fd3c4a7b451b02b1c43192f/src/midiseq/impl/read_smf_impl.hpp#L280
[alsa-251-272]: https://github.com/alsa-project/alsa-utils/blob/0abff54c5c60838da440f0efd9ed31783fe564db/seq/aplaymidi/aplaymidi.c#L251-L272
[alsa-322-334]: https://github.com/alsa-project/alsa-utils/blob/0abff54c5c60838da440f0efd9ed31783fe564db/seq/aplaymidi/aplaymidi.c#L322-L334
[alsa-358-369]: https://github.com/alsa-project/alsa-utils/blob/0abff54c5c60838da440f0efd9ed31783fe564db/seq/aplaymidi/aplaymidi.c#L358-L369
[alsa-410-413]: https://github.com/alsa-project/alsa-utils/blob/0abff54c5c60838da440f0efd9ed31783fe564db/seq/aplaymidi/aplaymidi.c#L410-L413
[alsa-439]: https://github.com/alsa-project/alsa-utils/blob/0abff54c5c60838da440f0efd9ed31783fe564db/seq/aplaymidi/aplaymidi.c#L439
[alsa-448-450]: https://github.com/alsa-project/alsa-utils/blob/0abff54c5c60838da440f0efd9ed31783fe564db/seq/aplaymidi/aplaymidi.c#L448-L450
[alsa-474]: https://github.com/alsa-project/alsa-utils/blob/0abff54c5c60838da440f0efd9ed31783fe564db/seq/aplaymidi/aplaymidi.c#L474
[alsa-492-524]: https://github.com/alsa-project/alsa-utils/blob/0abff54c5c60838da440f0efd9ed31783fe564db/seq/aplaymidi/aplaymidi.c#L492-L524
[alsa-552]: https://github.com/alsa-project/alsa-utils/blob/0abff54c5c60838da440f0efd9ed31783fe564db/seq/aplaymidi/aplaymidi.c#L552
[alsa-560-592]: https://github.com/alsa-project/alsa-utils/blob/0abff54c5c60838da440f0efd9ed31783fe564db/seq/aplaymidi/aplaymidi.c#L560-L592
[amt]: https://arxiv.org/pdf/2306.08620
[ardour-388-392]: https://github.com/Ardour/ardour/blob/060b6c53ff2607c1940042a85ad65bcbd22e5c3f/libs/evoral/SMF.cc#L388-L392
[ardour-398-401]: https://github.com/Ardour/ardour/blob/060b6c53ff2607c1940042a85ad65bcbd22e5c3f/libs/evoral/SMF.cc#L398-L401
[badmidi]: https://huggingface.co/datasets/projectlosangeles/badmidi
[blackmidi]: https://en.wikipedia.org/wiki/Black_MIDI
[broken]: https://midi.org/community/midi-specifications/these-broken-files-are-getting-to-me-please-help
[casioerr]: https://support.casio.com/global/en/emi/manual/ap-750_en/chap19-sec002.html
[casiousb]: https://support.casio.com/global/en/emi/manual/ap-750_en/chap14-sec002.html
[clipforum]: https://midi.org/community/midi-specifications/midi2-clip-file-specification-questions
[clipspec]: https://amei-music.github.io/midi2.0-docs/amei-pdf/M2-116-U_v1-0_MIDI_Clip_File_Specification.pdf
[corrupt1102]: https://midi.org/community/midi-software/corrupt-midi-file-1102
[cve-2003-0346]: https://nvd.nist.gov/vuln/detail/CVE-2003-0346
[cve-2003-0765]: https://nvd.nist.gov/vuln/detail/CVE-2003-0765
[cve-2010-4370]: https://nvd.nist.gov/vuln/detail/CVE-2010-4370
[cve-2017-11546]: https://nvd.nist.gov/vuln/detail/CVE-2017-11546
[cve-2017-11549]: https://nvd.nist.gov/vuln/detail/CVE-2017-11549
[cve-2023-26923]: https://nvd.nist.gov/vuln/detail/CVE-2023-26923
[cve-2026-111161]: https://nvd.nist.gov/vuln/detail/CVE-2026-111161
[cve-2026-121941]: https://nvd.nist.gov/vuln/detail/CVE-2026-121941
[drumstick-i23]: https://github.com/pedrolcl/drumstick/issues/23
[eseqmm]: https://www.mmdigest.com/Archives/Digests/199703/1997.03.14.10.html
[fluidsynth-i1351]: https://github.com/FluidSynth/fluidsynth/issues/1351
[fluidsynth-i1356]: https://github.com/FluidSynth/fluidsynth/issues/1356
[fluidsynth-i1361]: https://github.com/FluidSynth/fluidsynth/issues/1361
[fluidsynth-i1866]: https://github.com/FluidSynth/fluidsynth/issues/1866
[foo_midi-i77]: https://github.com/stuerp/foo_midi/issues/77
[fs-1045]: https://github.com/FluidSynth/fluidsynth/blob/e007fbf1b7d6db09c827a1cc1fb9039d3a2783a7/src/midi/fluid_midi.c#L1045
[fs-128]: https://github.com/FluidSynth/fluidsynth/blob/e007fbf1b7d6db09c827a1cc1fb9039d3a2783a7/src/midi/fluid_midi.c#L128
[fs-352]: https://github.com/FluidSynth/fluidsynth/blob/e007fbf1b7d6db09c827a1cc1fb9039d3a2783a7/src/midi/fluid_midi.c#L352
[fs-369-376]: https://github.com/FluidSynth/fluidsynth/blob/e007fbf1b7d6db09c827a1cc1fb9039d3a2783a7/src/midi/fluid_midi.c#L369-L376
[fs-380]: https://github.com/FluidSynth/fluidsynth/blob/e007fbf1b7d6db09c827a1cc1fb9039d3a2783a7/src/midi/fluid_midi.c#L380
[fs-395-400]: https://github.com/FluidSynth/fluidsynth/blob/e007fbf1b7d6db09c827a1cc1fb9039d3a2783a7/src/midi/fluid_midi.c#L395-L400
[fs-482]: https://github.com/FluidSynth/fluidsynth/blob/e007fbf1b7d6db09c827a1cc1fb9039d3a2783a7/src/midi/fluid_midi.c#L482
[fs-540-548]: https://github.com/FluidSynth/fluidsynth/blob/e007fbf1b7d6db09c827a1cc1fb9039d3a2783a7/src/midi/fluid_midi.c#L540-L548
[fs-557-578]: https://github.com/FluidSynth/fluidsynth/blob/e007fbf1b7d6db09c827a1cc1fb9039d3a2783a7/src/midi/fluid_midi.c#L557-L578
[fs-603]: https://github.com/FluidSynth/fluidsynth/blob/e007fbf1b7d6db09c827a1cc1fb9039d3a2783a7/src/midi/fluid_midi.c#L603
[fs-670-680]: https://github.com/FluidSynth/fluidsynth/blob/e007fbf1b7d6db09c827a1cc1fb9039d3a2783a7/src/midi/fluid_midi.c#L670-L680
[fs-889]: https://github.com/FluidSynth/fluidsynth/blob/e007fbf1b7d6db09c827a1cc1fb9039d3a2783a7/src/midi/fluid_midi.c#L889
[fs-945]: https://github.com/FluidSynth/fluidsynth/blob/e007fbf1b7d6db09c827a1cc1fb9039d3a2783a7/src/midi/fluid_midi.c#L945
[fs-976-977]: https://github.com/FluidSynth/fluidsynth/blob/e007fbf1b7d6db09c827a1cc1fb9039d3a2783a7/src/midi/fluid_midi.c#L976-L977
[ftpascii]: https://www.files.com/docs/clients-and-protocols/ftp-and-ftps/ascii-vs-binary-transfers
[ghsa]: https://github.com/Mindwerks/wildmidi/security/advisories/GHSA-wf5x-qm25-rf67
[jazztest]: https://github.com/jazz-soft/test-midi-files
[jsmidi-155]: https://github.com/carter-thaxton/midi-file/blob/f97a02956bdf09b2b72b9f900a82393973681f02/lib/midi-parser.js#L155
[jsmidi-180]: https://github.com/carter-thaxton/midi-file/blob/f97a02956bdf09b2b72b9f900a82393973681f02/lib/midi-parser.js#L180
[jsmidi-185-196]: https://github.com/carter-thaxton/midi-file/blob/f97a02956bdf09b2b72b9f900a82393973681f02/lib/midi-parser.js#L185-L196
[juce-110-125]: https://github.com/juce-framework/JUCE/blob/2c30378c68f3a28774cb91b27bd2321992767d96/modules/juce_audio_basics/midi/juce_MidiFile.cpp#L110-L125
[juce-143]: https://github.com/juce-framework/JUCE/blob/2c30378c68f3a28774cb91b27bd2321992767d96/modules/juce_audio_basics/midi/juce_MidiFile.cpp#L143
[juce-230-259]: https://github.com/juce-framework/JUCE/blob/2c30378c68f3a28774cb91b27bd2321992767d96/modules/juce_audio_basics/midi/juce_MidiFile.cpp#L230-L259
[juce-365-369]: https://github.com/juce-framework/JUCE/blob/2c30378c68f3a28774cb91b27bd2321992767d96/modules/juce_audio_basics/midi/juce_MidiFile.cpp#L365-L369
[juce-402]: https://github.com/juce-framework/JUCE/blob/2c30378c68f3a28774cb91b27bd2321992767d96/modules/juce_audio_basics/midi/juce_MidiFile.cpp#L402
[juce-409]: https://github.com/juce-framework/JUCE/blob/2c30378c68f3a28774cb91b27bd2321992767d96/modules/juce_audio_basics/midi/juce_MidiFile.cpp#L409
[juce-417-447]: https://github.com/juce-framework/JUCE/blob/2c30378c68f3a28774cb91b27bd2321992767d96/modules/juce_audio_basics/midi/juce_MidiFile.cpp#L417-L447
[juce-juce_midimessage-202-294]: https://github.com/juce-framework/JUCE/blob/2c30378c68f3a28774cb91b27bd2321992767d96/modules/juce_audio_basics/midi/juce_MidiMessage.cpp#L202-L294
[juce-juce_midimessage-280-283]: https://github.com/juce-framework/JUCE/blob/2c30378c68f3a28774cb91b27bd2321992767d96/modules/juce_audio_basics/midi/juce_MidiMessage.cpp#L280-L283
[juce-juce_midimessage-873]: https://github.com/juce-framework/JUCE/blob/2c30378c68f3a28774cb91b27bd2321992767d96/modules/juce_audio_basics/midi/juce_MidiMessage.cpp#L873
[jzz-141-151]: https://github.com/jazz-soft/JZZ-midi-SMF/blob/91562822e44115b729cea14232f6722773bc8096/javascript/JZZ.midi.SMF.js#L141-L151
[jzz-1450-1532]: https://github.com/jazz-soft/JZZ-midi-SMF/blob/91562822e44115b729cea14232f6722773bc8096/javascript/JZZ.midi.SMF.js#L1450-L1532
[jzz-160-170]: https://github.com/jazz-soft/JZZ-midi-SMF/blob/91562822e44115b729cea14232f6722773bc8096/javascript/JZZ.midi.SMF.js#L160-L170
[jzz-204]: https://github.com/jazz-soft/JZZ-midi-SMF/blob/91562822e44115b729cea14232f6722773bc8096/javascript/JZZ.midi.SMF.js#L204
[jzz-207-210]: https://github.com/jazz-soft/JZZ-midi-SMF/blob/91562822e44115b729cea14232f6722773bc8096/javascript/JZZ.midi.SMF.js#L207-L210
[jzz-212]: https://github.com/jazz-soft/JZZ-midi-SMF/blob/91562822e44115b729cea14232f6722773bc8096/javascript/JZZ.midi.SMF.js#L212
[jzz-213]: https://github.com/jazz-soft/JZZ-midi-SMF/blob/91562822e44115b729cea14232f6722773bc8096/javascript/JZZ.midi.SMF.js#L213
[jzz-217-230]: https://github.com/jazz-soft/JZZ-midi-SMF/blob/91562822e44115b729cea14232f6722773bc8096/javascript/JZZ.midi.SMF.js#L217-L230
[jzz-571-585]: https://github.com/jazz-soft/JZZ-midi-SMF/blob/91562822e44115b729cea14232f6722773bc8096/javascript/JZZ.midi.SMF.js#L571-L585
[kardisc]: https://midi.org/community/midi-specifications/how-many-midi-karaoke-formats-exist
[kawai]: https://www.adorama.com/col/productManuals/KWCA501WH.pdf
[largest]: https://midi.org/community/midi-software/what-is-the-largest-size-for-a-smf-file
[libsmf-137]: https://github.com/Ardour/ardour/blob/060b6c53ff2607c1940042a85ad65bcbd22e5c3f/libs/evoral/libsmf/smf_load.c#L137
[libsmf-194]: https://github.com/Ardour/ardour/blob/060b6c53ff2607c1940042a85ad65bcbd22e5c3f/libs/evoral/libsmf/smf_load.c#L194
[libsmf-209-246]: https://github.com/Ardour/ardour/blob/060b6c53ff2607c1940042a85ad65bcbd22e5c3f/libs/evoral/libsmf/smf_load.c#L209-L246
[libsmf-603-609]: https://github.com/Ardour/ardour/blob/060b6c53ff2607c1940042a85ad65bcbd22e5c3f/libs/evoral/libsmf/smf_load.c#L603-L609
[libsmf-749]: https://github.com/Ardour/ardour/blob/060b6c53ff2607c1940042a85ad65bcbd22e5c3f/libs/evoral/libsmf/smf_load.c#L749
[libsmf-79-82]: https://github.com/Ardour/ardour/blob/060b6c53ff2607c1940042a85ad65bcbd22e5c3f/libs/evoral/libsmf/smf_load.c#L79-L82
[libsmf-968]: https://github.com/Ardour/ardour/blob/060b6c53ff2607c1940042a85ad65bcbd22e5c3f/libs/evoral/libsmf/smf_load.c#L968
[libsmf-i8]: https://github.com/stump/libsmf/issues/8
[lmd]: https://colinraffel.com/projects/lmd/
[lmms-i4702]: https://github.com/LMMS/lmms/issues/4702
[lmms-i6056]: https://github.com/LMMS/lmms/issues/6056
[lmms-i6160]: https://github.com/LMMS/lmms/issues/6160
[m21-1422-1423]: https://github.com/cuthbertLab/music21/blob/99d87d48f1310883d426e92f441931994313c0a7/music21/midi/base.py#L1422-L1423
[m21-1460-1470]: https://github.com/cuthbertLab/music21/blob/99d87d48f1310883d426e92f441931994313c0a7/music21/midi/base.py#L1460-L1470
[m21-1780-1782]: https://github.com/cuthbertLab/music21/blob/99d87d48f1310883d426e92f441931994313c0a7/music21/midi/base.py#L1780-L1782
[m21-1792]: https://github.com/cuthbertLab/music21/blob/99d87d48f1310883d426e92f441931994313c0a7/music21/midi/base.py#L1792
[m21-1792-1800]: https://github.com/cuthbertLab/music21/blob/99d87d48f1310883d426e92f441931994313c0a7/music21/midi/base.py#L1792-L1800
[m21-920-930]: https://github.com/cuthbertLab/music21/blob/99d87d48f1310883d426e92f441931994313c0a7/music21/midi/base.py#L920-L930
[m21-translate-1943-1957]: https://github.com/cuthbertLab/music21/blob/99d87d48f1310883d426e92f441931994313c0a7/music21/midi/translate.py#L1943-L1957
[m21-translate-1960-1985]: https://github.com/cuthbertLab/music21/blob/99d87d48f1310883d426e92f441931994313c0a7/music21/midi/translate.py#L1960-L1985
[midi-file-i4]: https://github.com/carter-thaxton/midi-file/issues/4
[midicaps]: https://arxiv.org/pdf/2406.02255
[midifile-218-233]: https://github.com/craigsapp/midifile/blob/b505de837d90735427ab469a96af1839891bb406/src/MidiFile.cpp#L218-L233
[midifile-2846-2861]: https://github.com/craigsapp/midifile/blob/b505de837d90735427ab469a96af1839891bb406/src/MidiFile.cpp#L2846-L2861
[midifile-2876]: https://github.com/craigsapp/midifile/blob/b505de837d90735427ab469a96af1839891bb406/src/MidiFile.cpp#L2876
[midifile-3005-3051]: https://github.com/craigsapp/midifile/blob/b505de837d90735427ab469a96af1839891bb406/src/MidiFile.cpp#L3005-L3051
[midifile-358]: https://github.com/craigsapp/midifile/blob/b505de837d90735427ab469a96af1839891bb406/src/MidiFile.cpp#L358
[midifile-375-381]: https://github.com/craigsapp/midifile/blob/b505de837d90735427ab469a96af1839891bb406/src/MidiFile.cpp#L375-L381
[midifile-387]: https://github.com/craigsapp/midifile/blob/b505de837d90735427ab469a96af1839891bb406/src/MidiFile.cpp#L387
[midifile-407-419]: https://github.com/craigsapp/midifile/blob/b505de837d90735427ab469a96af1839891bb406/src/MidiFile.cpp#L407-L419
[midifile-452-496]: https://github.com/craigsapp/midifile/blob/b505de837d90735427ab469a96af1839891bb406/src/MidiFile.cpp#L452-L496
[midifile-498-502]: https://github.com/craigsapp/midifile/blob/b505de837d90735427ab469a96af1839891bb406/src/MidiFile.cpp#L498-L502
[midifile-506]: https://github.com/craigsapp/midifile/blob/b505de837d90735427ab469a96af1839891bb406/src/MidiFile.cpp#L506
[midifile-i27]: https://github.com/craigsapp/midifile/issues/27
[midifile-i31]: https://github.com/craigsapp/midifile/issues/31
[midifile-i79]: https://github.com/craigsapp/midifile/issues/79
[midifile-i87]: https://github.com/craigsapp/midifile/issues/87
[midifile-midieventlist-306-373]: https://github.com/craigsapp/midifile/blob/b505de837d90735427ab469a96af1839891bb406/src/MidiEventList.cpp#L306-L373
[midifilers-232-233]: https://github.com/webern/midi_file/blob/6523bad15fdeea9e76649eb4b669220a704dcf2b/src/file/track.rs#L232-L233
[midifilers-238-240]: https://github.com/webern/midi_file/blob/6523bad15fdeea9e76649eb4b669220a704dcf2b/src/file/track.rs#L238-L240
[midifilers-message-434-470]: https://github.com/webern/midi_file/blob/6523bad15fdeea9e76649eb4b669220a704dcf2b/src/core/message.rs#L434-L470
[midifilers-message-472-474]: https://github.com/webern/midi_file/blob/6523bad15fdeea9e76649eb4b669220a704dcf2b/src/core/message.rs#L472-L474
[midly-451-460]: https://github.com/kovaxis/midly/blob/0f652b5880248a62c3cafeaa6b084f8ea02e5ac4/src/smf.rs#L451-L460
[midly-689-694]: https://github.com/kovaxis/midly/blob/0f652b5880248a62c3cafeaa6b084f8ea02e5ac4/src/smf.rs#L689-L694
[midly-762-771]: https://github.com/kovaxis/midly/blob/0f652b5880248a62c3cafeaa6b084f8ea02e5ac4/src/smf.rs#L762-L771
[midly-event-120-137]: https://github.com/kovaxis/midly/blob/0f652b5880248a62c3cafeaa6b084f8ea02e5ac4/src/event.rs#L120-L137
[midly-event-138-143]: https://github.com/kovaxis/midly/blob/0f652b5880248a62c3cafeaa6b084f8ea02e5ac4/src/event.rs#L138-L143
[midly-event-298-299]: https://github.com/kovaxis/midly/blob/0f652b5880248a62c3cafeaa6b084f8ea02e5ac4/src/event.rs#L298-L299
[midly-event-575-577]: https://github.com/kovaxis/midly/blob/0f652b5880248a62c3cafeaa6b084f8ea02e5ac4/src/event.rs#L575-L577
[midly-i32]: https://github.com/kovaxis/midly/issues/32
[midly-i34]: https://github.com/kovaxis/midly/issues/34
[midly-lib-160-161]: https://github.com/kovaxis/midly/blob/0f652b5880248a62c3cafeaa6b084f8ea02e5ac4/src/lib.rs#L160-L161
[midly-primitive-385-414]: https://github.com/kovaxis/midly/blob/0f652b5880248a62c3cafeaa6b084f8ea02e5ac4/src/primitive.rs#L385-L414
[midly-riff-1-52]: https://github.com/kovaxis/midly/blob/0f652b5880248a62c3cafeaa6b084f8ea02e5ac4/src/riff.rs#L1-L52
[mido-108-113]: https://github.com/mido/mido/blob/d261ee41db32717fb73dfaa14162159fb6529ef5/mido/midifiles/midifiles.py#L108-L113
[mido-126-131]: https://github.com/mido/mido/blob/d261ee41db32717fb73dfaa14162159fb6529ef5/mido/midifiles/midifiles.py#L126-L131
[mido-153-160]: https://github.com/mido/mido/blob/d261ee41db32717fb73dfaa14162159fb6529ef5/mido/midifiles/midifiles.py#L153-L160
[mido-170-226]: https://github.com/mido/mido/blob/d261ee41db32717fb73dfaa14162159fb6529ef5/mido/midifiles/midifiles.py#L170-L226
[mido-292-296]: https://github.com/mido/mido/blob/d261ee41db32717fb73dfaa14162159fb6529ef5/mido/midifiles/midifiles.py#L292-L296
[mido-38]: https://github.com/mido/mido/blob/d261ee41db32717fb73dfaa14162159fb6529ef5/mido/midifiles/midifiles.py#L38
[mido-i187]: https://github.com/mido/mido/issues/187
[mido-i358]: https://github.com/mido/mido/issues/358
[mido-i43]: https://github.com/mido/mido/issues/43
[mido-i476]: https://github.com/mido/mido/issues/476
[mido-i480]: https://github.com/mido/mido/issues/480
[mido-i599]: https://github.com/mido/mido/issues/599
[mido-i675]: https://github.com/mido/mido/issues/675
[mido-i678]: https://github.com/mido/mido/issues/678
[mido-i682]: https://github.com/mido/mido/issues/682
[mido-i685]: https://github.com/mido/mido/issues/685
[mido-i690]: https://github.com/mido/mido/issues/690
[ms292207]: https://musescore.org/en/node/292207
[ms298054]: https://musescore.org/en/node/298054
[ms310158]: https://musescore.org/en/node/310158
[ms314124]: https://musescore.org/en/node/314124
[msclip]: https://microsoft.github.io/MIDI/kb/midi-clipboard-formats/
[muse-229-235]: https://github.com/musescore/MuseScore/blob/ecad6616301e7d31c7fecf120b1e018ee06b4256/src/importexport/midi/internal/midishared/midifile.cpp#L229-L235
[muse-256-269]: https://github.com/musescore/MuseScore/blob/ecad6616301e7d31c7fecf120b1e018ee06b4256/src/importexport/midi/internal/midishared/midifile.cpp#L256-L269
[muse-274-278]: https://github.com/musescore/MuseScore/blob/ecad6616301e7d31c7fecf120b1e018ee06b4256/src/importexport/midi/internal/midishared/midifile.cpp#L274-L278
[muse-304]: https://github.com/musescore/MuseScore/blob/ecad6616301e7d31c7fecf120b1e018ee06b4256/src/importexport/midi/internal/midishared/midifile.cpp#L304
[muse-318-336]: https://github.com/musescore/MuseScore/blob/ecad6616301e7d31c7fecf120b1e018ee06b4256/src/importexport/midi/internal/midishared/midifile.cpp#L318-L336
[muse-349]: https://github.com/musescore/MuseScore/blob/ecad6616301e7d31c7fecf120b1e018ee06b4256/src/importexport/midi/internal/midishared/midifile.cpp#L349
[muse-428-441]: https://github.com/musescore/MuseScore/blob/ecad6616301e7d31c7fecf120b1e018ee06b4256/src/importexport/midi/internal/midishared/midifile.cpp#L428-L441
[muse-505-512]: https://github.com/musescore/MuseScore/blob/ecad6616301e7d31c7fecf120b1e018ee06b4256/src/importexport/midi/internal/midishared/midifile.cpp#L505-L512
[muse-559-571]: https://github.com/musescore/MuseScore/blob/ecad6616301e7d31c7fecf120b1e018ee06b4256/src/importexport/midi/internal/midishared/midifile.cpp#L559-L571
[muse-585-634]: https://github.com/musescore/MuseScore/blob/ecad6616301e7d31c7fecf120b1e018ee06b4256/src/importexport/midi/internal/midishared/midifile.cpp#L585-L634
[muse-785-789]: https://github.com/musescore/MuseScore/blob/ecad6616301e7d31c7fecf120b1e018ee06b4256/src/importexport/midi/internal/midishared/midifile.cpp#L785-L789
[muse-792-809]: https://github.com/musescore/MuseScore/blob/ecad6616301e7d31c7fecf120b1e018ee06b4256/src/importexport/midi/internal/midishared/midifile.cpp#L792-L809
[muse-810-813]: https://github.com/musescore/MuseScore/blob/ecad6616301e7d31c7fecf120b1e018ee06b4256/src/importexport/midi/internal/midishared/midifile.cpp#L810-L813
[muse-importmidi_inner-246-261]: https://github.com/musescore/MuseScore/blob/ecad6616301e7d31c7fecf120b1e018ee06b4256/src/importexport/midi/internal/midiimport/importmidi_inner.cpp#L246-L261
[music21-i1574]: https://github.com/cuthbertLab/music21/issues/1574
[noload]: https://midi.org/community/midi-specifications/this-midi-score-does-not-loadimport-properly-on-many-players-why
[ocaml-mm-i22]: https://github.com/savonet/ocaml-mm/issues/22
[opends-i40]: https://github.com/VirInvictus/opends/issues/40
[partly]: https://midi.org/community/midi-specifications/the-file-is-damaged-and-could-only-partly-be-loaded
[pocket-synth-i4]: https://github.com/Provable-Games/pocket-synth/issues/4
[portsmf-87-119]: https://github.com/portsmf/portsmf/blob/e4a4b377f6105f7d0cda690782a3b7722b85bfc4/src/mfmidi.cpp#L87-L119
[portsmf-allegrosmfrd-204-222]: https://github.com/portsmf/portsmf/blob/e4a4b377f6105f7d0cda690782a3b7722b85bfc4/src/allegrosmfrd.cpp#L204-L222
[portsmf-allegrosmfrd-225-243]: https://github.com/portsmf/portsmf/blob/e4a4b377f6105f7d0cda690782a3b7722b85bfc4/src/allegrosmfrd.cpp#L225-L243
[pretty-101-107]: https://github.com/craffel/pretty-midi/blob/0df351ff2949ef80e788343e952fe15e473f0cde/pretty_midi/pretty_midi.py#L101-L107
[pretty-118-126]: https://github.com/craffel/pretty-midi/blob/0df351ff2949ef80e788343e952fe15e473f0cde/pretty_midi/pretty_midi.py#L118-L126
[pretty-169-185]: https://github.com/craffel/pretty-midi/blob/0df351ff2949ef80e788343e952fe15e473f0cde/pretty_midi/pretty_midi.py#L169-L185
[pretty-26]: https://github.com/craffel/pretty-midi/blob/0df351ff2949ef80e788343e952fe15e473f0cde/pretty_midi/pretty_midi.py#L26
[pretty-365-412]: https://github.com/craffel/pretty-midi/blob/0df351ff2949ef80e788343e952fe15e473f0cde/pretty_midi/pretty_midi.py#L365-L412
[pretty-midi-i112]: https://github.com/craffel/pretty-midi/issues/112
[pretty-midi-i165]: https://github.com/craffel/pretty-midi/issues/165
[pretty-midi-i175]: https://github.com/craffel/pretty-midi/issues/175
[pretty-midi-i25]: https://github.com/craffel/pretty-midi/issues/25
[pretty-midi-i263]: https://github.com/craffel/pretty-midi/issues/263
[pretty-midi-i49]: https://github.com/craffel/pretty-midi/issues/49
[pronom]: https://www.nationalarchives.gov.uk/PRONOM/fmt/1960
[psr]: https://forum.psrtutorial.com/index.php?msg=402802
[reader]: https://midi.org/community/midi-specifications/what-is-the-file-reader-supposed-to-do
[rolandfp40]: https://static.roland.com/manuals/fp-40_reference/en-US/627651979654234379.html
[rose-124-128]: https://github.com/tedfelix/rosegarden-official/blob/29e3d9c9ce4af038c10ec1443200309f75e45854/src/sound/MidiFile.cpp#L124-L128
[rose-1634-1642]: https://github.com/tedfelix/rosegarden-official/blob/29e3d9c9ce4af038c10ec1443200309f75e45854/src/sound/MidiFile.cpp#L1634-L1642
[rose-1654-1660]: https://github.com/tedfelix/rosegarden-official/blob/29e3d9c9ce4af038c10ec1443200309f75e45854/src/sound/MidiFile.cpp#L1654-L1660
[rose-209-241]: https://github.com/tedfelix/rosegarden-official/blob/29e3d9c9ce4af038c10ec1443200309f75e45854/src/sound/MidiFile.cpp#L209-L241
[rose-335-341]: https://github.com/tedfelix/rosegarden-official/blob/29e3d9c9ce4af038c10ec1443200309f75e45854/src/sound/MidiFile.cpp#L335-L341
[rose-392-397]: https://github.com/tedfelix/rosegarden-official/blob/29e3d9c9ce4af038c10ec1443200309f75e45854/src/sound/MidiFile.cpp#L392-L397
[rose-420]: https://github.com/tedfelix/rosegarden-official/blob/29e3d9c9ce4af038c10ec1443200309f75e45854/src/sound/MidiFile.cpp#L420
[rose-551-555]: https://github.com/tedfelix/rosegarden-official/blob/29e3d9c9ce4af038c10ec1443200309f75e45854/src/sound/MidiFile.cpp#L551-L555
[rose-648]: https://github.com/tedfelix/rosegarden-official/blob/29e3d9c9ce4af038c10ec1443200309f75e45854/src/sound/MidiFile.cpp#L648
[rose-672]: https://github.com/tedfelix/rosegarden-official/blob/29e3d9c9ce4af038c10ec1443200309f75e45854/src/sound/MidiFile.cpp#L672
[rp026]: https://midi.org/?p=1456
[running]: https://midi.org/community/creating-with-midi/running-status-observation-plus-other-updates-in-my-editor
[sdl-601-605]: https://github.com/libsdl-org/SDL_mixer/blob/2d48d0244b9f09043ec8845cce30341b17f4d9bf/src/timidity/readmidi.c#L601-L605
[sdl-626]: https://github.com/libsdl-org/SDL_mixer/blob/2d48d0244b9f09043ec8845cce30341b17f4d9bf/src/timidity/readmidi.c#L626
[somascape]: http://www.somascape.org/midi/tech/mfile.html
[songmachine-lib-i3]: https://github.com/rrgmc/songmachine-lib/issues/3
[sonivox-1137-1140]: https://github.com/pedrolcl/sonivox/blob/e3213f76436f4664e2a149c4a451e0df72f4e13e/arm-wt-22k/lib_src/eas_smf.c#L1137-L1140
[sonivox-eas_smfdata-36]: https://github.com/pedrolcl/sonivox/blob/e3213f76436f4664e2a149c4a451e0df72f4e13e/arm-wt-22k/lib_src/eas_smfdata.h#L36
[spec]: https://midimusic.github.io/tech/midispec.html
[symusic-i104]: https://github.com/Yikai-Liao/symusic/issues/104
[thesis]: https://colinraffel.com/publications/thesis.pdf
[timidity-384-431]: https://github.com/starg2/timidity41/blob/ddba2377f4453c5d386490e6ae930f95cf37a359/timidity/readmidi.c#L384-L431
[timidity-4962-5037]: https://github.com/starg2/timidity41/blob/ddba2377f4453c5d386490e6ae930f95cf37a359/timidity/readmidi.c#L4962-L5037
[timidity-5076-5104]: https://github.com/starg2/timidity41/blob/ddba2377f4453c5d386490e6ae930f95cf37a359/timidity/readmidi.c#L5076-L5104
[timidity-6994-7098]: https://github.com/starg2/timidity41/blob/ddba2377f4453c5d386490e6ae930f95cf37a359/timidity/readmidi.c#L6994-L7098
[timidity-7433-7439]: https://github.com/starg2/timidity41/blob/ddba2377f4453c5d386490e6ae930f95cf37a359/timidity/readmidi.c#L7433-L7439
[tone-82-116]: https://github.com/Tonejs/Midi/blob/1d3a1f539a2de55a448687285a393bc3aff7da1a/src/Track.ts#L82-L116
[tone-98-104]: https://github.com/Tonejs/Midi/blob/1d3a1f539a2de55a448687285a393bc3aff7da1a/src/Track.ts#L98-L104
[verifying]: https://midi.org/community/midi-software/verifying-validity-of-a-midi-file-windows
[wild-128]: https://github.com/Mindwerks/wildmidi/blob/cc9ee276c9852d9569f8d276d3d9e5da8342a739/src/f_midi.c#L128
[wild-139]: https://github.com/Mindwerks/wildmidi/blob/cc9ee276c9852d9569f8d276d3d9e5da8342a739/src/f_midi.c#L139
[wild-161]: https://github.com/Mindwerks/wildmidi/blob/cc9ee276c9852d9569f8d276d3d9e5da8342a739/src/f_midi.c#L161
[wild-174]: https://github.com/Mindwerks/wildmidi/blob/cc9ee276c9852d9569f8d276d3d9e5da8342a739/src/f_midi.c#L174
[wild-182-201]: https://github.com/Mindwerks/wildmidi/blob/cc9ee276c9852d9569f8d276d3d9e5da8342a739/src/f_midi.c#L182-L201
[wild-312-314]: https://github.com/Mindwerks/wildmidi/blob/cc9ee276c9852d9569f8d276d3d9e5da8342a739/src/f_midi.c#L312-L314
[wild-72-79]: https://github.com/Mindwerks/wildmidi/blob/cc9ee276c9852d9569f8d276d3d9e5da8342a739/src/f_midi.c#L72-L79
[wild-96]: https://github.com/Mindwerks/wildmidi/blob/cc9ee276c9852d9569f8d276d3d9e5da8342a739/src/f_midi.c#L96
[wild-file_io-28]: https://github.com/Mindwerks/wildmidi/blob/cc9ee276c9852d9569f8d276d3d9e5da8342a739/include/file_io.h#L28
[wild-internal_midi-2625-2643]: https://github.com/Mindwerks/wildmidi/blob/cc9ee276c9852d9569f8d276d3d9e5da8342a739/src/internal_midi.c#L2625-L2643
[wild-internal_midi-2730]: https://github.com/Mindwerks/wildmidi/blob/cc9ee276c9852d9569f8d276d3d9e5da8342a739/src/internal_midi.c#L2730
[wildmidi-i249]: https://github.com/Mindwerks/wildmidi/issues/249
[wildmidi-i259]: https://github.com/Mindwerks/wildmidi/issues/259
[wildmidi-i301]: https://github.com/Mindwerks/wildmidi/issues/301
[wildmidi-i92]: https://github.com/Mindwerks/wildmidi/issues/92
