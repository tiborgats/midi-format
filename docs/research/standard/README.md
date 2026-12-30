# The MIDI standard, 1.0 and 2.0: reference tables

These pages list what the MIDI standard defines: every message, every byte of the file formats, and the places where the documents are unclear. They are for people who work on this crate, or who want to check it against the standard. To use the crate you do not need them.

The documents of the standard are copyrighted, so no copy is in this repository; each page links its sources.

## 1. The pages

| Page | Content | Source |
|---|---|---|
| [documents.md](documents.md) | every valid document of the standard: number, edition, date, where to get it | lists and title pages |
| [smf.md](smf.md) | Standard MIDI Files (`.mid`) byte by byte, texts and lyrics, RMID (`.rmi`), XMF | original (RP-001 in English and Japanese); FF 21 second-hand |
| [clip-file.md](clip-file.md) | MIDI Clip File (`.midi2`); what is known of the container file | original; container and forum answers second-hand |
| [messages-midi1.md](messages-midi1.md) | messages of MIDI 1.0: channel and system messages, controllers, registered parameters, manufacturer numbers | original |
| [piano-profile.md](piano-profile.md) | the Piano Profile: velocities and dynamics, pedals, its messages; its reference files | original; files examined by us |
| [sysex.md](sysex.md) | every universal System Exclusive message, with MIDI Time Code, Show Control, Machine Control and MIDI-CI | original; Machine Control by text recognition from a scan |
| [ump.md](ump.md) | every message of MIDI 2.0 (Universal MIDI Packets), reserved ones included | original |
| [translation.md](translation.md) | converting messages from MIDI 1.0 to 2.0 and back, scaling of values, test values | original, recomputed |
| [ambiguities.md](ambiguities.md) | gaps and contradictions in the standard, and how other programs handle them | gaps original; others second-hand |
| [crate-scope.md](crate-scope.md) | what this crate contains and what it leaves out | our own decisions |

**Where a statement comes from.** *Original*: we read the document itself. *Second-hand*: from a web page, a forum or the source code of a program. *Own*: calculated or compared by us. "Not mentioned" means that the documents that we read do not say it.

**Left out on purpose:** the data fields inside Machine Control (110 pages), the sound tables of General MIDI, the inner structure of DLS and XMF, the JSON data of Property Exchange, the transports (USB, Bluetooth, network), and the names of about 850 manufacturers. None of them is needed to read or write a complete MIDI file.

## 2. Words and abbreviations

| Word | Meaning |
|---|---|
| shall, should, may | In the documents of MIDI 2.0: mandatory, recommended, optional. The older documents do not define such words; there our tables say "must" and "should" as the text does |
| reserved | Has no meaning yet. Do not write it |
| MIDI Association, AMEI | The two publishers of the standard, in the USA and in Japan |
| M1 | *MIDI 1.0 Detailed Specification*, version 4.2.1 |
| RP-nnn, CA-nnn, M2-nnn | Numbers of documents: recommended practice, addition to MIDI 1.0 (confirmation of approval), document of MIDI 2.0. All are listed in [documents.md](documents.md) |
| SMF | Standard MIDI File, `.mid`. The Clip File is also called SMF2 |
| Tick, division | The unit of time in a file, and the header field that says how long it is |
| SysEx | System Exclusive message: `F0`, data, `F7` |
| MSB, LSB | The more and the less significant part of a number that needs two or more bytes |
| RPN, NRPN | Registered parameter (defined by the standard) and non-registered parameter (defined by the manufacturer) |
| MTC | MIDI Time Code |
| UMP | Universal MIDI Packet: the form of all messages of MIDI 2.0, in packets of 4 to 16 bytes |
| MT | Message type: the first four bits of a packet |
| Group | A set of 16 channels in MIDI 2.0. There are 16 groups |
| DCS, DCTPQ | *Delta Clockstamp* and *Delta Clockstamp Ticks Per Quarter Note*: the packets for the time in a Clip File |
| JR | Jitter reduction: time stamps for live messages of MIDI 2.0 |
| MIDI-CI | MIDI Capability Inquiry: messages with which two devices find out what they can do |
| MUID | The random number that identifies a device in MIDI-CI |
| Profile, Property Exchange | Two parts of MIDI-CI: a named set of rules that a device can follow (for example the Piano Profile), and the exchange of settings as JSON |
| MPE | MIDI Polyphonic Expression: each note gets a channel of its own, so that it can be bent separately |
| DLS, XMF | File formats for sounds, and for MIDI files together with sounds |

## 3. The most important findings

1. **MIDI 2.0 has one published file format,** the Clip File: a single sequence without tracks. A format for several tracks is announced, but not published. For a piece with tracks, format 1 of the Standard MIDI File is still the only standard.
2. **The Clip File has no message for markers, cue points, track names, program names and device names,** and no rule for its default tempo. Converting a `.mid` to a clip loses these texts.
3. **For texts beyond ASCII a `.mid` does not state the encoding.** Texts *should* be printable ASCII, and the copyright is so by definition. The meaning of bytes above 127 is not defined, except for lyrics (RP-026).
4. **`FF 21`, the port event that is in many files, is in no official document.**
5. **Programs disagree about running status after SysEx and meta events,** which the standard forbids: of the three programs that we looked at, two accept it and one stops.
6. **Some printed examples are wrong** (the tuning table of the English edition 4.2.1, the sizes in the RMID example, a scaling table). They are listed in [ambiguities.md](ambiguities.md) and in [piano-profile.md](piano-profile.md) section 13, with the right value where it can be calculated.
7. **The Piano Profile (version 1.0) gives the first official numbers for two musical questions:** which velocities are *pp* or *forte* (MIDI 1.0 only calls 64 a *mezzo-forte*), and which pedal values are the half pedal (40 to 88). They are valid only for devices that follow the profile. It changes nothing in the file formats.

## 4. Documents that we do not have

| Document | Used instead | What may be missing here | Where to get it |
|---|---|---|---|
| **MIDI Project Container File** (successor of format 1) | the Association's announcement | everything: it is **not published**. Drafts only for corporate members | [page](https://midi.org/smf2-container-format-for-data-exchange) |
| General MIDI 1 Developer Guidelines | nothing | advice for manufacturers of instruments, no messages | [page](https://midi.org/general-midi-level-1-developer-guidelines), free account |
| XMF in one volume (xmf-12) | the documents of its parts | nothing | [free account](https://midi.org/extensible-music-format-xmf) |
| MIDI-CI 1.1a (outdated) | 1.2.1 | history only | [free account](https://midi.org/midi-ci-version-1-1a) |
| RP-051 ISMC | only its cover letter | its content | not found on any open page |
| IEC 63035:2017, abridged MIDI 1.0 | the MIDI 1.0 specification itself | nothing expected | [IEC](https://webstore.iec.ch/en/publication/31626), CHF 260 |

RP-038, M2-110 and M2-114 are in no list; whether they exist is not known.

Some pages of the MIDI Association ask for an account; the individual account is free ([join](https://midi.org/join-now)). With such an account we got RP-001 in English, the Piano Profile with its guide and reference files, MPE 1.1, MIDI Tuning (updated) and Network MIDI 2.0 version 1.0.1. The last one describes a transport and was not studied.

## 5. How the tables were checked

- The scaling formulas were run over all 7-bit and 14-bit values, and the printed examples recalculated.
- The lengths in the example files of RP-001 and the sizes in the RMID example were added up.
- The numbers of controllers and universal messages were compared with the web tables of the MIDI Association.
- The English edition of RP-001 was compared with the Japanese one, line by line; the differences are at the top of [smf.md](smf.md).
- Piano Profile: the velocity table, the formulas and the printed examples were recalculated, and the seven reference MIDI files examined byte by byte.
- The frequency table of the updated MIDI Tuning document was recalculated.
