//! Reads the MIDI files of a folder with each crate in turn, from memory, and prints the time and the memory for all of them.
use std::{
    alloc::{GlobalAlloc, Layout, System},
    fs,
    hint::black_box,
    path::Path,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::Instant,
};

const ROUNDS: usize = 9;
/// Enough to be more than the caches hold, and little enough for a run of a minute.
const MOST_BYTES: usize = 24_000_000;

struct Counting;
static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        PEAK.fetch_max(NOW.fetch_add(layout.size(), Relaxed) + layout.size(), Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        NOW.fetch_sub(layout.size(), Relaxed);
        unsafe { System.dealloc(at, layout) }
    }
}

#[global_allocator]
static MEMORY: Counting = Counting;

fn add(folder: &Path, paths: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(folder).expect("a folder").flatten() {
        let path = entry.path();
        if path.is_dir() { add(&path, paths) } else if path.extension().is_some_and(|end| end == "mid") { paths.push(path) }
    }
}

/// Reads a file and gives the number of its events, or `None` if it is refused.
type Reader = fn(&[u8]) -> Option<usize>;

const READERS: [(&str, Reader); 5] = [
    ("midi-format", |b| {
        let read = midi_format::read::read(b, &midi_format::read::ReadOptions::new(u32::MAX - 1)).ok()?;
        let count = black_box(read.into_standard()?).tracks.iter().map(|t| t.events.len()).sum();
        Some(count)
    }),
    ("midly", |b| Some(black_box(midly::Smf::parse(b).ok()?).tracks.iter().map(Vec::len).sum())),
    ("midi_file", |b| Some(black_box(midi_file::MidiFile::read(b).ok()?).tracks().map(|t| t.events().count()).sum())),
    ("oxideav-midi", |b| Some(black_box(oxideav_midi::smf::parse(b).ok()?).tracks.iter().map(|t| t.events.len()).sum())),
    ("sim-lib-midi-smf", |b| Some(black_box(sim_lib_midi_smf::read_smf(b).ok()?).tracks.iter().map(|t| t.events.len()).sum())),
];

fn main() {
    let folder = std::env::args().nth(1).expect("the folder with the files");
    let mut paths = Vec::new();
    add(Path::new(&folder), &mut paths);
    paths.sort();
    let mut files: Vec<Vec<u8>> = Vec::new();
    for path in &paths[..] {
        if files.iter().map(Vec::len).sum::<usize>() < MOST_BYTES { files.push(fs::read(path).expect("a file")) }
    }
    let bytes: usize = files.iter().map(Vec::len).sum();
    println!("{} files, {bytes} bytes", files.len());
    let mut times = [const { Vec::new() }; READERS.len()];
    for round in 0..ROUNDS {
        for i in 0..READERS.len() {
            let i = (i + round) % READERS.len();
            let start = Instant::now();
            for file in &files { black_box(READERS[i].1(black_box(file))); }
            times[i].push(start.elapsed().as_secs_f64());
        }
    }
    for ((name, read), times) in READERS.iter().zip(&mut times) {
        times.sort_by(f64::total_cmp);
        let (mut events, mut refused, mut most) = (0, 0, 0f64);
        for file in &files {
            let before = NOW.load(Relaxed);
            PEAK.store(before, Relaxed);
            match read(file) { Some(count) => events += count, None => refused += 1 }
            most = most.max((PEAK.load(Relaxed) - before) as f64 / file.len() as f64);
        }
        println!("{name:<18} {:>6.0} MB/s   {:>5.1} ns an event   refused {refused}   events {events}   memory at most {most:.1} times the file",
            bytes as f64 / times[ROUNDS / 2] / 1e6, times[ROUNDS / 2] * 1e9 / events as f64);
    }
}
