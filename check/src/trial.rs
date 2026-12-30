//! Runs tests that a loop without an end would hang, with a limit of time.

use crate::{
    Outcome,
    compile::{Place, output_within, project},
};
use std::{process::Command, time::Duration};

/// The damage trial, without the group that takes longest, that of clips, and the files made to take long.
const TESTS: [&[&str]; 3] =
    [&["--test", "trial", "--", "--skip", "trial_of_a_whole_piece"], &["--test", "trial_clip"], &["--test", "bounds"]];

/// Far above what it takes on a busy machine, building included.
const LIMIT: Duration = Duration::from_secs(900);

pub fn check() -> Result<Outcome, String> {
    let _place = Place::wait();
    let (mut faults, mut passed) = (Vec::new(), 0);
    for test in TESTS {
        let mut command = Command::new("cargo");
        command.args(["test", "--quiet", "--release", "--jobs", "4", "--manifest-path"]).arg(project().join("Cargo.toml")).args(test);
        match output_within(&mut command, LIMIT) {
            Ok(output) => {
                let said = String::from_utf8_lossy(&output.stdout);
                let counts = said.lines().filter_map(|line| line.strip_prefix("test result: ok. ")?.split(' ').next()?.parse::<u32>().ok());
                passed += counts.sum::<u32>();
                if !output.status.success() {
                    faults.push(format!("{}: {}\n{said}{}", test.join(" "), output.status, String::from_utf8_lossy(&output.stderr)));
                }
            }
            Err(reason) => faults.push(format!("{}: {reason}", test.join(" "))),
        }
    }
    if passed == 0 {
        faults.push("no test was run".to_owned());
    }
    let notes = vec!["That a loop ends is not shown in the code: a comment says why at each one, and these tests would hang.".to_owned()];
    Ok(Outcome { summary: format!("{passed} tests on damaged files and files made to take long, each group within {} s", LIMIT.as_secs()), faults, notes })
}
