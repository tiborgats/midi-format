# midi-format: Rationale

Why the crate is built as it is: for each decision what was decided, why, and what else was considered. Read it before you change one of these decisions. What the crate does in detail is in the [specification](specification.md), what it had to achieve in the [requirements](requirements.md).

The evidence is in [the standard](research/standard/README.md), [faults in practice](research/faults.md), [the crates that exist](research/crates.md) and [what others do better](research/features.md).

## 1. A crate of our own

**Decided:** a crate without dependencies and without `unsafe`, not a fork or a layer around another one.

**Why:** the reader must continue after damage and account for every byte. That shapes its core, and none of the 19 crates compared does it. Everything else that they lack could be added; this could not.

| Considered | For | Against |
|---|---|---|
| A layer around `midly` | least to write; the crate most used | panics on 14 bytes; loses the rest of a damaged track; nothing of MIDI 2.x. The layer would have to read the file itself to know what was lost, so it would be a second reader |
| A fork of `midly` | the panic is one line | the reader has to be rewritten all the same, to continue after damage; 14 lines of `unsafe`; 2.x missing |
| `oxideav-midi` | both kinds of files; every event kept; no panic in the test | part of a synthesizer of 53,463 lines; no byte positions in its errors; does not continue after damage; loses unknown chunks |
| `tutti-midi-file` | both kinds of files; byte positions in errors | was 14 days old when compared, unpublished, one author; its model always has a tempo and moves names, so it changes files by design |
| A C or C++ library | long in use | a bug there is a wrong memory access that Rust cannot contain; a C compiler for every target |
| Our own for files, an existing crate for the MIDI 2.0 messages | `zmidi-ump`, `manguebyte-midi` and `oxideav-midi` returned all 67 defined messages unchanged | these are an alpha version, a kit of 17,605 lines and a synthesizer; the message types are tables that the inventory has anyway; and any new version of a foreign crate can panic again |
| **Our own** | continuing after damage, the account of all bytes and both kinds of files are planned in from the start; one party answers for it | all of it has to be written and proven |

The tests of the comparison (41 sound files, 13 irregular and 34 damaged files, a million changed files) and its small reference reader are kept in `tests/survey` and test this crate too.

## 2. Two models for two kinds of files

**Decided:** `Smf` for Standard MIDI Files and `Clip` for MIDI Clip Files, each complete, and functions that convert between them and list what cannot be carried over. Notes, seconds and bars are worked out from `Smf`; for a clip, convert it first.

**Why:** the two formats can say different things, so a common model would lose some of both.

| Considered | For | Against |
|---|---|---|
| Everything becomes MIDI 2.0 packets | one model; the direction the standard takes | markers, cue points, names of tracks and of instruments have no packet; bank and parameter messages are joined, so the file cannot be given back |
| Everything becomes MIDI 1.0 events | the simple one | values of 16 and 32 bits are cut to 7 bits |
| **Two models** | nothing is lost | a program that wants notes from a clip has to convert it |

## 3. One tolerant reader

**Decided:** one reader that reads every file as far as possible and reports every fault. A program that wants to be strict asks the report. The [catalogue](research/faults.md#7-strict-or-tolerant) compares the four possible ways.

**Why:** two readers, or a switch, would give two results for one file, and twice the code to prove.

## 4. The caller names the habits it accepts

**Decided:** `ReadOptions::accept` takes a set of single faults (habits) that do not count as damage. By default it is empty.

**Why:** some programs always break a certain rule, such as leaving out the End of Track or the status byte after a text. A lost byte can look the same. The bytes do not show which it was; the caller may know where its files come from.

It is not a second way of reading: events, values and places come out the same, only the judgement differs. An accepted fault stays in the report, with every place.

| Considered | For | Against |
|---|---|---|
| Such faults always count as repaired | most such files are sound | damage that looks the same is then marked as certain |
| They always count as damage | nothing wrong is marked as certain | all tracks of a program that breaks a rule in every file are uncertain, and nothing can be done about it |
| Judge afterwards, by asking the report | the reader needs no parameter | one damage makes a whole track uncertain; the events would stay so, and writing would still demand that all of it be settled |
| **A set of single faults, given to `read`** | the caller vouches for exactly what it knows; the default excuses nothing | one parameter; the damage trial also runs with all habits accepted together |

**The crate knows the habits of some programs** (`Program`), although otherwise it knows no other program. Without this, every caller would have to search for the same faults again. A program is in the list only with a source for its fault, and its set has that fault and no other. [Few have one](research/features.md#7-programs-and-their-documented-faults); for the large sequencers no source was found, so they are not in the list.

## 5. Damage makes the whole track uncertain

![Decision tree showing how faults, accepted Habits, truncation, and Track 0 damage propagate to event, track, and timing trust levels.](images/damage-rules.svg)

**Decided:** as soon as damage is noticed in a track, all its events and times are Uncertain. The exception is a file that was cut off: what is there is whole.

**Why:** three claims that seem natural are wrong:

- **"What was read before the fault is safe."** If a byte is missing in a stretch without status bytes, the reader takes the time of the next note for a velocity, a key for a time, and continues without noticing, until some byte fits nowhere. So the damage is *before* the place where it is noticed.
- **"If the end of the track and the next chunk agree, only the length in the track header is wrong."** One lost byte inside the track gives exactly this picture. In `00 90 3C 40 | 81 48 80 3C 40 | …` without the `81`, everything reads without a fault, every note is ended, and every later time is 128 ticks early. The length itself is wrong only if the difference has a known cause: it is 0, or the largest number, or the same mistake of counting in every one of several tracks. Even a 0 can come from an added byte before the length; that case can be recognised.
- **"No note is wrong after a fault without being marked."** One changed byte can turn a velocity of 60 into 61, and the file is still valid. What can be demanded is this: once damage *is* noticed, nothing that it may have touched is marked as certain.

How far the doubt has to reach depends on what was noticed:

| Noticed | What may be wrong |
|---|---|
| Only the stated length does not fit | anything in the track; nothing shows where |
| The file ends early | nothing that is there |
| An event cannot be read | a stretch before it |

**The cost:** one impossible volume value makes a whole track Uncertain, although the rest is almost surely right, unless the caller accepts that fault. The notes are all there and can be used. That is better than marking something as certain that is not.

**Considered:** finer rules that keep some events of a damaged track as certain. One would be taken only if it left no wrong event unmarked in files damaged at every byte. None is built. The coarse rule passes this test ([results](unseen-damage.md)).

## 6. Reading stops at the first unreadable byte of a track

**Decided:** the rest of the track is reported as lost.

**Why:** continuing could only save what would otherwise be lost, and what it saved would still be Uncertain.

### The way back in

Ways to continue at a later place of the track:

| Way | For | Against |
|---|---|---|
| **Stop at the fault** | simple, never wrong | everything in the track after one unreadable byte is lost |
| Continue at the next byte and take what comes (music21) | simple | gives nonsense as music |
| Continue at the first place from which the bytes can be read exactly to the End of Track | simple; no number to be chosen | with a second damage further on nothing is saved; how often this fits by chance is not known |
| Weigh every reading by the bits it takes to explain the bytes with it: gaps and faults cost, data bytes earn | one measure for all kinds of damage | tried on twelve small tracks, these costs could not distinguish a shifted reading from the right one, and three small faults became one gap |

## 7. What is written

**Decided:** only what the standard allows; and where it leaves a choice, the form that no reader misunderstands.

| Question | Considered | Decided, and why |
|---|---|---|
| A status byte that repeats the one before | leave it out: smaller. Always write it: at most nearly a third larger | **always write it.** Both follow the standard, but readers disagree about leaving it out, and one lost byte then spoils more. Size does not matter here |
| End of a note without a known release velocity | Note Off with 64, the standard's value for "not sensed"; Note On with velocity 0, the standard's second form of a note's end | **Note On with velocity 0** in MIDI 1.0 messages. The standard allows it where no release velocity is sensed, and wants Note Off where one is. A receiver treats it like 64; but a 64 in a file can also have been measured, a 0 cannot |
| Tempo in a track where it is not allowed | leave it; refuse; move it to the first track at the same tick | **move it, and list the change.** The sound is the same and the file becomes correct |
| Faulty events of a file that was read | write them; leave them out without a report; refuse | **refuse, and name each,** until the caller has decided for each kind: leave out, or set a value |
| Giving back an unchanged file byte for byte | keep every peculiarity of the writer in the model | **not in the model.** To get the same bytes, copy the file. Keeping padded lengths and omitted status bytes would double the model for no musical gain |

## 8. The encoding of texts

**What the standard says:**

| Text | Encoding |
|---|---|
| Titles, track names, markers and other texts | plain ASCII is *advised* for exchange. Other codes are possible between programs on one computer; none is named |
| Copyright | plain ASCII by definition |
| Lyrics | Western European by default; reserved characters for ruby, line ends and song facts; `{@JP}` for Japanese; any other in Unicode, marked by the byte order mark ([RP-026](https://amei.or.jp/midistandardcommittee/Recommended_Practice/e/rp26.pdf) §6.1) |
| Clip Files | UTF-8 without a byte order mark, accents joined with their letters (NFC) |

**Decided for writing:** existing read texts keep their original bytes unless re-encoding is requested. For newly set lyrics and copyright the rule of the standard applies; for all other newly set texts ASCII where it is enough, else UTF-8 (with a byte order mark only when bare bytes would otherwise look like a Windows encoding or begin with U+FEFF). The caller can demand another encoding if a certain program needs it.

| Considered for a title with other letters | For | Against |
|---|---|---|
| The nearest plain letters ("Oszi dal") | follows the advice | loses letters without need, because the standard permits others |
| Western European | what some programs assume | has no ő, ű, no Cyrillic, no Japanese |
| Unicode with a byte order mark | as in the lyrics | the rule for lyrics is for lyrics only; programs show the mark as letters |
| **UTF-8 without a byte order mark** | has every letter; can be recognised with near certainty, because other texts are hardly ever valid UTF-8 by chance; the form of MIDI 2.0 | no document of MIDI 1.0 names it |

**Decided for reading,** in this order: what the file declares; plain ASCII; valid UTF-8; and only then a guess for all remaining texts of the file together.

- The guess uses what letters do in every language: a word does not mix scripts, a capital does not follow a small letter, a Latin word has some plain letters. That separates most Japanese, Cyrillic, Greek and Latin titles, not all.
- Western and Central European texts cannot be distinguished by their bytes (`F5` is õ in one and ő in the other). So the caller can name an encoding to prefer, for example by the language of its user. Without it the Western one is taken, the default of the standard.

## 9. How it is kept safe

| Danger | What prevents it |
|---|---|
| Panic | no `unsafe`, no indexing, no unchecked arithmetic, no `unwrap`, forbidden by lints for the whole crate; no dependency that could panic instead; no recursion; a check of the compiled code |
| Endless loop | every loop moves forward in the file or in a list of known length; the reader of Standard MIDI Files also has a budget of steps |
| Too much memory | nothing is reserved by a number that the file states; the memory is at most a fixed multiple of the size of the file |
| Too much time | the work grows with the size of the file, never with its square |
| Loss without a report | every byte belongs to exactly one stretch of the account; a test adds them up on every input |

Details are in the specification, [section 8](specification.md#8-safety).

## 10. What belongs in the crate

**Decided:**

| Inside | Outside |
|---|---|
| what turns bytes into values and back, or answers a question whose answer the file or the standard gives: the state at a tick, one stream of all events, names | what needs taste or a tolerance: quantising, chords, a guessed key |
| changes that the caller asks for and that can be listed one by one: another format, a passage, another key | changes that happen by themselves, or that drop music |
| what must be remembered between two live messages | what needs a clock, a device or a dialogue between two sides |

The [list of features](research/features.md) has a reason for each one that was compared, [crate-scope.md](research/standard/crate-scope.md) one for each part of the standard.

- **Live messages are inside, the connection is not.** To cut a stream into messages needs the same types and tables as a file, but no clock and no system. Finding and opening a device, USB, Bluetooth and sending at the right time differ on each system and need calls into it, in Rust `unsafe`. `midir` or another crate does this part.
- **Also outside:** sound; dialogues between two devices (MIDI-CI, sample dumps); unpacking archives; XMF and DLS, which are containers and sounds of their own; the MIDI 2.0 container for several tracks, which is not published. Messages of these kinds that are in a file are kept whole and named.
- **No `serde`,** although many crates have it. It would be a dependency, and the names of our types would become a file format that may never change.
