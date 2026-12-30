# MIDI 1.0: every message

Part of [the reference tables of the MIDI standard](README.md), which also explain the abbreviations. Universal System Exclusive messages are in [sysex.md](sysex.md).

**Read in the original:** *MIDI 1.0 Detailed Specification*, document version 4.2.1, 96-1-4 ([page of the MIDI Association](https://midi.org/midi-1-0-detailed-specification)), called "M1" below, with its page numbers; "T-n" are its tables at the end. Also read: its additions (CA and RP documents), all from the [list of AMEI](https://amei.or.jp/midistandardcommittee/RP&CAj.html). **Second-hand:** the numbering of controllers 0–127 was compared with the Association's [web table](https://midi.org/midi-1-0-control-change-messages), which includes the later additions.

M1 does not define "must" and "should"; they are used here as M1 uses them.

## 1. Bytes and parsing

| Rule | Where |
|---|---|
| Status byte: top bit 1. Data byte: top bit 0 | M1 p. 5 |
| Running status: after a channel message the same status may be left out | M1 p. 5, App. A-2 |
| It continues after System Real Time messages, and is cancelled by any System Exclusive and System Common message | M1 p. 5, App. A-2 |
| Real-time messages may come between any two bytes, also inside other messages | M1 p. 30 |
| Undefined status F4, F5: ignore them; they cancel running status. F9, FD: ignore them; running status continues | M1 App. A-2 |
| Data bytes are ignored if there is no status that applies to them | M1 p. 6, App. A-2 |
| A message that the receiver does not support is ignored, together with its data bytes | M1 p. 6 |
| System Exclusive ends with F7 or with any other status byte except real time | M1 p. 34 |

## 2. Channel voice messages (M1 pp. 9–19, T-2)

n = channel 0–15 (shown to people as 1–16).

| Status | Message | Data | Rules |
|---|---|---|---|
| 8n | Note Off | note, release velocity | 64 if the keyboard does not measure velocity |
| 9n | Note On | note, velocity 1–127 | velocity 0 = Note Off. 64 if it is not measured. Each Note On must get its own Note Off |
| An | Polyphonic key pressure | note, pressure | |
| Bn | Control change | controller 0–119, value | section 3 |
| Bn | Channel mode | 120–127, value | section 5 |
| Cn | Program change | program 0–127 | one data byte |
| Dn | Channel pressure | pressure | one data byte |
| En | Pitch bend | LSB, MSB | centre 00 40 (8192) |

Note 60 is middle C; the range is 0–127 (M1 p. 10). How far pitch bend goes is set by the receiver or RPN 0.

## 3. Controllers

**Pairs.** 0–31 are the high 7 bits, 32–63 the low 7 bits of the same controller (M1 pp. 11–12). Sending the high part alone is allowed; the receiver then sets the low part to 0. If only the low part changes, the high need not be sent again. Controllers 84, 88 and 98–101 have their own rules.

| No. | Low | Name | Source |
|---|---|---|---|
| 0 | 32 | Bank select. Send both parts, then a program change; only the program change changes the sound | M1 p. 13 |
| 1 | 33 | Modulation | T-3 |
| 2 | 34 | Breath | T-3 |
| 3 | 35 | undefined | T-3 |
| 4 | 36 | Foot controller | T-3 |
| 5 | 37 | Portamento time | T-3 |
| 6 | 38 | Data entry, for RPN and NRPN | M1 p. 17 |
| 7 | 39 | Channel volume | T-3 |
| 8 | 40 | Balance | M1 p. 13 |
| 9 | 41 | undefined | T-3 |
| 10 | 42 | Pan. Law: [RP-036](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp36.pdf), see below | T-3 |
| 11 | 43 | Expression | T-3 |
| 12, 13 | 44, 45 | Effect control 1, 2 | M1 p. 14 |
| 14, 15 | 46, 47 | undefined | T-3 |
| 16–19 | 48–51 | General purpose 1–4 | M1 p. 12 |
| 20–31 | 52–63 | undefined | T-3 |
| 64 | none | Damper pedal (hold 1) | T-3 |
| 65 | none | Portamento on/off | T-3 |
| 66 | none | Sostenuto | T-3 |
| 67 | none | Soft pedal | T-3 |
| 68 | none | Legato footswitch (≥ 64 legato) | M1 p. 14 |
| 69 | none | Hold 2 | T-3 |
| 70 | none | Sound controller 1: sound variation | M1 p. 14 |
| 71 | none | 2: timbre / harmonic intensity | [RP-021](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp21.pdf) |
| 72 | none | 3: release time | M1, RP-021 |
| 73 | none | 4: attack time | M1, RP-021 |
| 74 | none | 5: brightness | M1, RP-021 |
| 75 | none | 6: decay time | RP-021 |
| 76 | none | 7: vibrato rate | RP-021 |
| 77 | none | 8: vibrato depth | RP-021 |
| 78 | none | 9: vibrato delay | RP-021 |
| 79 | none | 10: undefined | RP-021 |
| 80–83 | none | General purpose 5–8 | M1 p. 12 |
| 84 | none | Portamento control: value = note from which the next note glides | M1 p. 16 |
| 85–87 | none | undefined | T-3 |
| 88 | none | High resolution velocity prefix, section 4 | [CA-031](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/ca-31.pdf) |
| 89, 90 | none | undefined | T-3 |
| 91 | none | Effects 1 depth: reverb send | [RP-023](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp23.pdf) |
| 92 | none | Effects 2 depth (formerly tremolo) | T-3 |
| 93 | none | Effects 3 depth: chorus send | RP-023 |
| 94 | none | Effects 4 depth (formerly celeste) | T-3 |
| 95 | none | Effects 5 depth (formerly phaser) | T-3 |
| 96, 97 | none | Data increment, decrement; the value byte is ignored | M1 p. 17, [RP-018](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp18.pdf) |
| 98, 99 | none | NRPN low, high | M1 p. 17 |
| 100, 101 | none | RPN low, high | M1 p. 17 |
| 102–119 | none | undefined | T-3 |
| 120–127 | none | channel mode, section 5 | T-5 |

- **Switches** (64–69): 0–63 off, 64–127 on. A receiver may read more steps, for example half pedal. Which values are the half pedal is fixed only in the Piano Profile: 40 to 88 ([piano-profile.md](piano-profile.md) section 4).
- **Pan law** (RP-036, recommended): p = max(0, value − 1) / 126; left 20·log10(cos(π/2·p)) dB, right 20·log10(sin(π/2·p)) dB. So 0 and 1 are both hard left, 64 the centre.
- **Volume and expression** in General MIDI: 40·log10(value/127) dB each ([GM Lite §3.2.3](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/gml-v1.pdf)).

### Registered parameters (RPN)

Select with 101 and 100, then set with 6 (and 38) or with 96, 97. The choice is valid until another is made (M1 p. 17). The numbers of RPN and NRPN "must be managed separately" by a receiver, and after both halves were sent, one new half is enough: `64 QL, 63 PM, 62 PL, 65 QM` means QM QL, and a further `62 PL"` means PM PL" (M1 pp. 2.17-2 and 2.17-3 of the [Japanese edition](https://amei.or.jp/midistandardcommittee/MIDI1.0.pdf), translated). `7F 7F` ends it; this null is in the tables of the Japanese edition and of the Association's web page and in GM2 §3.4.5, but not in the English table T-4 of version 4.2.1.

| MSB / LSB | Name | Value | Source |
|---|---|---|---|
| 00/00 | Pitch bend sensitivity | high: semitones, low: cents | M1 p. 18 |
| 00/01 | Channel fine tuning | 14 bits, centre 40 00, unit 100/8192 cent | M1; [RP-022](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp22.pdf) |
| 00/02 | Channel coarse tuning | high only, 40 = 0, one step = 100 cents | M1; RP-022 |
| 00/03 | Tuning program | high only, 0–127 (M1 writes "1–128") | M1 p. 50; CA-020 |
| 00/04 | Tuning bank | high only, 0–127 (M1 writes "1–128") | M1 p. 50; CA-020 |
| 00/05 | Modulation depth range | defined by the manufacturer; in General MIDI 2 high: semitones, low: 100/128 cent, default 00 40 | [CA-026](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/ca26.pdf), [RP-044](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp44.pdf) |
| 00/06 | MPE configuration | on channel 1 = lower zone, on 16 = upper; value = number of member channels 0–15 | [CA-034](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/ca034.pdf) |
| 00/07 | Sensitivity of per-note pitch bend | MIDI 2.0 only | M2-104 §7.4.13 |
| 20/20, 20/21 | Bipolar pressure, bipolar third dimension | only in the MPE profile | [M2-120](https://amei-music.github.io/midi2.0-docs/amei-pdf/M2-120-UM_v2-0-3_MIDI_Polyphonic_Expression_Profile.pdf) §4.8 |
| 20/22, 20/23 | Type and amount of orchestral mute | only in that profile | [M2-123](https://amei-music.github.io/midi2.0-docs/amei-pdf/M2-123-UM_v1-0_Note-On_Orchestral_Articulation_Profile.pdf) §8.1 |
| 3D/00–08 | Three-dimensional sound, below | high **and** low must be sent | [RP-049](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp49.pdf) |
| 40/30–38 | Drawbars 16′, 5⅓′, 8′, 4′, 2⅔′, 2′, 1⅗′, 1⅓′, 1′ | only in that profile | [M2-121](https://amei-music.github.io/midi2.0-docs/amei-pdf/M2-121-UM_v1-0-2_Drawbar-Organ-Profile.pdf) §6 |
| 40/39–3E | Vibrato/chorus type, on; percussion on, soft, fast, 2nd/3rd | same | M2-121 §6.1.2 |
| 40/3F | reserved | same | M2-121 |
| 40/40, 40/41 | Key click, leakage | same | M2-121 §6.1.2 |
| 41/00–0A | Piano: size, type, scale tuning, tonic, minimum velocity, dynamic range, reverb type, lid, rendering delay, sound generator, highest damper | only in that profile | M2-126 §8.3, [piano-profile.md](piano-profile.md) section 5 |
| 41/20–2D | Piano: mute, stretch tuning, unison width, noises, hammer hardness, resonances, velocity curve offset, fixed velocity, reverb send | same | same |
| 60/20–2D | Rotary: slow/fast, on, brake, horn slow, horn fast, woofer slow, woofer fast, horn acceleration, horn deceleration, woofer acceleration, woofer deceleration, horn level, woofer level, overdrive | only in that profile | [M2-122](https://amei-music.github.io/midi2.0-docs/amei-pdf/M2-122-UM_v1-0-2_Rotary-Speaker-Profile.pdf) |
| 7F/7F | null: no parameter chosen | none | see above |
| all others | reserved | not defined | M1 T-4 |

**RP-049**, bank 3D: 00 azimuth (d·360/16384 − 180 degrees) · 01 elevation · 02 gain (steps of 0.01 dB; 7F 7F = 0 dB, 0 = silence) · 03 distance ratio (7F 7F = 1; default 00 10) · 04 maximum distance (default 1000 units) · 05 gain at maximum distance (default 51 0F = −60 dB) · 06 reference distance ratio ((1 + d)/16384; default 00 10) · 07 pan spread angle (default 4A 55, about 30°) · 08 roll angle (default 40 00). A device that supports these must use both parts.

**Increment and decrement** (RP-018): for RPN 0 and 1 they change the low part, for 2, 3, 4 the high part; later parameters state it themselves, otherwise the low part. In RPN 0 the low part runs 0–99 and carries at 100. "For Non-Registered Parameters, behavior of Data Increment and Data Decrement must be specified by the manufacturer for each parameter" (p. 2), so the size of their step is not known.

**NRPN**: 16,384 numbers, free to each manufacturer (M1 p. 17).

## 4. High resolution velocity (CA-031)

- `Bn 58 vv` gives 7 low bits for the velocity of the **next** Note On or Note Off on this channel.
- Other messages may stand between. It applies to this one note only.
- The 14-bit value is velocity · 128 + vv. Lowest Note On 0080H, highest 3FFFH. A Note On with velocity 0 is still a Note Off, whatever the prefix.
- Optional. Must not be used in MIDI 2.0 (M2-104 §7.4.6).

## 5. Channel mode messages (M1 pp. 20–26, T-5)

| No. | Value | Message | Rules |
|---|---|---|---|
| 120 | 0 | All sound off | silence at once, including held notes and notes that are dying away |
| 121 | 0 | Reset all controllers | see below |
| 122 | 0 / 127 | Local control off / on | |
| 123 | 0 | All notes off | the damper pedal still holds the notes. It must not be sent instead of the Note Offs |
| 124 | 0 | Omni off | also all notes off |
| 125 | 0 | Omni on | also all notes off |
| 126 | M | Mono on (poly off) | M = number of channels; 0 = as many as there are voices. Also all notes off |
| 127 | 0 | Poly on (mono off) | also all notes off |

Mode 1 omni on, poly · 2 omni on, mono · 3 omni off, poly · 4 omni off, mono (M1 p. 6). A device reacts to mode messages only on its basic channel.

**Reset all controllers** after [RP-015](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp15.pdf) (revised 1998; recommended):

| Is set | Stays as it is |
|---|---|
| 11 to 127; 1 to 0; 64, 65, 66, 67 to 0 | 0/32, 7, 10, program |
| 98–101 to 127 (null) | 70–79, 91–95 |
| pitch bend to the centre | 120–127 |
| channel and key pressure to 0 | values of RPN and NRPN |

All others to 0, or as the manufacturer writes in the manual.

## 6. System Common (M1 pp. 27–29, T-6)

| Status | Message | Data |
|---|---|---|
| F0 | System Exclusive | manufacturer, data, F7 |
| F1 | MIDI Time Code quarter frame | `0nnndddd` |
| F2 | Song position pointer | LSB, MSB; unit 6 MIDI clocks (1/16 note) |
| F3 | Song select | song 0–127 |
| F4, F5 | undefined, reserved | not defined |
| F6 | Tune request | none |
| F7 | End of exclusive | none |

**Quarter frame** ([MTC, version 4.2.1](https://midi.org/midi-time-code)): nnn 0, 1 frames low, high · 2, 3 seconds · 4, 5 minutes · 6, 7 hours. The high part of the hours is `0rrh`: rr 0 = 24, 1 = 25, 2 = 30 drop frame, 3 = 30. Four are sent in each frame, a whole time takes two frames. Example 01:37:52:16 at 30: `F1 00, 11, 24, 33, 45, 52, 61, 76`.

## 7. System Real Time (M1 pp. 30–33, T-7)

| Status | Message | Rules |
|---|---|---|
| F8 | Timing clock | 24 in a quarter |
| F9 | undefined, reserved | |
| FA | Start | begins at 0 with the next clock |
| FB | Continue | |
| FC | Stop | |
| FD | undefined, reserved | |
| FE | Active sensing | optional. After the first one, some message must arrive at least every 300 ms, otherwise the receiver ends all notes |
| FF | System reset | back to the state after switching on; a device must not send it automatically when it is switched on |

In a file, FF is a meta event and none of these messages has a form of its own ([smf.md](smf.md) section 3).

## 8. Manufacturer numbers (M1 p. 34, T-11)

| Number | Use |
|---|---|
| 00 | not a number: two more bytes follow |
| 01–1F | America |
| 20–3F | Europe (list now: "European & Asian") |
| 40–5F | Japan, given out by AMEI |
| 60–7C | other |
| 7D | not commercial: for schools and research. Not allowed in products sold to the public |
| 7E, 7F | universal non-real time, real time |
| 00 00 00 | not used |
| 00 00 01 – 00 1F 7F | America |
| 00 20 00 – 00 3F 7F | Europe |
| 00 40 00 – 00 5F 7F | Japan |
| 00 60 00 – 00 7F 7F | other |

The names for these numbers are a list of about 850 entries, some marked "Reserved": [table of the MIDI Association](https://midi.org/sysexidtable) (three-byte numbers in it reach 00 48 08). They are not copied here because the list changes; its page writes 60H to 7FH as "reserved for other uses".

In MIDI 2.0 the numbers take 16 bits, see [ump.md](ump.md) section 7.

## 9. What General MIDI and MPE require

These are rules for instruments, not for the form of messages. They use only messages listed above and in [sysex.md](sysex.md).

| Document | Adds to the messages |
|---|---|
| General MIDI 1 (RP-003) | 128 programs, percussion on channel 10, GM System On |
| [General MIDI 2](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/GM2-v12a.pdf) (RP-024, 1.2a) | bank select 79H/… melody and 78H/… rhythm, more controllers, scale tuning, global parameters, controller destinations, key-based control |
| [General MIDI Lite](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/gml-v1.pdf) (RP-033) | a smaller set for telephones |
| [Scalable Polyphony MIDI](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/sp-midi_all_v1a.pdf) (RP-034, 035) | polyphony message |
| MPE ([M1-100-UM version 1.1](https://midi.org/mpe-midi-polyphonic-expression), 32 pages; [1.0 = RP-053](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp053.pdf)) | one note a channel in a zone; RPN 6 sets the zones; bend, channel pressure and 74 for each note |

**MPE 1.1 against 1.0** (both read in the original). Version 1.1 describes itself as "Updated for clarity. No technical design changes." The messages are the same. What differs:

| Point | 1.0 | 1.1 |
|---|---|---|
| Name of the zone's first channel | Master Channel | Manager Channel |
| Words | must, should | *shall*, *should*, *may*, and a table of what is mandatory, optional, prohibited (App. E) |
| Messages for the zone that come on a member channel | must be ignored | should be ignored; the table lists them as optional |
| Program Change on a member channel, mode 3 | should be ignored | shall be ignored |
| Pressure set to zero before Note On and Note Off | must | should |
| Polyphonic pressure on member channels | "reserved for a future extension" | prohibited |
| Controller 124 (omni off) | not to be sent | optional; 125 prohibited |
| Controller 120 on the zone's first channel | allowed, for the zone | prohibited in the table |
| Note On with velocity 0 | to be read as release velocity 64 (§3.3.2) | the advice was removed; it is still in M1 p. 10 |
| New | not in it | advice on how two devices avoid answering the configuration message endlessly (App. A.1), how bends are added up (App. C), how pressure and controller 74 are combined (App. D) |

RPN 6 is written there as 65H (101) first, then 64H (100). In either version one example is wrong: `E2 2B 41` is one semitone, not a quarter tone ([ambiguities](ambiguities.md), M17).
