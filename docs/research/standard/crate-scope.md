# What the crate contains, and what it leaves out

Part of [the reference tables of the MIDI standard](README.md), which also explain the abbreviations. This page gives the reasons; the exact scope is in [section 1 of the specification](../../specification.md#1-what-it-covers).

**The rule:** the crate turns bytes into values and values into bytes, and knows the rules for their form. It does nothing at a point in time, does not talk to a device, and makes no sound.

## 1. Inside

| Part | Why |
|---|---|
| Standard MIDI File, formats 0, 1 and 2: reading and writing everything in [smf.md](smf.md) | the main purpose |
| MIDI Clip File: reading and writing ([clip-file.md](clip-file.md)) | the only published file format of MIDI 2.0 |
| RMID: the MIDI file inside; the other blocks are kept as bytes | little work, and such files exist |
| All channel messages, with the names of controllers and registered parameters | files consist mostly of them |
| All types of Universal MIDI Packets; reserved ones are kept as bytes | a Clip File may contain any of them |
| System Exclusive: joining its packets, removing and adding `F0` and `F7`, recognising the manufacturer and the universal numbers | how a message is divided is a matter of the file format |
| The universal messages that say something about the **music**, as values: tables of tuning, master volume, master balance, master tuning, General MIDI on and off, time signature, bar number, key-based control, controller destination, global parameters, polyphony, Set Profile On. Also the full time of MIDI Time Code, and the identity request and reply | they are data of a performance |
| Scaling of values, and the translation between MIDI 1.0 and 2.0 ([translation.md](translation.md)) | arithmetic with fixed rules; both kinds of files can then be read in the same way |
| Tempo map: ticks to seconds and back, over all tracks, and for divisions in SMPTE frames | everyone needs it and it is easily done wrong; it is arithmetic, not a clock |
| Bars and beats from the time signatures | the same reason |
| Texts: always the raw bytes, and the characters where the encoding is known or can be guessed | the standard has rules for the encoding of lyrics only |
| A list of findings: every breach of the standard with its place in the file | real files break the rules, and a reader that does not say so gives wrong data |

## 2. Outside

| Part | Why |
|---|---|
| USB, Bluetooth, network, RTP, DIN, IEEE 1394 | transports: they need devices, time and the operating system |
| Finding devices and ports | needs the operating system |
| Clocks, sending at the right time, jitter reduction, Active Sensing, following MIDI Time Code | need a running clock |
| MIDI-CI as a dialogue: discovery, MUIDs, property requests and their JSON data | needs two sides and state; Property Exchange is forbidden in a Clip File |
| Handshakes: sample dump, file dump, Machine Control, two-phase Show Control | also dialogues. Their single messages are kept as bytes |
| Sound: General MIDI sounds, DLS, 3D sound, laws for pan and volume | the task of a synthesizer. The formulas are in [messages-midi1.md](messages-midi1.md) |
| Correcting a performance: quantising, matching notes to a score | not in the standard |

## 3. Borderline cases

| Part | For | Against | Decision |
|---|---|---|---|
| Reading a live stream of bytes | uses the same message types; small; needs no clock | is no file | inside: [`live`](../../../src/live/mod.rs) |
| Splitting texts and SysEx into packets | a Clip File needs it | nothing | inside |
| Pairing Note On with Note Off | everyone needs it | the standard does not say how overlapping notes of one key are paired | inside, separate from the events: [`music`](../../../src/music/mod.rs) |
| Making notes longer while the damper pedal is down | often needed | an interpretation | outside. The state of the pedal at a tick is available |
| MIDI-CI messages as values | Set Profile On is allowed in a Clip File | the others hardly occur in files | Set Profile On as a value; the others by name, with their bytes |
| Show Control, Machine Control, cueing as values | completeness | no use in music files; 100 pages for Machine Control alone | by name, with their bytes |
| XMF | contains MIDI files | a container with compression and an inner structure of its own; hardly met today (our judgement, not measured) | outside |
| MIDI Project Container File | will be the successor of format 1 | not published | nothing can be built yet |
| Names of manufacturers | useful for display | about 850 entries in a list that keeps changing | outside; the number is given |

## 4. Further decisions

- **A file does not come back byte for byte, but with the same meaning.** Running status, faults and unusual lengths are not copied; unknown chunks and unknown meta events are. If you change nothing, keep the bytes that you have.
- **A breach of the standard does not stop the reader.** It continues where it can and reports the breach. What other programs do is in [ambiguities.md](ambiguities.md).
- **The names of the [Piano Profile](piano-profile.md) are known,** as those of the other published profiles.

How the crate is tested against these tables is in [section 9 of the specification](../../specification.md#9-proof).
