//! Follows what the crate may call outside itself through the compiled library of the compiler that
//! is installed, for each machine: each entry of `crash::ALLOWED` down to its last call. A call through
//! a pointer is not followed, but only those may make one that write to the caller's output.

use crate::{
    Outcome, arm,
    compile::{CONFIGS, FOLLOWED, Folder, Machine, followed_release, output},
    crash,
    graph::{PREFIXES, first_word, without_hashes},
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs::File,
    path::{Path, PathBuf},
    process::Command,
};

/// The parts of the library that the crate can reach.
const PARTS: [&str; 3] = ["core", "alloc", "compiler_builtins"];

/// What stands outside the library: the system's own copying, and the allocator of the program.
const ELSEWHERE: [&str; 10] = [
    "memcpy",
    "memmove",
    "memset",
    "memcmp",
    "bcmp",
    "__rustc::__rust_alloc",
    "__rustc::__rust_alloc_zeroed",
    "__rustc::__rust_realloc",
    "__rustc::__rust_dealloc",
    "__rustc::__rust_no_alloc_shim_is_unstable_v2",
];

/// Ways to an end of the program that are known, each with why it cannot be gone, and the versions
/// of Rust that have it.
const KNOWN: [(&str, &str, &[&str]); 10] = [
    // Division by 0; see the comment at the entries themselves.
    (
        "__udivti3",
        "an instruction that ends the program",
        FOLLOWED,
    ),
    (
        "__umodti3",
        "an instruction that ends the program",
        FOLLOWED,
    ),
    // Only if there are not as many names as fields; see there too.
    (
        "<core::fmt::Formatter>::debug_struct_fields_finish",
        "core::panicking::assert_failed",
        &["1.100"],
    ),
    (
        "<core::fmt::Formatter>::debug_struct_fields_finish",
        UNWRAP,
        &["1.101"],
    ),
    // They only hand their fields on to the one above.
    (
        "<core::fmt::Formatter>::debug_struct_field1_finish",
        UNWRAP,
        &["1.101"],
    ),
    (
        "<core::fmt::Formatter>::debug_struct_field2_finish",
        UNWRAP,
        &["1.101"],
    ),
    (
        "<core::fmt::Formatter>::debug_struct_field3_finish",
        UNWRAP,
        &["1.101"],
    ),
    (
        "<core::fmt::Formatter>::debug_struct_field4_finish",
        UNWRAP,
        &["1.101"],
    ),
    (
        "<core::fmt::Formatter>::debug_struct_field5_finish",
        UNWRAP,
        &["1.101"],
    ),
    // Only if the name to write does not begin in the text of all names; see there too.
    (
        "<core::fmt::Formatter>::debug_c_like_enum_write_str",
        UNWRAP,
        &["1.101"],
    ),
];

const UNWRAP: &str = "core::option::unwrap_failed";

/// Parts of the names of functions that end the program.
const ENDS: [&str; 7] = [
    "panic",
    "unwrap_failed",
    "expect_failed",
    "_fail",
    "handle_error",
    "handle_alloc_error",
    "capacity_overflow",
];

/// What the library has for another machine only.
const ABSENT: [(&str, Machine); 4] = [
    ("__udivdi3", Machine::Pc64),
    ("__umoddi3", Machine::Pc64),
    ("__udivdi3", Machine::Arm64),
    ("__umoddi3", Machine::Arm64),
];

const POINTER: &str = "a call through a pointer";

/// A function of the library.
#[derive(Default)]
struct Function {
    to: BTreeSet<String>,
    /// Whether it holds an instruction that ends the program.
    stops: bool,
    /// Whether it calls through a pointer.
    calls_pointer: bool,
}

pub fn check() -> Result<Outcome, String> {
    let sysroot = output(Command::new("rustc").args(["--print", "sysroot"]))?;
    let mut faults = Vec::new();
    let mut seen = BTreeSet::new();
    let mut counts = Vec::new();
    let release = followed_release()?;
    let allowed = crash::allowed_symbols_for(release);
    let known: Vec<(&str, &str)> = KNOWN
        .iter()
        .filter(|(_, _, releases)| releases.contains(&release))
        .map(|(name, end, _)| (*name, *end))
        .collect();
    for config in CONFIGS.iter().filter(|config| !config.guarded) {
        let folder = Path::new(sysroot.trim())
            .join("lib/rustlib")
            .join(config.machine.target())
            .join("lib");
        let functions = functions(&folder, config.machine)?;
        let mut followed = BTreeSet::new();
        for allowed in allowed
            .iter()
            .filter(|name| !ELSEWHERE.contains(&name.as_str()))
        {
            if !functions.contains_key(allowed) {
                if !ABSENT.contains(&(allowed, config.machine)) {
                    faults.push(format!("for {config} {allowed} stands nowhere in the library, so nothing is known about it"));
                }
                continue;
            }
            for (end, way) in ends(&functions, allowed, &mut followed) {
                let known = known
                    .iter()
                    .find(|(name, known)| name == allowed && end.starts_with(known));
                if let Some(known) = known {
                    seen.insert(known);
                } else {
                    faults.push(format!("for {config} {allowed} leads to {end}:\n{way}"));
                }
            }
        }
        if followed.len() < 30 {
            faults.push(format!("for {config} only {} functions of the library were found: its form was not understood", followed.len()));
        }
        counts.push(format!("{} for {config}", followed.len()));
    }
    // They show too that the ends in the library are seen at all.
    for (name, end) in known.iter().filter(|known| !seen.contains(known)) {
        faults.push(format!("{name} does not lead to {end}, as it is known to: the library was not understood, or KNOWN can be shorter"));
    }
    let summary = format!(
        "what the crate may call was followed through the compiled library: functions looked into: {}",
        counts.join(", ")
    );
    Ok(Outcome {
        summary,
        faults,
        notes: Vec::new(),
    })
}

/// The ends of the program that can be reached from an allowed function, with the way there; and
/// what is called and stands nowhere in the library.
fn ends<'a>(
    functions: &'a BTreeMap<String, Function>,
    start: &'a str,
    followed: &mut BTreeSet<&'a str>,
) -> Vec<(String, String)> {
    let mut before: BTreeMap<&str, Option<&str>> = BTreeMap::from([(start, None)]);
    let mut open = VecDeque::from([start]);
    let mut ends = Vec::new();
    while let Some(name) = open.pop_front() {
        let way = || {
            let way: Vec<&str> = std::iter::successors(Some(name), |at| before[at]).collect();
            way.into_iter().rev().collect::<Vec<_>>().join("\n-> ")
        };
        if ENDS.iter().any(|part| name.contains(part)) {
            ends.push((name.to_owned(), way()));
            continue;
        }
        let Some(function) = functions.get(name) else {
            if !ELSEWHERE.contains(&name) {
                ends.push((
                    format!("{name}, which stands nowhere in the library"),
                    way(),
                ));
            }
            continue;
        };
        followed.insert(name);
        // Only what is handed the caller's output, and only in a function that writes to it.
        if function.calls_pointer
            && !(crash::calls_the_output(start) && crash::calls_the_output(name))
        {
            ends.push((POINTER.to_owned(), way()));
        }
        if function.stops {
            ends.push(("an instruction that ends the program".to_owned(), way()));
        }
        for to in &function.to {
            if !before.contains_key(to.as_str()) {
                before.insert(to, Some(name));
                open.push_back(to);
            }
        }
    }
    ends
}

/// All functions of the library, by their readable names, each with what it names.
fn functions(folder: &Path, machine: Machine) -> Result<BTreeMap<String, Function>, String> {
    let mut functions = BTreeMap::new();
    for part in PARTS {
        add(
            &mut functions,
            &readable(&archive(folder, part)?, machine)?,
            machine,
        )
        .map_err(|fault| format!("{part}, {fault}"))?;
    }
    Ok(functions)
}

/// Adds the functions of one part of the library, from its machine code as a text.
fn add(
    functions: &mut BTreeMap<String, Function>,
    text: &str,
    machine: Machine,
) -> Result<(), String> {
    let mut inside: Option<String> = None;
    let (mut of_pc, mut of_arm) = (Jumps::default(), arm::Function::default());
    // Two functions with the same code can be one, of which the machine code shows only one name.
    let mut places: BTreeMap<(&str, &str), Vec<String>> = BTreeMap::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut targets = BTreeSet::new();
    for (at, line) in lines.iter().enumerate() {
        if line.contains("file format ") {
            join(functions, &mut places);
        }
        if let Some((place, name)) = line
            .split_once('\t')
            .filter(|(place, _)| place.contains(" F "))
        {
            let place = place.split_once(' ').map_or((place, ""), |(at, rest)| {
                (
                    at,
                    rest.rsplit_once(" F ").map_or(rest, |(_, section)| section),
                )
            });
            let name = name
                .split_once(' ')
                .map_or(name, |(_, name)| name.trim().trim_start_matches(".hidden "));
            places.entry(place).or_default().push(without_hashes(name));
            continue;
        }
        if let Some(name) = line
            .strip_suffix(">:")
            .and_then(|line| line.split_once(" <"))
            .map(|(_, name)| without_hashes(name))
        {
            function_ends(functions, inside.as_deref(), &mut of_pc);
            functions.entry(name.clone()).or_default();
            of_arm = arm::Function::default();
            targets = targets_of(&lines[at + 1..], machine);
            inside = Some(name);
            continue;
        }
        let Some(function) = inside.as_ref().and_then(|name| functions.get_mut(name)) else {
            continue;
        };
        // A place that the linker fills in: `4: R_X86_64_PLT32 name-0x4`.
        if let Some((_, place)) = [": R_X86_64_", ": R_386_", ": R_AARCH64_"]
            .iter()
            .find_map(|kind| line.split_once(kind))
        {
            let (kind, name) = place
                .split_once(|c: char| c.is_whitespace())
                .map_or(("", ""), |(kind, name)| (kind, name.trim()));
            let name = name
                .rsplit_once(['-', '+'])
                .filter(|(_, by)| by.starts_with("0x"))
                .map_or(name, |(name, _)| name);
            function.calls_pointer |= match machine {
                Machine::Arm64 => {
                    if kind.starts_with("LD64_GOT") {
                        of_arm.fill_in();
                    }
                    false
                }
                _ => of_pc.fill_in(name),
            };
            // Data is named by its section.
            if !name.starts_with('.') && name != "_GLOBAL_OFFSET_TABLE_" {
                function.to.insert(without_hashes(name));
            }
            continue;
        }
        if line
            .split_once(':')
            .is_some_and(|(place, _)| targets.contains(place.trim()))
        {
            of_pc.meet();
            of_arm.meet();
        }
        // The place, the operation, its operands, and a remark.
        let Some((_, instruction)) = line
            .split_once('\t')
            .filter(|(place, _)| place.ends_with(':'))
        else {
            continue;
        };
        let mut parts = instruction.split('\t').map(str::trim);
        let instruction = parts.next().unwrap_or_default();
        match machine {
            Machine::Arm64 => {
                let operands = parts
                    .next()
                    .unwrap_or_default()
                    .split(" <")
                    .next()
                    .unwrap_or_default();
                let step = of_arm.run(instruction, operands).map_err(|fault| {
                    format!("{}: {fault}", inside.as_deref().unwrap_or_default())
                })?;
                function.calls_pointer |= step.calls_pointer;
                function.stops |= step.stops;
            }
            _ => {
                function.calls_pointer |= of_pc.run(instruction);
                // ud0 to ud2, int and int3.
                let (op, _) = without_prefixes(instruction);
                function.stops |= op.starts_with("ud") || op.starts_with("int") || op == "hlt";
            }
        }
    }
    function_ends(functions, inside.as_deref(), &mut of_pc);
    join(functions, &mut places);
    Ok(())
}

/// The places to which the branches of the function go whose lines begin here: `1f` of `jne 1f <f+0x1f>`.
fn targets_of<'a>(lines: &[&'a str], machine: Machine) -> BTreeSet<&'a str> {
    let inside = lines.iter().take_while(|line| !line.ends_with(">:"));
    let branches = inside
        .filter_map(|line| line.split_once('\t'))
        .map(|(_, instruction)| without_prefixes(instruction));
    let branches = branches.filter(|(operation, _)| match machine {
        Machine::Arm64 => arm::is_branch(operation),
        _ => operation.starts_with('j') || operation.starts_with("loop"),
    });
    branches
        .filter_map(|(_, operands)| operands.split_once(" <")?.0.rsplit([' ', '\t']).next())
        .collect()
}

fn without_prefixes(instruction: &str) -> (&str, &str) {
    let (mut operation, mut operands) = first_word(instruction);
    while PREFIXES.contains(&operation) {
        (operation, operands) = first_word(operands);
    }
    (operation, operands)
}

/// Whether a function with these instructions calls through a pointer. For `check self`.
pub fn calls_pointer(instructions: &str, machine: Machine) -> Result<bool, String> {
    let mut functions = BTreeMap::new();
    add(&mut functions, &format!("0 <f>:\n{instructions}"), machine)?;
    Ok(functions
        .get("f")
        .is_some_and(|function| function.calls_pointer))
}

/// Whether an instruction for a PC ends the program. For `check self`.
pub fn stops(instruction: &str) -> Result<bool, String> {
    let mut functions = BTreeMap::new();
    add(
        &mut functions,
        &format!("0 <f>:\n 0:\t{instruction}\n"),
        Machine::Pc64,
    )?;
    Ok(functions.get("f").is_some_and(|function| function.stops))
}

/// Whether an end is found from the function `start` of a part of the library. For `check self`.
pub fn leads_to_an_end(text: &str, start: &str) -> Result<bool, String> {
    let mut functions = BTreeMap::new();
    add(&mut functions, text, Machine::Pc64)?;
    Ok(!ends(&functions, start, &mut BTreeSet::new()).is_empty())
}

/// A call through a pointer in the last instruction is one, since no name of the linker's came.
fn function_ends(
    functions: &mut BTreeMap<String, Function>,
    name: Option<&str>,
    jumps: &mut Jumps,
) {
    if let Some(function) = name.and_then(|name| functions.get_mut(name)) {
        function.calls_pointer |= std::mem::take(jumps).open;
    }
}

/// Tells calls through a pointer in the code for x86-64 and i686 from those of a name that the linker
/// fills in, and from jumps to a place in the same function, whose distance stands in a table:
/// `movslq (%rcx,%rax,4),%rax`, `add %rcx,%rax`, `jmp *%rax`.
#[derive(Default)]
struct Jumps {
    /// Whether the last instruction called through a pointer, if no name follows.
    open: bool,
    /// Whether that was a jump, for which the linker can fill in the place of a table.
    is_jump: bool,
    /// What the last instruction loaded out of a list of numbers with 32 bits.
    loaded: Option<String>,
    /// Registers that hold a distance from such a list, and those to which one was added.
    distances: BTreeSet<String>,
    places: BTreeSet<String>,
}

impl Jumps {
    /// Whether the instruction before this one called through a pointer.
    fn run(&mut self, instruction: &str) -> bool {
        let was_call = std::mem::take(&mut self.open);
        self.loaded = None;
        let (operation, operands) = without_prefixes(instruction);
        let operands = operands.split('#').next().unwrap_or_default().trim();
        self.is_jump = operation.starts_with("jmp");
        if operation.starts_with("call") || self.is_jump {
            self.open = operands
                .strip_prefix('*')
                .is_some_and(|to| !(self.is_jump && self.places.contains(to)));
            self.distances.clear();
            self.places.clear();
            return was_call;
        }
        let (from, to) = operands.rsplit_once(',').unwrap_or(("", operands));
        if !to.starts_with('%')
            || ["cmp", "test"]
                .iter()
                .any(|asks| operation.starts_with(asks))
        {
            return was_call;
        }
        let is_place = operation.starts_with("add")
            && (self.distances.contains(to) || self.distances.contains(from));
        self.distances.remove(to);
        self.places.remove(to);
        if is_place {
            self.places.insert(to.to_owned());
        } else if from.ends_with(",4)") {
            match operation {
                "movslq" => drop(self.distances.insert(to.to_owned())),
                // On i686 any number is loaded so: only the linker's name shows that it comes from a table.
                "mov" => self.loaded = Some(to.to_owned()),
                _ => {}
            }
        }
        was_call
    }

    /// Forgets what is known, at a place to which a branch goes: on the other way it may not be so.
    fn meet(&mut self) {
        self.loaded = None;
        self.distances.clear();
        self.places.clear();
    }

    /// Takes down that the linker fills something in the last instruction. Gives whether that called
    /// through a pointer all the same.
    fn fill_in(&mut self, name: &str) -> bool {
        let loaded = self.loaded.take().filter(|_| name.starts_with(".rodata"));
        self.distances.extend(loaded);
        let is_named = !name.starts_with('.') || self.is_jump && name.starts_with(".rodata");
        std::mem::take(&mut self.open) && !is_named
    }
}

/// Gives each function that is another name of a second one what that one names. Takes the places.
fn join(
    functions: &mut BTreeMap<String, Function>,
    places: &mut BTreeMap<(&str, &str), Vec<String>>,
) {
    for names in std::mem::take(places).into_values() {
        let Some(shown) = names
            .iter()
            .find(|name| functions.contains_key(*name))
            .cloned()
        else {
            continue;
        };
        for name in names.into_iter().filter(|name| *name != shown) {
            functions.entry(name).or_default().to.insert(shown.clone());
        }
    }
}

/// The machine code of an archive as a text, with readable names.
fn readable(archive: &Path, machine: Machine) -> Result<String, String> {
    let folder = Folder::new("library")?;
    // The one that reads the code of its own machine only may not know another.
    let objdump = if machine == Machine::Arm64 {
        "aarch64-linux-gnu-objdump"
    } else {
        "objdump"
    };
    let text = output(
        Command::new(objdump)
            .args(["--syms", "--disassemble", "--reloc", "--no-show-raw-insn"])
            .arg(archive),
    )?;
    // A function in a section of its own is named by that, which `c++filt` would not read.
    let text = text.replace(".text.unlikely.", "").replace(".text.", "");
    let list = folder.write("code.txt", &text)?;
    let file = File::open(&list).map_err(|e| format!("{}: {e}", list.display()))?;
    output(Command::new("c++filt").arg("--no-verbose").stdin(file))
}

fn archive(folder: &Path, part: &str) -> Result<PathBuf, String> {
    let files = std::fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let is_it = |path: &PathBuf| {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        name.starts_with(&format!("lib{part}-")) && name.ends_with(".rlib")
    };
    files
        .filter_map(|file| Some(file.ok()?.path()))
        .find(is_it)
        .ok_or_else(|| format!("{} holds no lib{part}", folder.display()))
}
