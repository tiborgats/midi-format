# Survey of Rust crates for MIDI files

This page helps you to choose a MIDI crate, or to check the comparison in our [README](../../README.md#compared-with-other-crates). We ran 19 crates that read `.mid` files (18 completed the million-file run; `rimd` was stopped after 14 attempts), and the MIDI 2.0 code of 8 projects, on the same files.

Versions are in [section 3](#3-all-crates-looked-at); dates, downloads and issue counts are as of 26 December 2026. `midi-format` itself is not in the tables, because it was written after the survey; its results are in the README.

**Words used here**

| Word | Meaning |
|---|---|
| 1.0 file | Standard MIDI File, `.mid` |
| Clip File | MIDI Clip File, `.midi2`, the file format of MIDI 2.0 |
| UMP | Universal MIDI Packet: the form of all MIDI 2.0 messages |
| RMID | `.rmi`: a `.mid` inside a RIFF file |
| Chunk | a block of a `.mid`: `MThd` is the header, `MTrk` a track; other names are allowed and may hold private data of a program |
| Sound file | follows the standard |
| Irregular file | can be read in only one way, but breaks a rule about the value or position of an event, for example a tempo of 0 |
| Damaged file | its header, a chunk or an event is broken |
| Refused | the crate returned an error and no content |

## 1. Which crate for what

**No crate met all our requirements:** never crash, lose nothing, and tell exactly what is damaged. These come nearest for a single purpose:

| You need | Look at | Know before you choose |
|---|---|---|
| the crate that most others use, and that opens nearly everything | `midly` | It drops what it cannot read without a warning, and panics on a file of 14 bytes if overflow checks are on (the default in debug builds). With its feature `strict` it returns errors instead; the panic stays. Last release January 2023 |
| no crash on damaged files | `midi_file`, `zmidi-file`, `tutti-midi-file`, `oxideav-midi`, `sim-lib-midi-smf`, `formatkit-audio`, `midi_oxide`, `manguebyte-midi`, `scriptorium-midi`, `oxisound-smf`, `nom-midi` | None of them panicked or hung on one million changed files. `midi_file`, `midi_oxide` and `oxisound-smf` can request very much memory for a tiny file |
| an error that says where the file is damaged | `sim-lib-midi-smf` (byte), `tutti-midi-file` (track and byte) | Both can change the order of events ([5.4](#54-real-recordings)) |
| files that come back complete after reading and writing | `oxideav-midi` | It returned every event unchanged, but drops unknown chunks and extra header bytes. It refuses files with more than 1,000,000 events |
| Clip Files (`.midi2`) | `oxideav-midi`, `tutti-midi-file` | `tutti-midi-file` is only on GitHub. `zmidi-file` reads clips too, with fewer checks |
| `.rmi` files | `midly`, `lumino-midly` | Reading only |
| MIDI 2.0 messages without files | `zmidi-ump`, `manguebyte-midi`, `oxideav-midi`, `tutti-ump` | `midi2` is used most, but kept only 58 of the 67 defined messages unchanged ([7.2](#72-the-messages)) |

- **None of the eight strongest crates continues after damage and tells you what is missing.** You get an error only, or, from `midly` without `strict`, the readable part without a warning.
- **No crate keeps a file complete.** None returned all 41 sound test files unchanged; what most of them drop is unknown chunks and extra header bytes.
- **Few are both widely used and maintained.** `midly` is the most downloaded, but has had no commit since June 2024. Six of the eight strongest are less than a year old.

## 2. The eight strongest compared

The entries summarise the measurements of sections 5 to 8.

| | midly `strict` | midi_file | zmidi-file | tutti-midi-file | oxideav-midi | sim-lib-midi-smf | formatkit-audio | manguebyte-midi |
|---|---|---|---|---|---|---|---|---|
| No panic and no hang in the test | **no** ¹ | yes | yes | yes | yes | yes | yes | yes; by its source, writing more than 65,535 tracks panics |
| No `unsafe` | no, 14 lines | yes | yes | yes | yes, except in tests | yes | yes | yes |
| Memory is limited by the size of the file, not by numbers written in it | yes | **no** | yes | yes | yes | yes | yes | yes |
| Reads all 41 sound files | yes | yes | yes | yes | yes | no, 40 | yes | yes |
| Keeps every event of them | yes | yes | yes | no | yes | no | yes, but not the time of End of Track | no |
| Keeps unknown chunks and extra header bytes | no | no | no | no | no | no | no | no |
| Can write each of the 2,796 real recordings that it read | yes | yes | no | yes, changed | yes | yes, changed | yes, changed | yes, changed |
| Accepts so many of 33 kinds of damage | 7 | 9 | 11, 3 of them with a warning | 5, with a warning | 11 | 1 | 1 | 12 |
| An error says where the damage is | no | roughly | no | yes | no | yes | sometimes | no |
| Continues after damage and says so | no | no | no | no | no | no | no | no |
| RMID | reads | no | no | no | no | no | no | no |
| Clip File | no | no | yes, few checks | yes | yes | no | no | no, only UMP messages |
| Last commit | 2024-06 | 2026-07 | 2026-11 | 2026-12 | 2026-12 | release 2026-09 | release 2026-12 | 2026-12 |
| Licence | Unlicense | MIT | MIT | MIT or Apache-2.0 | MIT | MPL-2.0: changes to its files must stay open | MIT or Apache-2.0 | MIT or Apache-2.0 |

¹ A file of 14 bytes makes it panic, if it was compiled with overflow checks.

## 3. All crates looked at

"Lines" counts every `.rs` file under `src`, tests and comments included. "`unsafe`" counts the lines with this word outside comments. Downloads are those of crates.io over all time.

### 3.1 Crates that read or write 1.0 files

All of these were run.

| Crate | Version | Released | Last commit | Downloads | Licence | Lines | `unsafe` | Covers (1.0 = `.mid`, Clip File = `.midi2`) |
|---|---|---|---|---:|---|---:|---:|---|
| [midly](https://crates.io/crates/midly) | 0.5.3 | 2023-01-01 | [2024-06-15](https://github.com/kovaxis/midly) | 893,884 | Unlicense | 4,786 | 14 | 1.0 read, write; RMID read |
| [lumino-midly](https://crates.io/crates/lumino-midly) | 0.7.0 | 2026-11-19 | [2026-11-19](https://github.com/PenguinBMDevs/midly-fork) | 4,473 | Unlicense | 10,311 | 34 | a fork of `midly` for speed |
| [midi_file](https://crates.io/crates/midi_file) | 0.2.0 | 2026-07-19 | [2026-07-19](https://github.com/webern/midi_file) | 13,224 | MIT | 4,726 | 0 | 1.0 read, write |
| [zmidi-file](https://crates.io/crates/zmidi-file) | 0.1.0-alpha.1 | 2026-10-28 | [2026-11-09](https://github.com/Zetaohm/zetaohm-midi) | 56 | MIT | 3,744 | 0 | 1.0 and Clip File, read, write |
| tutti-midi-file, [only on GitHub](https://github.com/tutti-audio/tutti-midi-spec) | commit 0d72a71 | never | 2026-12-26 | not on crates.io | MIT or Apache-2.0 | 10,149 | 0 | 1.0 and Clip File, read, write, convert |
| [oxideav-midi](https://crates.io/crates/oxideav-midi) | 0.0.6 | 2026-12-13 | [2026-12-14](https://github.com/OxideAV/oxideav-midi) | 348 | MIT | 53,463 | 3, tests only | 1.0 and Clip File, read, write; also a synthesizer |
| [sim-lib-midi-smf](https://crates.io/crates/sim-lib-midi-smf) | 0.4.0 | 2026-09-04 | not looked up | 2,062 | MPL-2.0 | 2,428 | 0 | 1.0 read, write |
| [formatkit-audio](https://crates.io/crates/formatkit-audio) | 0.2.5 | 2026-12-20 | not looked up | 273 | MIT or Apache-2.0 | 5,840 | 0 | 1.0 read, write; also WAV |
| [midi_oxide](https://crates.io/crates/midi_oxide) | 0.2.1 | 2026-12-20 | [2026-12-20](https://github.com/Discordanian/midi_oxide) | 20 | MIT or Apache-2.0 | 3,546 | 0 | 1.0 read, write |
| [manguebyte-midi](https://crates.io/crates/manguebyte-midi) | 0.2.0 | 2026-11-13 | [2026-12-06](https://github.com/alessonqueirozdev-hub/manguebyte) | 747 | MIT or Apache-2.0 | 17,605 | 0 | 1.0 read, write; UMP |
| [scriptorium-midi](https://crates.io/crates/scriptorium-midi) | 0.3.0 | 2026-12-25 | not looked up | 13 | MIT | 949 | 0 | 1.0: notes, tempo and controllers; other events are only counted |
| [midi-msg](https://crates.io/crates/midi-msg) | 0.9.0 | 2026-05-08 | [2026-05-08](https://github.com/AlexCharlton/midi-msg) | 54,627 | MIT | 9,866 | 2 | live messages; 1.0 read, write |
| [oxisound-smf](https://crates.io/crates/oxisound-smf) | 0.2.1 | 2026-08-06 | not looked up | 415 | Apache-2.0 | 1,299 | 0 | 1.0 read, write |
| [midix](https://crates.io/crates/midix) | 4.0.0-alpha.7 | 2025-10-03 | [2025-09-25](https://github.com/dsgallups/midix) | 10,327 | MIT or Apache-2.0 | 8,124 | 5 | 1.0 read only |
| [ghakuf](https://crates.io/crates/ghakuf) | 0.5.6 | 2020-10-04 | [2021-01-09](https://github.com/acknak/ghakuf) | 39,157 | MIT/Apache-2.0 | 1,941 | 0 | 1.0 read, write |
| [miami](https://crates.io/crates/miami) | 0.1.3 | 2025-01-26 | [2025-01-26](https://github.com/BradenEverson/miami) | 3,160 | MIT | 2,076 | 0 | 1.0 in part |
| [nom-midi](https://crates.io/crates/nom-midi) | 0.5.1 | 2019-07-17 | [2019-07-17](https://github.com/richard-uk1/nom-midi-rs) | 9,288 | Apache-2.0/MIT | 1,034 | 2 | 1.0 read only |
| [augmented-midi](https://crates.io/crates/augmented-midi) | 1.8.0 | 2024-08-26 | not looked up | 25,629 | MIT | 1,421 | 0 | 1.0 read, write (writing not run) |
| [rimd](https://crates.io/crates/rimd) | 0.0.1 | 2016-02-09 | not looked up | 17,656 | MIT | 1,877 | 0 | 1.0 in part |

The tables of section 5 have two more rows: `midly strict` is `midly` built with its feature [`strict`](https://docs.rs/crate/midly/0.5.3/source/src/lib.rs#158-163). "small reader" is an unpublished program that reads only the notes and pedals of recordings.

### 3.2 Crates for MIDI 2.0

| Crate | Version | Released | Last commit | Downloads | Licence | Covers | Run |
|---|---|---|---|---:|---|---|---|
| [midi2](https://crates.io/crates/midi2) | 0.11.1 | 2026-04-09 | [2026-11-03](https://github.com/midi2-dev/bl-midi2-rs) | 36,983 | MIT or Apache-2.0 | UMP messages, MIDI-CI; **no Clip File** | yes |
| [zmidi-ump](https://crates.io/crates/zmidi-ump) | 0.1.0-alpha.1 | 2026-10-28 | [2026-11-09](https://github.com/Zetaohm/zetaohm-midi) | 2,051 | MIT | UMP messages; `zmidi-file` builds on it | yes |
| tutti-ump, [only on GitHub](https://github.com/tutti-audio/tutti-midi-spec) | commit 0d72a71 | never | 2026-12-26 | not on crates.io | MIT or Apache-2.0 | UMP messages; `tutti-midi-file` builds on it | yes |
| `oxideav-midi`, `manguebyte-midi` | see 3.1 | see 3.1 | see 3.1 | see 3.1 | see 3.1 | UMP messages; `oxideav-midi` also the Clip File | yes |
| midi2-tools, [only on GitHub](https://github.com/andreimatveyeu/midi2-tools) | commit cf4680a | never | 2026-06-19, the only one | not on crates.io | Apache-2.0 or MIT | splits a Clip File into packets, does not check its rules | yes |
| [midi2-clip](https://crates.io/crates/midi2-clip) | 0.1.0 | 2024-09-02 | [2024-10-02](https://github.com/BenLeadbetter/midi2-clip) | 1,256 | MIT or Apache-2.0 | meant for the Clip File; reader and writer are not written yet: [`todo!()`](https://docs.rs/crate/midi2-clip/0.1.0/source/src/lib.rs#27) | yes |
| [midi20](https://crates.io/crates/midi20) | 0.2.0 | 2024-05-04 | [2024-12-17](https://github.com/m-hilgendorf/midi20) | 3,960 | MIT | UMP in part; no Clip File | yes |
| tpt-av-control, [only on GitHub](https://github.com/tpt-solutions/tpt-av-control) | commit f39fe4e | never | 2026-10-01 | not on crates.io | Apache-2.0 | UMP among other studio protocols; no file format | no; only searched for names |

The Clip File ([M2-116-U 1.0](https://amei-music.github.io/midi2.0-docs/amei-pdf/M2-116-U_v1-0_MIDI_Clip_File_Specification.pdf)) is the only published file format of MIDI 2.0. The format for several clips is [announced, not published](https://midi.org/smf2-container-format-for-data-exchange), so no crate can support it. A similarly named paper in the forum, [MCN-1.0-D1](https://midi.org/wp-content/uploads/wpforo/default_attachments/1715955183-MIDI-20-Container-File-Binary-Format-Specification-draft-1.pdf), is the draft of another company.

### 3.3 Not run because of the licence

These are under the GPL, LGPL or AGPL, whose conditions extend to programs that use the crate.

| Crate | Licence |
|---|---|
| [apres](https://crates.io/crates/apres) | GPL-2.0-or-later |
| [bmidi](https://crates.io/crates/bmidi) | LGPL-3.0 |
| [rameau_midi](https://crates.io/crates/rameau_midi) | AGPL-3.0-or-later |
| [lumino-midi-io](https://crates.io/crates/lumino-midi-io), [-loader](https://crates.io/crates/lumino-midi-loader), [-model](https://crates.io/crates/lumino-midi-model) | AGPL |
| [lx-aura-midi](https://crates.io/crates/lx-aura-midi) | GPL-3.0-or-later |
| [midi-2](https://crates.io/crates/midi-2), [midi-2-protocol](https://crates.io/crates/midi-2-protocol), [midi-2-ci](https://crates.io/crates/midi-2-ci) | AGPL-3.0-only; one line of code each |

### 3.4 Read, not run

| Crate | Why it was not run |
|---|---|
| [vf_audio-midi](https://crates.io/crates/vf_audio-midi) 0.1.0 (2 downloads, MIT or Apache-2.0) | 54 lines with `unsafe`, no repository named. Its reader skips a RIFF wrapper, unknown chunks, extra bytes and a missing End of Track without a warning; its errors name track and byte offset |
| [midi-reader-writer](https://crates.io/crates/midi-reader-writer) 0.1.3, [duet-midi](https://crates.io/crates/duet-midi) 0.4.0, [lyrica](https://crates.io/crates/lyrica) 0.2.1 | they read files with `midly`, so its results apply |
| [ferraus-midi](https://crates.io/crates/ferraus-midi) 0.1.6 (Apache-2.0 or MIT) | a model for editing files, with its own reader; knows RMID; read in part |
| [midia](https://crates.io/crates/midia) 0.1.1 (MIT) | writes files, but does not read them |
| [mkmidilibrary](https://crates.io/crates/mkmidilibrary) 0.4.0 (MIT) | a notation library of 26,890 lines, 19 with `unsafe`; the file code is a small part; read in part |

### 3.5 Libraries in other languages

Not built, not run, and their source was not read for this survey. Licence and dates are from the GitHub API. To call a C or C++ library from Rust you need a C or C++ compiler for every build, and `unsafe` for every call. What several of these libraries do with damaged files is in the [catalogue of faults](faults.md#3-what-existing-readers-do).

| Library | Licence | Last push | Stars | Covers, by its description or its name |
|---|---|---|---:|---|
| [craigsapp/midifile](https://github.com/craigsapp/midifile) | BSD-2-Clause | 2026-12-23 | 904 | files 1.0 |
| [celtera/libremidi](https://github.com/celtera/libremidi) | [BSD-2-Clause, parts MIT](https://github.com/celtera/libremidi/blob/master/LICENSE.md) | 2026-12-25 | 726 | devices, UMP, files 1.0 |
| [Tracktion/choc](https://github.com/Tracktion/choc) | ISC | 2026-12-19 | 870 | files 1.0 among much else |
| [schellingb/TinySoundFont](https://github.com/schellingb/TinySoundFont) (`tml.h`) | MIT | 2026-11-16 | 910 | reading 1.0 for playing |
| [stump/libsmf](https://github.com/stump/libsmf) | BSD, two clauses | 2019-01-28 | 49 | files 1.0 |
| [atsushieno/cmidi2](https://github.com/atsushieno/cmidi2) | MIT | 2026-11-08 | 69 | UMP |
| [midi2-dev/AM_MIDI2.0Lib](https://github.com/midi2-dev/AM_MIDI2.0Lib) | MIT | 2026-09-01 | 74 | UMP, MIDI-CI |
| [sauloverissimo/midi2](https://github.com/sauloverissimo/midi2) | MIT | 2026-12-24 | 24 | UMP |
| [midi2-dev/MIDI2.0Workbench](https://github.com/midi2-dev/MIDI2.0Workbench) | MIT | 2026-10-21 | 90 | "MIDI 2.0 Testing Tool", in JavaScript |
| [atsushieno/ktmidi](https://github.com/atsushieno/ktmidi) | MIT | 2026-05-08 | 104 | files and UMP, in Kotlin |
| [JZZ.midi.SMF](https://github.com/jazz-soft/JZZ-midi-SMF) | MIT | not recorded | not recorded | files 1.0 and clips, in JavaScript; continues after a fault and lists the faults ([catalogue, section 3](faults.md#3-what-existing-readers-do)) |

## 4. How it was tested

One Rust program ran all crates, built in release mode with `overflow-checks = true`. Each crate ran in its own process with at most 6 GB of memory. A panic was caught and counted, and a crate that took more than 2 seconds for a file was stopped and counted as hung.

A small reference reader, written for this test from the standard (RP-001), decides whether a file is sound, irregular or damaged, and what its events are. It and the hand-made files are in the repository at `tests/survey/`; the program that runs the other crates is not.

| Set | Number | Content |
|---|---:|---|
| Sound | 41 | one for each feature of the standard: formats 0, 1, 2; all channel messages; running status; SysEx whole, in parts, and as raw bytes; every meta event; ticks counted in SMPTE frames; unknown chunks; longer header; texts in UTF-8, Latin-1, Shift-JIS |
| Irregular | 14 | tempo 0, nine sharps, a name after the first note, and so on (later refined to 13 in `tests/survey/files.rs` after moving "byte above 127 inside a SysEx" to Damaged) |
| Damaged | 33 | one for each kind of damage, listed in [5.2](#52-which-kinds-of-damage-are-accepted) (34 in `tests/survey/files.rs` after that reclassification) |
| Cuts | 2,405 | the sound files cut after every byte |
| Changed | 1,000,000 | sound files with random changes, seed 20261226 |
| Real recordings | 2,796 | 162 MB; private, so only counts are given here |
| Clips | 15 sound, 11 damaged, 1,184 cuts, 200,000 changed | MIDI Clip Files |
| UMP | 67 defined messages, 400,000 random packets | messages alone, without a file |

**What the test cannot show**

- That a crate never panics: only that these files did not make it panic.
- That the reference reader is always right. It is one reading of the standard. Where the crates disagreed with it, we looked at the smallest examples of the five strongest crates, not at each file.
- Speed: the machine was busy with other work. How fast files are read ([reading-speed.md](reading-speed.md)) and live messages ([delay.md](delay.md)) was measured separately, for some of the crates.

## 5. Results for 1.0 files

### 5.1 One million changed files

By the reference reader 965,356 of them are damaged. The other 34,644 are sound or irregular.

| Crate | panicked | hung | damaged files refused with an error | damaged files accepted without a warning | damaged files accepted with a warning | sound files refused | irregular files refused | sound and irregular files read | written: same events | written: same bytes | written: changed without a warning | written: changed with a warning | written: damaged file | files with an oversized memory request |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| midly | 962 | 0 | 468,134 | 496,260 | 0 | 0 | 0 | 34,644 | 31,830 | 27,572 | 2,679 | 0 | 135 | 0 |
| midly strict | 841 | 0 | 957,344 | 7,171 | 0 | 27 | 571 | 34,046 | 31,830 | 27,572 | 2,216 | 0 | 0 | 0 |
| lumino-midly | 962 | 0 | 468,134 | 496,260 | 0 | 0 | 0 | 34,644 | 31,830 | 27,572 | 2,679 | 0 | 135 | 0 |
| midi_file | 0 | 0 | 951,932 | 13,424 | 0 | 0 | 1,331 | 33,313 | 30,425 | 29,165 | 2,888 | 0 | 0 | 336 |
| zmidi-file | 0 | 0 | 936,394 | 5,371 | 23,591 | 0 | 1,603 | 33,041 | 26,709 | 22,520 | 1,136 | 0 | 0 | 0 |
| tutti-midi-file | 0 | 0 | 952,840 | 71 | 12,445 | 0 | 0 | 34,644 | 28,985 | 618 | 0 | 5,659 | 0 | 0 |
| oxideav-midi | 0 | 0 | 931,850 | 33,506 | 0 | 0 | 0 | 34,644 | 33,504 | 29,631 | 1,140 | 0 | 0 | 0 |
| sim-lib-midi-smf | 0 | 0 | 965,056 | 300 | 0 | 651 | 588 | 33,405 | 30,379 | 26,851 | 3,026 | 0 | 0 | 0 |
| formatkit-audio | 0 | 0 | 965,341 | 15 | 0 | 0 | 2,987 | 31,657 | 27,348 | 23,839 | 4,309 | 0 | 0 | 0 |
| midi_oxide | 0 | 0 | 940,042 | 25,314 | 0 | 0 | 1,057 | 33,587 | 28,461 | 24,628 | 4,276 | 0 | 0 | 18,827 |
| manguebyte-midi | 0 | 0 | 914,092 | 51,264 | 0 | 0 | 518 | 34,126 | 26,218 | 23,435 | 7,908 | 0 | 0 | 0 |
| scriptorium-midi | 0 | 0 | 919,124 | 8 | 46,224 | 635 | 1,461 | 32,548 | 12,747 | 9,242 | 1,477 | 18,324 | 0 | 0 |
| midi-msg | 3,990 | 0 | 909,852 | 51,609 | 0 | 2,523 | 863 | 31,163 | 22,017 | 18,576 | 8,488 | 0 | 658 | 0 |
| oxisound-smf | 0 | 0 | 933,671 | 31,685 | 0 | 1,125 | 15 | 33,504 | 24,633 | 21,086 | 1,787 | 0 | 7,084 | 22,299 |
| midix | 104 | 0 | 874,847 | 90,405 | 0 | 2,399 | 982 | 31,263 | 31,263 | 0 | 0 | 0 | 0 | 0 |
| ghakuf | 17,887 | 0 | 910,158 | 37,342 | 0 | 1,655 | 1,238 | 31,720 | 26,525 | 23,890 | 4,301 | 0 | 894 | 592 |
| miami | 1,798 | 0 | 322,473 | 641,170 | 0 | 9,101 | 2,664 | 22,794 | 20,691 | 20,080 | 2,062 | 0 | 41 | 301,634 |
| nom-midi | 0 | 0 | 954,758 | 10,598 | 0 | 5,822 | 1,257 | 27,565 | 27,565 | 0 | 0 | 0 | 0 | 0 |
| augmented-midi | 485 | 0 | 908,688 | 56,188 | 0 | 689 | 1,604 | 32,346 | 31,442 | 0 | 904 | 0 | 0 | 0 |
| small reader | 0 | 0 | 958,546 | 6,810 | 0 | 16,951 | 6,351 | 11,342 | 11,342 | 0 | 0 | 0 | 0 | 0 |

The files were changed at random, so the numbers compare the crates with each other; they do not say how often this happens with files from real programs. The most important column for a choice is "damaged files accepted without a warning": with such a file your program gets wrong or incomplete data and cannot know it.

How to read the columns:

- **with a warning:** the crate reported at least one change or oddity of the file, not necessarily this fault. `tutti-midi-file` reports the default tempo that it adds to nearly every file, so changes that it does not report can hide in this column; see [section 6](#6-what-the-source-code-shows).
- **written:** what the crate wrote after it had read a sound or irregular file. `zmidi-file` refused to write 5,196 of the files that it had read, `midi_oxide` 850.
- `midix`, `nom-midi`, `augmented-midi` and the small reader were not made to write. For them "same events" means only that they found the right number of events.
- **oversized memory request:** a single request for more than 64 KB plus 64 times the size of the file.
- `rimd` is not in the table: it hangs even on an empty file, and was stopped after 14 attempts.
- The small reader refuses files without a note on purpose, hence its many refused sound files. Of the 6,810 damaged files that it accepted, 4,249 have a last chunk that states more bytes than the file has, and 1,634 an event cut off by the end of its chunk.

**The smallest files that break a crate:**

| Crate | File, in hexadecimal | What happens |
|---|---|---|
| `midly`, with and without `strict`; `lumino-midly` | `4D546864 00000006 0000 0001 803C` | panic, "attempt to negate with overflow", [primitive.rs line 495](https://docs.rs/crate/midly/0.5.3/source/src/primitive.rs#490-505). Without overflow checks it returns an error, as it should |
| `midi-msg` | header, then `4D54726B 00000003 00F001` | panic, slice out of range, [file.rs line 524](https://docs.rs/crate/midi-msg/0.9.0/source/src/file.rs#520-526) |
| `midix` | an SMPTE offset not of 5 bytes | panic by its own [assertion](https://docs.rs/crate/midix/4.0.0-alpha.7/source/src/file/meta/mod.rs#123) |
| `midi_file` | `4D546864 00000006 0000 0001 01E0 4D54726B 0000000B 00 F0 FFFFFF7F 01 00FF2F00` | requests 268,435,455 bytes of memory for a file of 33 bytes, [byte_iter.rs line 314](https://docs.rs/crate/midi_file/0.2.0/source/src/byte_iter.rs#313-314); then returns an error |
| `ghakuf` | the same file | the same request, [reader.rs line 333](https://docs.rs/crate/ghakuf/0.5.6/source/src/reader.rs#330-335) |
| `midly` | header, then a key signature `FF 59` with too few bytes | drops the rest of the track without a warning; with `strict` it returns an error. Known as [issue 32](https://github.com/kovaxis/midly/issues/32) |

### 5.2 Which kinds of damage are accepted

One file for each kind of damage. An x means that the crate accepted the file, without a warning or with one that need not name the fault. An empty cell means that it refused the file with an error. `tutti-midi-file` gave some warning for all its five; `zmidi-file` lets you notice a wrong number of tracks by comparing the number in the header with the tracks.

Three of the 33 kinds are not in the table because all these crates refuse them: an empty file, a header shorter than 6 bytes, and a file without `MThd`.

| Damage | midly | midly strict | midi_file | zmidi-file | tutti-midi-file | oxideav-midi | sim-lib-midi-smf | formatkit-audio | midi_oxide | manguebyte-midi | small reader |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 0 ticks per frame | x | x | x | x |  | x |  |  | x | x |  |
| 3 stray bytes at the end | x |  | x |  |  |  |  |  | x | x | x |
| 65535 tracks declared | x |  |  | x |  | x |  |  |  | x |  |
| End of Track with data | x | x |  | x | x | x |  |  |  | x |  |
| SysEx length beyond its chunk | x |  |  |  |  |  |  |  |  |  |  |
| SysEx length of 256 MB | x |  |  |  |  |  |  |  |  |  |  |
| chunk longer than the file | x |  |  |  |  |  |  |  |  |  | x |
| chunk of 4 GB | x |  |  |  |  |  |  |  |  |  | x |
| data after End of Track | x | x |  |  |  | x |  |  | x | x |  |
| data byte above 127 | x |  | x |  |  |  |  |  |  |  |  |
| division 0 | x | x |  | x |  |  |  |  |  |  |  |
| event cut by the end of its chunk | x |  |  |  |  |  |  |  |  |  |  |
| fewer tracks than declared | x |  |  | x |  | x |  |  |  | x |  |
| file cut before End of Track | x |  |  |  |  |  |  |  |  |  |  |
| file cut inside a note | x |  |  |  |  |  |  |  |  |  |  |
| format 0 with 2 tracks | x |  | x | x |  | x |  |  | x | x | x |
| format above 2 |  |  |  | x | x |  |  |  |  |  |  |
| impossible SMPTE rate |  |  |  |  |  |  |  |  | x | x |  |
| meta length of 256 MB | x |  |  |  |  |  |  |  |  |  |  |
| more tracks than declared | x |  | x | x |  | x |  |  | x | x | x |
| no End of Track | x | x |  |  | x | x |  |  | x | x |  |
| number longer than 4 bytes | x |  |  |  |  |  |  |  |  |  |  |
| second header | x |  | x | x |  | x |  | x | x | x | x |
| status F4 | x |  |  |  |  |  |  |  |  |  |  |
| status F8 | x |  | x |  |  |  | x |  |  |  |  |
| status left out after a SysEx | x |  |  |  |  |  |  |  |  |  |  |
| status left out after a meta event | x |  |  |  |  |  |  |  |  | x |  |
| status left out with none before | x |  |  |  |  |  |  |  |  |  |  |
| tempo of 2 bytes | x | x | x | x | x | x |  |  |  |  |  |
| time signature of 1 byte | x | x | x | x | x | x |  |  |  |  |  |

Of the 2,405 sound files that were cut off, these were accepted without a warning: 1,648 by `midly`; 63 each by `oxideav-midi` and `zmidi-file`; 8 each by `midi_file`, `midi_oxide` and the small reader; none by `midly` with `strict`, `tutti-midi-file`, `sim-lib-midi-smf`, `formatkit-audio`, `oxisound-smf` and `nom-midi`.

### 5.3 The 41 sound and 14 irregular files

The sound files:

| Crate | sound files read | sound files refused | written: same events | written: same bytes | written: changed without a warning | written: changed with a warning | written: damaged file |
|---|---:|---:|---:|---:|---:|---:|---:|
| midly | 41 | 0 | 39 | 34 | 2 | 0 | 0 |
| midly strict | 41 | 0 | 39 | 34 | 2 | 0 | 0 |
| lumino-midly | 41 | 0 | 39 | 34 | 2 | 0 | 0 |
| midi_file | 41 | 0 | 39 | 39 | 2 | 0 | 0 |
| zmidi-file | 41 | 0 | 39 | 34 | 2 | 0 | 0 |
| tutti-midi-file | 41 | 0 | 38 | 1 | 0 | 3 | 0 |
| oxideav-midi | 41 | 0 | 39 | 37 | 2 | 0 | 0 |
| sim-lib-midi-smf | 40 | 1 | 38 | 36 | 2 | 0 | 0 |
| formatkit-audio | 41 | 0 | 38 | 36 | 3 | 0 | 0 |
| midi_oxide | 41 | 0 | 37 | 35 | 4 | 0 | 0 |
| manguebyte-midi | 41 | 0 | 32 | 31 | 9 | 0 | 0 |
| scriptorium-midi | 40 | 1 | 18 | 14 | 2 | 20 | 0 |
| midi-msg | 36 | 5 | 28 | 26 | 7 | 0 | 1 |
| oxisound-smf | 39 | 2 | 28 | 26 | 1 | 0 | 10 |
| midix | 36 | 5 | 36 | 0 | 0 | 0 | 0 |
| ghakuf | 38 | 3 | 32 | 30 | 4 | 0 | 2 |
| miami | 31 | 10 | 29 | 29 | 2 | 0 | 0 |
| nom-midi | 33 | 8 | 33 | 0 | 0 | 0 | 0 |
| augmented-midi | 40 | 1 | 38 | 0 | 2 | 0 | 0 |
| rimd | 32 | 9 | 29 | 27 | 3 | 0 | 0 |
| small reader | 16 | 25 | 16 | 0 | 0 | 0 | 0 |

The irregular files:

| Crate | irregular files read | irregular files refused | written: same events | written: same bytes | written: changed without a warning | written: changed with a warning | written: damaged file | writing refused |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| midly | 14 | 0 | 11 | 10 | 3 | 0 | 0 | 0 |
| midly strict | 13 | 1 | 11 | 10 | 2 | 0 | 0 | 0 |
| lumino-midly | 14 | 0 | 11 | 10 | 3 | 0 | 0 | 0 |
| midi_file | 13 | 1 | 9 | 8 | 4 | 0 | 0 | 0 |
| zmidi-file | 12 | 2 | 4 | 3 | 0 | 0 | 0 | 8 |
| tutti-midi-file | 14 | 0 | 9 | 0 | 0 | 5 | 0 | 0 |
| oxideav-midi | 14 | 0 | 14 | 13 | 0 | 0 | 0 | 0 |
| sim-lib-midi-smf | 13 | 1 | 10 | 9 | 3 | 0 | 0 | 0 |
| formatkit-audio | 9 | 5 | 9 | 8 | 0 | 0 | 0 | 0 |
| midi_oxide | 12 | 2 | 10 | 9 | 0 | 0 | 0 | 2 |
| manguebyte-midi | 13 | 1 | 12 | 11 | 1 | 0 | 0 | 0 |
| scriptorium-midi | 11 | 3 | 3 | 2 | 0 | 8 | 0 | 0 |
| midi-msg | 13 | 1 | 9 | 8 | 4 | 0 | 0 | 0 |
| oxisound-smf | 14 | 0 | 9 | 8 | 2 | 0 | 3 | 0 |
| midix | 13 | 1 | 13 | 0 | 0 | 0 | 0 | 0 |
| ghakuf | 13 | 1 | 10 | 10 | 3 | 0 | 0 | 0 |
| miami | 11 | 3 | 9 | 8 | 2 | 0 | 0 | 0 |
| nom-midi | 12 | 2 | 12 | 0 | 0 | 0 | 0 | 0 |
| augmented-midi | 12 | 2 | 12 | 0 | 0 | 0 | 0 | 0 |
| rimd | 10 | 4 | 10 | 10 | 0 | 0 | 0 | 0 |
| small reader | 5 | 9 | 5 | 0 | 0 | 0 | 0 | 0 |

What the eight strongest lost or changed in the sound files:

| Crate | Lost or changed |
|---|---|
| `midly`, with and without `strict`; `midi_file`; `zmidi-file`; `oxideav-midi` | two things, without a warning: chunks other than `MThd` and `MTrk`, and header bytes after the sixth |
| `formatkit-audio` | the same two, and the time between the last event and End of Track |
| `sim-lib-midi-smf` | extra header bytes; **events at the same tick come in another order**; a file with an unknown chunk is refused |
| `tutti-midi-file` | unknown chunks and extra header bytes; the order of the first meta events; a tempo and a time signature are added to files that have none (40 of 41 files), which it reports |
| `manguebyte-midi` | the same two; SysEx events that begin with F7 become F0 events (3 files); Note On with velocity 0 becomes Note Off (2); texts that are not UTF-8 change (2) |

### 5.4 Real recordings

2,083 files in the first set, 713 in the second. By the reference reader each of them is sound or irregular, none damaged.

First set, 2,083 files:

| Crate | sound and irregular files read | sound files refused | irregular files refused | written: same events | written: same bytes | written: changed without a warning | written: changed with a warning | written: damaged file | writing refused |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| midly | 2,083 | 0 | 0 | 2,083 | 390 | 0 | 0 | 0 | 0 |
| midly strict | 2,083 | 0 | 0 | 2,083 | 390 | 0 | 0 | 0 | 0 |
| lumino-midly | 2,083 | 0 | 0 | 2,083 | 390 | 0 | 0 | 0 | 0 |
| midi_file | 2,083 | 0 | 0 | 2,083 | 396 | 0 | 0 | 0 | 0 |
| zmidi-file | 2,083 | 0 | 0 | 2,068 | 390 | 0 | 0 | 0 | 15 |
| tutti-midi-file | 2,083 | 0 | 0 | 389 | 0 | 1,678 | 16 | 0 | 0 |
| oxideav-midi | 2,083 | 0 | 0 | 2,083 | 6 | 0 | 0 | 0 | 0 |
| sim-lib-midi-smf | 2,083 | 0 | 0 | 201 | 4 | 1,882 | 0 | 0 | 0 |
| formatkit-audio | 2,083 | 0 | 0 | 391 | 2 | 1,692 | 0 | 0 | 0 |
| midi_oxide | 2,083 | 0 | 0 | 2,083 | 6 | 0 | 0 | 0 | 0 |
| manguebyte-midi | 2,083 | 0 | 0 | 1,782 | 2 | 301 | 0 | 0 | 0 |
| scriptorium-midi | 2,083 | 0 | 0 | 389 | 388 | 0 | 1,694 | 0 | 0 |
| midi-msg | 2,083 | 0 | 0 | 2,082 | 6 | 1 | 0 | 0 | 0 |
| oxisound-smf | 2,083 | 0 | 0 | 2,082 | 6 | 0 | 0 | 1 | 0 |
| midix | 2,083 | 0 | 0 | 2,083 | 0 | 0 | 0 | 0 | 0 |
| ghakuf | 2,083 | 0 | 0 | 2,082 | 6 | 1 | 0 | 0 | 0 |
| miami | 4 | 2,064 | 15 | 0 | 0 | 4 | 0 | 0 | 0 |
| nom-midi | 6 | 2,063 | 14 | 6 | 0 | 0 | 0 | 0 | 0 |
| augmented-midi | 2,083 | 0 | 0 | 2,083 | 0 | 0 | 0 | 0 | 0 |
| rimd | 2,082 | 1 | 0 | 2,082 | 6 | 0 | 0 | 0 | 0 |
| small reader | 2,083 | 0 | 0 | 2,083 | 0 | 0 | 0 | 0 | 0 |

Second set, 713 files:

| Crate | sound and irregular files read | sound files refused | irregular files refused | written: same events | written: same bytes | written: changed without a warning | written: changed with a warning | written: damaged file | writing refused |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| midly | 713 | 0 | 0 | 713 | 625 | 0 | 0 | 0 | 0 |
| midly strict | 713 | 0 | 0 | 713 | 625 | 0 | 0 | 0 | 0 |
| lumino-midly | 713 | 0 | 0 | 713 | 625 | 0 | 0 | 0 | 0 |
| midi_file | 713 | 0 | 0 | 713 | 635 | 0 | 0 | 0 | 0 |
| zmidi-file | 713 | 0 | 0 | 273 | 269 | 0 | 0 | 0 | 440 |
| tutti-midi-file | 713 | 0 | 0 | 239 | 0 | 31 | 443 | 0 | 0 |
| oxideav-midi | 713 | 0 | 0 | 713 | 10 | 0 | 0 | 0 | 0 |
| sim-lib-midi-smf | 713 | 0 | 0 | 285 | 9 | 428 | 0 | 0 | 0 |
| formatkit-audio | 713 | 0 | 0 | 239 | 0 | 474 | 0 | 0 | 0 |
| midi_oxide | 713 | 0 | 0 | 713 | 10 | 0 | 0 | 0 | 0 |
| manguebyte-midi | 713 | 0 | 0 | 642 | 0 | 71 | 0 | 0 | 0 |
| scriptorium-midi | 713 | 0 | 0 | 239 | 239 | 0 | 474 | 0 | 0 |
| midi-msg | 713 | 0 | 0 | 713 | 10 | 0 | 0 | 0 | 0 |
| oxisound-smf | 713 | 0 | 0 | 713 | 10 | 0 | 0 | 0 | 0 |
| midix | 713 | 0 | 0 | 713 | 0 | 0 | 0 | 0 | 0 |
| ghakuf | 713 | 0 | 0 | 713 | 10 | 0 | 0 | 0 | 0 |
| miami | 10 | 272 | 431 | 0 | 0 | 10 | 0 | 0 | 0 |
| nom-midi | 10 | 272 | 431 | 10 | 0 | 0 | 0 | 0 | 0 |
| augmented-midi | 713 | 0 | 0 | 713 | 0 | 0 | 0 | 0 | 0 |
| rimd | 713 | 0 | 0 | 713 | 10 | 0 | 0 | 0 | 0 |
| small reader | 713 | 0 | 0 | 713 | 0 | 0 | 0 | 0 | 0 |

- `midly`, `lumino-midly`, `midi_file`, `oxideav-midi` and `midi_oxide` returned every event of all 2,796 files as the reference reads them.
- `sim-lib-midi-smf` puts events of the same tick into another order in 2,310 of the 2,796 files. `formatkit-audio` moves End of Track in 2,166. `zmidi-file` reads 455 files that it then refuses to write.
- `tutti-midi-file` writes the track name before the Channel Prefix that preceded it, in 1,675 files, and moves another of the first events in 34 more. It does not report this, because it regards such a move as correct ([read.rs line 456](https://github.com/tutti-audio/tutti-midi-spec/blob/0d72a718d2732fadea0d59293ca6cb2ac4a3b4c7/crates/tutti-midi-file/src/smf/read.rs#L456)).
- "Same bytes" is rare in the first set even where every event is the same, because crates differ in whether they leave out repeated status bytes (running status). `midi_file` remembers whether the file did. Why the other files differ was not examined.

### 5.5 RMID

`midly`, with and without `strict`, and `lumino-midly` read the MIDI file inside a RIFF file. `miami` accepts the file, but requests 771,751,936 bytes of memory for its 54 bytes. All others refuse it. None of the crates that we ran writes RMID.

## 6. What the source code shows

This is from reading the code, in addition to the tests. The tests of each crate were counted (`#[test]`), not run.

| Crate | What it drops or changes | What an error tells you | Limits, and panics left in the code | Tests; fuzzing |
|---|---|---|---|---|
| `midly` | [ends a damaged track without a warning](https://docs.rs/crate/midly/0.5.3/source/src/smf.rs#762-771) and [takes the rest of the file for a chunk that is too long](https://docs.rs/crate/midly/0.5.3/source/src/smf.rs#450-461) unless `strict`; [unknown chunks ignored](https://docs.rs/crate/midly/0.5.3/source/src/smf.rs#470-471) always | the kind of fault, not where | the panic of [5.1](#51-one-million-changed-files); `unsafe` in `arena.rs`, `primitive.rs` and `smf.rs` | 13; no fuzzing |
| `midi_file` | [unknown chunks and extra header bytes](https://docs.rs/crate/midi_file/0.2.0/source/src/lib.rs#264-280) skipped; data bytes above 127 accepted | kind and "around byte n" | requests as much memory as a length in the file says | 22; none |
| `zmidi-file` | [unknown chunks skipped](https://docs.rs/crate/zmidi-file/0.1.0-alpha.1/source/src/smf_reader.rs#108-130); comparing the number of tracks is left to the caller | [the kind, not where](https://docs.rs/crate/zmidi-file/0.1.0-alpha.1/source/src/smf_format.rs#34-60) | none found outside the tests; borrows from the file, allocates nothing | 75, and random tests; [a script for fuzzing](https://github.com/Zetaohm/zetaohm-midi) |
| `tutti-midi-file` | adds tempo and time signature ([defaults.rs](https://github.com/tutti-audio/tutti-midi-spec/blob/0d72a718d2732fadea0d59293ca6cb2ac4a3b4c7/crates/tutti-midi-file/src/smf/defaults.rs#L65-L68)), moves or drops [misplaced first events](https://github.com/tutti-audio/tutti-midi-spec/blob/0d72a718d2732fadea0d59293ca6cb2ac4a3b4c7/crates/tutti-midi-file/src/smf/opening.rs#L44-L125), both reported by `read_changes()`; not reported: unknown chunks, extra header bytes, a [missing End of Track](https://github.com/tutti-audio/tutti-midi-spec/blob/0d72a718d2732fadea0d59293ca6cb2ac4a3b4c7/crates/tutti-midi-file/src/smf/read.rs#L565) | kind, track, byte | a few `expect` on values the code has just made | 299; 19 fuzzing targets, run daily |
| `oxideav-midi` | [unknown chunks and a wrong number of tracks](https://docs.rs/crate/oxideav-midi/0.0.6/source/src/smf.rs#9396-9428) are accepted without a warning; so are data after End of Track and a missing End of Track | a text with values, not where | at most [1,000,000 events in a file](https://docs.rs/crate/oxideav-midi/0.0.6/source/src/smf.rs#74): a longer one is refused | 1,034; fuzzing of 1.0 files, clips and UMP |
| `sim-lib-midi-smf` | [sorts the events of a track](https://docs.rs/crate/sim-lib-midi-smf/0.4.0/source/src/model.rs#353-371); accepts F1 to F3, F6, F8 and others as raw events | kind and byte | [limits for everything](https://docs.rs/crate/sim-lib-midi-smf/0.4.0/source/src/limits.rs#32-38), set by the caller; [any chunk but `MTrk` refused](https://docs.rs/crate/sim-lib-midi-smf/0.4.0/source/src/reader.rs#94-98) | 25; none |
| `formatkit-audio` | [End of Track is always written at time 0 after the last event](https://docs.rs/crate/formatkit-audio/0.2.5/source/src/smf.rs#599); unknown chunks skipped, as documented | kind and value, in some cases where | limits set by the caller | 36; none |
| `manguebyte-midi` | [texts forced into UTF-8](https://docs.rs/crate/manguebyte-midi/0.2.0/source/src/file.rs#469-470); running status continues after a meta event | the kind, not where | [writing panics above 65,535 tracks](https://docs.rs/crate/manguebyte-midi/0.2.0/source/src/file.rs#293) | 179; none, [proposed in request 71](https://github.com/alessonqueirozdev-hub/manguebyte/pull/71) |
| `midi_oxide` | texts that are not UTF-8 [changed](https://docs.rs/crate/midi_oxide/0.2.1/source/src/reader.rs#314); data after End of Track dropped | the kind, not where | requests memory for the [stated number of tracks](https://docs.rs/crate/midi_oxide/0.2.1/source/src/reader.rs#56) | 25; none |
| `midi-msg` | [SMPTE divisions are read from the wrong bits](https://docs.rs/crate/midi-msg/0.9.0/source/src/file.rs#246-257), so all four sound files with them are refused; SysEx it does not know is lost on writing | the kind | two slices can go out of range | 67; none |
| `oxisound-smf` | writes damaged files: 6 of the sound ones with SysEx, 4 with SMPTE divisions | not looked at | requests memory for the stated number of tracks | not counted |

**Ticks to seconds.** A tempo map that converts ticks to seconds is in `tutti-midi-file` ([sequence.rs](https://github.com/tutti-audio/tutti-midi-spec/blob/0d72a718d2732fadea0d59293ca6cb2ac4a3b4c7/crates/tutti-midi-file/src/smf/sequence.rs#L134)), `oxideav-midi` ([smf.rs](https://docs.rs/crate/oxideav-midi/0.0.6/source/src/smf.rs#6570)), `sim-lib-midi-smf` ([model.rs](https://docs.rs/crate/sim-lib-midi-smf/0.4.0/source/src/model.rs#254)), `manguebyte-midi` ([file.rs](https://docs.rs/crate/manguebyte-midi/0.2.0/source/src/file.rs#323)) and `midi_oxide` ([timing.rs](https://docs.rs/crate/midi_oxide/0.2.1/source/src/timing.rs#230)). We found none by name in `midly`, `midi_file`, `zmidi-file` and `formatkit-audio`. Their results were not checked.

## 7. Results for MIDI 2.0

### 7.1 The Clip File

| | tutti-midi-file | oxideav-midi | zmidi-file | midi2-tools | midi2-clip |
|---|---:|---:|---:|---:|---:|
| 15 sound clips: read | 15 | 15 | 15 | 15 | **panic** |
| of these: the same events after writing | 14 | 15 | 14 (a) | 15 | nothing was read |
| of these: the same bytes after writing | 11 | 13 | 2 | 15 | nothing was read |
| 11 damaged clips: accepted | 0 | 2 | 5 | 8 | panic |
| 1,184 clips cut off: accepted | 0 | 0 | 109 | 143 | panic |
| 200,000 changed clips: panicked | 0 | 0 | 0 | 0 | 184,799 |
| of these: damaged, accepted without a warning | 4,067 (b) | 5,688 | 49,206 | 82,948 | nothing was read |
| of these: sound, refused | 673 | 2,274 | 0 | 0 | nothing was read |
| of these: sound, changed on writing | 9,327 (b) | 515 | 7,180 | 0 | nothing was read |

(a) Our test did not hand the profiles (Set Profile On messages) to the writer of `zmidi-file`. Whether the crate would write them was not tried.
(b) The smallest examples have two time stamps in a row, or a Utility message of undefined status. `tutti-midi-file` drops both, and the jitter reduction clock, as padding, and [says so in its documentation](https://github.com/tutti-audio/tutti-midi-spec/blob/0d72a718d2732fadea0d59293ca6cb2ac4a3b4c7/crates/tutti-midi-file/src/clip/file.rs#L147). We did not settle whether the standard allows them in a file.

- `oxideav-midi` accepted a clip with 0 ticks per quarter note, and one with two tempos before its start.
- `zmidi-file` accepted clips without an end, without a start, with two starts, with two tempos and with 0 ticks. Three of these five it then refuses to write.
- `midi2-tools` checks only that the packets are complete.

### 7.2 The messages

| | manguebyte-midi | zmidi-ump | oxideav-midi | tutti-ump | midi2 | midi20 |
|---|---:|---:|---:|---:|---:|---:|
| 67 defined messages: the same words after reading and writing | 67 | 67 | 67 | 66 | 58 | 48 |
| 400,000 random packets: panicked | 0 | 0 | 0 | 0 | 0 | 109,624 |

- `midi2` refuses single packets of a longer SysEx on purpose, does not support Mixed Data Sets ([issue 14](https://github.com/midi2-dev/bl-midi2-rs/issues/14)), and returned one word of four for Function Block Discovery. It calls itself ["still in early development"](https://github.com/midi2-dev/bl-midi2-rs).
- `midi20` panics on 19 of the 67 messages when their status is asked for ([channel1.rs line 195](https://docs.rs/crate/midi20/0.2.0/source/src/message/channel1.rs#195)).
- On random packets most crates also clear reserved bits. These differences were not examined one by one.

## 8. Maintenance

"24, 2" means 24 in all, of which 2 are still open.

| Project | Authors, commits | Issues in all, still open | Pull requests in all, still open | Notes |
|---|---|---|---|---|
| [midly](https://github.com/kovaxis/midly) | 7, 97 | 24, 2 | 10, 3 | The owner confirmed [issue 32](https://github.com/kovaxis/midly/issues/32); the [fix, request 33](https://github.com/kovaxis/midly/pull/33), has no comment and is not merged |
| [midi_file](https://github.com/webern/midi_file) | 3, 83 | 22, 0 | 16, 0 | |
| [midi-msg](https://github.com/AlexCharlton/midi-msg) | 9, 157 | 12, 0 | 20, 1 | |
| [zetaohm-midi](https://github.com/Zetaohm/zetaohm-midi) | 1, 95 | 2, 0 | not recorded | one published version, an alpha |
| [tutti-midi-spec](https://github.com/tutti-audio/tutti-midi-spec) | 1, 830 | 0, 0 | 11 in all; open ones not recorded | all commits were made within two weeks; nothing published; needs Rust 1.100 and another Git repository pinned to a commit |
| [oxideav-midi](https://github.com/OxideAV/oxideav-midi) | 2, 148 | 0, 0 | 8 in all; open ones not recorded | |
| [manguebyte](https://github.com/alessonqueirozdev-hub/manguebyte) | 4, 567 | 26, 14 | 49, 14 | 13 of the open issues have no comment; none is about files |
| [midi_oxide](https://github.com/Discordanian/midi_oxide) | 1, 14 | 0, 0 | not recorded | |
| [formatkit](https://github.com/JidouGhost-TL/formatkit) | not looked up | 0, 0 | not recorded | |
| [sim-music](https://github.com/sim-nest/sim-music) | not looked up | 0, 0 | 39, 3 | |
| [midi2](https://github.com/midi2-dev/bl-midi2-rs) | 8, 683 | 14, 8 | 74, 2 | 4 of the open issues have no comment |

Not looked up: `midix` and `oxisound-smf`.

## 9. How the crates were found

We searched [crates.io](https://crates.io/) through its API with the words midi, smf, "standard midi file", ump, "midi 2.0", "universal midi packet", rmid, "midi clip", midi parser, sequencer and others. This gave 1,995 different crates, of which 415 name MIDI, SMF or UMP. We downloaded 870 and searched their source for the marks of MIDI files (`MTrk`, `MThd`, `SMF2CLIP`), for UMP and for the use of `midly`; 217 have at least one of them. On GitHub the same words gave 187 repositories.

- The crates that are not on this page were left out because their source has none of these marks, or because they are players, editors or other programs whose file code is not offered as a library, or read files with `midly`. The repositories were judged by their description only.
- About 60 further crates do not name MIDI but contain code for MIDI files (programs for notation, players, studios). They use `midly` or a private reader, and were not read.
- GitLab had no library for MIDI files. Codeberg refused the search, so it was not searched.
