# Universal System Exclusive messages: every number

Part of [the reference tables of the MIDI standard](README.md), which also explain the abbreviations.

**Read in the original:** *MIDI 1.0 Detailed Specification* 4.2.1 ("M1", with page), [MIDI Time Code 4.2.1](https://midi.org/midi-time-code), [MIDI Show Control 1.1.1](https://midi.org/midi-show-control), [MIDI Machine Control 1.0](https://midi.org/midi-machine-control) (a scan, read by text recognition), [MIDI-CI 1.2.1](https://midi.org/midi-ci-specification) and the CA and RP documents named at each message ([list of AMEI](https://amei.or.jp/midistandardcommittee/RP&CAj.html)). The list of numbers was compared with the [web table](https://midi.org/midi-1-0-universal-system-exclusive-messages) of the MIDI Association: nothing of it is missing here.

All numbers are hexadecimal. `dev` = device number, 7F = all devices. A number in brackets, such as (2), is a count of bytes. Numbers of more than one byte have the least significant byte first, if nothing else is said.

Form: `F0 7E dev sub1 sub2 … F7` (non-real time) or `F0 7F dev sub1 sub2 … F7` (real time).

All these messages are **optional** for a device. *Obsolete* and *reserved* are the words of the document. A manufacturer's own message has the form `F0`, manufacturer number, any 7-bit data, `F7`.

## 1. Overview

| 7E: non-real time | sub1 | 7F: real time |
|---|---|---|
| unused | 00 | unused |
| Sample dump header | 01 | MIDI Time Code |
| Sample data packet | 02 | MIDI Show Control |
| Sample dump request | 03 | Notation information |
| MIDI Time Code cueing | 04 | Device control |
| Sample dump extensions | 05 | Real time MTC cueing |
| General information | 06 | MIDI Machine Control commands |
| File dump | 07 | MIDI Machine Control responses |
| MIDI tuning standard | 08 | MIDI tuning standard |
| General MIDI | 09 | Controller destination |
| Downloadable Sounds | 0A | Key-based instrument control |
| File reference | 0B | Scalable Polyphony MIDI |
| MIDI Visual Control | 0C | Mobile phone control |
| MIDI Capability Inquiry | 0D | not defined |
| End of file | 7B | not defined |
| Wait | 7C | not defined |
| Cancel | 7D | not defined |
| NAK | 7E | not defined |
| ACK | 7F | not defined |

All others are not assigned.

## 2. Non-real time (7E)

### 01, 02, 03, 05: sample dump (M1 pp. 35–39)

| Message | Data after `F0 7E dev` |
|---|---|
| Header | `01` · number (2) · bits per sample 08–1C (1) · period in ns (3) · length in words (3) · loop start (3) · loop end (3) · loop kind (1: 00 forward, 01 back and forth, 7F off) |
| Packet | `02` · count (1) · 120 data bytes · checksum |
| Request | `03` · number (2) |
| Loop points | `05 01` · number (2) · loop (2; 7F 7F = delete all) · kind (1) · start (3) · end (3) |
| Loop request | `05 02` · number (2) · loop (2; 7F 7F = all) |
| Name | `05 03` · number (2) · length of language tag (1) · tag · length of name (1) · name |
| Name request | `05 04` · number (2) |
| Extended header | `05 05` · number (2) · bits (1) · rate in Hz, whole part (4) · fraction (4) · length (5) · loop start (5) · loop end (5) · loop kind (1) · channels (1) |
| Extended loop points | `05 06` · number (2) · loop (2) · kind (1) · start (5) · end (5) |
| Extended loop request | `05 07` · number (2) · loop (2) |

- Checksum: XOR of all bytes from 7E to the last data byte. Packet with F0 and F7: 127 bytes.
- 05 03 to 05 07 come from [CA-019](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/ca19.pdf) (2001). Loop kinds of the extended form: 00–03 forward (one way, both ways, the same with release), 40–43 backward, 7E once backward, 7F once forward.

### 04: MIDI Time Code cueing (MTC document)

`04 sub2 hr mn sc fr ff sl sm [information]`; hr contains the frame rate as `0rrhhhhh` (rr: see the end of section 3); ff = hundredths of a frame; sl sm = event number.

| sub2 | Meaning | sub2 | Meaning |
|---|---|---|---|
| 00 | special (event number 00 00 offset, 01 00 enable list, 02 00 disable, 03 00 clear, 04 00 stop, 05 00 request list) | 08 | event stop with information |
| 01 | punch in | 09 | delete event start |
| 02 | punch out | 0A | delete event stop |
| 03 | delete punch in | 0B | cue point |
| 04 | delete punch out | 0C | cue point with information |
| 05 | event start | 0D | delete cue point |
| 06 | event stop | 0E | event name in the information |
| 07 | event start with information | others | reserved |

The information is any MIDI data in nibbles, low nibble first: `91 46 7F` becomes `01 09 06 04 0F 07`; with 0E it is ASCII text in nibbles.

### 06: general information (M1 p. 40)

| Message | Data |
|---|---|
| Identity request | `06 01` |
| Identity reply | `06 02` · manufacturer (1, or 3 if the first is 00) · family (2) · member (2) · revision (4) |

### 07: file dump (M1 pp. 41–46)

| Message | Data |
|---|---|
| Header | `07 01` · sender (1) · type (4 letters) · length (4; 0 = not known) · name |
| Packet | `07 02` · count (1) · number of encoded bytes − 1 (1) · data · checksum (XOR of all after F0) |
| Request | `07 03` · device that asks (1) · type (4) · name |

- Types: `MIDI`, `MIEX`, `ESEQ`, `TEXT`, `BIN␣`, `MAC␣`.
- Every seven bytes are sent as eight: first a byte `0ABCDEFG` with their seven top bits, then the seven bytes without the top bit. At most 137 bytes a packet.

### 08: tuning (M1 pp. 47–51; CA-020, CA-021)

| sub2 | Message | Data |
|---|---|---|
| 00 | Bulk request | program |
| 01 | Bulk reply | program · name (16) · 128 × frequency (3) · checksum |
| 03 | Request with bank | bank · program |
| 04 | Key-based dump | bank · program · name (16) · 128 × frequency (3) · checksum |
| 05 | Scale/octave dump, 1 byte | bank · program · name (16) · 12 × 1 · checksum |
| 06 | Scale/octave dump, 2 bytes | bank · program · name (16) · 12 × 2 · checksum |
| 07 | Single note change with bank, not acting on sounding notes | bank · program · number · number × [key, frequency (3)] |
| 08 | Scale/octave, 1 byte | channels (3) · 12 × 1 |
| 09 | Scale/octave, 2 bytes | channels (3) · 12 × 2 |

- **Frequency**, 3 bytes, high first: semitone, then 14 bits of 100/16384 cent. `7F 7F 7F` = no change. Test values: `3C 00 00` middle C 261.6256 Hz, `45 00 00` is A at 440 Hz (the English 4.2.1 prints `43 00 00`, the Japanese edition `45 00 00`; see [ambiguities](ambiguities.md)).
- Octave, 1 byte: 00 = −64, 40 = 0, 7F = +63 cents. 2 bytes, high first: 00 00 = −100, 40 00 = 0, 7F 7F ≈ +100 cents. Order C to B.
- Channels: first byte bits 0–1 channels 15–16, second 8–14, third 1–7.
- Checksum: XOR of all bytes except F0, F7 and the checksum itself, then AND 7F ([CA-020](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/ca20.pdf)).
- **Updated tuning text** ([MIDI Tuning, updated specification](https://midi.org/midi-tuning-updated-specification), 8 pages, copyright 1999–2004, a web page of the Association printed in 2016; read in the original). It combines M1, CA-020, CA-021 and RP-020, without a new message or another layout. New in it: manufacturers calculated the checksum of `08 01` differently, so "receivers may ignore the checksum in that message"; this is not said of the later dumps. It corrects A at 440 Hz to `45 00 00`, but has wrong frequencies of its own ([ambiguities](ambiguities.md), M2).
- The offsets of 08 and 09 count from the preset tuning of the instrument, not from the result of an earlier message. As a real-time message (7F) they act on sounding notes too, as 7E only on later ones (CA-021).
- Default of an instrument for 08, 09: RP-020 ([letter](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp20.pdf)); in General MIDI 2: [RP-037](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp37.pdf).

### 09 to 0C

| Number | Message | Data | Source |
|---|---|---|---|
| 09 01 | General MIDI 1 on | none | M1 p. 52 |
| 09 02 | General MIDI off | none | M1 p. 52 |
| 09 03 | General MIDI 2 on | none | [CA-027](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/ca27.pdf) |
| 0A 01 / 02 | Downloadable Sounds on / off | none | MMA-0017 |
| 0A 03 / 04 | Its voice allocation off / on | none | same |
| 0B 01 | Open file | context (2) · length (2) · type (4) · address, ended by 00 | [CA-018](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/ca18.pdf) |
| 0B 02 | Select contents | context · length · DLS or SF2: count and maps; WAV: bank, program, base note, range, tuning, volume · extension | CA-018 |
| 0B 03 | Open and select | both | CA-018 |
| 0B 04 | Close | context · length | CA-018 |
| 0B, extension 00 01 | Offset of the bank | length · bank (2) · flags | [CA-028](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/ca28.pdf) |
| 0B 00, 05–7F | reserved | | CA-018 |
| 0C 01 | MIDI Visual Control 1.0 | address (3) · data · sum | [RP-050](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp50spec(mvc).pdf), CA-032 |

Visual Control addresses: `10 00 00` on/off, `10 00 01` channel for clips, `10 00 02` channel for effects, `10 00 03` notes on · `10 10 00–03` controllers for speed and dissolve · `10 20 00–05` three effect controllers · `10 30 01` speed range, `10 30 02`, `03` lowest and highest key · others up to `10 7F 7F` reserved. The sum makes the low 7 bits of address + data + sum zero.

### 0D: MIDI Capability Inquiry (M2-101 version 1.2.1, App. E)

All begin with: `F0 7E` · address (00–0F channel, 7E group, 7F function block) · `0D` · sub2 · version (1; now 02) · source MUID (4) · destination MUID (4; `7F 7F 7F 7F` = all). MUIDs are 28-bit random numbers, LSB first.

| sub2 | Message | Data after this beginning |
|---|---|---|
| 00–0F | reserved | |
| 10–15 | Protocol negotiation | **obsolete since version 1.2** |
| 16–1F | reserved | |
| 20 | Profile inquiry | none |
| 21 | Reply | enabled: count (2), 5 bytes each · disabled: count (2), 5 bytes each |
| 22 | Set Profile On | profile (5) · number of channels (2, since message version 2) |
| 23 | Set Profile Off | profile (5) · reserved (2) |
| 24 / 25 | Profile enabled / disabled | profile (5) · number of channels (2) |
| 26 / 27 | Profile added / removed | profile (5) |
| 28 | Profile details inquiry | profile (5) · target (1) |
| 29 | Reply | profile (5) · target (1) · length (2) · data |
| 2A–2E | reserved | |
| 2F | Profile specific data | profile (5) · length (4) · data |
| 30 / 31 | Property Exchange capabilities, reply | simultaneous requests (1) · version major, minor |
| 32, 33 | Has Property Data, reply | reserved |
| 34 / 35 | Get Property Data, reply | see below |
| 36 / 37 | Set Property Data, reply | see below |
| 38 / 39 | Subscription, reply | see below |
| 3A–3E | reserved | |
| 3F | Notify | see below; ACK and NAK have replaced it |
| 40 / 41 | Process Inquiry capabilities, reply | reply: bitmap (1; bit 0 = MIDI Message Report) |
| 42 | MIDI Message Report inquiry | control (1) · system (1) · reserved (1) · channel (1) · notes (1), bitmaps |
| 43 | Reply | the four bitmaps |
| 44 | End of report | none |
| 45 | **not in the document** | |
| 46–6F | reserved | |
| 70 / 71 | Discovery, reply | manufacturer (3) · family (2) · model (2) · revision (4) · categories (1) · largest message (4) · output path (1); the reply adds the function block (1) |
| 72 / 73 | Endpoint information, reply | status (1); the reply: status · length (2) · data |
| 74–7C | reserved | |
| 7D / 7F | ACK / NAK | the sub2 answered (1) · code (1) · code data (1) · details (5) · length (2) · text |
| 7E | Invalidate MUID | target MUID (4) |

- Property data (34–39, 3F): request (1) · header length (2) · header (JSON) · number of chunks (2; 0 = not known) · this chunk (2, from 1) · length (2) · data.
- Profile number: 7E · bank · number · version · level; or a manufacturer number (3) and 2 bytes of its own.
- Only for **22 Set Profile On** does the standard say where it is in a file, see [clip-file.md](clip-file.md). Property Exchange is forbidden in a Clip File.
- The categories, rules and resources for the dialogue between devices are in [M2-101, M2-102, M2-103, M2-105 to 112, M2-117](documents.md).

### 7B–7F: handshake (M1 pp. 36, 44–46)

`F0 7E dev 7B pp F7` end of file · `7C` wait · `7D` cancel · `7E` NAK · `7F` ACK; pp = number of the packet.

## 3. Real time (7F)

| Number | Message | Data | Source |
|---|---|---|---|
| 01 01 | MTC full message | hr mn sc fr | MTC |
| 01 02 | MTC user bits | u1–u9 | MTC |
| 02 | Show Control | section 4 | RP-002, 014 |
| 03 01 | Bar number | 14 bits, signed: 00 40 not running · 01 40 to 00 00 count-in · 01 00 to 7E 3F bar · 7F 3F running, bar not known | M1 p. 54 |
| 03 02 | Time signature, at once | length · nn dd cc bb [· nn dd …] | M1 p. 55 |
| 03 42 | Time signature, with the next bar | same | M1 p. 55 |
| 04 01 | Master volume | 14 bits | M1 p. 57 |
| 04 02 | Master balance | 14 bits, 00 00 left | M1 p. 57 |
| 04 03 | Master fine tuning | 14 bits, 00 40 = 0, unit 100/8192 cent | [CA-025](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/ca25.pdf) |
| 04 04 | Master coarse tuning | 00 · semitones, 40 = 0 | CA-025 |
| 04 05 | Global parameter control | path length, width of number, width of value · path · [number (MSB first), value (LSB first)] … | [CA-024](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/ca24.pdf) |
| 05 sub2 | Cueing now: 00 special, 01/02 punch, 05–08 start/stop, 0B, 0C cue, 0E name; 03, 04, 09, 0A, 0D reserved | sl sm [information] | MTC, RP-008 |
| 06 | Machine Control command | section 5 | RP-013 |
| 07 | Machine Control response | section 5 | RP-013 |
| 08 02 | Single note tuning change | program · number · [key, frequency (3)] … | M1 p. 49 |
| 08 07 | the same with bank | bank · program · number · … | CA-020 |
| 08 08 / 09 | Scale/octave, 1 or 2 bytes | as 7E 08 08 / 09 | CA-021 |
| 09 01 | Destination of channel pressure | channel · [destination, range] … | [CA-022](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/ca22.pdf) |
| 09 02 | Destination of key pressure | same | CA-022 |
| 09 03 | Destination of a controller | channel · controller 01–1F, 40–5F · [destination, range] … | CA-022 |
| 0A 01 | Key-based control | channel · key · [controller, value] …; not allowed: 00, 06, 20, 26, 60–65, 7A–7F; 78 fine and 79 coarse tuning | [CA-023](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/ca23.pdf) |
| 0B 01 | Maximum instantaneous polyphony | [channel, voices] … in order of priority | [CA-029](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/spmidi-ca29.pdf) |
| 0C 00 | Mobile phone control | class · index · command · data | [RP-046](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp46.pdf), CA-030 |

- 09, destinations: 00 pitch, 01 filter cutoff, 02 amplitude, 03 LFO on pitch, 04 LFO on filter, 05 LFO on amplitude.
- 0C, classes: 0 reserved, 1 of a manufacturer, 2 vibrator, 3 LED, 4 display, 5 keypad, 6–126 reserved, 127 all. Commands: 0 reserved, 1 of a manufacturer, 2 reset, 3 on, 4 off, 5 follow channels, 6 colour (3), 7 level (1), 8–127 reserved. Index 127 = all.
- 01 01 and hr elsewhere: `0rrhhhhh`, rr 0 = 24, 1 = 25, 2 = 30 drop frame, 3 = 30.

## 4. MIDI Show Control (RP-002, RP-014; version 1.1.1)

`F0 7F dev 02 format command data F7`, at most 128 bytes. Device 00–6F single, 70–7E groups, 7F all.

**Formats** (00 = reserved for extensions; not named = not assigned):

| Range | Values |
|---|---|
| 01–06 | lighting: 01 general, 02 moving lights, 03 colour changers, 04 strobes, 05 lasers, 06 chasers |
| 10–18 | sound: 10 general, 11 music, 12 CD players, 13 EPROM playback, 14 tape machines, 15 intercoms, 16 amplifiers, 17 effects, 18 equalizers |
| 20–2A | machinery: 20 general, 21 rigging, 22 flys, 23 lifts, 24 turntables, 25 trusses, 26 robots, 27 animation, 28 floats, 29 breakaways, 2A barges |
| 30–38 | video: 30 general, 31 tape machines, 32 cassette machines, 33 disc players, 34 switchers, 35 effects, 36 character generators, 37 still stores, 38 monitors |
| 40–45 | projection: 40 general, 41 film, 42 slides, 43 video, 44 dissolvers, 45 shutters |
| 50–58 | process: 50 general, 51 hydraulic oil, 52 water, 53 CO2, 54 compressed air, 55 natural gas, 56 fog, 57 smoke, 58 cracked haze |
| 60–64 | pyrotechnics: 60 general, 61 fireworks, 62 explosions, 63 flame, 64 smoke pots |
| 7F | all |

**Commands** (00 = reserved for extensions):

| Code | Command | Code | Command | Code | Command |
|---|---|---|---|---|---|
| 01 | GO | 10 | GO/JAM_CLOCK | 1B / 1C | OPEN / CLOSE_CUE_LIST |
| 02 | STOP | 11 / 12 | STANDBY_+ / − | 1D / 1E | OPEN / CLOSE_CUE_PATH |
| 03 | RESUME | 13 / 14 | SEQUENCE_+ / − | 20 | STANDBY |
| 04 | TIMED_GO | 15 / 16 | START / STOP_CLOCK | 21 | STANDING_BY |
| 05 | LOAD | 17 | ZERO_CLOCK | 22 | GO_2PC |
| 06 | SET | 18 | SET_CLOCK | 23 | COMPLETE |
| 07 | FIRE | 19 | MTC_CHASE_ON | 24 | CANCEL |
| 08 | ALL_OFF | 1A | MTC_CHASE_OFF | 25 | CANCELLED |
| 09 / 0A | RESTORE / RESET | | | 26 | ABORT |
| 0B | GO_OFF | | | | |

Cue number, list and path are ASCII digits and points, separated by 00. TIMED_GO has a time `hr mn sc fr ff` before them. SET: control (2) · value (2) · an optional time. FIRE: macro (1). Commands 20–26 belong to the two-phase commit with sequence number and checksum (document section 5).

## 5. MIDI Machine Control (RP-013, version 1.0)

`F0 7F dev 06 commands F7`, `F0 7F dev 07 responses F7`. One message may contain several commands.

**The number gives the length:** 00 extension · 01–3F no data · 40–77 a count byte, then so many bytes · 78–7F handshake without data.

| Commands | |
|---|---|
| 01 STOP · 02 PLAY · 03 DEFERRED PLAY · 04 FAST FORWARD · 05 REWIND · 06 RECORD STROBE · 07 RECORD EXIT · 08 RECORD PAUSE · 09 PAUSE · 0A EJECT · 0B CHASE · 0C COMMAND ERROR RESET · 0D MMC RESET | without data |
| 40 WRITE · 41 MASKED WRITE · 42 READ · 43 UPDATE · 44 LOCATE · 45 VARIABLE PLAY · 46 SEARCH · 47 SHUTTLE · 48 STEP · 49 ASSIGN SYSTEM MASTER · 4A GENERATOR COMMAND · 4B MIDI TIME CODE COMMAND · 4C MOVE · 4D ADD · 4E SUBTRACT · 4F DROP FRAME ADJUST · 50 PROCEDURE · 51 EVENT · 52 GROUP · 53 COMMAND SEGMENT · 54 DEFERRED VARIABLE PLAY · 55 RECORD STROBE VARIABLE | with a count byte |
| 7C WAIT · 7F RESUME | handshake |

| Responses and information fields | |
|---|---|
| 01 SELECTED TIME CODE · 02 SELECTED MASTER CODE · 03 REQUESTED OFFSET · 04 ACTUAL OFFSET · 05 LOCK DEVIATION · 06 GENERATOR TIME CODE · 07 MIDI TIME CODE INPUT · 08–0F GP0–GP7 (general purpose registers; 08 in full: GP0 / LOCATE POINT) | 5 bytes |
| 21–2F the same in the same order, short | 2 bytes |
| 40 SIGNATURE · 41 UPDATE RATE · 42 RESPONSE ERROR · 43 COMMAND ERROR · 44 COMMAND ERROR LEVEL · 45 TIME STANDARD · 46 SELECTED TIME CODE SOURCE · 47 SELECTED TIME CODE USERBITS · 48 MOTION CONTROL TALLY · 49 VELOCITY TALLY · 4A STOP MODE · 4B FAST MODE · 4C RECORD MODE · 4D RECORD STATUS · 4E TRACK RECORD STATUS · 4F TRACK RECORD READY | with a count byte |
| 50 GLOBAL MONITOR · 51 RECORD MONITOR · 52 TRACK SYNC MONITOR · 53 TRACK INPUT MONITOR · 54 STEP LENGTH · 55 PLAY SPEED REFERENCE · 56 FIXED SPEED · 57 LIFTER DEFEAT · 58 CONTROL DISABLE · 59 RESOLVED PLAY MODE · 5A CHASE MODE · 5B GENERATOR COMMAND TALLY · 5C GENERATOR SET UP · 5D GENERATOR USERBITS · 5E MIDI TIME CODE COMMAND TALLY · 5F MIDI TIME CODE SET UP | with a count byte |
| 60 PROCEDURE RESPONSE · 61 EVENT RESPONSE · 62 TRACK MUTE · 63 VITC INSERT ENABLE · 64 RESPONSE SEGMENT · 65 FAILURE | with a count byte |
| 7C WAIT · 7F RESUME | handshake |

Numbers not named are reserved. The inner layout of each field (track bitmaps, speeds, error codes) fills some 100 pages of RP-013 and is not repeated here. The crate keeps these messages as bytes, for which it does not need the layout.
