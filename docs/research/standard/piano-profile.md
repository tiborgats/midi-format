# The Piano Profile of MIDI 2.0

Part of [the reference tables of the MIDI standard](README.md), which also explain the abbreviations.

The Piano Profile defines what velocities, pedal values and other controllers mean on a piano. A profile is a set of rules that a device can say it follows, through MIDI-CI. The names that this one gives to reserved numbers are known to the crate.

**Read in the original** ([page of the Association, free account](https://midi.org/midi-ci-profile-for-piano)):

| Document | Edition | Name on this page |
|---|---|---|
| M2-126-UM *MIDI-CI Profile for Piano* | 1.0, 54 pages | "§" |
| M2-126-IG *Implementation Guide* | 1.0, 23 pages. "Nothing in this document defines any rules" (§1.1) | "guide §" |
| M2-126-RF reference files | archive "20260716" | section 11 |

It is based on MIDI-CI 1.2 and on M2-115 version 1.0.2.

**What is in it.** Mostly the meaning of messages that exist already: which velocity is *forte*, which pedal values are the half pedal. It adds a few messages.

**All values are written in MIDI 2.0 resolution** (velocity 16 bits, controllers 32), but the messages of MIDI 1.0 may be used too (§1.3.1). Values marked "7-bit" below are scaled down by the rules of M2-115 ([translation.md](translation.md)).

**For whom** (§2.1): digital pianos, acoustic pianos driven by MIDI, tone generators, controller keyboards. Not for electric pianos, and it says nothing about accompaniment. A device can have three parts: a *Sender* (keys and pedals), a *Tone Generator* (electronic sound), a *Reproducing Unit* (moves real keys). *Receiver* = the last two.

## 1. The profile number, and switching the profile on (§3)

| Item | Value |
|---|---|
| Profile number | `7E 20 00 01 xx` |
| `xx` (level) | 00 = supports a part of it, but less than the minimum · 01 = the minimum · 02–7F reserved |
| Kind | Single Channel Profile: it is on for one channel |
| On Set Profile On | a receiver **shall** set all values to the defaults of the profile; if there is no default (volume), it decides itself (§5.4) |

## 2. Velocity (§4.1)

Velocity means the speed of the **hammer** at the string. Senders **shall** send by this curve (§6.1.2), receivers **shall** sound by it (§5.1.2).

| Dynamics | 7-bit centre | 7-bit range | 16-bit centre | 16-bit range |
|---|---|---|---|---|
| silent | 1 | 1 | 0200 | 0000–03FF |
| pppp | 10 | 2–17 | 1400 | 0400–23FF |
| ppp | 25 | 18–32 | 3200 | 2400–41FF |
| pp | 40 | 33–46 | 5000 | 4200–5DFF |
| p | 53 | 47–59 | 6A00 | 5E00–77FF |
| mp | 66 | 60–72 | 8410 | 7800–9248 |
| mf | 79 | 73–85 | 9E79 | 9249–ACB1 |
| f | 92 | 86–98 | B8E3 | ACB2–C71B |
| ff | 104 | 99–111 | D145 | C71C–E185 |
| fff | 117 | 112–122 | EBAE | E186–F7DE |
| ffff | 125 | 123–127 | FBEF | F7DF–FFFF |

- MIDI 1.0 only shows a rough scale from *ppp* to *fff*, and says that 64 "would correspond to a mezzo-forte note" (M1 p. 10). Here each dynamic mark has a range, and 64 is *mp*. The text speaks of an **average**: of 100 notes meant as *fortissimo*, the mean "should be approximately" the centre (§4.1). The guide adds that the limits "might not be treated as exact" (guide §5.2).
- The 16-bit numbers are those with 7 bits, scaled up by M2-115 (own, recomputed: all agree). Reducing 16 bits to 7 does not always give the same mark at the borders: 9248 is *mp*, but its top 7 bits are 73, *mf*.
- **Silent notes** (§4.1.3): the quietest note that sounds has velocity 0400. A Note On below that **shall** give no sound. The limit can be moved (41/04 in section 5).

**Velocity and hammer speed** (guide §7.1, no rule): velocity = K1 · log10(speed) + K2, the speed in percent of the fastest hammer. K1 = 127 ÷ log10(100 ÷ s), K2 = 127 − 2 · K1; `s` = the slowest hammer speed that sounds, in percent. The curve of the profile is drawn with s = 3. Computed from it:

| Velocity (7-bit) | 10 | 25 | 40 | 53 | 66 | 79 | 92 | 104 | 117 | 125 |
|---|---|---|---|---|---|---|---|---|---|---|
| Hammer speed, % of the fastest | 4.0 | 6.0 | 9.1 | 13 | 19 | 27 | 38 | 53 | 76 | 95 |

The guide gives `s` for two grand pianos as 4.3 and 3.8, for the action of an electric piano 10.8, for a synthesizer key 5.9, for a semi-weighted key 4.9. In a grand the hammer runs about four times as fast as the front of the key while the jack pushes it.

## 3. Notes, release, half-pressed keys

| Point | Sender | Receiver | Where |
|---|---|---|---|
| Note numbers | **shall** use 15 (21) for the lowest A, 3C (60) for middle C, 6C (108) for the highest C. **Should** send all 88; more or fewer allowed | **should** support 15–6C | §6.1.1, §5.1.1 |
| Note On | velocity by the curve | **shall** sound each note in its range from the minimum velocity on | §5.1.1 |
| Note Off | **shall** send a Note Off **message** to end a note | **shall** end the note | §6.2, §5.2 |
| Note Off velocity | **should** say how fast the damper falls: 0000 slowest, **8000 ordinary**, FFFF fastest | **should** follow it | §6.2, §5.2 |
| Speed of the key in addition to that of the hammer | **may** send it: attribute type **04**, 16 bits, same curve | may ignore it | §8.1 |
| Position of a key, hammer or damper | **may**: three per-note controllers, section 6 | **may** | §8.4 |

- **A key pressed half way** has no message in MIDI 1.0. A key pressed to the bottom without sound is a Note On with a velocity below the limit (7-bit: 1).
- **Timing:** there is no rule for the time resolution, the delay or the jitter of a sender. Only the delay of a receiver can be asked for and set (41/08).

## 4. Pedals

For all pedals: 00000000 = pedal up, FFFFFFFF = pressed down, default 0. A sender that **has** the pedal **shall** send its controller.

| Pedal | Sender | Receiver | Where |
|---|---|---|---|
| **64** damper | **should** be continuous with a half pedal area; may be on/off | **shall** follow on/off; **should** follow the half pedal | §4.2, §5.3, §6.3 |
| **66** sostenuto | continuous or on/off | **should**; on/off only. It holds the notes whose keys are down at that moment, not later ones | §6.4, §7.1.1 |
| **67** una corda | **should** be continuous (linear); may be on/off | **should**; continuous, or on/off | §6.5, §7.1.2 |

- On/off: from **80000000** (7-bit 64) on it is on.
- **Half pedal: 50000000 to B0000000** (7-bit **40 to 88**, guide §11.3). At the lower end the damper just begins to leave the string, at the upper end it no longer touches it (§4.2.1).
- Only the *value* is defined. The position of the pedal for it is "undefined" and differs from piano to piano: each instrument has to convert its own pedal positions to these values.
- A pedal pressed again just after the key was let go catches a note that has not yet died away (§4.2).
- Resonance of the strings from controller 64 is optional (§5.3).
- How often the values must be sent is not said.

## 5. Other controllers

**Controllers that exist already:**

| No. | Rule for receivers | Where |
|---|---|---|
| 120 all sound off, 123 all notes off | should | §7.1 |
| 121 reset all controllers | should; program, bank, 7, 10 and **11** stay. (RP-015 sets 11 to 127) | §7.1.4 |
| 7 volume | should: 40 · log10(value ÷ largest) dB | §8.2.1 |
| 72 release time, 74 brightness | relative to the centre 80000000. "Should" in the text, "optional" in App. C | §8.2 |
| 91 | not defined by the profile | §8.3.25 |

**New registered controllers, bank 41** (= RPN 41/xx, §8.3). "T" = tone generator.

| LSB | Name | Value | Force |
|---|---|---|---|
| 00 | Piano size | millimetres in the top 14 bits | T may |
| 01 | Piano type | nine equal ranges: grand concert, semi-concert, medium, baby; upright full, studio, console, spinet; other. Default concert grand | T may |
| 02 | Scale tuning | 32 ranges: equal, just major, just minor, Pythagorean, Kirnberger, meantone, Werckmeister, unknown, then 24 of the maker. Default equal | T should |
| 03 | Scale tonic | 16 ranges: none, A, A♯ … G♯, 3 of the maker. Default C | T should |
| 04 | Minimum velocity to render | top 16 bits; default 0400 | T should |
| 05 | Dynamic range | 0 to 80 dB between velocities 0400 and FFFF; default the middle | T should |
| 06 | Simple reverb type | 16 ranges: rooms, halls, club, stage, cathedral, plate, spring, gated, reverse, 5 reserved | T should |
| 07 | Lid position | five ranges from closed to off; default full stick | T should |
| 08 | Rendering delay | milliseconds in the top 14 bits; 0 = as fast as possible; 500 ms usual where keys are moved | may |
| 09 | Sound generator selector | none, tone generator, reproducing unit, both (default) | hybrids should |
| 0A | Highest note with a damper | top 7 bits. Higher notes ring out whatever key and pedals do | T may |
| 20 | Sordino, mute | off, on | T should |
| 21–2A | Stretch tuning · unison width · sustain pedal noise · damper noise · hammer thump · key release noise · key down noise · hammer hardness · sound board resonance · sympathetic resonance | relative to the centre | may |
| 2B | Velocity curve offset | lighter or heavier than the curve; **shall** clear 2C and an adjusted curve | T should |
| 2C | Fixed velocity | top 16 bits (7 in MIDI 1.0): all notes at this velocity. **Shall** be cleared by Set Profile On, by 2B and by controller 121 | may |
| 2D | Simple reverb send | **shall** be linear in amplitude | T should |

## 6. Per-note controllers, only in MIDI 2.0 (§8.4)

| No. | Name | Value |
|---|---|---|
| 0D | Key position | 0 = up, FFFFFFFF = down |
| 0E | Hammer position | 0 = at rest, FFFFFFFF = at the string |
| 0F | Damper position | up to 01FFFFFF full contact · 02000000–FE000000 partial · above: off the string |

A sender or receiver **may** use them. A receiver that does **shall** keep the values for later notes too; it may ignore Per-Note Management. A sender need not send damper movements that are caused by the pedal.

## 7. Flex Data 01 0D: description of the piano (§8.5)

Status bank 01, status **0D**, "Instrument Used: Piano Description Text": a UTF-8 text by the common rules of Flex Data ([ump.md](ump.md) section 8), such as maker, year and model. A sender **may** send it; the text calls it "particularly useful for prerecorded MIDI content".

## 8. The velocity curve of a receiver, changed by message (§9, optional)

Through MIDI-CI *Profile Specific Data* (`0D 2F`); the data:

| Bytes | Content |
|---|---|
| 1 | 00 set · 01 get · 02 declare, or the answer to get |
| 1 | number of points: 00 no preference (only in get) · 01 = 9 · 02 = 129 · 03 = 1025 |
| 1 | store: 00 temporary (lost at each reset, as Set Profile On) · 01–7F a memory of the device |
| 1, 1 | lowest and highest note for which it is valid |
| 3 each | the points, only in set and declare: a 16-bit velocity in 7 + 7 + 2 bits, lowest first |

The points are at equal distances; the first **shall** be for velocity 0000, the last for FFFF. The curve is relative to the default one, so the straight line changes nothing. Length: 5 + 3 × points.

## 9. Asking a device what it can do (§10)

*Profile Details Inquiry* (`0D 28`), target 40. A device with the profile **shall** answer (`0D 29`) with 31 bytes. D0–D6 are bits.

| Byte | Content |
|---|---|
| 1 | D0 has a sender · D1 a tone generator · D2 a reproducing unit |
| 2 | as a sender: D0 key velocity · **D1 Note Off velocity** · **D2 controller 64 continuous with half pedal** · D3 66 · D4 67 · D5 67 continuous · D6 7 |
| 3 | D0 11 · D1 72 · D2 74 · D3 120 · D4 121 · D5 123 |
| 4 | 41/00 to 41/06 |
| 5 | 41/07 to 41/0A |
| 6 | 41/20 to 41/26 |
| 7 | 41/27 to 41/2D |
| 8 | D0 key · D1 hammer · D2 damper position |
| 9 | D0 description text |
| 10 | adjustable curve: D0–D3 get (any, 9, 129, 1025) · D4–D6 set (9, 129, 1025) |
| 11, 12 | piano size in millimetres, low part first; 0 = not fixed |
| 13 | highest note with a damper; 0 = can be changed |
| 14–25 | the same as 2–13, as a receiver |
| 26, 27 | lowest and highest note that can be played |
| 28, 29 | shortest rendering delay in ms, low part first |
| 30, 31 | present rendering delay |

A sender may list what it never sends, for example a pedal that is not plugged in.

## 10. The minimum, and files

**Minimum for level 01** (App. C). M mandatory, R recommended, O optional.

| Feature | Sender | Receiver |
|---|---|---|
| Velocity by the curve | M | M |
| Answer to the inquiry of section 9 | M | M |
| 64 | M if it has the pedal | M |
| 64 continuous with half pedal | R | R |
| Note Off velocity | R | R |
| 66, 67 | M if it has the pedal | R |
| 7, 120, 121, 123 | O | R |
| everything else | O | O |

**In a file** (App. B): *Set Profile On* "can be included".

| File | Where |
|---|---|
| Clip File | at the beginning of the Clip Configuration Header |
| Format 0 | at the beginning of the file |
| Format 1 | at the beginning of the track with the piano |

- For formats 0 and 1 "the exact implementation is undefined": these files are older than profiles.
- It must have the right profile number, and as device number the channel of the piano.
- It may be followed by settings: volume, pan, the controllers of section 5.
- Piano size and type "might be used in a Standard MIDI File to declare properties of the original instrument" (§8.3.1, §8.3.2).
- *Own conclusion:* 16-bit velocity, key velocity, per-note controllers and the description text are MIDI 2.0 messages, so of these files only the Clip File can have them. In formats 0 and 1 a text about the piano belongs in FF 04 (instrument name).

## 11. The reference files

**The archive** M2-126-RF (listed, sound files not unpacked): 79 entries, 920,576,808 bytes: 7 MIDI files, 22 WAV recordings of the same music and tests, the rest are folders and system files of a Macintosh. There is no read-me and no licence in it.

**The MIDI files**, examined byte by byte (own). All are format 0 with one track and 480 ticks a quarter, channel 1, and have no SysEx message, so no Set Profile On either.

| File (beginning of the name) | Bytes | Seconds | Notes | Velocities | Messages of 64 (different values) | Remarks |
|---|---|---|---|---|---|---|
| 8Notes10Vel | 928 | 242 | 80 | the ten centres 10 to 117, and 127 | 1 | all A's from 21 to 105. Track name says 13 velocities, instrument name 10. Note Off velocity always 64. The only one with FF 20 besides Liszt |
| Brahms Op. 118 No. 2 | 27,873 | 264 | 1,666 | 1–90 | 3,502 (128) | **breaks a rule for the place of events**, see below. 3 notes of velocity 1. 7 Note Ons for a key that was not released yet. The pedal ends at 1, not 0 |
| Burgmüller Op. 100 No. 25 | 6,144 | 83 | 682 | 25–90 | 378 (89) | 2 messages of polyphonic pressure |
| Chopin Op. 10 No. 3 | 26,211 | 165 | 1,554 | 3–99 | 4,526 (113) | 26 of polyphonic pressure, values 0 and 127 only |
| Chopin Op. 10 No. 3 "pptoff" | 5,430 | 35 | 286 | 7–99 | 1,029 (110) | 5 of polyphonic pressure |
| Liszt Consolation 3 | 13,643 | 244 | 1,039 | 6–77 | 1,156 (128) | 1 Note On for a key that was not released yet |
| Sustain Pedal Check | 2,147 | 253 | 210 | 64 | 54 (27) | the pedal at 27 heights, 0 to 127, twice. Copyright in two FF 01 instead of FF 02, without an owner. Empty FF 03 |

**Do they follow the rules for Standard MIDI Files (RP-001)?**

| Rule | Result |
|---|---|
| Header, chunk lengths, variable-length quantities in the shortest form | yes, all seven |
| End of Track is present and the last event, with nothing after it | yes, all |
| No running status after a meta event; the first event has its status byte | yes, all |
| Every note ends | yes, all: as many Note Offs as Note Ons, always as a Note Off **message** |
| FF 03 at time 0 (must), FF 54 before any delta time (should), tempo and time signature at the beginning (should) | **not Brahms:** its first event comes after 1920 ticks, so all of these are there. The others: yes |
| Copyright in FF 02 ([smf.md](smf.md) section 5) | not used by *Sustain Pedal Check*, which writes text events |

In the five pieces the Note Off velocity really varies (35 to 124 different values), and pedal values are sent often: the median distance between two messages is 10 to 19 ticks.

## 12. Terms of use, as printed

**Both documents**, word for word: "ALL RIGHTS RESERVED. NO PART OF THIS DOCUMENT MAY BE REPRODUCED OR TRANSMITTED IN ANY FORM OR BY ANY MEANS, ELECTRONIC OR MECHANICAL, INCLUDING INFORMATION STORAGE AND RETRIEVAL SYSTEMS, WITHOUT PERMISSION IN WRITING FROM THE MIDI MANUFACTURERS ASSOCIATION." Copyright 2026 AMEI (Japan) and MMA (elsewhere).

**The reference files:** the archive holds no terms. The only sentence on their use is in §4.3: "Developers may use these files in listening tests, comparing against their own implementation." Passing them on is not mentioned, so we treat it as not allowed. They are not part of this repository.

## 13. Misprints

Found by us, by calculating and comparing.

| No. | Place | What is printed | What is right |
|---|---|---|---|
| P1 | §4.1 | *ff* about "0xD145F" | D145 (Table 6) |
| P2 | §3.2, §9.2.1 | "Section 9"; "Table 17", "Figure 10" | Section 10; Table 20, Figure 12 |
| P3 | §9.2.1 | length = 5 + "Number of Adjustment Points" × 3, which is the name of a field with the values 1 to 3 | the number of points, 9, 129 or 1025, is meant |
| P4 | Table 7 | 80000000 = −11.9 dB | −12.04 by the formula; −11.9 is 64 of 127 |
| P5 | Table 17 | FFFFFFFF gives velocity "0xFF00" | FFFF, being its top 16 bits |
| P6 | §4.2.3 | 50000000 and B0000000 are each in two ranges | no effect |
| P7 | §8.2 against App. C | controllers 72, 74: *should*, but "optional" | not settled |
| P8 | Tables 18, 21, 22 | the last byte of the profile number fixed as 01 | a device of level 00 has 00; not said |
| P9 | guide §7.1 | receiver's formula: speed = 10^((K2 + V) ÷ K1) | (V − K2) ÷ K1. As printed, velocity 127 gives 11 %, not 100 % |
| P10 | guide §7.1 | the slowest sounding hammer gets velocity 0 | in MIDI 1.0 that is a Note Off; at least 2 by section 2 |
| P11 | guide Table 7 | 90 counted as half pedal | the half pedal ends at 88 |
| P12 | guide Table 8 | controllers 120, 121, 123 with value 7F | 0 by MIDI 1.0 |
| P13 | guide §11.1 | names and date of the reference files | they differ from those in the archive |
