//! What the damage trials share: how a file is damaged, how its places move by that, and the counting.

use std::{
    fmt::Write,
    ops::Range,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
};

use crate::common::hex;

/// How places move by a damage at one place.
///
/// A byte taken out of a row of equal ones could have been any of them, and so could one that was put in:
/// the file is the same. So both know the whole row.
#[derive(Clone, Copy)]
pub enum Move {
    No,
    /// So many bytes were taken out; they began at one of the places `first..=last`.
    Out { first: usize, last: usize, count: usize },
    /// One was put in before one of the bytes `first..=last`.
    In { first: usize, last: usize },
}

impl Move {
    pub fn out(old: &[u8], at: usize, count: usize) -> Self {
        // One place further on the same file is left, if the byte that stays then equals the one that goes.
        let same = |start: usize| old.get(start + count) == Some(&old[start]);
        let before = (0..at).rev().take_while(|start| same(*start)).count();
        let behind = (at..old.len()).take_while(|start| same(*start)).count();
        Self::Out { first: at - before, last: at + behind, count }
    }

    pub fn put(old: &[u8], at: usize, value: u8) -> Self {
        let before = old[..at].iter().rev().take_while(|byte| **byte == value).count();
        let behind = old[at..].iter().take_while(|byte| **byte == value).count();
        Self::In { first: at - before, last: at + behind }
    }

    /// Where a border between two bytes can stand afterwards.
    pub fn border(self, old: usize) -> (usize, usize) {
        match self {
            Self::No => (old, old),
            // A border among the bytes taken out stands where they began.
            Self::Out { first, last, count } => (first.clamp(old.saturating_sub(count), old), last.clamp(old.saturating_sub(count), old)),
            Self::In { first, last } => (old + usize::from(last < old), old + usize::from(first <= old)),
        }
    }

    /// How many bytes a stretch can have lost, and how many won.
    pub fn change(self) -> (usize, usize) {
        match self {
            Self::No => (0, 0),
            Self::Out { count, .. } => (count, 0),
            Self::In { .. } => (0, 1),
        }
    }
}

/// How places move by the whole damage.
#[derive(Clone, Copy)]
pub enum Moved {
    /// At one place, or at two: the later one first, both by the places of the undamaged file.
    By { later: Move, earlier: Move },
    /// Only so many bytes are left.
    Cut(usize),
}

impl Moved {
    pub const NO: Self = Self::once(Move::No);

    pub const fn once(only: Move) -> Self {
        Self::By { later: only, earlier: Move::No }
    }

    /// Where a border between two bytes can stand afterwards.
    pub fn border(self, old: usize) -> (usize, usize) {
        match self {
            Self::Cut(_) => (old, old),
            // The later one does not move what stands before it, where the earlier one is.
            Self::By { later, earlier } => {
                let (least, most) = later.border(old);
                (earlier.border(least).0, earlier.border(most).1)
            }
        }
    }

    /// The largest stretch that an old one can have become.
    pub fn widest(self, old: &Range<usize>) -> Range<usize> {
        self.border(old.start).0..self.border(old.end).1
    }

    /// Whether `new` can be what the old stretch has become.
    pub fn leads(self, old: &Range<usize>, new: &Range<usize>) -> bool {
        let within = |(least, most): (usize, usize), at: usize| least <= at && at <= most;
        let length = old.end - old.start;
        let lengths = match self {
            // What is left of an event. Its content is compared too, so only an End of Track can pass
            // that lacks nothing but its length byte (specification 2.4, files that were cut off).
            Self::Cut(size) => return new.start == old.start && new.end == old.end.min(size),
            Self::By { later, earlier } => {
                let ((lost, won), (more_lost, more_won)) = (later.change(), earlier.change());
                (length.saturating_sub(lost + more_lost), length + won + more_won)
            }
        };
        within(self.border(old.start), new.start) && within(self.border(old.end), new.end) && within(lengths, new.end - new.start)
    }
}

#[derive(Clone, Copy, Default)]
pub struct Score {
    pub files: u64,
    pub refused: u64,
    pub noticed: u64,
    /// Events given out as certain that are not in the original, in files where damage was noticed.
    pub wrong_noticed: u64,
    /// The same where it was not.
    pub wrong_unseen: u64,
    /// Events that are given out nowhere, in files that were not refused.
    pub missing: u64,
    pub right_certain: u64,
    pub right_uncertain: u64,
    pub wrong_uncertain: u64,
    /// Sound files in which two all-zero events were called damage: counted apart.
    pub zeros: u64,
}

impl Score {
    pub fn numbers(&self) -> [u64; 10] {
        let Self { files, refused, noticed, wrong_noticed, wrong_unseen, missing, right_certain, right_uncertain, wrong_uncertain, zeros } =
            *self;
        [files, refused, noticed, wrong_noticed, wrong_unseen, missing, right_certain, right_uncertain, wrong_uncertain, zeros]
    }

    pub fn add(&mut self, other: &Self) {
        self.files += other.files;
        self.refused += other.refused;
        self.noticed += other.noticed;
        self.wrong_noticed += other.wrong_noticed;
        self.wrong_unseen += other.wrong_unseen;
        self.missing += other.missing;
        self.right_certain += other.right_certain;
        self.right_uncertain += other.right_uncertain;
        self.wrong_uncertain += other.wrong_uncertain;
        self.zeros += other.zeros;
    }
}

/// The files that fail a demand: how many, and the smallest with what differs.
#[derive(Clone)]
pub struct Failure {
    pub files: u64,
    pub bytes: Vec<u8>,
    pub text: String,
}

/// Wrong but certain events of the files that have a finding of one kind.
pub struct Blame {
    pub kind: String,
    pub files: u64,
    pub events: u64,
    /// The right events that are given out as certain in the same files.
    pub right: u64,
}

#[derive(Default)]
pub struct Tally {
    pub scores: [Score; 11],
    pub failures: [Option<Failure>; 4],
    pub blame: Vec<Blame>,
}

impl Tally {
    pub fn fail(&mut self, demand: usize, bytes: &[u8], text: impl FnOnce() -> String) {
        match &mut self.failures[demand] {
            // The smallest, and the first in the order of the bytes: the same whichever thread comes first.
            Some(failure) => {
                failure.files += 1;
                if (bytes.len(), bytes) < (failure.bytes.len(), &failure.bytes[..]) {
                    (failure.bytes, failure.text) = (bytes.to_vec(), text());
                }
            }
            none => *none = Some(Failure { files: 1, bytes: bytes.to_vec(), text: text() }),
        }
    }

    pub fn blame(&mut self, kind: &str, files: u64, events: u64, right: u64) {
        match self.blame.iter_mut().find(|blame| blame.kind == kind) {
            Some(blame) => {
                blame.files += files;
                blame.events += events;
                blame.right += right;
            }
            None => self.blame.push(Blame { kind: kind.to_owned(), files, events, right }),
        }
    }

    pub fn add(&mut self, other: &Self) {
        for (score, more) in self.scores.iter_mut().zip(&other.scores) {
            score.add(more);
        }
        for (demand, more) in other.failures.iter().enumerate() {
            if let Some(more) = more {
                self.fail(demand, &more.bytes, || more.text.clone());
                // `fail` counted one of them.
                self.failures[demand].as_mut().unwrap().files += more.files - 1;
            }
        }
        for more in &other.blame {
            self.blame(&more.kind, more.files, more.events, more.right);
        }
    }
}

/// The damage of a single byte, or of a few from it on.
#[derive(Clone, Copy)]
pub enum Edit {
    Change(u8),
    Remove,
    Add(u8),
    /// 16 bytes, but no more than up to this place.
    Zero { end: usize },
}

impl Edit {
    /// Damages `bytes` at `at`, up to where they are still those of `old`. `None` if that changes nothing.
    pub fn apply(self, old: &[u8], bytes: &mut Vec<u8>, at: usize) -> Option<Move> {
        match self {
            Self::Change(value) if value == old[at] => return None,
            Self::Change(value) => bytes[at] = value,
            Self::Zero { end } => {
                let end = end.min(at + 16);
                if old[at..end].iter().all(|byte| *byte == 0) {
                    return None;
                }
                bytes[at..end].fill(0);
            }
            Self::Remove => {
                bytes.remove(at);
                return Some(Move::out(old, at, 1));
            }
            Self::Add(value) => {
                bytes.insert(at, value);
                return Some(Move::put(old, at, value));
            }
        }
        Some(Move::No)
    }
}

pub const ADDED_VALUES: [u8; 6] = [0x00, 0x40, 0x7F, 0x80, 0x90, 0xFF];

/// Damages so many places, every `step`th, on all processors.
pub fn on_all_processors(places: usize, step: usize, damage: impl Fn(usize, &mut Tally) + Sync) -> Tally {
    let next = AtomicUsize::new(0);
    let work = || {
        let mut tally = Tally::default();
        loop {
            let at = next.fetch_add(step, Ordering::Relaxed);
            if at >= places {
                return tally;
            }
            damage(at, &mut tally);
        }
    };
    let mut tally = Tally::default();
    let threads = thread::available_parallelism().map_or(4, usize::from);
    thread::scope(|scope| {
        let workers = (0..threads).map(|_| scope.spawn(work)).collect::<Vec<_>>();
        for worker in workers {
            match worker.join() {
                Ok(part) => tally.add(&part),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
    });
    tally
}

/// The rows for the kinds of damage, then the findings to blame, then the demands that are not met.
pub fn table(title: &str, kinds: &[&str], demands: &[&str], tally: &Tally) -> String {
    let mut out = format!("\n{title}\n{:<11}", "");
    for column in
        ["files", "refused", "noticed", "wrong!not.", "wrong!uns.", "missing", "right cert.", "right unc.", "wrong unc.", "zeros"]
    {
        write!(out, "{column:>12}").unwrap();
    }
    for (kind, score) in kinds.iter().zip(&tally.scores) {
        write!(out, "\n{kind:<11}").unwrap();
        for number in score.numbers() {
            write!(out, "{number:>12}").unwrap();
        }
    }
    out.push('\n');
    let mut blame = tally.blame.iter().collect::<Vec<_>>();
    blame.sort_by(|one, other| other.events.cmp(&one.events).then_with(|| one.kind.cmp(&other.kind)));
    for Blame { kind, files, events, right } in blame {
        writeln!(out, "  {events:>9} wrong but certain events beside {right:>9} right ones in {files:>7} files: {kind}").unwrap();
    }
    for (demand, failure) in demands.iter().zip(&tally.failures) {
        if let Some(Failure { files, bytes, text }) = failure {
            writeln!(out, "  FAILED {demand}\n    {files} files, the smallest: {}\n    {text}", hex(bytes)).unwrap();
        }
    }
    out
}
