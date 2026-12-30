# Universal MIDI Packet: every message of MIDI 2.0

Part of [the reference tables of the MIDI standard](README.md), which also explain the abbreviations. A MIDI 2.0 message is a packet of one to four 32-bit words; this page gives the layout of every message.

Source, read in the original: **M2-104-UM, Universal MIDI Packet (UMP) Format and MIDI 2.0 Protocol, version 1.1.2** ([AMEI copy](https://amei-music.github.io/midi2.0-docs/amei-pdf/M2-104-UM_v1-1-2_UMP_and_MIDI_2-0_Protocol_Specification.pdf)). "§" is a section, "App." an appendix, "Fig."/"Tab." a figure or table of that document unless another is named. A number in brackets, such as (4), is a count of bits. The fields are listed from the most significant bit on.

Everything not defined is **reserved**: senders shall not use it and shall write zero, receivers shall not rely on the zero (§2.1.3).

## 1. The packet

| Fact | Where | Force |
|---|---|---|
| A packet is one, two, three or four 32-bit words. It holds one whole message, or one part of a longer data message, and nothing else | §2.1 | shall |
| The first 4 bits of the first word are the Message Type (MT). It alone determines the size | §2.1.2, Tab. 4 | shall |
| Groups 0–15 are shown to people as 1–16. Each has its own 16 channels, so 256 channels in all | §2.1.2 | shall |
| MT 0 and MT F have no group; a future type may or may not have one | §2.1.2 | a statement, not a rule |
| Byte order is *not* defined by this document; the file format or the transport defines it (the Clip File: big endian) | §2.1.1; M2-116 §3 | a statement, not a rule |
| There is no running status | App. J.1 | a statement, not a rule |
| Text is UTF-8, normalised to NFC, without a byte order mark, except where a message says otherwise | §1.8 | shall (the mark) |

| MT | Bits | Words | Content | State |
|---|---|---|---|---|
| 0 | 32 | 1 | Utility | defined, no group |
| 1 | 32 | 1 | System Common and System Real Time | defined |
| 2 | 32 | 1 | MIDI 1.0 channel voice | defined |
| 3 | 64 | 2 | Data: System Exclusive, 7-bit | defined |
| 4 | 64 | 2 | MIDI 2.0 channel voice | defined |
| 5 | 128 | 4 | Data: System Exclusive 8, Mixed Data Set | defined |
| 6, 7 | 32 | 1 | not defined | reserved, but the size is defined |
| 8, 9, A | 64 | 2 | not defined | reserved, but the size is defined |
| B, C | 96 | 3 | not defined | reserved, but the size is defined |
| D | 128 | 4 | Flex Data | defined |
| E | 128 | 4 | not defined | reserved, but the size is defined |
| F | 128 | 4 | UMP Stream | defined, no group |

Because the sizes of the reserved types are fixed, a reader can keep a packet that it does not know, and continue after it (§2.1.4).

**Which types go with which protocol.** MIDI 1.0 protocol in UMP: types 0, 1, 2, 3, 5, D, F, never 4 (§3.2.1). MIDI 2.0 protocol: types 0, 1, 3, 4, 5, D, F, never 2 (§3.3.1). Within one group, types 2 and 4 shall not both be used (§7.4). There is one exception for live connections: a function block that represents a MIDI 1.0 port may stay with MIDI 1.0 while the endpoint uses 2.0 (§6.2, §7.1.6.2).

## 2. MT 0: Utility (§7.2, App. F Tab. 26)

Layout: MT (4) · reserved (4) · status (4) · data (20).

| Status | Message | Data | Rules |
|---|---|---|---|
| 0 | NOOP | 20 bits zero | §7.2.1 |
| 1 | JR Clock | 4 reserved, 16 bits sender time | unit 1/31250 s (32 µs); wraps after 2.09712 s; shall be sent at least every 250 ms (§7.2.2.1) |
| 2 | JR Timestamp | 4 reserved, 16 bits sender time | gives the time of the messages that follow, until the next one; simultaneous messages may share one (§7.2.2.2) |
| 3 | Delta Clockstamp Ticks Per Quarter Note (DCTPQ) | 4 reserved, 16 bits | 1–65,535; 0 is reserved (§7.2.3.1) |
| 4 | Delta Clockstamp (DCS) | 20 bits: ticks since the last event | 0–1,048,575 (§7.2.3.2) |
| 5–F | reserved | not defined | not defined |

JR messages belong to a live connection; DCTPQ and DCS belong to files, and most receivers ignore them on a connection. No document that we read says whether JR messages are allowed in a Clip File (see [ambiguities](ambiguities.md)).

## 3. MT 1: System Common and System Real Time (§7.6, Tab. 17)

Layout: MT · group · status byte (8) · data byte 1 · data byte 2. Unused bytes are zero.

| Status | Message | Data |
|---|---|---|
| F0 | reserved (System Exclusive uses MT 3) | not defined |
| F1 | MIDI Time Code quarter frame | `0nnndddd` |
| F2 | Song Position Pointer | LSB, then MSB (7 bits each) |
| F3 | Song Select | `0sssssss` |
| F4, F5 | reserved | not defined |
| F6 | Tune Request | none |
| F7 | reserved | not defined |
| F8 | Timing Clock | none |
| F9 | reserved | not defined |
| FA / FB / FC | Start / Continue / Stop | none |
| FD | reserved | not defined |
| FE | Active Sensing | none |
| FF | Reset | none |

## 4. MT 2: MIDI 1.0 channel voice (§7.3)

Layout: MT · group · opcode (4) · channel (4) · byte · byte. The bytes are those of MIDI 1.0 unchanged. Two-byte messages leave the last byte zero.

| Opcode | Message | Bytes |
|---|---|---|
| 8 | Note Off | note, velocity |
| 9 | Note On | note, velocity (0 still means Note Off) |
| A | Poly Pressure | note, pressure |
| B | Control Change | index, value |
| C | Program Change | program, 0 |
| D | Channel Pressure | pressure, 0 |
| E | Pitch Bend | LSB, MSB |
| 0–7, F | reserved | not defined |

## 5. MT 4: MIDI 2.0 channel voice (§7.4, App. F Tab. 30, App. G)

Word 1: MT · group · opcode (4) · channel (4) · index (16). Word 2: data (32). "r" is a reserved bit.

| Opcode | Message | Index field | Data word | Translates to 1.0 |
|---|---|---|---|---|
| 0 | Registered Per-Note Controller | r note (7), controller (8) | 32-bit value | no |
| 1 | Assignable Per-Note Controller | r note, controller (8) | 32-bit value | no |
| 2 | Registered Controller (RPN) | r bank (= RPN MSB), r index (= RPN LSB) | 32-bit value | yes |
| 3 | Assignable Controller (NRPN) | r bank, r index | 32-bit value | yes |
| 4 | Relative Registered Controller | r bank, r index | two's complement, 32 bits | no |
| 5 | Relative Assignable Controller | r bank, r index | two's complement, 32 bits | no |
| 6 | Per-Note Pitch Bend | r note, reserved | unsigned, centre 0x80000000 | no |
| 7 | reserved | not defined | not defined | not defined |
| 8 | Note Off | r note, attribute type (8) | velocity (16), attribute (16) | yes |
| 9 | Note On | r note, attribute type (8) | velocity (16), attribute (16) | yes |
| A | Poly Pressure | r note, reserved | 32-bit value | yes |
| B | Control Change | r index, reserved | 32-bit value | yes |
| C | Program Change | reserved (8), option flags (8; lowest bit B = bank valid) | r program (8), reserved (8), r bank MSB (8), r bank LSB (8) | yes |
| D | Channel Pressure | reserved (16) | 32-bit value | yes |
| E | Pitch Bend | reserved (16) | unsigned, centre 0x80000000 | yes |
| F | Per-Note Management | r note, option flags (8; D = bit 1, S = bit 0) | reserved | no |

Rules of single messages:

| Message | Rule | Where, force |
|---|---|---|
| Note On | Velocity 0 is a real, sounding Note On and **not** a Note Off | §7.4.2 |
| Attribute type 0 | no attribute; the attribute is sent as 0 and ignored | §7.4.14, shall |
| Attribute type 1 | manufacturer specific, and also "type unknown" | §7.4.14 |
| Attribute type 2 | defined by the active MIDI-CI Profile | §7.4.14 |
| Attribute type 3 | pitch 7.9: 7 bits semitone, 9 bits fraction; the note number is then only an index; for this one note | §7.4.14, §7.4.15.3 |
| Attribute types 4–FF | reserved in this document. The Piano Profile gives **4** a meaning: speed of the key ([piano-profile.md](piano-profile.md) section 3). [M2-123](https://amei-music.github.io/midi2.0-docs/amei-pdf/M2-123-UM_v1-0_Note-On_Orchestral_Articulation_Profile.pdf) version 1.0 gives **10–17** a meaning while its Profile is switched on: 10 core sounds, sustains and strikes · 11 staccatos and shorts · 12 trills and repeats on one note · 13 trills over an interval · 14 further sustained colours · 15 gestures of pitch and loudness · 16 scales, runs, arpeggios · 17 effects and noises | Tab. 8 |
| Per-Note Management | D = 1 detaches the sounding notes of that number from per-note controllers; S = 1 sets the controllers to their defaults; both: detach first, then reset; neither: no function | §7.4.5 |
| Control Change 6, 38, 98–101 | senders should use Registered/Assignable Controllers instead | §7.4.6, should |
| Control Change 0, 32 | senders should use Program Change with B = 1 instead; receivers should ignore 0, 6, 32, 38, 98–101 | §7.4.6, should |
| Control Change 88 | shall not be used for high-resolution velocity | §7.4.6, shall |
| Control Change 84, 126 | value (source note; number of channels) in the top 7 bits; the other 25 are ignored | §7.4.6.1, shall |
| RPN 0/0 pitch bend range | semitones in the top 7 bits, cents in the next 7; 18 ignored | §7.4.7.1 |
| RPN 0/2, 0/3, 0/4, 0/6 | value in the top 7 bits; 25 ignored (coarse tuning, tuning program, tuning bank, MPE configuration) | §7.4.7.1 |
| RPN 0/7 | sensitivity of Per-Note Pitch Bend, fixed point 7.25 in units of 100 cents; no function in MIDI 1.0; receivers shall take the 7 whole bits | §7.4.13 |
| Program Change | B = 0: the bank stays, and the bank bytes are sent as zero; B = 1: first the bank, then the program | §7.4.9 |

**Registered Per-Note Controllers** (App. A, Tab. 22): 1 modulation · 2 breath · 3 pitch 7.25 (absolute, 7 bits semitone and 25 bits fraction; persists; at least 9 fraction bits recommended) · 7 volume · 8 balance · 10 pan · 11 expression · 70 sound variation · 71 timbre/harmonic intensity · 72 release time · 73 attack time · 74 brightness · 75 decay time · 76 vibrato rate · 77 vibrato depth · 78 vibrato delay · 79 undefined sound controller 10 · 91 reverb send · 92 effects 2 depth · 93 chorus send · 94 effects 4 depth · 95 effects 5 depth. All others (0, 4–6, 9, 12–69, 80–90, 96–255) are reserved here; M2-123 §8.2 uses 12 for the playing position while its Profile is on, M2-126 §8.4 uses 13, 14, 15 for the position of key, hammer, damper ([piano-profile.md](piano-profile.md) section 6).

**What decides the pitch of a note** (§7.4.15), the first that is present: attribute 3 of the Note On; Registered Per-Note Controller 3; an earlier MIDI Tuning message; the note number. Channel tuning (RPN 1, 2), Pitch Bend and Per-Note Pitch Bend are added on top.

**Reset All Controllers** does not touch per-note controllers or Per-Note Pitch Bend (App. B.2). Channel mode messages act within one group only (App. B.1).

## 6. MT 3: System Exclusive with 7-bit data (§7.7, App. E)

Layout: MT · group · status (4) · number of bytes (4) · 6 data bytes.

| Status | Meaning |
|---|---|
| 0 | complete message in one packet |
| 1 | start |
| 2 | continue (any number of them) |
| 3 | end |
| 4–F | not defined, so reserved |

- The number of bytes is 0–6. A start or continue packet may hold fewer than 6 and this does not end the message.
- F0 and F7 are not stored. The manufacturer number is in the first data bytes, as in MIDI 1.0.
- A complete or a start packet with 0 bytes is in the table, but marked as not valid today, because every message needs a manufacturer number (App. E.1, note to Tab. 24).
- Between start and end, the same group may have only its own continue packets and System Real Time messages (shall). Any other packet on the group ends the message. Packets without a group and packets of other groups may come between (§7.7.1).

## 7. MT 5: System Exclusive 8 and Mixed Data Set (§7.8–7.10)

**System Exclusive 8.** Layout: MT · group · status (4) · number of bytes (4) · stream id (8) · 13 data bytes. Status 0 complete, 1 start, 2 continue, 3 end.

- The number of bytes counts the stream id: 1–14. Zero is not valid. 15 (F) only in an end packet: the message was aborted, and the data before it cannot be trusted. An end packet with 1 byte says that the data before it are good (§7.8.1).
- A device with a single stream uses stream id 0; several streams only up to the number the receiver declares.
- The data begins with a 16-bit manufacturer number, then device id and the sub-ids if they apply.
- Any other messages may come between its packets.

**Mixed Data Set.** A set consists of chunks; a chunk is a header packet and its payload packets.

| Packet | Word 1 | Word 2 | Word 3 | Word 4 |
|---|---|---|---|---|
| Header, status 8 | MT · group · 8 · set id (4) · number of valid bytes in this chunk (16) | number of chunks (16) · number of this chunk (16) | manufacturer (16) · device (16) | sub-id 1 (16) · sub-id 2 (16) |
| Payload, status 9 | MT · group · 9 · set id (4) · payload | payload | payload | payload |

- The valid bytes include the 16 of the header. The last payload is padded with zeros.
- Chunks count from 1. Number of chunks 0 = not known; the last chunk then declares it. The set ends when the two are equal. "Number of this chunk" 0 in a last chunk: the data before it cannot be trusted (§7.9.1).
- Device FFFF is "all devices", as 7F in MIDI 1.0. Up to 16 sets at once in a group.
- Status 4–7 and A–F of MT 5 are not defined, so reserved.

**16-bit manufacturer number** (§7.10): a one-byte number *n* becomes `0x00nn`. A three-byte number `00 a b` becomes `0x8000 | a << 8 | b`. In the other direction: if the top bit is 0, one byte, else three. The special numbers 7D, 7E, 7F become 0x007D, 0x007E, 0x007F; 0x0000 is reserved.

## 8. MT D: Flex Data (§7.5)

Word 1: MT · group · form (2) · address (2) · channel (4) · status bank (8) · status (8). Words 2–4: data.

| Field | Values |
|---|---|
| Form | 0 complete, 1 start, 2 continue, 3 end. A message has at most 32 packets (shall), so 384 data bytes |
| Address | 0 to the channel, 1 to the group (channel field then 0), 2 and 3 reserved |
| Status bank | 0 setup and performance, 1 metadata text, 2 performance text, 3–FF reserved |

Between start and end there should be only its own continue packets, System Real Time messages and JR Clock (§7.5.2, should).

**Bank 0** (form 0 always):

| Status | Message | Address | Data |
|---|---|---|---|
| 0 | Set Tempo | group | word 2: length of a quarter note in units of 10 ns (32 bits); words 3, 4 reserved. Slowest tempo 1.39698 per minute (§7.5.3) |
| 1 | Set Time Signature | group | word 2: numerator (8; "1 to 256") · denominator (8; power of two, 2 = quarter; **0 = not a standard denominator**) · number of 1/32 notes in 24 clocks (8) · reserved (8) (§7.5.4) |
| 2 | Set Metronome | group | word 2: MIDI clocks per primary click · bar accent 1 · 2 · 3; word 3: subdivision clicks 1 · 2 · reserved (16); word 4 reserved. The accents add up to the beats of the bar; undivided bar: accent 1 = beats, others 0 (§7.5.5) |
| 3, 4 | not defined | not defined | **not mentioned in the document**, so not defined |
| 5 | Set Key Signature | group or channel | word 2: sharps/flats (4, two's complement; −7 to 7; −8 = unknown or not standard) · tonic (4) · reserved (24) (§7.5.7) |
| 6 | Set Chord Name | group or channel | see below (§7.5.8) |
| 7–FF | reserved | not defined | not defined |

Tonic: 0 unknown (in a chord: no chord), 1 A, 2 B, 3 C, 4 D, 5 E, 6 F, 7 G, 8–F reserved. In a key signature the accidental of the tonic follows from the signature: five sharps with D means D sharp (Tab. 12).

**Chord**, word 2: tonic accidentals (4) · tonic (4) · type (8) · alteration 1 type (4), degree (4) · alteration 2 type, degree. Word 3: alteration 3 type, degree · alteration 4 type, degree · reserved (16). Word 4: bass accidentals (4) · bass note (4) · bass chord type (8) · bass alteration 1 type, degree · bass alteration 2 type, degree.

- Accidentals −2 to 2; for the bass also −8 = same note as the tonic, bass note then 0.
- Alteration: 0 none, 1 add the degree, 2 subtract, 3 raise (adding if needed), 4 lower (adding if needed), 5–15 reserved.
- Chord types: 00 no chord · 01 major · 02 major 6th · 03 major 7th · 04 major 9th · 05 major 11th · 06 major 13th · 07 minor · 08 minor 6th · 09 minor 7th · 0A minor 9th · 0B minor 11th · 0C minor 13th · 0D dominant · 0E dominant 9th · 0F dominant 11th · 10 dominant 13th · 11 augmented · 12 augmented 7th · 13 diminished · 14 diminished 7th · 15 half diminished · 16 minor triad with major 7th · 17 pedal (1+8) · 18 power (1+5) · 19 suspended 2nd · 1A suspended 4th · 1B 7th suspended 4th · 1C–FF reserved. The bass chord has the same values, 00 = none.

**Banks 1 and 2: text** (§7.5.9; 12 bytes in each packet, UTF-8; unused bytes 0, and 0 only in a complete or end packet, shall):

| Bank | Status | Text | Note |
|---|---|---|---|
| 1 | 00 | metadata of unknown kind | |
| 1 | 01 | project name | address should be the group |
| 1 | 02 | name of the composition | |
| 1 | 03 | name of the clip | address should be the group |
| 1 | 04 | copyright | |
| 1 | 05 | composer | |
| 1 | 06 | lyricist | |
| 1 | 07 | arranger | |
| 1 | 08 | publisher | |
| 1 | 09 | primary performer | |
| 1 | 0A | accompanying performer | |
| 1 | 0B | date of the recording or concert | shall follow ISO 8601 (§7.5.9.2) |
| 1 | 0C | place of the recording or concert | |
| 1 | 0D | description of the piano used | not in M2-104 1.1.2; defined by M2-126 §8.5 ([piano-profile.md](piano-profile.md) section 7) |
| 1 | 0E–FF | reserved | not defined |
| 2 | 00 | performance text of unknown kind | |
| 2 | 01 | lyrics | one syllable a message |
| 2 | 02 | language of the lyrics | a BCP 47 tag |
| 2 | 03 | ruby (reading aid over the lyrics) | one syllable a message |
| 2 | 04 | language of the ruby | a BCP 47 tag |
| 2 | 05–FF | reserved | not defined |

Several names in one message should be separated by a comma. **Lyrics** (§7.5.10): a syllable has the time of its note. A space at its end ends the word, a carriage return (0D) the line, and a line feed (0A) after it the paragraph; without any of them the word continues. A hyphen is written only in words that have one. A complete packet that has only zeros is a melisma: the previous syllable is still sung; if the word ends with it, a message with a space follows at once. Ruby works in the same way (§7.5.12). A language is valid for the same address until the next one (§7.5.11, §7.5.13).

## 9. MT F: UMP Stream (§7.1)

Word 1: MT · form (2) · status (10) · 16 bits. Forms as in Flex Data. Only Start of Clip and End of Clip belong in files; the others are for the dialogue between two devices.

| Status | Message | Data |
|---|---|---|
| 000 | Endpoint Discovery | version major, minor (1, 1); word 2, last byte: filter, from the lowest bit e info, d identity, n name, i product instance, s stream configuration |
| 001 | Endpoint Info Notification | version; word 2: static blocks (1) · number of blocks (7; 0–32) · reserved · M2, M1 (bits 9, 8) · reserved · receives JR, sends JR (bits 1, 0) |
| 002 | Device Identity Notification | manufacturer (3 bytes), family (LSB, MSB), model (LSB, MSB), software revision (4 bytes) |
| 003 | Endpoint Name Notification | UTF-8, 14 bytes a packet, at most 98 |
| 004 | Product Instance Id Notification | ASCII 32–126, at most 42 bytes |
| 005 | Stream Configuration Request | protocol (8; 1 = MIDI 1.0, 2 = MIDI 2.0, others reserved) · reserved (6) · receive JR · send JR |
| 006 | Stream Configuration Notification | as 005 |
| 010 | Function Block Discovery | block number (FF = all), filter: bit 0 info, bit 1 name |
| 011 | Function Block Info Notification | active (1) · block (7) · reserved (2) · interface hint (2) · MIDI 1.0 (2) · direction (2); word 2: first group · groups spanned · MIDI-CI version · number of SysEx 8 streams |
| 012 | Function Block Name Notification | block number, then UTF-8, 13 bytes a packet, at most 91 |
| 020 | **Start of Clip** | reserved |
| 021 | **End of Clip** | reserved |
| all others | reserved | not defined |
