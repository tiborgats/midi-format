//! Checks midi-format: `cargo run -p check -- all`, or one of the checks alone.

mod arm;
mod bodies;
mod compile;
mod crash;
mod folder;
mod graph;
mod library;
mod lints;
mod memory;
mod prove;
mod source;
mod symbol;
mod trial;

use std::{path::Path, process::ExitCode, time::{Duration, Instant}};

/// What a check found. An `Err` in its place is a reason why it could not be made: a failure too.
#[derive(Default)]
pub struct Outcome {
    /// What was looked at, in a few words.
    pub summary: String,
    /// What is wrong; empty if all is well.
    pub faults: Vec<String>,
    /// What the check cannot show. It is always told, and is no fault.
    pub notes: Vec<String>,
}

type Check = fn() -> Result<Outcome, String>;

const CHECKS: [(&str, Check); 6] = [
    ("crash", crash::check),
    ("library", library::check),
    ("self", prove::check),
    ("lints", lints::check),
    ("memory", memory::check),
    ("trial", trial::check),
];

/// The checks that look into compiled code. They need a compiler whose library was followed; the others take any.
const OF_COMPILED_CODE: [&str; 5] = ["all", "crash", "library", "self", "instances"];

const USAGE: &str = "check all | crash | library | self | lints | memory | trial | instances | folder <path>";

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    if let [memory::ONE_JOB, name] = arguments[..] {
        return if memory::run_one(name) { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }
    let is_of_code = arguments.first().is_some_and(|name| OF_COMPILED_CODE.contains(name));
    let version = if is_of_code { compile::followed_version } else { compile::version };
    match compile::find_project().and_then(|()| version()) {
        Ok(version) => println!("{version}"),
        Err(reason) => {
            eprintln!("{reason}");
            return ExitCode::FAILURE;
        }
    }
    let good = match arguments[..] {
        ["all"] => run(&CHECKS),
        ["instances"] => run(&[("instances", crash::print_instances)]),
        ["folder", path] => {
            let start = Instant::now();
            print("folder", &folder::check(Path::new(path)), start.elapsed())
        },
        [name] => match CHECKS.iter().find(|(known, _)| *known == name) {
            Some(check) => run(&[*check]),
            None => usage(),
        },
        _ => usage(),
    };
    if good { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

fn usage() -> bool {
    eprintln!("{USAGE}");
    false
}

/// Runs the checks side by side and prints them in their order.
fn run(checks: &[(&str, Check)]) -> bool {
    compile::lower_priority();
    std::thread::scope(|scope| {
        let timed = |check: Check| {
            let start = Instant::now();
            (check(), start.elapsed())
        };
        let running: Vec<_> = checks.iter().map(|&(name, check)| (name, scope.spawn(move || timed(check)))).collect();
        running.into_iter().fold(true, |good, (name, check)| {
            let (outcome, time) = check.join().unwrap_or_else(|_| (Err("the check itself panicked".to_owned()), Duration::ZERO));
            print(name, &outcome, time) && good
        })
    })
}

fn print(name: &str, outcome: &Result<Outcome, String>, time: Duration) -> bool {
    let (word, summary, faults, notes) = match outcome {
        Ok(Outcome { summary, faults, notes }) if faults.is_empty() => ("ok", summary.as_str(), &[][..], &notes[..]),
        Ok(Outcome { summary, faults, notes }) => ("FAILED", summary.as_str(), &faults[..], &notes[..]),
        Err(reason) => ("FAILED", "could not be made", std::slice::from_ref(reason), &[][..]),
    };
    println!("{name:<7} {word:<6} {:>5.1} s  {summary}", time.as_secs_f32());
    for (mark, lines) in [("", faults), ("note: ", notes)] {
        for line in lines {
            println!("    {mark}{}", line.trim_end().replace('\n', "\n        "));
        }
    }
    faults.is_empty()
}
