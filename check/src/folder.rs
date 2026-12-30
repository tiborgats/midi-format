//! Reads every file below a folder. Prints totals only: neither names nor contents of single files.

use crate::Outcome;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};

/// How a file ends that the reader refuses, though nothing is wrong with the file.
const OUR_FAULT: &str = "refused through a fault of ours";

/// Reads one file and says in a few words how it ended. The totals count each ending.
fn examine(bytes: &[u8]) -> &'static str {
    use midi_format::{read, report::Level};
    match read::read(bytes, &read::ReadOptions::new(u32::MAX)) {
        Ok(reading) => match reading.report.worst() {
            Level::Exact => "exact",
            Level::Repaired => "repaired",
            Level::Uncertain => "uncertain",
            Level::Lost => "with something lost",
        },
        Err(refused) => match refused.kind {
            read::RefusedKind::Memory | read::RefusedKind::MemoryLimit | read::RefusedKind::Steps => OUR_FAULT,
            _ => "refused",
        },
    }
}

#[derive(Default)]
struct Totals {
    bytes: u64,
    panics: u64,
    unreadable: u64,
    endings: BTreeMap<&'static str, u64>,
}

pub fn check(folder: &Path) -> Result<Outcome, String> {
    let (files, mut unreadable) = files(folder)?;
    let (next, totals) = (AtomicUsize::new(0), Mutex::new(Totals::default()));
    // The message of a panic could hold what stands in a file.
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(1, usize::from) {
            scope.spawn(|| {
                let mut own = Totals::default();
                while let Some(file) = files.get(next.fetch_add(1, Relaxed)) {
                    match std::fs::read(file) {
                        Ok(bytes) => {
                            own.bytes += bytes.len() as u64;
                            match std::panic::catch_unwind(|| examine(&bytes)) {
                                Ok(ending) => *own.endings.entry(ending).or_default() += 1,
                                Err(_) => own.panics += 1,
                            }
                        }
                        Err(_) => own.unreadable += 1,
                    }
                }
                let mut all = totals.lock().unwrap_or_else(|broken| broken.into_inner());
                all.bytes += own.bytes;
                all.panics += own.panics;
                all.unreadable += own.unreadable;
                own.endings.into_iter().for_each(|(ending, count)| *all.endings.entry(ending).or_default() += count);
            });
        }
    });
    std::panic::set_hook(hook);

    let totals = totals.into_inner().unwrap_or_else(|broken| broken.into_inner());
    unreadable += totals.unreadable;
    let endings: String = totals.endings.iter().map(|(ending, count)| format!("; {count} {ending}")).collect();
    let mut faults = Vec::new();
    if files.is_empty() {
        faults.push("there is no file in the folder".to_owned());
    }
    if totals.panics > 0 {
        faults.push(format!("{} files made the reader panic", totals.panics));
    }
    let ours = totals.endings.get(OUR_FAULT).copied().unwrap_or(0);
    if ours > 0 {
        faults.push(format!("{ours} files were {OUR_FAULT}: too little memory, or too many steps"));
    }
    if unreadable > 0 {
        faults.push(format!("{unreadable} files or folders could not be opened"));
    }
    Ok(Outcome { summary: format!("{} files, {} bytes{endings}", files.len(), totals.bytes), faults, notes: Vec::new() })
}

/// All files below the folder, and how many folders could not be opened. Links are not followed.
fn files(folder: &Path) -> Result<(Vec<PathBuf>, u64), String> {
    std::fs::read_dir(folder).map_err(|e| format!("the folder cannot be opened: {e}"))?;
    let (mut files, mut unreadable, mut open) = (Vec::new(), 0, vec![folder.to_owned()]);
    while let Some(folder) = open.pop() {
        let Ok(entries) = std::fs::read_dir(folder) else {
            unreadable += 1;
            continue;
        };
        for entry in entries {
            match entry.and_then(|entry| Ok((entry.file_type()?, entry.path()))) {
                Ok((kind, path)) if kind.is_dir() => open.push(path),
                Ok((kind, path)) if kind.is_file() => files.push(path),
                Ok(_) => {}
                Err(_) => unreadable += 1,
            }
        }
    }
    Ok((files, unreadable))
}
