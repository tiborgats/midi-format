# How reliable the report is

This page answers three questions about `Reading::report`. The numbers come from two trials in which 1.6 million damaged files were read and compared with the undamaged originals.

*Noticed* means here that the file was refused, or that the report has a finding not already present in the undamaged original that is damage (`Finding::damage`) or a loss (`Level::Lost`). *Certain* events have the level Exact or Repaired and a certain time:

```rust
event.level() <= Level::Repaired && event.tick().certain
```

## If the report shows no fault, can I trust the file?

It depends on what can have happened to the file:

| What happened | Standard MIDI File (`.mid`) | MIDI Clip File (`.midi2`) |
|---|---|---|
| bytes lost or added, or the file cut off | nearly always noticed. In the few cases that were not, no event was wrong | a single byte, or a cut: always noticed, except bytes added after the end, which harm nothing. Several bytes at once can go unnoticed, because a multiple of 4 can be whole packets |
| a byte changed | noticed in about half of the cases | noticed in 8 of 100 cases |
| 16 bytes in a row set to 0 | nearly always noticed: 5 of 3,215 cases were not | noticed in 231 of 1,206 cases |

An unnoticed change gives another valid file. **If a file must arrive unchanged, compare it with its source, or keep a checksum:** neither format has one.

## If the report shows a fault, can I trust the rest?

![Decision tree showing how faults, accepted Habits, truncation, and Track 0 damage propagate to event, track, and timing trust levels.](images/damage-rules.svg)

**Yes, everything that is marked as certain.** In a track with noticed damage, no wrong event was marked as certain, in any of the damaged files. The reader achieves this by marking the whole track as uncertain, or the whole clip.

This holds for the track with the damage. If two tracks are damaged, the damage of one can be noticed and that of the other not; for the other track the first question applies.

## What do I risk when I accept a habit?

Some programs always break a certain rule of the standard, and real damage can look the same. With [`Habits`](../src/habit.rs) you say which of these faults are no damage in your file. If the file is damaged after all, the reader marks wrong events as certain that it would otherwise have marked as uncertain.

- Accept a habit only for a file whose source you know, and only the habit of that source. `Program::habits` gives it for a known program.
- `DataByteAbove127` and `TrackLengthWrong` have the highest risk, because a changed byte and a lost or added byte look just like them. [The numbers for each habit](#what-an-accepted-habit-costs) are below.
- An accepted fault stays in the report, with `Finding::expected` set.

## How the trials work

Files whose content is known, made for the trials, are damaged at every byte in turn (after the 8-byte `SMF2CLIP` header for Clip Files, since a damaged header is refused). For Standard MIDI Files there are twelve, the largest near 2 KB; for Clip Files five. Every event that is read from a damaged file is compared with the original. An event is counted as **wrong but certain** if it is marked as certain, but the original has no event with this content at this place and time.

- **One changed byte can make many events wrong.** The file states for each event how long after the previous one it comes. If one such time has changed, all events after it in the track have moved, and each of them is counted.
- **The numbers do not say how likely damage is in your files.** The trials try each kind of damage once at each byte. Three fifths of the Standard MIDI Files with one changed byte come from the largest of the twelve.

The files and the damage are fixed, so you get the same numbers when you run the trials yourself in the repository (the Standard MIDI File tables below count the twelve plain `.mid` files, excluding the four RIFF-wrapped files that the test prints separately under `RIFF frames`):

```text
cargo test --release --test trial -- --nocapture
cargo test --release --test trial_clip -- --nocapture
```

What the trials demand of the reader is in [section 11 of the specification](specification.md#11-the-damage-trial).

## Standard MIDI Files

No habit accepted, as with `ReadOptions::new`:

| Damage | Damaged files | Refused | Noticed in the report | Not noticed | Wrong but certain events |
|---|---:|---:|---:|---:|---:|
| one byte changed, to each of the 255 other values | 822,885 | 12,240 | 404,874 | 405,771 | 10,797,802 |
| one byte removed | 3,227 | 72 | 3,143 | 12 | 0 |
| one byte added, with six different values | 19,362 | 306 | 18,950 | 106 | 0 |
| 16 bytes set to 0 | 3,215 | 132 | 3,078 | 5 | 21 |
| the file cut off | 3,227 | 264 | 2,922 | 41 | 0 |
| 2 to 8 bytes taken out | 22,169 | 672 | 21,483 | 14 | 0 |
| one byte changed in each of two tracks | 365,457 | 0 | 249,415 | 116,042 | 12,866,439 |
| one byte removed in each of two tracks | 1,438 | 4 | 1,434 | 0 | 0 |
| one byte added in each of two tracks | 8,628 | 15 | 8,607 | 6 | 0 |
| 16 bytes set to 0 in each of two tracks | 1,422 | 4 | 1,418 | 0 | 0 |

- **"Not noticed"** also has files whose report shows a fault that is no damage: one that concerns only the changed event.
- **In the two-track rows** a file counts as noticed if the damage of one track was noticed. The wrong events are those of the other track.

## Clip Files

A clip consists of packets of a fixed size. A changed byte after the 8-byte `SMF2CLIP` header therefore moves nothing after it, and usually leaves a valid clip. None of these post-header damaged clips was refused (damaging the 8-byte header itself is refused as `NoHeader`).

| Damage | Damaged files | Noticed in the report | Not noticed | Wrong but certain events |
|---|---:|---:|---:|---:|
| one byte changed, to each of the 255 other values | 325,380 | 25,824 | 299,556 | 528,534 |
| one byte removed | 1,276 | 1,276 | 0 | 0 |
| one byte added | 7,656 | 7,586 | 70 | 0 |
| 16 bytes set to 0 | 1,206 | 231 | 975 | 2,966 |
| the file cut off | 1,276 | 1,276 | 0 | 0 |
| 4 to 16 bytes taken out | 15,938 | 11,896 | 4,042 | 13,315 |
| 1 to 6 whole packets taken out | 843 | 155 | 688 | 2,497 |

- **One byte changed, not noticed:** in 132,847 of the 325,380 files the report had no finding at all. The others have a finding that is no damage, most often a reserved bit that is set.
- **One byte added, not noticed:** in all 70 cases the byte was after the end of the clip.

## What an accepted habit costs

The same trial of Standard MIDI Files, with **all ten habits accepted at once**. Wrong but certain events:

| Damage | No habit accepted | All habits accepted |
|---|---:|---:|
| one byte changed | 10,797,802 | 26,784,265 |
| one byte removed | 0 | 180,400 |
| one byte added | 0 | 1,145,445 |
| 16 bytes set to 0 | 21 | 144 |
| the file cut off | 0 | 93 |
| 2 to 8 bytes taken out | 0 | 1,434,964 |
| one byte changed in each of two tracks | 12,866,439 | 31,733,713 |
| one byte removed in each of two tracks | 0 | 215,343 |
| one byte added in each of two tracks | 0 | 1,361,368 |
| 16 bytes set to 0 in each of two tracks | 0 | 54 |

The same by habit: the files in which a fault of this kind was accepted and at least one event was wrong but certain. A file with several accepted faults counts in each of their rows, so the rows cannot be added up. No habit was tried alone. The [specification](specification.md#breaches-that-the-caller-may-accept) says exactly what each habit means.

| Accepted habit | The fault | Files | Wrong but certain events in them |
|---|---|---:|---:|
| `DataByteAbove127` | a data byte above 127 in a channel message | 391,338 | 42,322,790 |
| `TrackLengthWrong` | a wrong track length | 44,575 | 4,353,574 |
| `SystemMessageAsEvent` | a system message as an event of the file | 9,700 | 1,109,203 |
| `StatusLeftOutAfterMeta` | no status byte after a meta event | 3,434 | 189,045 |
| `StatusLeftOutAfterSysEx` | no status byte after a SysEx | 2,439 | 161,546 |
| `EndOfTrackMissing` | no End of Track | 13,166 | 104,273 |
| `StatusInSysEx` | a byte above 127 inside a SysEx | 4,056 | 102,090 |
| `EventsAfterEndOfTrack` | events after End of Track | 49 | 3,508 |
| `DeltaTimeTooLarge` | too large a time between two events | 543 | 1,578 |
| `LooseBytes` | bytes that belong to no chunk | 266 | 798 |
