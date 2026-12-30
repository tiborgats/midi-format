//! Which function refers to which, read from the compiler's assembly text.
//!
//! The compiler writes this text from the same instructions and data as an object file. In it each
//! call, each address of a function and each entry of a table of functions stands with the name of
//! what is meant: the assembler has nothing else to go by. So every name outside a register or a
//! number is a reference. Only a call through a pointer names nothing.
//!
//! What is not understood is an error, never passed over: a directive that is not known here, an
//! instruction outside a function, a label that is nowhere. A name that no file defines is an
//! outside symbol, and those are allowed one by one.
//!
//! Every function has a label of its own, every constant a section of its own. The instructions of
//! 64-bit ARM are read in `arm.rs`.

use crate::{arm, compile::Machine, symbol::Symbol};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    fs::File,
    path::{Path, PathBuf},
    process::Command,
};

/// One function, one section of data, or a symbol that is not in the files read.
#[derive(Default)]
pub struct Node {
    /// The readable name; that of the symbol until all files are read.
    pub name: String,
    /// What its name says; `None` for data and for names that Rust did not make.
    pub symbol: Option<Symbol>,
    pub is_function: bool,
    /// Whether its code or data was read.
    pub is_inside: bool,
    /// Whether it calls through a pointer whose target the code does not show.
    pub calls_pointer: bool,
    /// Whether its address is taken, other than to call it at once.
    pub address_taken: bool,
    /// Whether it names a function other than to call it, or a table of functions.
    pub gives_address: bool,
    /// Whether it holds an instruction that ends the program.
    pub stops: bool,
    /// The largest value that it copies or fills at once. The unoptimised build does so with what a
    /// function gives back, and that stands on the stack of whoever calls it. Not read for i686.
    pub moves: u64,
    /// How many bytes of the stack it takes, with the place to return to.
    pub frame: u64,
    pub to: BTreeSet<usize>,
}

#[derive(Default)]
pub struct Graph {
    pub nodes: Vec<Node>,
    global: HashMap<String, usize>,
    /// Functions that are only another name of a second one.
    same: Vec<(usize, usize)>,
}

/// What a name in the text stands for.
#[derive(Clone, Copy)]
enum Place {
    Function(usize),
    /// Data, by its section.
    Data(usize),
    /// A place inside a function, or the difference between two such.
    Inside,
}

/// One line of the text, without its comment.
enum Line<'a> {
    Label(&'a str),
    Directive(&'a str, &'a str),
    /// `name = value`, in either spelling.
    Same(&'a str, &'a str),
    /// The operation without its prefixes, and its operands.
    Instruction(&'a str, &'a str),
}

/// Directives that put values into a section.
const VALUES: [&str; 8] = [
    ".quad", ".long", ".short", ".value", ".word", ".byte", ".xword", ".hword",
];
/// Directives that refer to nothing that runs.
const SILENT: [&str; 24] = [
    ".ascii",
    ".asciz",
    ".string",
    ".zero",
    ".skip",
    ".space",
    ".fill",
    ".p2align",
    ".prefalign",
    ".align",
    ".balign",
    ".globl",
    ".weak",
    ".hidden",
    ".protected",
    ".type",
    ".size",
    ".file",
    ".ident",
    ".addrsig",
    ".addrsig_sym",
    ".section",
    ".text",
    ".att_syntax",
];
/// What may stand before an operation without being one.
pub const PREFIXES: [&str; 11] = [
    "lock", "rep", "repe", "repz", "repne", "repnz", "notrack", "bnd", "data16", "rex64", "cs",
];

/// What is known of the third argument of a call, in `%rdx`, after an instruction for a PC: the number that was put there, or 0 as
/// soon as anything else can be in it.
pub fn third_after(operation: &str, operands: &str, before: u64) -> u64 {
    const NAMES: [&str; 5] = ["%rdx", "%edx", "%dx", "%dl", "%dh"];
    // These write to it without naming it.
    const HIDDEN: [&str; 9] = [
        "call",
        "cltd",
        "cqto",
        "cwtd",
        "cpuid",
        "rdtsc",
        "rdpmc",
        "cmpxchg8b",
        "cmpxchg16b",
    ];
    // With one operand the product or the quotient fills `%rdx` and `%rax`.
    const WIDE: [&str; 4] = ["mul", "imul", "div", "idiv"];
    let begins = |names: &[&str]| names.iter().any(|name| operation.starts_with(name));
    let (first, last) = operands.rsplit_once(", ").unwrap_or(("", operands));
    let is_hidden = begins(&HIDDEN)
        || (first.is_empty() && begins(&WIDE))
        || (begins(&["xchg", "xadd"]) && NAMES.contains(&first));
    if is_hidden {
        return 0;
    }
    let only_reads = (begins(&["cmp", "test", "push"]) && !begins(&["cmpxchg"]))
        || matches!(operation, "btl" | "btq");
    if only_reads || !NAMES.contains(&last) {
        return before;
    }
    let is_all = operation.starts_with("mov") && matches!(last, "%rdx" | "%edx");
    first
        .strip_prefix('$')
        .filter(|_| is_all)
        .and_then(|number| number.parse().ok())
        .unwrap_or(0)
}

impl Graph {
    pub fn read(texts: &[PathBuf], machine: Machine) -> Result<Self, String> {
        let mut graph = Self::default();
        for path in texts {
            let text = crate::compile::read(path)?;
            graph
                .add(&text, machine)
                .map_err(|fault| format!("{}: {fault}", path.display()))?;
        }
        // A name can stand for another that came before it, and that one for a third.
        for (name, of) in std::mem::take(&mut graph.same).into_iter().rev() {
            graph.nodes[of].address_taken |= graph.nodes[name].address_taken;
        }
        // Data that leads to a function is a table of functions.
        for node in 0..graph.nodes.len() {
            let is_table = |to: &usize| {
                !graph.nodes[*to].is_function
                    && graph.nodes[*to]
                        .to
                        .iter()
                        .any(|to| graph.nodes[*to].is_function)
            };
            graph.nodes[node].gives_address |= graph.nodes[node].to.iter().any(is_table);
        }
        if let Some(path) = texts.first() {
            graph.make_readable(path)?;
        }
        Ok(graph)
    }

    fn add(&mut self, text: &str, machine: Machine) -> Result<(), String> {
        let lines = text
            .lines()
            .flat_map(|line| statements(line, machine))
            .collect::<Result<Vec<_>, _>>()?;
        let places = self.places(&lines)?;
        let (mut section, mut function) = (None, None);
        let mut stack = Stack::default();
        let mut of_arm = arm::Function::default();
        // A function that is taken from the table of the linker, and the register that holds it. If the register is
        // called before anything else uses it, that is a call: `movq f@GOTPCREL(%rip), %rax`, `callq *%rax`.
        let mut loaded: Option<(&str, &str)> = None;
        let mut third = 0;
        for line in &lines {
            let goes_on = matches!(line, Line::Instruction(..) | Line::Directive(..))
                && !matches!(line, Line::Directive(".size", _));
            if let (Some((name, _)), Some(source)) = (loaded.take_if(|_| !goes_on), function) {
                self.refer(source, name, &places, false)?;
            }
            match *line {
                Line::Label(name) => match places.get(name) {
                    Some(Place::Function(node)) => {
                        (function, stack, of_arm, third) =
                            (Some(*node), Stack::default(), arm::Function::default(), 0);
                    }
                    Some(Place::Data(node)) => section = Some(*node),
                    // Every way of the function may lead here.
                    _ => {
                        of_arm.meet();
                        third = 0;
                    }
                },
                // What follows belongs to the next label.
                Line::Directive(".section" | ".text", _) => {
                    (section, function, third) = (None, None, 0)
                }
                Line::Directive(".size", operands) => {
                    let name = names(operands).next();
                    if name.is_some_and(|name| matches!(places.get(name), Some(Place::Function(_))))
                    {
                        if let Some(node) = function {
                            if !of_arm.is_understood() {
                                return Err(format!(
                                    "{}: takes more of the stack than its instructions show",
                                    self.nodes[node].name
                                ));
                            }
                            self.nodes[node].frame = match machine {
                                // The call has put down where to go on, noted or not.
                                Machine::Pc64 => stack.most.max(8).saturating_add(stack.below),
                                Machine::Pc32 => stack.most.max(4),
                                Machine::Arm64 => of_arm.frame,
                            };
                        }
                        function = None;
                        third = 0;
                    }
                }
                Line::Directive(directive, operands) if VALUES.contains(&directive) => {
                    for name in names(operands) {
                        let source = function
                            .or(section)
                            .ok_or_else(|| format!("a value outside a section: {operands}"))?;
                        self.refer(source, name, &places, false)?;
                    }
                }
                Line::Directive(directive, operands) if directive.starts_with(".cfi_") => {
                    match machine {
                        Machine::Arm64 => of_arm.note(directive, operands)?,
                        _ => stack.note(directive, operands)?,
                    }
                }
                Line::Directive(..) | Line::Same(..) => {}
                Line::Instruction(operation, operands) if machine == Machine::Arm64 => {
                    let source = function.ok_or_else(|| {
                        format!("an instruction outside a function: {operation} {operands}")
                    })?;
                    let step = of_arm.run(operation, operands)?;
                    for name in step.names {
                        self.refer(source, name, &places, step.goes_there)?;
                    }
                    let node = &mut self.nodes[source];
                    node.calls_pointer |= step.calls_pointer;
                    node.stops |= step.stops;
                    node.moves = node.moves.max(step.moves);
                }
                Line::Instruction(operation, operands) => {
                    stack.run(operation, operands)?;
                    let source = function.ok_or_else(|| {
                        format!("an instruction outside a function: {operation} {operands}")
                    })?;
                    let calls = operation.starts_with("call");
                    // The length for `memcpy` and `memset` is the third argument.
                    if calls
                        && ["memcpy", "memmove", "memset"]
                            .iter()
                            .any(|copy| operands.contains(copy))
                    {
                        self.nodes[source].moves = self.nodes[source].moves.max(third);
                    }
                    third = third_after(operation, operands, third);
                    let is_called = |into: &str| calls && operands.strip_prefix('*') == Some(into);
                    if let Some((name, into)) = loaded.take() {
                        if is_called(into) {
                            self.refer(source, name, &places, true)?;
                            continue;
                        }
                        // The last two letters are those of its halves too: `%rax`, `%eax`, `%ax`.
                        if calls
                            || operation.starts_with('j')
                            || operands.contains(&into[into.len().saturating_sub(2)..])
                        {
                            self.refer(source, name, &places, false)?;
                        } else {
                            loaded = Some((name, into));
                        }
                    }
                    let load = operands
                        .split_once("@GOTPCREL(%rip), ")
                        .filter(|_| loaded.is_none() && operation.starts_with("mov"));
                    if load.is_some() {
                        loaded = load;
                        continue;
                    }
                    for name in names(operands) {
                        self.refer(source, name, &places, calls || operation.starts_with('j'))?;
                    }
                    // A jump through a pointer is a table of jumps in the build that looks for cycles.
                    self.nodes[source].calls_pointer |= calls && names(operands).next().is_none();
                    // ud0 to ud2, int and int3.
                    self.nodes[source].stops |= operation.starts_with("ud")
                        || operation.starts_with("int")
                        || operation == "hlt";
                }
            }
        }
        Ok(())
    }

    /// Makes the nodes of what a text defines.
    fn places<'a>(&mut self, lines: &[Line<'a>]) -> Result<HashMap<&'a str, Place>, String> {
        let (mut shared, mut functions) = (HashSet::new(), HashSet::new());
        for line in lines {
            match *line {
                Line::Directive(".globl" | ".weak", operands) => shared.extend(names(operands)),
                Line::Directive(".type", operands) if operands.ends_with("@function") => {
                    functions.extend(names(operands).next())
                }
                _ => {}
            }
        }
        let mut places: HashMap<&str, Place> = HashMap::new();
        let mut data: HashMap<&str, usize> = HashMap::new();
        let (mut section, mut is_code) = (".text", true);
        for line in lines {
            let (name, place) = match *line {
                Line::Directive(".text", _) => {
                    (section, is_code) = (".text", true);
                    continue;
                }
                Line::Directive(".section", operands) => {
                    let mut parts = operands.split(',');
                    section = parts.next().unwrap_or_default();
                    is_code = parts.next().is_some_and(|flags| flags.contains('x'));
                    continue;
                }
                Line::Label(name) if functions.contains(name) => {
                    (name, Place::Function(self.function(name, &shared)))
                }
                Line::Label(name) if !is_code => {
                    (name, Place::Data(self.section(section, &mut data)))
                }
                Line::Label(name) if name.starts_with(".L") => (name, Place::Inside),
                Line::Label(name) => {
                    return Err(format!("{name} stands among the code and is no function"));
                }
                Line::Same(name, value) => {
                    let of = names(value).next().and_then(|of| places.get(of)).copied();
                    match of.ok_or_else(|| {
                        format!("{name} is the same as {value}, which stands nowhere before it")
                    })? {
                        // Two functions with the same code, of which one was kept.
                        Place::Function(of) => {
                            let node = self.function(name, &shared);
                            self.nodes[node].to.insert(of);
                            self.same.push((node, of));
                            (name, Place::Function(node))
                        }
                        place => (name, place),
                    }
                }
                _ => continue,
            };
            places.insert(name, place);
        }
        Ok(places)
    }

    /// Takes down that `source` names `name`.
    fn refer(
        &mut self,
        source: usize,
        name: &str,
        places: &HashMap<&str, Place>,
        is_called: bool,
    ) -> Result<(), String> {
        let node = match places.get(name) {
            Some(Place::Inside) => return Ok(()),
            Some(Place::Function(node) | Place::Data(node)) => *node,
            None if name.starts_with(".L") => {
                return Err(format!("the label {name} stands nowhere"));
            }
            None => self.symbol(name),
        };
        self.nodes[node].address_taken |= !is_called;
        self.nodes[source].gives_address |= !is_called && self.nodes[node].is_function;
        self.nodes[source].to.insert(node);
        Ok(())
    }

    fn function(&mut self, symbol: &str, shared: &HashSet<&str>) -> usize {
        let node = if shared.contains(symbol) {
            self.symbol(symbol)
        } else {
            self.new_node(symbol)
        };
        (self.nodes[node].is_function, self.nodes[node].is_inside) = (true, true);
        node
    }

    fn new_node(&mut self, symbol: &str) -> usize {
        self.nodes.push(Node {
            name: symbol.to_owned(),
            symbol: Symbol::read(symbol),
            ..Node::default()
        });
        self.nodes.len() - 1
    }

    /// The node of a symbol that all files share.
    fn symbol(&mut self, symbol: &str) -> usize {
        if let Some(node) = self.global.get(symbol) {
            return *node;
        }
        let node = self.new_node(symbol);
        self.global.insert(symbol.to_owned(), node);
        node
    }

    /// The node of a section of data. `known` holds those of this file.
    fn section<'a>(&mut self, name: &'a str, known: &mut HashMap<&'a str, usize>) -> usize {
        *known.entry(name).or_insert_with(|| {
            self.nodes.push(Node {
                name: format!("data {name}"),
                is_inside: true,
                ..Node::default()
            });
            self.nodes.len() - 1
        })
    }

    /// Translates the names of all symbols, with a list beside the texts that were read.
    fn make_readable(&mut self, beside: &Path) -> Result<(), String> {
        let list = beside.with_extension("names");
        let names: String = self
            .nodes
            .iter()
            .map(|node| format!("{}\n", node.name))
            .collect();
        std::fs::write(&list, names).map_err(|e| format!("{}: {e}", list.display()))?;
        let list = File::open(&list).map_err(|e| format!("{}: {e}", list.display()))?;
        let names =
            crate::compile::output(Command::new("c++filt").arg("--no-verbose").stdin(list))?;
        if names.lines().count() != self.nodes.len() {
            return Err("c++filt gave a list of another length".to_owned());
        }
        self.nodes
            .iter_mut()
            .zip(names.lines())
            .for_each(|(node, name)| node.name = without_hashes(name));
        Ok(())
    }

    /// The nodes that can be reached from `start`, each with the one before it on a shortest way.
    /// Goes on only from those that `through` allows; `start` itself is in it only if a way leads back.
    pub fn reached(&self, start: usize, through: impl Fn(&Node) -> bool) -> BTreeMap<usize, usize> {
        let (mut before, mut open) = (BTreeMap::new(), VecDeque::from([start]));
        while let Some(at) = open.pop_front() {
            for &next in &self.nodes[at].to {
                if let std::collections::btree_map::Entry::Vacant(entry) = before.entry(next) {
                    entry.insert(at);
                    if next != start && through(&self.nodes[next]) {
                        open.push_back(next);
                    }
                }
            }
        }
        before
    }

    /// The nodes from which one of these can be reached, themselves included. Goes back only over those
    /// that `through` allows.
    pub fn leading_to(
        &self,
        ends: impl Fn(&Node) -> bool,
        through: impl Fn(&Node) -> bool,
    ) -> BTreeSet<usize> {
        let mut from: Vec<Vec<usize>> = vec![Vec::new(); self.nodes.len()];
        for (at, node) in self.nodes.iter().enumerate() {
            node.to.iter().for_each(|to| from[*to].push(at));
        }
        let mut open: Vec<usize> = (0..self.nodes.len())
            .filter(|node| ends(&self.nodes[*node]))
            .collect();
        let mut found: BTreeSet<usize> = open.iter().copied().collect();
        while let Some(at) = open.pop() {
            open.extend(
                from[at]
                    .iter()
                    .copied()
                    .filter(|before| found.insert(*before))
                    .filter(|before| through(&self.nodes[*before])),
            );
        }
        found
    }

    /// The way from `start` to `end`, one name to a line.
    pub fn way(&self, start: usize, end: usize, before: &BTreeMap<usize, usize>) -> String {
        let (mut way, mut at) = (vec![end], end);
        while let Some(&previous) = before.get(&at) {
            way.push(previous);
            at = previous;
            if at == start {
                break;
            }
        }
        // The names of data differ from build to build and say nothing.
        let name = |node: &usize| {
            Some(self.nodes[*node].name.as_str())
                .filter(|name| !name.starts_with("data "))
                .unwrap_or("a table")
        };
        let names: Vec<&str> = way.iter().rev().map(name).collect();
        names.join("\n-> ")
    }

    /// The nodes that stand on a cycle or between two: all others are taken away from the ends.
    pub fn on_cycles(&self, among: &BTreeSet<usize>) -> BTreeSet<usize> {
        let mut left = among.clone();
        loop {
            let aimed: BTreeSet<usize> = left
                .iter()
                .flat_map(|node| &self.nodes[*node].to)
                .copied()
                .collect();
            let kept: BTreeSet<usize> = left
                .iter()
                .copied()
                .filter(|node| aimed.contains(node) && !self.nodes[*node].to.is_disjoint(&left))
                .collect();
            if kept.len() == left.len() {
                return left;
            }
            left = kept;
        }
    }
}

/// How much of the stack a function for x86-64 or i686 takes, read from what the compiler notes for debuggers: the
/// distance from the end of the stack to where the caller's part begins. A function that moves its
/// end of the stack to a round address counts from a second register; then what is taken is added.
#[derive(Default)]
struct Stack {
    now: u64,
    most: u64,
    kept: Vec<u64>,
    /// Whether the distance is counted from the frame's own register, so that what is taken after
    /// that is not noted. The register in the loop that touches each page is not meant.
    by_other: bool,
    /// How far it writes below the end of the stack without moving it: a function for x86-64 that calls no
    /// other may do so for 128 bytes, the red zone.
    below: u64,
}

/// The bytes below the end of the stack that a function for x86-64 may use.
const RED_ZONE: u64 = 128;

impl Stack {
    fn note(&mut self, directive: &str, operands: &str) -> Result<(), String> {
        let number = |text: &str| {
            text.trim()
                .parse::<i64>()
                .map_err(|_| format!("a place on the stack not understood: {directive} {operands}"))
        };
        let is_other = |register: &str| ["%rbp", "%ebp"].contains(&register.trim());
        match directive {
            ".cfi_def_cfa_offset" => self.now = number(operands)?.unsigned_abs(),
            ".cfi_adjust_cfa_offset" => {
                self.now = self.now.saturating_add_signed(number(operands)?)
            }
            ".cfi_def_cfa_register" => self.by_other = is_other(operands),
            ".cfi_def_cfa" => {
                let (register, offset) = operands
                    .split_once(',')
                    .ok_or_else(|| format!("not understood: {directive} {operands}"))?;
                (self.by_other, self.now) = (is_other(register), number(offset)?.unsigned_abs());
            }
            ".cfi_remember_state" => self.kept.push(self.now),
            ".cfi_restore_state" => {
                self.now = self
                    .kept
                    .pop()
                    .ok_or("a state of the stack that was not kept")?
            }
            _ => {}
        }
        self.most = self.most.max(self.now);
        Ok(())
    }

    fn run(&mut self, operation: &str, operands: &str) -> Result<(), String> {
        for (at, _) in operands.match_indices("(%rsp") {
            // `-16` of `%rax, -16(%rsp)`.
            let offset = operands[..at]
                .rsplit([',', ' ', '\t', ':', '*'])
                .next()
                .and_then(|offset| offset.parse::<i64>().ok());
            if let Some(offset) = offset.filter(|offset| *offset < 0) {
                self.below = self.below.max(offset.unsigned_abs().min(RED_ZONE));
            }
        }
        let Some((what, _)) = operands
            .rsplit_once(',')
            .filter(|(_, to)| ["%rsp", "%esp"].contains(&to.trim()))
        else {
            if self.by_other && operation.starts_with("push") {
                self.most = self.most.saturating_add(8);
            }
            return Ok(());
        };
        let number = what
            .strip_prefix('$')
            .and_then(|number| number.parse::<i64>().ok());
        match (operation.trim_end_matches(['q', 'l']), number) {
            ("sub", Some(bytes)) if self.by_other && bytes > 0 => {
                self.most = self.most.saturating_add(bytes.unsigned_abs())
            }
            ("add", Some(bytes)) if self.by_other && bytes < 0 => {
                self.most = self.most.saturating_add(bytes.unsigned_abs())
            }
            ("and", Some(mask)) => self.most = self.most.saturating_add(mask.unsigned_abs()),
            ("sub" | "add", Some(_)) => {}
            // Back to where it was.
            ("mov", _) => {}
            ("lea", _) if !what.starts_with('-') || what.contains("bp") => {}
            // A comparison changes nothing.
            ("cmp" | "test", _) => {}
            _ => {
                return Err(format!(
                    "the end of the stack is moved in a way that is not known: {operation} {operands}"
                ));
            }
        }
        Ok(())
    }
}

/// The bytes of the stack that a function with these lines takes. For `check self`.
pub fn frame(lines: &str, machine: Machine) -> Result<u64, String> {
    let mut graph = Graph::default();
    graph.add(
        &format!("\t.type\tf,@function\nf:\n{lines}\t.size\tf, .-f\n"),
        machine,
    )?;
    graph
        .nodes
        .iter()
        .find(|node| node.is_function)
        .map(|node| node.frame)
        .ok_or_else(|| "no function was found".to_owned())
}

/// The statements of a line of the text.
fn statements(line: &str, machine: Machine) -> Vec<Result<Line<'_>, String>> {
    let line = line.trim();
    // Only in what follows can a quoted text hold the marks looked for below.
    if [".ascii", ".asciz", ".string", ".file", ".ident"]
        .iter()
        .any(|text| line.starts_with(text))
    {
        return Vec::new();
    }
    let comment = if machine == Machine::Arm64 { "//" } else { "#" };
    let line = line.split(comment).next().unwrap_or_default();
    line.split(';')
        .map(str::trim)
        .filter(|statement| !statement.is_empty())
        .filter_map(|text| statement(text).transpose())
        .collect()
}

/// `None` for a prefix that stands alone.
fn statement(text: &str) -> Result<Option<Line<'_>>, String> {
    if let Some(name) = text.strip_suffix(':') {
        return Ok(Some(Line::Label(unquoted(name))));
    }
    if let Some((name, value)) = text.split_once(" = ") {
        return Ok(Some(Line::Same(unquoted(name), value)));
    }
    let (mut word, mut rest) = first_word(text);
    if word == ".set" {
        let (name, value) = rest
            .split_once(',')
            .ok_or_else(|| format!("not understood: {text}"))?;
        return Ok(Some(Line::Same(unquoted(name), value)));
    }
    if word.starts_with('.') {
        let is_known =
            VALUES.contains(&word) || SILENT.contains(&word) || word.starts_with(".cfi_");
        return if is_known {
            Ok(Some(Line::Directive(word, rest)))
        } else {
            Err(format!("directive not known: {text}"))
        };
    }
    while PREFIXES.contains(&word) {
        (word, rest) = first_word(rest);
    }
    Ok((!word.is_empty()).then_some(Line::Instruction(word, rest)))
}

pub fn first_word(text: &str) -> (&str, &str) {
    text.split_once(char::is_whitespace)
        .map_or((text, ""), |(word, rest)| (word, rest.trim_start()))
}

fn unquoted(name: &str) -> &str {
    name.trim().trim_matches('"')
}

/// The names in operands or values: all but registers, numbers, and what follows an `@`.
fn names(operands: &str) -> impl Iterator<Item = &str> {
    let mut rest = operands;
    std::iter::from_fn(move || {
        loop {
            let first = rest.chars().next()?;
            let after = &rest[first.len_utf8()..];
            let is_part = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '$');
            let word = |text: &str| text.find(|c| !is_part(c)).unwrap_or(text.len());
            match first {
                '"' => {
                    let (name, behind) = after.split_once('"').unwrap_or((after, ""));
                    rest = behind;
                    return Some(name);
                }
                '%' | '@' => rest = &after[word(after)..],
                '0'..='9' => rest = &rest[word(rest)..],
                // The mark of a number or an address that stands in the instruction itself.
                '$' => rest = after,
                _ if is_part(first) => {
                    let (name, behind) = rest.split_at(word(rest));
                    rest = behind;
                    return Some(name);
                }
                _ => rest = after,
            }
        }
    })
}

/// Takes the `[5a22de53]` away that older programs put behind the name of a crate.
pub fn without_hashes(name: &str) -> String {
    let (mut clean, mut rest) = (String::new(), name);
    while let Some((before, after)) = rest.split_once('[') {
        clean.push_str(before);
        let is_crate = clean.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
        match after.split_once(']') {
            Some((hash, after))
                if is_crate && !hash.is_empty() && hash.bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                rest = after
            }
            _ => {
                clean.push('[');
                rest = after;
            }
        }
    }
    clean + rest
}
