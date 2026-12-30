//! Shows in the compiled code that no function of the crate can panic, abort or call itself, and
//! how much of the stack it takes; for x86-64 and i686 with Linux and 64-bit ARM with Android, with
//! and without debug assertions.

use crate::{
    Outcome,
    bodies::{self, Called},
    compile::{Build, CONFIGS, Config, Folder, compile, followed_release, project, read},
    graph::{Graph, Node},
    memory, source,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

/// What the crate may call outside itself. None of these panics or takes memory without an error:
/// `check library` follows each through the compiled library down to its last call, for each machine.
/// `WRITES` and `SHOWS` name those that call through a pointer, and what stands behind it.
const ALLOWED: &[&str] = &[
    // Copying and comparing bytes.
    "memcpy",
    "memmove",
    "memset",
    "memcmp",
    "bcmp",
    // Memory, with a null pointer where there is none; the last is an empty mark.
    "__rustc::__rust_alloc",
    "__rustc::__rust_alloc_zeroed",
    "__rustc::__rust_realloc",
    "__rustc::__rust_dealloc",
    "__rustc::__rust_no_alloc_shim_is_unstable_v2",
    "<alloc::string::String>::try_reserve",
    // Divisions of 128 bits, plain arithmetic without a call. By 0 they would end the program, but
    // every such divisor in the crate is a `NonZero` or goes through `checked_`: any other division
    // brings the compiler's own test for 0 and a call of `core::panicking`, which is refused.
    "__udivti3",
    "__umodti3",
    // The same for 64 bits, where a register has 32. ARM divides by 0 without an end, but there too the
    // compiler's own test stands before it.
    "__udivdi3",
    "__umoddi3",
    // Reading and writing texts.
    "core::str::converts::from_utf8",
    "<core::fmt::Formatter>::write_str",
    "<str as core::fmt::Display>::fmt",
    "<bool as core::fmt::Display>::fmt",
    // Goes through the row of texts and values that `write!` made, and writes each.
    "core::fmt::write",
    // Counts the characters of a text, by a function without calls, and fills up with others.
    "<core::fmt::Formatter>::pad",
    // What `derive(Debug)` calls, for types with up to five fields and for lists.
    // From Rust 1.101 on, those with a number call `debug_struct_fields_finish`, see there.
    "<core::fmt::Formatter>::debug_struct_field1_finish",
    "<core::fmt::Formatter>::debug_struct_field2_finish",
    "<core::fmt::Formatter>::debug_struct_field3_finish",
    "<core::fmt::Formatter>::debug_struct_field4_finish",
    "<core::fmt::Formatter>::debug_struct_field5_finish",
    // Only in Rust 1.100: later the ones above write tuples too.
    "<core::fmt::Formatter>::debug_tuple_field1_finish",
    "<core::fmt::Formatter>::debug_tuple_field2_finish",
    "<core::fmt::Formatter>::debug_tuple_field3_finish",
    "<core::fmt::Formatter>::debug_list",
    "<core::fmt::builders::DebugList>::entry",
    "<core::fmt::builders::DebugList>::finish",
    // The same for tuples and for `core::slice::Iter`. A field in several lines goes through the
    // library's `PadAdapter`, which only searches for the ends of lines.
    "<core::fmt::Formatter>::debug_tuple",
    "<core::fmt::builders::DebugTuple>::field",
    "<core::fmt::builders::DebugTuple>::finish",
    // The same for more fields. It ends the program if there are fewer names than fields: by an
    // assertion in Rust 1.100, by an `unwrap` from 1.101 on, where the names stand in one text with
    // spaces between them. No one calls it but `derive(Debug)`, which writes down both: a stable
    // compiler lets no other code do so, and no name in Rust holds a space.
    "<core::fmt::Formatter>::debug_struct_fields_finish",
    // From Rust 1.101 on, for an enum of five or more variants, all without fields. It is given all
    // names in one text and the place where the one to write begins, and ends the program if that
    // place is not in the text. It too is called by `derive(Debug)` alone, which counts the place
    // while it writes the text.
    "<core::fmt::Formatter>::debug_c_like_enum_write_str",
];

/// Entries of `ALLOWED` that stand in the library of these versions of Rust only. For others they are
/// not allowed.
const ONLY_IN: [(&str, &[&str]); 4] = [
    (
        "<core::fmt::Formatter>::debug_tuple_field1_finish",
        &["1.100"],
    ),
    (
        "<core::fmt::Formatter>::debug_tuple_field2_finish",
        &["1.100"],
    ),
    (
        "<core::fmt::Formatter>::debug_tuple_field3_finish",
        &["1.100"],
    ),
    (
        "<core::fmt::Formatter>::debug_c_like_enum_write_str",
        &["1.101"],
    ),
];

/// Numbers may be written in these ways. Not `u128`, whose way holds an index.
const NUMBERS: [&str; 10] = [
    "u8", "u16", "u32", "u64", "usize", "i8", "i16", "i32", "i64", "isize",
];
const WAYS: [&str; 3] = ["Display", "LowerHex", "UpperHex"];

/// Those that call the caller's own output, a `core::fmt::Write`.
const WRITES: [&str; 4] = [
    "<core::fmt::Formatter>::",
    "core::fmt::write",
    "core::fmt::builders::",
    " as core::fmt::",
];
/// Those that also call a function that writes a value. Its address is given to them.
const SHOWS: [&str; 6] = [
    "core::fmt::write",
    "_finish",
    ">::field",
    ">::entry",
    ">::key",
    ">::value",
];

/// What the library tests itself in its own unsafe code, where debug assertions are on. Such a test
/// can fail only if unsafe code breaks a rule, and the crate has none: the library's own would have
/// to be wrong. Nothing else on a stable compiler can call it.
const GUARDS: [&str; 2] = [
    "core::panicking::panic_nounwind_fmt",
    "core::panicking::panic_nounwind",
];

/// The end of a list that grows where there is no memory. In a developer's build the way to it stays
/// in the code of `src/mem.rs`: there `push` and `extend_from_slice` stand behind a test that there
/// is room, and the compiler leaves their own test out only where it may join the two. The guards
/// keep it from that. The test before them is the same in both builds, since `src/` has no `cfg`
/// that asks for the build, and no `debug_assert`; so the way is never gone in this one either. It is accepted only for a
/// function that has no such way in the build without the guards.
const STAYS: &str = "alloc::raw_vec::handle_error";

/// What the library calls where there is no memory, and what asks for memory.
const NO_MEMORY: [&str; 3] = [
    "alloc::alloc::handle_alloc_error",
    STAYS,
    "alloc::raw_vec::capacity_overflow",
];
const TAKES_MEMORY: [&str; 3] = [
    "__rustc::__rust_alloc",
    "__rustc::__rust_alloc_zeroed",
    "__rustc::__rust_realloc",
];

/// Methods of the library that a type of the crate takes over, that panic by their description if
/// the caller gives a wrong number, and that no crate can write by hand: what `step_by` gives can be
/// made only in the library.
const CALLERS_FAULT: [&str; 1] = [" as core::iter::traits::iterator::Iterator>::step_by"];

/// The most bytes that the crate may take of the stack: its deepest chain of calls, unoptimised and
/// without the frames of the library. Stands in the specification, 8.3.
const MOST_STACK: u64 = 16 << 10;

/// Parts of names that may never be allowed.
const NEVER: [&str; 10] = [
    "core::panicking",
    "core::option",
    "core::result",
    "core::slice::index",
    "alloc::raw_vec",
    "handle_alloc_error",
    "alloc::fmt::format",
    "panic",
    "fail",
    "expect",
];

pub fn check() -> Result<Outcome, String> {
    let folder = Folder::new("crash")?;
    let whole = Whole::compile(&folder)?;
    Ok(whole.outcome)
}

/// Prints the generic functions, each with all types and numbers for which it was looked into.
pub fn print_instances() -> Result<Outcome, String> {
    let folder = Folder::new("instances")?;
    let instances = bodies::instances(&Whole::compile(&folder)?.plain, NAME);
    for names in instances.values() {
        println!(
            "{}",
            names
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join("\n    ")
        );
    }
    Ok(Outcome {
        summary: format!("{} generic functions", instances.len()),
        ..Outcome::default()
    })
}

const NAME: &str = "midi_format";

/// The crate in all configurations.
struct Whole {
    outcome: Outcome,
    /// The unoptimised code for 64 bits without debug assertions.
    plain: Graph,
}

impl Whole {
    fn compile(folder: &Folder) -> Result<Self, String> {
        let (own, calls) = (
            project().join("src/lib.rs"),
            project().join("check/reach/lib.rs"),
        );
        let results: Vec<Result<Examined, String>> = std::thread::scope(|scope| {
            let examine = |config: Config| {
                let into = folder
                    .path()
                    .join(format!("{:?}-{}", config.machine, config.guarded));
                examine(&into, NAME, &own, Some(&calls), config)
            };
            let running: Vec<_> = CONFIGS
                .map(|config| scope.spawn(move || examine(config)))
                .into_iter()
                .collect();
            running
                .into_iter()
                .map(|one| {
                    one.join()
                        .unwrap_or_else(|_| Err("reading the compiled code panicked".to_owned()))
                })
                .collect()
        });
        let mut examined = Vec::new();
        for (config, result) in CONFIGS.iter().zip(results) {
            examined.push(result.map_err(|reason| format!("{config}: {reason}"))?);
        }
        let mut faults: BTreeMap<String, Vec<Config>> = BTreeMap::new();
        for one in &examined {
            let without = examined
                .iter()
                .find(|other| {
                    other.config
                        == Config {
                            guarded: false,
                            ..one.config
                        }
                })
                .ok_or("no build without guards")?;
            for fault in one.faults(without) {
                faults.entry(fault).or_default().push(one.config);
            }
        }
        let mut told: Vec<String> = faults
            .into_iter()
            .map(|(fault, configs)| {
                let configs: Vec<String> = configs.iter().map(Config::to_string).collect();
                if configs.len() == CONFIGS.len() {
                    fault
                } else {
                    format!("{fault}\n(only for {})", configs.join(", "))
                }
            })
            .collect();
        let first = examined.swap_remove(0);
        let mut sources = Vec::new();
        for file in crate::compile::files_of(&read(&first.list_of_files)?)? {
            sources.push((source::short(&file), source::plain(&read(&file)?)));
        }
        let (mut public, mut private) = (BTreeSet::new(), BTreeSet::new());
        for (_, plain) in &sources {
            public.extend(source::public_types(plain));
            private.extend(source::private_methods(plain));
        }
        let compared = bodies::compare(&read(&first.list)?, &first.cycle, NAME);
        told.extend(compared.faults);
        told.extend(bodies::unequal(&first.cycle, NAME, &public, &private));
        let deepest: Vec<String> = std::iter::once(&first)
            .chain(&examined)
            .map(|one| format!("{} bytes for {}", one.deepest.0, one.config))
            .collect();
        let summary = format!(
            "{} functions call {} outside; {} unoptimised ones followed for cycles; all of the {} functions in the source are among them \
             but {} that are derived or only copy; deepest stack, without the library's own: {}",
            first.functions,
            first.outside,
            first.followed,
            compared.bodies,
            compared.derived,
            deepest.join(", ")
        );
        let (shown, silent) = (memory::shown(), [memory::SILENT, memory::HANDS_ON].concat());
        told.extend(in_silence(
            NAME,
            &first.takers,
            &sources,
            |function, says| {
                says && shown.contains(function) || silent.iter().any(|(name, _)| *name == function)
            },
        ));
        for (name, _) in silent
            .iter()
            .filter(|(name, _)| !first.takers.iter().any(|(called, _)| called.name == *name))
        {
            told.push(format!("{name} takes no memory, so SILENT or HANDS_ON in check/src/memory.rs can be shorter"));
        }
        for (name, _) in memory::HANDS_ON
            .iter()
            .filter(|(name, _)| !takes_none_itself(&first, name))
        {
            told.push(format!("{name} takes memory with each closure for which it was compiled, so it may not stand in HANDS_ON in check/src/memory.rs"));
        }
        let instances = bodies::instances(&first.cycle, NAME);
        let mut notes = vec![
            format!(
                "{} generic functions were looked into for {} choices of types and numbers; `check instances` lists them. For others \
                 nothing is shown but that public numbers are held to a sealed trait.",
                instances.len(),
                instances.values().map(BTreeSet::len).sum::<usize>()
            ),
            "Behind a pointer stands every function whose address is taken in the code seen here. If only the user's code makes the \
             table, for a type of his own or a closure that calls back into the crate, that way cannot be shown."
                .to_owned(),
            "With debug assertions the library's tests of its own unsafe code stay, and the way to the end of a full list in \
             src/mem.rs: neither can be gone, see check/src/crash.rs, GUARDS and STAYS."
                .to_owned(),
            "Some methods of the library panic or end the program by their own description, on the types of the crate too: `step_by(0)`, \
             `sum` and `product` of numbers, `to_string` and `collect` without memory. No crate can change that."
                .to_owned(),
        ];
        notes.extend(
            memory::SILENT
                .iter()
                .map(|(name, why)| format!("{name} takes memory and has no error for it: {why}.")),
        );
        Ok(Self {
            outcome: Outcome {
                summary,
                faults: told,
                notes,
            },
            plain: first.cycle,
        })
    }
}

/// What was found in one crate in one configuration.
pub struct Examined {
    config: Config,
    /// Functions that end the program, with the way there.
    ends: Vec<End>,
    faults: Vec<String>,
    own: BTreeSet<String>,
    functions: usize,
    outside: usize,
    followed: usize,
    /// The bytes of the deepest chain of calls, and the chain.
    deepest: (u64, String),
    cycle: Graph,
    /// The functions of the crate that take memory, however far down.
    takers: BTreeSet<Taker>,
    /// The compiler's list of the functions in the source, and that of the files.
    list: PathBuf,
    list_of_files: PathBuf,
}

struct End {
    start: String,
    name: String,
    text: String,
}

impl Examined {
    /// All that is wrong. `without` is the same crate without debug assertions.
    fn faults(&self, without: &Self) -> Vec<String> {
        let is_known = |end: &&End| {
            let stays = end.name == STAYS
                && without.own.contains(&end.start)
                && !without
                    .ends
                    .iter()
                    .any(|other| other.start == end.start && other.name == STAYS);
            self.config.guarded && (GUARDS.contains(&end.name.as_str()) || stays)
        };
        let ends = self
            .ends
            .iter()
            .filter(|end| !is_known(end))
            .map(|end| end.text.clone());
        ends.chain(self.faults.iter().cloned()).collect()
    }
}

/// All that is wrong with a small crate in one configuration. If `whole`, all its functions must be compiled.
pub fn faults(
    folder: &Path,
    name: &str,
    own: &Path,
    calls: Option<&Path>,
    config: Config,
    whole: bool,
) -> Result<Vec<String>, String> {
    let of = |config: Config| {
        examine(
            &folder.join(config.guarded.to_string()),
            name,
            own,
            calls,
            config,
        )
    };
    let one = of(config)?;
    let mut faults = if config.guarded {
        one.faults(&of(Config {
            guarded: false,
            ..config
        })?)
    } else {
        one.faults(&one)
    };
    if whole {
        faults.extend(bodies::compare(&read(&one.list)?, &one.cycle, name).faults);
        let plain = source::plain(&read(own)?);
        // In an example the word of a function is enough.
        faults.extend(in_silence(
            name,
            &one.takers,
            &[("src/lib.rs".to_owned(), plain.clone())],
            |_, says| says,
        ));
        faults.extend(bodies::unequal(
            &one.cycle,
            name,
            &source::public_types(&plain),
            &source::private_methods(&plain),
        ));
    }
    Ok(faults)
}

/// Looks into one crate. `calls` is a second one that calls its generic functions, which are compiled
/// only where they are used.
fn examine(
    folder: &Path,
    name: &str,
    own: &Path,
    calls: Option<&Path>,
    config: Config,
) -> Result<Examined, String> {
    let build = |build: Build, into: &str| {
        let into = folder.join(into);
        let mut texts = vec![compile(&into, name, own, &[], build, config)?];
        if let Some(calls) = calls {
            texts.push(compile(&into, "calls", calls, &[name], build, config)?);
        }
        Graph::read(&texts, config.machine)
    };
    let (reach, cycle) = std::thread::scope(|scope| {
        let reach = scope.spawn(|| build(Build::Reach, "reach"));
        let cycle = build(Build::Cycle, "cycle");
        (reach.join(), cycle)
    });
    let (reach, mut cycle) = (
        reach.map_err(|_| "reading the optimised code panicked")??,
        cycle?,
    );
    let allowed = allowed_symbols_for(followed_release()?);
    let mut faults = refused_entries(&allowed);
    let (outside, ends) = ends(&reach, name, &allowed);
    faults.extend(past_mem(&cycle, name, &allowed));
    let takers = takers(&cycle, name);
    let (followed, cycles) = cycles(&mut cycle, name);
    let deepest = if cycles.is_empty() {
        deepest(&cycle, &followed)
    } else {
        (0, String::new())
    };
    faults.extend(cycles);
    if deepest.0 > MOST_STACK {
        faults.push(format!(
            "a chain of calls takes {} bytes of the stack, more than {MOST_STACK}:\n{}",
            deepest.0, deepest.1
        ));
    }
    for node in own_functions(&cycle, name)
        .into_iter()
        .map(|node| &cycle.nodes[node])
        .filter(|node| node.moves > MOST_STACK)
    {
        faults.push(format!(
            "{} moves a value of {} bytes, which stands on the stack of its caller",
            node.name, node.moves
        ));
    }
    let own: BTreeSet<String> = own_functions(&reach, name)
        .into_iter()
        .map(|node| reach.nodes[node].name.clone())
        .collect();
    if own.is_empty() || followed.is_empty() {
        faults.push(format!(
            "no function of {name} was found in the compiled code"
        ));
    }
    let followed = followed
        .iter()
        .filter(|node| cycle.nodes[**node].is_function)
        .count();
    let into = folder.join("cycle");
    let (list, list_of_files) = (
        into.join(format!("{name}.mir")),
        into.join(format!("{name}.d")),
    );
    Ok(Examined {
        config,
        ends,
        faults,
        functions: own.len(),
        own,
        outside,
        followed,
        deepest,
        cycle,
        takers,
        list,
        list_of_files,
    })
}

/// All that may be called with this version of Rust, an entry of `compile::FOLLOWED`: what of `ALLOWED`
/// its library has, and the ways to write a number.
pub fn allowed_symbols_for(release: &str) -> BTreeSet<String> {
    let is_elsewhere = |name: &str| {
        ONLY_IN
            .iter()
            .any(|(only, releases)| *only == name && !releases.contains(&release))
    };
    let numbers = NUMBERS
        .iter()
        .flat_map(|number| WAYS.map(|way| format!("<{number} as core::fmt::{way}>::fmt")));
    ALLOWED
        .iter()
        .filter(|entry| !is_elsewhere(entry))
        .map(|entry| (*entry).to_owned())
        .chain(numbers)
        .collect()
}

/// Whether a function of the library may call through a pointer: by its name it is one of those that
/// write to the caller's own output.
pub fn calls_the_output(name: &str) -> bool {
    WRITES.iter().any(|part| name.contains(part))
}

/// The entries of a list of allowed symbols that may not be in it.
pub fn refused_entries(allowed: &BTreeSet<String>) -> Vec<String> {
    let refused = allowed
        .iter()
        .filter(|entry| NEVER.iter().any(|part| entry.contains(part)));
    refused
        .map(|entry| format!("{entry} may not stand on the list of allowed symbols"))
        .collect()
}

/// Whether a function belongs to the crate or to the one that calls its generic functions.
fn is_own(node: &Node, name: &str) -> bool {
    match &node.symbol {
        Some(symbol) => symbol.is_of(name) || symbol.is_of("calls"),
        // A name that Rust did not make, but compiled here: `no_mangle`.
        None => node.is_function && node.is_inside,
    }
}

/// The functions that a user can come to: those that the crate defines, private ones too, default
/// methods that its types take over, those that call its generic functions, and what is run when a
/// value of one of its types goes away.
fn own_functions(graph: &Graph, name: &str) -> Vec<usize> {
    let is_start = |node: &Node| {
        let drops =
            node.name.starts_with("core::ptr::drop_") && node.name.contains(&format!("{name}::"));
        node.is_function
            && (drops || is_own(node, name))
            && !CALLERS_FAULT.iter().any(|end| node.name.ends_with(end))
    };
    (0..graph.nodes.len())
        .filter(|node| is_start(&graph.nodes[*node]))
        .collect()
}

/// Follows every reference and reports what is not allowed, for each function of the crate that
/// comes to it without passing through another. Gives also the number of outside symbols met.
fn ends(graph: &Graph, name: &str, allowed: &BTreeSet<String>) -> (usize, Vec<End>) {
    let own: BTreeSet<usize> = own_functions(graph, name).into_iter().collect();
    let (mut outside, mut ends) = (BTreeSet::new(), Vec::new());
    for &start in &own {
        let mut push = |name: &str, text: String| {
            ends.push(End {
                start: graph.nodes[start].name.clone(),
                name: name.to_owned(),
                text,
            })
        };
        if graph.nodes[start].stops {
            push(
                "",
                format!(
                    "{} holds an instruction that ends the program",
                    graph.nodes[start].name
                ),
            );
        }
        let before = graph.reached(start, |node| !is_own(node, name));
        for &end in before.keys().filter(|end| !own.contains(end)) {
            let node = &graph.nodes[end];
            if node.stops {
                push(
                    "",
                    format!(
                        "an instruction that ends the program is reached:\n{}",
                        graph.way(start, end, &before)
                    ),
                );
            }
            if !node.is_inside {
                outside.insert(end);
                if !allowed.contains(&node.name) {
                    push(
                        &node.name,
                        format!(
                            "{} is reached:\n{}",
                            node.name,
                            graph.way(start, end, &before)
                        ),
                    );
                }
            }
        }
    }
    (outside.len(), ends)
}

/// A function that takes memory: how the sources name it, and its whole name.
type Taker = (Called, String);

/// Whether it is a function that `alloc` has compiled itself. All of them are taken to ask for memory.
fn is_of_alloc(node: &Node) -> bool {
    !node.is_inside
        && node
            .symbol
            .as_ref()
            .is_some_and(|symbol| symbol.home == "alloc")
}

/// The functions outside `src/mem.rs` from which a way leads to the end of the program for want of
/// memory. Looked for in the unoptimised code: the optimiser takes an allocation away that nothing
/// uses, but not in every build. What `alloc` has compiled itself is not seen here, so of that only
/// what is allowed may be called.
fn past_mem(graph: &Graph, name: &str, allowed: &BTreeSet<String>) -> Vec<String> {
    let is_end = |node: &Node| {
        NO_MEMORY.iter().any(|end| node.name.contains(end))
            || is_of_alloc(node) && !allowed.contains(&node.name)
    };
    let leading = graph.leading_to(is_end, |node| !is_own(node, name));
    let is_mem = |node: &Node| {
        node.symbol.as_ref().is_some_and(|symbol| {
            symbol
                .definition
                .strip_prefix(name)
                .and_then(|rest| rest.strip_prefix("::t"))
                .is_some_and(|rest| {
                    rest.trim_start_matches(|c: char| c.is_ascii_digit())
                        .starts_with("mem::")
                })
        })
    };
    let starts = own_functions(graph, name)
        .into_iter()
        .filter(|start| leading.contains(start) && !is_mem(&graph.nodes[*start]));
    let told = starts.filter_map(|start| {
        let before = graph.reached(start, |node| !is_own(node, name));
        let end = before
            .keys()
            .copied()
            .find(|end| is_end(&graph.nodes[*end]))?;
        Some(format!(
            "{} takes memory past src/mem.rs, and ends the program where there is none:\n{}",
            graph.nodes[start].name,
            graph.way(start, end, &before)
        ))
    });
    told.collect()
}

/// The functions that a user can call and that take memory, but of which nothing shows that they say
/// so where there is none. One that is not found in the source could be such a function.
fn in_silence(
    name: &str,
    takers: &BTreeSet<Taker>,
    sources: &[(String, String)],
    is_shown: impl Fn(&str, bool) -> bool,
) -> Vec<String> {
    let functions = source::functions_of(sources);
    let is_of_crate = |of: &str| of.split("::").next() == Some(name);
    let mut told = BTreeMap::new();
    for (called, name) in takers {
        let says = match &called.of_trait {
            // To call a function through `FnOnce` is to call the function.
            Some(of) if of.starts_with("core::ops::function::") => continue,
            // The library's own are public.
            Some(of) if !is_of_crate(of) => Some(false),
            None if called.is_local => continue,
            _ => match functions.get(&(called.module.clone(), called.name.clone())) {
                Some(None) => continue,
                Some(says) => *says,
                None => None,
            },
        };
        let why = match says {
            Some(says) if is_shown(&called.name, says) => continue,
            Some(_) => "nothing shows that it says so where there is none",
            None => {
                "it was not found in the source, so nothing shows that it says so where there is none"
            }
        };
        told.entry(&called.name)
            .or_insert(format!("{} takes memory, but {why}:\n{name}", called.name));
    }
    told.into_values().collect()
}

/// Whether a function was also compiled so that it takes no memory.
fn takes_none_itself(examined: &Examined, name: &str) -> bool {
    examined
        .cycle
        .nodes
        .iter()
        .filter(|node| node.is_function && node.is_inside)
        .any(|node| {
            let symbol = node
                .symbol
                .as_ref()
                .filter(|symbol| symbol.home == NAME && symbol.closures.is_empty());
            let called = symbol
                .and_then(|symbol| bodies::called(symbol, &node.name))
                .filter(|called| called.name == name);
            called.is_some() && !examined.takers.iter().any(|(_, taker)| *taker == node.name)
        })
}

/// The functions of the crate that ask for memory, however far down. Not where only a closure or a type
/// of the caller asks for it.
fn takers(graph: &Graph, name: &str) -> BTreeSet<Taker> {
    let is_callers = |node: &Node| {
        node.symbol
            .as_ref()
            .is_some_and(|symbol| symbol.home == "calls")
    };
    let leading = graph.leading_to(
        |node| TAKES_MEMORY.contains(&node.name.as_str()) || is_of_alloc(node),
        |node| !is_callers(node),
    );
    let takers = leading
        .into_iter()
        .map(|node| &graph.nodes[node])
        .filter_map(|node| {
            let symbol = node.symbol.as_ref().filter(|symbol| {
                node.is_function && node.is_inside && symbol.is_of(name) && !symbol.is_shim
            })?;
            Some((bodies::called(symbol, &node.name)?, node.name.clone()))
        });
    takers.collect()
}

/// Looks for functions that can come back to themselves, and gives all that were followed. A
/// function that calls through a pointer may meet each one whose address is taken anywhere in the
/// texts, the library's own among them: a value behind the pointer can have been made far from the
/// call. What is called outside may do the same with the caller's output, and with a value that it
/// was given to show, unless the address of the way to show it stands beside the call.
fn cycles(graph: &mut Graph, name: &str) -> (BTreeSet<usize>, Vec<String>) {
    let functions: Vec<usize> = (0..graph.nodes.len())
        .filter(|node| graph.nodes[*node].is_function && graph.nodes[*node].is_inside)
        .collect();
    let behind: Vec<usize> = functions
        .iter()
        .copied()
        .filter(|node| graph.nodes[*node].address_taken)
        .collect();
    let having = |parts: &[&str]| -> Vec<usize> {
        behind
            .iter()
            .copied()
            .filter(|node| {
                parts
                    .iter()
                    .any(|part| graph.nodes[*node].name.contains(part))
            })
            .collect()
    };
    let (writers, showers) = (having(&["core::fmt::Write>::"]), having(&["::fmt"]));
    let mut more: Vec<(usize, &[usize])> = Vec::new();
    for &node in &functions {
        let calls = |list: &[&str]| {
            graph.nodes[node].to.iter().any(|to| {
                !is_own(&graph.nodes[*to], name)
                    && list.iter().any(|part| graph.nodes[*to].name.contains(part))
            })
        };
        if graph.nodes[node].calls_pointer {
            // What the library has to show its own types calls the output only, unless the type holds a pointer to a function.
            let this = &graph.nodes[node];
            let only_writes = !is_own(this, name)
                && this.name.contains("core::fmt::")
                && !["dyn ", "fn("].iter().any(|part| this.name.contains(part));
            more.push((node, if only_writes { &writers } else { &behind }));
        }
        if calls(&WRITES) {
            more.push((node, &writers));
        }
        if is_own(&graph.nodes[node], name) && calls(&SHOWS) && !graph.nodes[node].gives_address {
            more.push((node, &showers));
        }
    }
    for (node, to) in more {
        graph.nodes[node].to.extend(to);
    }
    let mut open = own_functions(graph, name);
    let mut followed: BTreeSet<usize> = open.iter().copied().collect();
    while let Some(node) = open.pop() {
        open.extend(
            graph.nodes[node]
                .to
                .iter()
                .copied()
                .filter(|next| followed.insert(*next)),
        );
    }
    let (mut faults, mut told) = (Vec::new(), BTreeSet::new());
    for node in graph.on_cycles(&followed) {
        if told.contains(&node) || !graph.nodes[node].is_function {
            continue;
        }
        let before = graph.reached(node, |_| true);
        if before.contains_key(&node) {
            let mut at = node;
            loop {
                told.insert(at);
                at = before[&at];
                if at == node {
                    break;
                }
            }
            faults.push(format!(
                "a function can come back to itself:\n{}",
                graph.way(node, node, &before)
            ));
        }
    }
    (followed, faults)
}

/// The most bytes of the stack that a chain of calls among these nodes takes, and the chain. There
/// must be no circle among them.
fn deepest(graph: &Graph, among: &BTreeSet<usize>) -> (u64, String) {
    // The bytes from a node on, and the next one of its deepest chain.
    let mut known: BTreeMap<usize, (u64, Option<usize>)> = BTreeMap::new();
    let (mut begun, mut open) = (BTreeSet::new(), among.iter().copied().collect::<Vec<_>>());
    while let Some(&node) = open.last() {
        let to = &graph.nodes[node].to;
        if begun.insert(node) {
            open.extend(to.iter().filter(|to| !begun.contains(to)));
        } else {
            open.pop();
            if !known.contains_key(&node) {
                let next = to
                    .iter()
                    .filter_map(|to| Some((known.get(to)?.0, *to)))
                    .max();
                known.insert(
                    node,
                    (
                        graph.nodes[node].frame + next.map_or(0, |(bytes, _)| bytes),
                        next.map(|(_, next)| next),
                    ),
                );
            }
        }
    }
    let Some((&start, &(bytes, _))) = known.iter().max_by_key(|(_, (bytes, _))| *bytes) else {
        return (0, String::new());
    };
    let chain = std::iter::successors(Some(start), |at| known[at].1);
    let lines: Vec<String> = chain
        .filter(|at| graph.nodes[*at].is_function)
        .map(|at| format!("{:>6} {}", graph.nodes[at].frame, graph.nodes[at].name))
        .collect();
    (bytes, lines.join("\n"))
}
