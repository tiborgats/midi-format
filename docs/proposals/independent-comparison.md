# Proposal: a comparison that does not depend on our own judge

**Status: trial made, nothing built.** It concerns the row "Accepted without any warning" in the [README](../../README.md#compared-with-other-crates), where this crate has 0. The trial found no file that contradicts the 0, so the README stays as it is. The comparison program below is worth building only if the table is to convince others.

## The problem

The 0 is counted in files that are "damaged", and a file is damaged if [`tests/survey/refsmf.rs`](../../tests/survey/refsmf.rs) says so. That reader is ours, and [`tests/random.rs`](../../tests/random.rs) fails if this crate does not report a file that it calls damaged. So 0 is a condition that the crate must meet before a release. It is not something that the comparison found out. The other crates were written without this judge.

Two more things make the row hard to trust:

- The program that ran the other crates is not in the repository, so nobody can repeat the count.
- The README does not show the strongest rivals in this row: `formatkit-audio` has 15 and `scriptorium-midi` 8 ([survey](../research/crates.md#51-one-million-changed-files)).

## The proposal

**Do not judge the files at all.** Take files that every compared crate reads without a report, change some bytes, and count one thing for each crate: **how many of the changed files does it read without a report?** That a file was changed is a fact, so no reader has to decide what is damaged.

| Result | When, for reading alone |
|---|---|
| reported | the crate returns an error or a warning. For this crate: `read` fails, or `report.faults()` is not empty |
| **not reported** | everything else |
| crashed | the crate panics |

No crate can reach 0, because some changes give another valid file. The number is only useful next to those of the other crates, and next to the number of files that no crate reported.

**A second count uses the judgement of somebody else.** The collection [test-midi-files](https://github.com/jazz-soft/test-midi-files) (MIT licence) has 76 `.mid` files. Its author named 19 of them as faulty: 14 `test-illegal-message-…`, 2 `test-corrupt-file-…`, `test-empty-file`, `test-not-a-midi-file` and `test-tempo-events-track-smf1-bad`. Count for each crate how many of the 19 it reads without a report, and how many of the other 57 it reports. The last number is needed because a crate that reports a fault in every file would otherwise win.

### What a trial of it gave

Seven crates; one to four random changes in each file, made by `mutate` in [`tests/survey/files.rs`](../../tests/survey/files.rs), as in the survey. Half of the files with one track also get the length of that track corrected, so that the damage is inside it.

Changed files that were not reported:

| Crate | our files, seed 20261226 | our files, seed 777 | files by another author, seed 20261226 |
|---|---:|---:|---:|
| *Changed files* | *198,843* | *198,888* | *29,969* |
| midi-format 0.9.0 | **5,517** | **5,535** | **2,894** |
| formatkit-audio 0.2.5 | 5,951 | 5,996 | 2,977 |
| sim-lib-midi-smf 0.4.0 | 6,211 | 6,252 | 3,029 |
| midly 0.5.3 with `strict` | 7,623, crashed on 197 | 7,587, crashed on 169 | 3,165, crashed on 5 |
| midi_file 0.2.0 | 8,541 | 8,660 | 4,331 |
| oxideav-midi 0.0.6 | 12,789 | 12,682 | 3,332 |
| midly 0.5.3 | 108,524, crashed on 220 | 108,971, crashed on 196 | 27,401, crashed on 5 |
| *Reported by no crate* | *5,502* | *5,508* | *2,881* |

The files by another author are from test-midi-files. Only files that all seven crates read without a report were changed: 40 of our 41, and 50 of the 74 that are smaller than 20,000 bytes. The trial also required that the six other crates can write the file again. The final program does not need that, and for the 50 files it made no difference.

The 76 unchanged files by the other author:

| Crate | named as faulty, not reported (of 19) | not named as faulty, reported (of 57) |
|---|---:|---:|
| midi-format | **0** | 4 |
| formatkit-audio | 1 | 3 |
| midly with `strict` | 1 | 3 |
| oxideav-midi | 1 | 2 |
| sim-lib-midi-smf | 10 | 4 |
| midi_file | 13 | 2 |
| midly | 17 | 0 |

What this shows:

- **This crate has the best number in all three columns, but it is not 0.** Nearly all the files that it did not report were reported by no other crate either.
- **`formatkit-audio` is close:** it missed 8 % more of our files, and 3 % more of the others. The large difference is to `midly` without `strict`.
- **None of the 13,946 files that this crate did not report breaks the standard.** Our reference reader finds no fault in them. In 55 of them (15, 27 and 13) another crate reported something. These were looked at one by one:

  | What the other crate refused | Files | What the standard says |
  |---|---:|---|
  | a meta event that is longer than usual | 38 | must be read, and the extra bytes ignored. This crate lists it as a harmless finding |
  | a port number (`FF 21`) above 127 | 15 | this event is in no official document |
  | a time signature with the denominator 2,048 | 1 | allowed |
  | an unknown chunk before the first track | 1 | must be skipped |

- **In the other direction,** this crate alone reported 95 of the 29,969 changed files by the other author, for three reasons: a byte above 127 inside a SysEx message (53), a meta event at a place where the standard does not allow it (29), a SysEx message without its end (13).
- **Of the files that their author named as faulty, this crate reports all.** This is a 0 that does not come from our own judge. But it is a small number of files, and 14 of the 19 have the same kind of fault.
- **The 4 other files that it reports** have two tracks in format 0, a status byte left out after a meta event or after a SysEx message, and a tempo outside the first track (named "nonstandard" by the author).

### What to change, if the table is to convince others

1. **The text.** In the README, name the row "Accepted without any warning, of 965,356 files that our own reference reader calls damaged", remove its ✅, and add to footnote ²:

   > Our tests require this 0. In the same count `formatkit-audio` has 15 and `scriptorium-midi` 8.

2. **Write a new comparison program and put it in the repository,** in a folder `compare/`: its own `Cargo.toml` and `Cargo.lock` with exact versions, not a member of the workspace and not in the published package. This crate then still has no dependency. It has the seven crates of the trial and `scriptorium-midi`, with one short function for each. It is built in release mode with `overflow-checks = true`, as in the survey, because the crashes of `midly` depend on that. It is built twice, with and without the feature `strict` of `midly`, because Cargo cannot use both forms of one version in one build. The old private program cannot be published as it is: it uses code of other private projects.

3. **Replace the README row** by three, and add `formatkit-audio` to the crates shown:
   - changed files that were not reported (the files by the other author, 200,000 changes, seed 20261226; the footnote says how many no crate reported)
   - files named as faulty by their author that were not reported, of 19
   - other files of the same author that were reported, of 57

   The results for our own files go into the [survey](../research/crates.md).

4. **List the disagreements, in both directions.** The program prints, by kind and with the smallest example, the changed files that only this crate reports, and those that it does not report but another crate does (for the trial, the second list is the table above). For each kind, write down which crate is right, with the place in the standard. The first of the three rows gets a ✅ only after that.

5. **Keep `tests/random.rs` as it is.** It is a good test of the crate, but no source for a comparison. In the survey the old column stays, with the note that this crate was developed against this judge and the others were not.

Step 1 can be done alone. Steps 2 to 4 belong together.

## Other ways that were considered

| Way | For | Against |
|---|---|---|
| Only publish the old program | anyone can repeat the count | the judge is still ours, so the 0 still proves nothing |
| Take a reader by someone else as the judge | not ours | it has faults too, and a crate by the same author, or with the same view of the standard, would win |
| Let the majority of the crates decide | no single judge | many crates make the same mistakes, and the majority is then wrong; crates that copy each other count twice |
| Only step 1 | almost no work | honest, but the reader gets no useful number in its place |
| Remove the row | no work | the difference to `midly`, the most used crate, is real and important for the choice |
| Count only changed files that the crate reads differently from the unchanged one | leaves out changes that do no harm | needs a definition of "the same" for each crate, and favours crates that drop data: a change in dropped data looks harmless. In the trial it made `formatkit-audio` look better than it is |
| **Count every changed file without a report** | needs no opinion about the standard; repeatable; works with files by others and with crates that cannot write | harmless changes count too; does not say *why* a file should have been reported, which is why step 4 is needed |

## What the new comparison cannot show

- **How often this happens with real files.** The changes are random.
- **Whether a crate reads an unchanged file correctly.** The survey tests that separately ([5.3](../research/crates.md#53-the-41-sound-and-14-irregular-files)).
- **How the crate does with files that we have never seen.** We had test-midi-files while the crate was developed.
- **That we are neutral.** We still choose the files, the kinds of change and the crates. Publishing the program lets others change all three.
