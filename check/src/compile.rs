//! Starts the compiler and the other programs.

use std::{
    fmt,
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    str::Chars,
    sync::{Condvar, Mutex, OnceLock, PoisonError},
    time::{Duration, Instant},
};

/// The versions of Rust for which every entry of `crash::ALLOWED` was followed through the compiled
/// library. How a new one is added stands in `docs/building.md`, section 4.
pub const FOLLOWED: &[&str] = &["1.100", "1.101"];

static PROJECT: OnceLock<PathBuf> = OnceLock::new();

/// The project's folder.
pub fn project() -> &'static Path {
    PROJECT
        .get()
        .expect("the project is looked for before anything else")
}

/// Finds the project in which the tool was started. Its examples, its list of allowed symbols and
/// the crate that `check memory` runs are built into it, so it must stand in the tree it is from.
pub fn find_project() -> Result<(), String> {
    let here = std::env::current_dir().map_err(|e| format!("the working folder: {e}"))?;
    let home = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("check/ stands in no folder")?;
    let found = project_around(&here, home)?;
    PROJECT
        .set(found)
        .map_err(|_| "the project was looked for twice".to_owned())
}

/// The project around the folder `here`, for a tool that was built in `home`.
pub fn project_around(here: &Path, home: &Path) -> Result<PathBuf, String> {
    let is_project = |folder: &&Path| {
        folder.join("src/lib.rs").is_file() && folder.join("check/reach/lib.rs").is_file()
    };
    let found = here
        .ancestors()
        .find(is_project)
        .ok_or_else(|| format!("{} is in no tree of midi-format", here.display()))?;
    let whole = |path: &Path| {
        path.canonicalize()
            .map_err(|e| format!("{}: {e}", path.display()))
    };
    if whole(home).is_ok_and(|home| whole(found) == Ok(home)) {
        Ok(found.to_owned())
    } else {
        Err(format!(
            "this tool was built in {}, not in {}: start it there with `cargo run -p check`",
            home.display(),
            found.display()
        ))
    }
}

/// The compiler's version.
pub fn version() -> Result<String, String> {
    Ok(output(Command::new("rustc").arg("--version"))?
        .trim()
        .to_owned())
}

/// The same. A compiler whose library was not looked into is refused.
pub fn followed_version() -> Result<String, String> {
    followed().map(|(version, _)| version)
}

/// The entry of `FOLLOWED` for the compiler that runs.
pub fn followed_release() -> Result<&'static str, String> {
    followed().map(|(_, release)| release)
}

/// Both. The compiler is asked only once.
fn followed() -> Result<(String, &'static str), String> {
    static FOUND: OnceLock<Result<(String, &'static str), String>> = OnceLock::new();
    let find = || {
        let version = version()?;
        match release(&version) {
            Some(release) => Ok((version, release)),
            None => Err(format!(
                "{version}: the list of allowed symbols was followed through the library of Rust {} only; see docs/building.md, section 4",
                FOLLOWED.join(", ")
            )),
        }
    };
    FOUND.get_or_init(find).clone()
}

pub fn is_followed(version: &str) -> bool {
    release(version).is_some()
}

/// The entry of `FOLLOWED` for what `rustc --version` says.
pub fn release(version: &str) -> Option<&'static str> {
    let number = version.split(' ').nth(1).unwrap_or_default();
    FOLLOWED.iter().copied().find(|known| {
        number
            .strip_prefix(known)
            .is_some_and(|rest| rest.starts_with('.') && !rest.contains('-'))
    })
}

/// Everything started from here on gives way to the rest of the machine, as Cargo's own compiles
/// do through the wrapper that a direct call of `rustc` goes past.
pub fn lower_priority() {
    #[cfg(target_os = "linux")]
    {
        unsafe extern "C" {
            fn setpriority(which: i32, who: u32, priority: i32) -> i32;
        }
        // SAFETY: takes three numbers and touches no memory. 0, 0 is this process; if it is
        // refused, all runs as before.
        unsafe { setpriority(0, 0, 19) };
    }
}

/// One of the few programs that may run at once.
pub struct Place;

static FREE: (Mutex<usize>, Condvar) = (Mutex::new(4), Condvar::new());

impl Place {
    pub fn wait() -> Self {
        let free = FREE.0.lock().unwrap_or_else(PoisonError::into_inner);
        *FREE
            .1
            .wait_while(free, |free| *free == 0)
            .unwrap_or_else(PoisonError::into_inner) -= 1;
        Self
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        *FREE.0.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        FREE.1.notify_one();
    }
}

/// Where Cargo keeps what it makes on the way: `target/`, unless its settings name another folder.
fn build_folder() -> Result<&'static Path, String> {
    static FOUND: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    let look = || {
        let mut cargo = Command::new("cargo");
        let told = output(
            cargo
                .args([
                    "metadata",
                    "--format-version",
                    "1",
                    "--no-deps",
                    "--offline",
                ])
                .current_dir(project()),
        )?;
        // Older ones, such as that of Rust 1.88, have no build folder of their own: they keep everything in `target/`.
        let folder =
            text_field(&told, "build_directory").or_else(|| text_field(&told, "target_directory"));
        folder
            .map(PathBuf::from)
            .ok_or_else(|| "cargo metadata names no build folder".to_owned())
    };
    FOUND.get_or_init(look).as_deref().map_err(Clone::clone)
}

/// The text of a field of the outermost object of a JSON text. A field of the same name further inside, or a text that only
/// looks like one, does not count.
fn text_field(json: &str, name: &str) -> Option<String> {
    let (mut rest, mut depth) = (json, 0_usize);
    while let Some(at) = rest.find(['{', '[', '}', ']', '"']) {
        let (mark, behind) = (rest.as_bytes()[at], &rest[at + 1..]);
        rest = behind;
        match mark {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth = depth.checked_sub(1)?,
            _ => {
                let (text, behind) = json_text(behind)?;
                rest = behind;
                if let Some(value) = behind
                    .trim_start()
                    .strip_prefix(':')
                    .filter(|_| depth == 1 && text == name)
                {
                    return Some(json_text(value.trim_start().strip_prefix('"')?)?.0);
                }
            }
        }
    }
    None
}

/// A JSON text behind its first quotation mark, and what follows its last.
fn json_text(json: &str) -> Option<(String, &str)> {
    let mut text = String::new();
    let mut chars = json.chars();
    loop {
        text.push(match chars.next()? {
            '"' => return Some((text, chars.as_str())),
            '\\' => match chars.next()? {
                'b' => '\u{8}',
                'f' => '\u{C}',
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                'u' => {
                    let first = json_unit(&mut chars)?;
                    // A character above U+FFFF is written as two units.
                    let second = if (0xD800..0xDC00).contains(&first) {
                        chars = chars.as_str().strip_prefix("\\u")?.chars();
                        Some(json_unit(&mut chars)?)
                    } else {
                        None
                    };
                    char::decode_utf16([first].into_iter().chain(second))
                        .next()?
                        .ok()?
                }
                same @ ('"' | '\\' | '/') => same,
                _ => return None,
            },
            other => other,
        });
    }
}

/// The four digits behind `\u`.
fn json_unit(chars: &mut Chars<'_>) -> Option<u16> {
    let (digits, rest) = chars.as_str().split_at_checked(4)?;
    *chars = rest.chars();
    u16::from_str_radix(digits, 16).ok()
}

/// A folder in the build folder that is gone when the check ends.
pub struct Folder(PathBuf);

impl Folder {
    pub fn new(name: &str) -> Result<Self, String> {
        let path = build_folder()?
            .join("check")
            .join(format!("{name}-{}", std::process::id()));
        std::fs::create_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Self(path))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Writes a file, with the folders above it.
    pub fn write(&self, name: &str, text: &str) -> Result<PathBuf, String> {
        let path = self.0.join(name);
        let above = path.parent().ok_or("no folder")?;
        std::fs::create_dir_all(above)
            .and_then(|()| std::fs::write(&path, text))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // A folder that stays is no fault of what was checked.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn read(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The output of a program that must succeed.
pub fn output(command: &mut Command) -> Result<String, String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let output = command
        .env("LC_ALL", "C")
        .output()
        .map_err(|e| format!("{name}: {e}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(format!(
            "{name}: {}\n{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

/// The output of a program that must end by itself within a time. If it does not, it is stopped,
/// with all that it started.
pub fn output_within(command: &mut Command, limit: Duration) -> Result<Output, String> {
    let name = command.get_program().to_string_lossy().into_owned();
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(command, 0);
    let start = Instant::now();
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{name}: {e}"))?;
    let group = child.id();
    let (done, ended) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let output = Child::wait_with_output(child);
        // If no one waits any more, the time is over and the result does not count.
        let _ = done.send(());
        output
    });
    let is_late = ended
        .recv_timeout(limit.saturating_sub(start.elapsed()))
        .is_err();
    if is_late {
        let _ = Command::new("kill")
            .args(["-KILL", "--", &format!("-{group}")])
            .status();
    }
    let output = reader
        .join()
        .map_err(|_| "the program could not be watched")?
        .map_err(|e| format!("{name}: {e}"))?;
    if is_late {
        Err(format!(
            "{name}: not at its end after {} s",
            limit.as_secs()
        ))
    } else {
        Ok(output)
    }
}

/// A machine with its system.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Machine {
    /// x86-64 with Linux.
    Pc64,
    /// i686 with Linux, for 32 bits.
    Pc32,
    /// 64-bit ARM with Android.
    Arm64,
}

/// For what the crate is compiled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Config {
    pub machine: Machine,
    /// With `debug_assertions`, as in a developer's build: the library's guards are compiled in.
    pub guarded: bool,
}

const fn config(machine: Machine, guarded: bool) -> Config {
    Config { machine, guarded }
}

pub const PLAIN: Config = config(Machine::Pc64, false);
pub const CONFIGS: [Config; 6] = [
    PLAIN,
    config(Machine::Pc64, true),
    config(Machine::Pc32, false),
    config(Machine::Pc32, true),
    config(Machine::Arm64, false),
    config(Machine::Arm64, true),
];

impl Machine {
    pub fn target(self) -> &'static str {
        match self {
            Self::Pc64 => "x86_64-unknown-linux-gnu",
            Self::Pc32 => "i686-unknown-linux-gnu",
            Self::Arm64 => "aarch64-linux-android",
        }
    }
}

impl fmt::Display for Machine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Pc64 => "x86-64",
            Self::Pc32 => "i686",
            Self::Arm64 => "ARM64",
        })
    }
}

impl fmt::Display for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}{}",
            self.machine,
            if self.guarded {
                " with debug assertions"
            } else {
                ""
            }
        )
    }
}

/// The crate with its feature, as it is by default: that holds every line of `src/`. Without the feature it is a part of the same.
const WHOLE: [&str; 2] = ["--cfg", "feature=\"alloc\""];

#[derive(Clone, Copy)]
pub enum Build {
    /// Optimised: what cannot happen is gone, so what is left can be reached.
    Reach,
    /// Unoptimised: a call of itself has not become a loop, and nothing is inlined.
    Cycle,
}

/// Compiles one crate without dependencies but those `beside` it and gives its assembly text. The
/// compiler's list of all functions (`mir`) and of all files (`d`) stand beside the unoptimised one.
///
/// `link-dead-code` keeps functions that nothing calls: private ones, and `#[inline]` ones that
/// otherwise only the user's crate compiles. Without unwinding, the way out of a panic is not
/// compiled: it runs only when a panic is under way already, and holds calls of the library that
/// would hide those that matter. With static relocations a call names its function: otherwise the
/// unoptimised code first loads the address, and looks like a call through a pointer.
pub fn compile(
    into: &Path,
    name: &str,
    source: &Path,
    beside: &[&str],
    build: Build,
    config: Config,
) -> Result<PathBuf, String> {
    let mut command = Command::new("rustc");
    command
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "lib",
            "--crate-name",
            name,
            "--cap-lints",
            "allow",
        ])
        .args(WHOLE);
    let lists = if matches!(build, Build::Cycle) {
        "asm,metadata,mir,dep-info"
    } else {
        "asm,metadata"
    };
    command.args(["--emit", lists, "--target", config.machine.target()]);
    command.args([
        "-C",
        "codegen-units=1",
        "-C",
        "link-dead-code",
        "-C",
        "overflow-checks=on",
    ]);
    command.args([
        "-C",
        if config.guarded {
            "debug-assertions=on"
        } else {
            "debug-assertions=off"
        },
    ]);
    command.args([
        "-C",
        "panic=abort",
        "-C",
        "symbol-mangling-version=v0",
        "-C",
        "relocation-model=static",
    ]);
    command.args([
        "-C",
        match build {
            Build::Reach => "opt-level=3",
            Build::Cycle => "opt-level=0",
        },
    ]);
    for other in beside {
        command.arg("--extern").arg(format!(
            "{other}={}",
            into.join(format!("lib{other}.rmeta")).display()
        ));
    }
    std::fs::create_dir_all(into).map_err(|e| format!("{}: {e}", into.display()))?;
    let _place = Place::wait();
    output(command.arg("--out-dir").arg(into).arg(source))?;
    Ok(into.join(format!("{name}.s")))
}

/// The files of which the compiler makes a crate, by its own word. `list` is what it wrote with `dep-info`.
pub fn files_of(list: &str) -> Result<Vec<PathBuf>, String> {
    if let Some(line) = list.lines().find(|line| line.starts_with("# env-dep")) {
        return Err(format!(
            "what is compiled depends on the environment: {line}"
        ));
    }
    // Each file also stands as a rule of its own, without anything behind the colon.
    let files: Vec<PathBuf> = list
        .lines()
        .filter_map(|line| Some(line.strip_suffix(':')?.replace("\\ ", " ").into()))
        .collect();
    if files.is_empty() {
        Err("the compiler names no file".to_owned())
    } else {
        Ok(files)
    }
}

/// The same for the crate of the file `source`.
pub fn sources(source: &Path, into: &Path) -> Result<Vec<PathBuf>, String> {
    std::fs::create_dir_all(into).map_err(|e| format!("{}: {e}", into.display()))?;
    let list = into.join("sources.d");
    let mut command = Command::new("rustc");
    command
        .args([
            "--edition",
            "2024",
            "--crate-type",
            "lib",
            "--cap-lints",
            "allow",
        ])
        .args(WHOLE)
        .arg("--emit");
    command
        .arg(format!("dep-info={}", list.display()))
        .arg(source);
    let _place = Place::wait();
    output(&mut command)?;
    files_of(&read(&list)?)
}

/// A word of clippy: the file, the line, the lint or the compiler's number.
#[derive(Debug)]
pub struct Refusal {
    pub file: String,
    pub line: String,
    pub lint: String,
}

/// Lints that `src/` lifts in few places. They are told wherever they strike, whatever an
/// attribute says; who may lift them is for the caller to judge.
pub const LIFTED: [&str; 2] = ["clippy::disallowed_methods", "clippy::as_conversions"];

/// Lints that nothing in `src/` lifts. They are forbidden from outside: to lift one is an error, in
/// a macro or a group too.
const FORBIDDEN: [&str; 27] = [
    "unsafe_code",
    "clippy::unwrap_used",
    "clippy::expect_used",
    "clippy::panic",
    "clippy::unreachable",
    "clippy::todo",
    "clippy::unimplemented",
    "clippy::indexing_slicing",
    "clippy::string_slice",
    "clippy::arithmetic_side_effects",
    "clippy::exit",
    "clippy::disallowed_macros",
    "clippy::disallowed_types",
    "clippy::infinite_loop",
    "clippy::maybe_infinite_iter",
    "clippy::infinite_iter",
    "clippy::mem_forget",
    "clippy::large_stack_arrays",
    // What clippy says of an `as` that is not a widening.
    "clippy::cast_possible_truncation",
    "clippy::cast_possible_wrap",
    "clippy::cast_sign_loss",
    "clippy::cast_precision_loss",
    "unconditional_recursion",
    "unconditional_panic",
    // An error that no one looks at.
    "unused_must_use",
    "clippy::let_underscore_must_use",
    "clippy::unused_result_ok",
];

/// Runs clippy with the project's `clippy.toml` over the library of the package in `folder`. The
/// lints stand here, so that nothing in the sources can take one away.
pub fn clippy(folder: &Path) -> Result<Vec<Refusal>, String> {
    clippy_with(folder, &[], false, None)
}

/// The same in an isolated target directory inside `folder`, so temporary example crates never touch
/// the caller's `CARGO_TARGET_DIR` or `CARGO_BUILD_BUILD_DIR`.
pub fn clippy_isolated(folder: &Path) -> Result<Vec<Refusal>, String> {
    clippy_with(folder, &[], false, Some(&folder.join("target")))
}

/// The same without default features (no `alloc`), enforcing the same forbidden lints and denying all warnings.
pub fn clippy_without_features(folder: &Path) -> Result<Vec<Refusal>, String> {
    clippy_with(folder, &["--no-default-features"], true, None)
}

fn clippy_with(
    folder: &Path,
    extra: &[&str],
    deny_warnings: bool,
    target: Option<&Path>,
) -> Result<Vec<Refusal>, String> {
    let mut command = Command::new("cargo");
    command
        .args(["clippy", "--quiet", "--lib", "--message-format", "json"])
        .args(extra)
        .arg("--manifest-path")
        .arg(folder.join("Cargo.toml"))
        .arg("--");
    if deny_warnings {
        command.args(["-D", "warnings"]);
    }
    command.args(FORBIDDEN.iter().flat_map(|lint| ["-F", lint]));
    command.args(LIFTED.iter().flat_map(|lint| ["--force-warn", lint]));
    if let Some(target) = target {
        command
            .env("CARGO_TARGET_DIR", target)
            .env("CARGO_BUILD_BUILD_DIR", target);
    }
    let _place = Place::wait();
    let result = command
        .env("LC_ALL", "C")
        .env("CLIPPY_CONF_DIR", project())
        .output()
        .map_err(|e| format!("cargo clippy: {e}"))?;
    let refusals: Vec<Refusal> = String::from_utf8_lossy(&result.stdout)
        .lines()
        .filter_map(refusal)
        .collect();
    let has_error = refusals
        .iter()
        .any(|refusal| !LIFTED.contains(&refusal.lint.as_str()));
    if result.status.success() != has_error {
        Ok(refusals)
    } else {
        Err(format!(
            "cargo clippy: {}\n{}",
            result.status,
            String::from_utf8_lossy(&result.stderr)
        ))
    }
}

/// Runs the library unit tests without default features (`no_std`, no `alloc`).
pub fn check_without_alloc(folder: &Path) -> Result<(), String> {
    let mut test = Command::new("cargo");
    test.args([
        "test",
        "--quiet",
        "--jobs",
        "4",
        "--lib",
        "--no-default-features",
        "--manifest-path",
    ])
    .arg(folder.join("Cargo.toml"));
    let _place = Place::wait();
    output(&mut test).map(|_| ())
}

/// Reads one line of the compiler's messages, an error or one of the lints that are always told.
/// Its notes stand before the level and have no code.
fn refusal(line: &str) -> Option<Refusal> {
    let (_, code) = line.split_once(r#""code":{"code":""#)?;
    let (lint, _) = code.split_once('"')?;
    let level = if LIFTED.contains(&lint) {
        r#""level":"warning""#
    } else {
        r#""level":"error""#
    };
    let (_, places) = line.split_once(level)?;
    // Places inside the library's macros come with paths of their own.
    let (_, place) = places.split_once(r#""file_name":"src/"#)?;
    let (file, place) = place.split_once('"')?;
    let (_, place) = place.split_once(r#""line_start":"#)?;
    let line = place.split(|c: char| !c.is_ascii_digit()).next()?;
    Some(Refusal {
        file: file.to_owned(),
        line: line.to_owned(),
        lint: lint.to_owned(),
    })
}
