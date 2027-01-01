# How the crate is built: rules and checks

For everyone who changes the crate. What the crate has to do is in the [specification](specification.md); this page has the rules for the code and the documentation, the parts of the source, and what the checks show.

## 1. Rules for all code in `src/`

- **Nothing that can panic.** No `unsafe`, `unwrap`, `expect`, `panic!`, `unreachable!`, asserts, indexing, slicing with `[a..b]`, `as` (except lossless widening in `src/value.rs`). Plain `+ - * / %` and unary `-` on integers are forbidden: use `checked_`, `wrapping_`, or `saturating_` (only where the bound makes saturation impossible, with a comment that says why). Shifts only by constants smaller than the width. Division only by a `NonZero` type or `checked_div`.
- **Memory only through `crate::mem`.** `clippy.toml` lists the forbidden calls (`push`, `collect`, `clone`, `to_vec`, `sort`, `format!`, `Box::new` …). Types that hold a `Vec` or `String` have no `Clone`; where a copy is needed they have `try_clone()`. Every public function that allocates returns a `Result`.
- **What the reader and the view of the music hold is counted.** In everything that `read` or `Smf::music_within` calls, lists grow only through `mem::Limit`, which is handed on from call to call. Code that frees such a list must report it to the `Limit` (`less`, `back_to`). `tests/bounds.rs` compares the count with the allocator, to the byte.
- **No stable sort of the library,** because it allocates and aborts. Merge lists that are sorted already, or use `mem::sort_by_key`, a stable merge sort whose buffer can fail: `sort_by_key(list: &mut Vec<T>, key: impl Fn(&T) -> K) -> Result<(), OutOfMemory>`, `T: Copy`.
- **No counting by the library** (`count`, `enumerate`, `position`, `zip(0..)`), because its additions can panic. Use `numbered()` and `place_of()` of `crate::numbered`.
- **No recursion. Every loop moves forward** in the input or in a list of known length. Work grows with the size of the input, never with its square, never with a number stated in it (no loop over ticks).
- **No invented value.** Missing or impossible data is `None`, `Damaged` or a finding.
- **One path for each public type.** A module whose types its parent re-exports is private (except `message::channel` for `ChannelMessage`/`ChannelKind`, also re-exported at `message`). Only the names every first program needs are at the crate root; `clip::write` and `convert` re-export the shared write-outcome types from `smf::write`, and `music` re-exports `Half` from `translate`, each with `#[doc(no_inline)]` so callers need not import the other module.
- **`#[non_exhaustive]`** on every public enum that can grow: top-level file [`Content`](../src/read.rs), faults, findings, changes and refusals, errors, encodings, option enums (`Texts`, `Groups`, `OpenEnd`, `Inexact`, `AtEdge`), clip sections (`ClipPlace`), and message enums that a later MIDI standard can extend. Not on closed wire-message wrappers where callers must handle every case (`Live`, `AsMidi1`, `AsMidi2`), nor on enums closed by the format (`Format`, `NumberFault`).
- **`#[non_exhaustive]` on structs** that can gain fields in future versions: results (`Reading`, `Refused`, `Written`, `Passage`), file models (`Smf`, `Track`, `Clip`, `Finding`), option/builder inputs (`ReadOptions`, `WriteOptions`, `ToClip`, `ToSmf`, `NewClipNote`, each with constructors and `with_*` setters), and records of the music view (`Note`, `PlacedText`, `TempoChange` …). Not on fixed small values that callers construct or compare with literals (`NewNote`, `Spot`, `BarBeat`, `SysExPart`, `Chunk`, `Change { at, kind }`, `Refusal { at, why }`).
- `no_std` (with a default-on `alloc` feature for files and `Music`; live MIDI 1.0/2.0 works without a heap allocator); no dependency; oldest Rust 1.88. Names from MIDI, plain English comments that say why, `///` on every public item, `#[must_use]` where it fits. Lines up to 140 characters.
- Tests are in `tests/`, one file for each part, never in `src/`. Files that depend on `alloc` begin with `#![cfg(feature = "alloc")]`, and tests begin with `#![allow(clippy::disallowed_methods, clippy::disallowed_macros, clippy::unwrap_used, clippy::indexing_slicing)]`. Expected values come from the inventory or the standard, never from the code's own output.

## 1a. Rules for all documentation

The reader is a programmer who knows Rust and has a MIDI file or device, but has not read the standard, the specification or the rest of this documentation.

1. **Say what the reader needs to do the task,** in this order: what it is for, how to use it, what can surprise. Nothing else.
2. **No statement that nobody would doubt,** such as "a wrong note that looks right cannot be noticed" or "cannot prevent a panic in your own code". A limit is stated only if a reader would expect otherwise, and with what to do about it.
3. **Every phrase answers "of what, in what, from where?" by itself.** Not "with its place" but "with its byte position in the file and its track". Say where a number counts from.
4. **Explain a term where it first appears on a page,** in a few words, or link to it: tick, clip, running status, division, SysEx, meta event, bank. Give the usual English MIDI name, not one of our own ("time signature", not "meter").
5. **No internal code in public documentation:** no `B6`, `F3`, `D.3.3` or section number in front of a sentence. A reference to the standard goes to the end, in brackets, with the name of the document.
6. **Common words, one meaning each, normal word order.** "Has", "is in", "after", "without a warning"; not "stands", "behind", "in silence", "but for", "gives up". Use the same word for the same thing everywhere.
7. **Short.** One idea in a sentence. An example or a table in place of a paragraph. The why only where the reader would otherwise do the wrong thing.
8. **No dates,** unless the reader does something else because of them. What was compared is named with its version.
9. **A measured number comes with what it depends on:** the processor, the build and the input for a time; what the files were for a count. And with what the reader can conclude from it.
10. **No mark or word that leaves two readings open,** such as "–" for "not supported or not measured".
11. **True.** A number comes from a measurement or the code; if you cannot confirm a statement in the code, ask or leave it out.

## 2. The parts of the source

A name without an ending, such as `src/smf/write`, is a file (`write.rs`) or a folder with several files (`write/`).

| Part | Files | What the other parts use of it |
|---|---|---|
| Reader | `src/read.rs`, `src/program.rs`, `src/habit.rs`, `src/report.rs`, `src/smf/{read,frame,track,meta,wrapped}` | see the code below |
| Packets | `src/message/packet/` | `Packet` (1 to 4 words, `Copy`), `Packet::words()`, `Packet::from_words(&[u32]) -> Option<(Packet, usize)>` (by the fixed size of its type), `Packet::message() -> PacketMessage`; reserved packets are kept whole |
| System messages, names, scaling | `src/message/{system,sysex}`, `src/message/universal/` (one file for each family of messages), `src/names.rs`, `src/scale.rs` | `SystemMessage` (`Copy`), `Universal::read(&[u8])`, `Universal::write(..)`, the scaling functions `up`, `down`, `zero_up`, `zero_down`, `step`, `from_step` |
| Texts | `src/text/`, `check/src/bin/tables.rs` | `Encoding`, `Text`, `Known`, `LyricPart`, `decode`, `encode`, `guess`, `compose` |
| Music view | `src/music/`: `state/` (the settings of a channel), `time/` (tempos, bars, silences), `events`, `notes`, `texts` | `Music`, `Note`, `TempoMap`, `ChannelState` |
| Model, building and repair of a `.mid` | `src/smf/{event,model,build,repair}` | `Smf`, `Event`, `What`, `Adding` |
| Editing | `src/smf/edit/` (`append`, `clean`, `format`, `order`, `passage`, `transform`), `src/smf/{held,pairs,remake,texts}` | `EditError`, `Difference`, `Passage` |
| Writer | `src/smf/write/` (`plan` decides, `encode` gives the bytes), `src/riff.rs` | `Written`, `Change`, `WriteOptions`, `WriteError` |
| Live, translation, clips, conversion | `src/live/`, `src/translate/`, `src/clip/`, `src/convert/` | `ByteStream`, `PacketStream`, `Clip` |
| Sentences in English | `src/words/` | `Display` for findings, changes and events |

```rust
// src/read.rs  (all five types below are #[non_exhaustive])
pub fn read(bytes: &[u8], options: &ReadOptions) -> Result<Reading, Refused>;
pub struct ReadOptions { pub largest: u32, pub accept: Habits, pub most_memory: Option<u64> }   // ReadOptions::new(largest) + with_largest/with_accept/with_most_memory
pub struct Reading { pub content: Content, pub report: Report }   // as_standard/as_clip, into_standard/into_clip
pub enum Content { Standard(Smf), Clip(Clip) }
pub struct Refused { pub kind: RefusedKind, pub at: u32 }
pub enum RefusedKind { TooLarge, Empty, OtherFormat(OtherFormat), NoHeader, NoTrack, Memory, MemoryLimit, Steps }
// src/program.rs
pub enum Program { .. }  impl Program { pub const fn habits(self) -> Habits; pub const fn source(self) -> &'static str; }
// src/music
impl Smf { pub fn music(&self) -> Result<Vec<Music<'_>>, OutOfMemory>; }   // one; for format 2 one for each track
impl Smf { pub fn single_music(&self) -> Result<Music<'_>, NoMusic>; }   // NoMusic::NotSingle for format 2 without exactly one track
impl Smf { pub fn music_within(&self, most_memory: u64) -> Result<Vec<Music<'_>>, NoMusic>; }   // NoMusic { Memory, MemoryLimit, NotSingle }
```

## 3. Decisions about reading that tests refer to

Comments in the tests name this section. The full rules are in the specification, sections [2.2](specification.md#22-the-report) and [2.4](specification.md#24-damage).

- **Habits:** which faults do not count as damage is a parameter, `ReadOptions::accept`: a set of `Habit`s, or that of a named `Program`. Not accepted, a habit is damage and makes its whole track Uncertain. Accepted, it is no damage: level Repaired, `expected: true`, still in the report. What the fault itself leaves unknown stays unknown: a value above 127 stays `Damaged`, ticks after a too large delta time stay uncertain.
- **All places of all findings** are kept, not only the first ones.
- **The report is about bytes.** So `ReadOptions` has no `text` and no `silence`: a guessed encoding is stated by the text (`Known::Guessed`), long silences by `Music::silences(limit)`.
- **Budget of steps:** the reader of Standard MIDI Files counts its steps, a fixed number for each byte of the file, and ends with `RefusedKind::Steps` when they are used up. It guards against a bug in the crate.
- **End of a track:** if the stated end is neither the end of the file nor the start of another chunk, the plain reading goes no further than the next `MTrk` whose first event can be read; rules 1 to 3 of "Where a track ends" apply to what is before it. A chunk that is tried as a track is read only to its stated end.
- **Files that were cut off:** an event cut by the end of the file does not count as another damage.
- **Changed line ends:** all places count in the file as it was changed back; the account ends with one `RemovedLineEnds` stretch.
- **Larger contents** are in a `Vec`, not in a `Box`, because a `Box` cannot report too little memory.

## 4. What `check` shows, and what it cannot

`cargo run -p check -- all` runs all checks side by side, holding at most four compile slots at once (the `trial` slot runs `cargo test --jobs 4`); each check can be run alone by its name.

| Check | What it shows |
|---|---|
| `crash` | In the optimised code no function of the crate leads to a panic or an abort; in the unoptimised code no function calls itself, directly or through others, the deepest chain of calls stays below the limit of the stack, and nothing outside `src/mem.rs` leads to the end of the program for lack of memory. Every function that a user can call and that takes memory must be in one of the three lists of `memory`; one that is not found in the source is refused, unless it is inside another function. For x86-64 and i686 with Linux and for 64-bit ARM with Android, each with and without debug assertions. Every function that the compiler lists in the source was compiled and seen, generic ones for the types in `check/reach`. |
| `library` | What the crate calls outside itself is followed through the compiled library down to its last call, for the same three machines. A call or jump through a pointer cannot be followed. It is accepted only in functions that write to the caller's own output, which are listed by name: `core::fmt::write`, the methods of `Formatter` and of its builders, and those of the traits of `core::fmt`. |
| `self` | The tool itself works: one example of each kind of fault is refused, and the allowed forms pass. |
| `lints` | `unsafe` and the lints of its own list, forbidden from outside, so that no `allow` lifts them (for both default and `--no-default-features` builds); no-alloc library unit tests; forms that would hide code from the other checks; a comment with the reason at every loop of the forms below; no type that can contain itself. |
| `memory` | The check runs jobs, each with typical calls of the crate, and lets each allocation of a job fail once. The job must then end with an error; a result that does not report it is refused. Each job also has a limit for the memory it holds. Every public function that takes memory is in one of three lists: `SHOWN` for those that can return the error, with their job or test; `SILENT` for those without an error for it, with the reason; `HANDS_ON` for those that only hand results to a closure, where a closure inside the crate takes memory. |
| `trial` | Damaged files, and files made to take long, are read within a limit of time. |
| `folder <path>` | All files of a folder are read. |

**Rules that follow for `src/`**

- Above every `while` and `loop`, the `next` of an iterator, `cycle`, `repeat`, `successors` and similar functions, a range without an end, and a range up to a number that is neither a literal nor the length of a list, there is a comment `// Ends: …` that says why it ends. `MAX` is no literal, and `a.len()` counts only as the whole end, not in `a.len() * b`. A range that has a name (a variable, a parameter or a field) needs the comment where the same file loops over it by that name; most such ranges are only stretches of the file. `RangeInclusive::new(…)` and `Range { … }` always need it.
- A public type or function with a const number as parameter restricts it by a sealed trait (`where [u8; N]: Room`), and `check/reach` calls every method for each number.
- Every generic function is called in `check/reach/lib.rs`; `check crash` names what is missing there, `check instances` lists what was seen.
- No `Ord` and `PartialOrd` by `derive`: the `clamp` that comes with them panics. `value::ordered!` writes them. Every iterator whose type is `pub` has a `count` of its own (`numbered::count_of`); none is an `ExactSizeIterator`, whose `len` can panic.
- No `dyn` and no `fmt::Arguments`, which hides one; no `#[macro_export]`, no `cfg` except `#[cfg(test)]` before a file of `tests/` and standalone module-top-level `#[cfg(feature = "alloc")]` (never `not(...)`, never nested inside a function/struct/`impl`, never on a glob `use` or trait `impl`, so the default build audits 100% of `src/` and `--no-default-features` compiles a strict subset), no `#[path]` and `include!` elsewhere, no `size_hint` by hand. The crate never makes a `fmt::Error` itself, not under another name either. So there is no `default()` in a function that writes a text, and no `T::default()` in one that returns `Result<_, T>`.

**What it cannot show**

- That a loop ends, or how long it takes: for this there are the comments, the budget of steps and the tests with a limit of time. Work that grows with the square of the input is not seen.
- That a loop has its comment if its range is used in another way than those above. The tool searches the text for those forms only. It does not see a range that is handed to a function of the library, as in `a.zip(all)` or `a.extend(0..b)`; returned by a function or a closure; kept in a tuple, a list or an `Option`; taken out of a type by a pattern; or in a field over which another file loops; nor a type or function of the library under another name.
- That the crate never makes the error of a writer itself, if generic code does it in another way than by `default()` in the function that returns it: by a function that returns a `T`, by `unwrap_or_default()`, by a trait of the crate.
- Recursion through a pointer that only the user's code makes: a closure that calls the function to which it was given, or a trait object of the user's own type.
- Generic code for types that `check/reach` does not use. It is written so that these types decide nothing about safety. The same holds for the default methods that such a type takes over from the library, except those that the rules above exclude; and for what the library does with an iterator that the crate returns as `impl Iterator`.
- What the library does by its own description, on the types of the crate as on all others: `step_by(0)` panics; `sum` and `product` can overflow on an iterator of numbers; `to_string()` and `collect()` end the program if there is no memory. Nor what code of the user does that the crate calls.
- With debug assertions, two calls that can end the program remain in the compiled code, although they are never reached: the library tests its own unsafe code, and in `src/mem.rs` the library's handling of a full list is still there after our own test. Both are accepted there, and only there; `GUARDS` and `STAYS` in `check/src/crash.rs` say why. Anything else that is new in that build is refused.
- The stack that the library's own functions take, and what the system does if it does not have memory that it promised.
- Other machines and systems than the three, and other settings of the compiler than those in `check/src/compile.rs`.

**64-bit ARM (`check/src/arm.rs`):**

- Decodes AArch64 instructions against an explicit allowlist; any unrecognized instruction or operand fails the check.
- Register tracking resets at branch targets (as on x86-64/i686), except the stack pointer delta, which is verified against compiler unwind notes.
- Treats `brk` as an abort; rejects any `__aarch64_*` compiler atomic helpers (the crate uses no atomics).
- Large stack frames emit per-page stack-probe loads; staying below the stack limit prevents stack overflow there.
- Integer division by 0 returns 0 on ARM64 hardware, but rustc emits an explicit zero-check branch before it, which `crash` still flags.
- Runs unoptimized builds for ARM64 as well because its debug stack frames are larger than x86-64's.

**What it needs.** The `clippy` component and the targets `x86_64-unknown-linux-gnu`, `i686-unknown-linux-gnu` and `aarch64-linux-android` of the compiler, plus `c++filt`, `objdump`, and `aarch64-linux-gnu-objdump` for `library`.

**Another version of Rust.** The checks take any version from 1.88 on, but older ones than 1.99 can fail for reasons in their library or compiler: in 1.98.1 the way to write a number holds an index. `check crash` runs `library` too, because what the crate may call is allowed by its name, and only `library` shows that the functions of this compiler keep to it. If `library` fails with a new version, it names the function of the library and the way to the end of the program. Then find out whether the crate can come there. If it cannot, add the end to `KNOWN` or `OF_DERIVE` in `check/src/library.rs` with the reason; if it can, take the function off `ALLOWED` in `check/src/crash.rs` and change the crate. The functions that only `derive(Debug)` calls change often, so a rule allows them by the form of their name (`is_of_derive`).
