//! Shows that no code of the crate escapes the check of the compiled code.
//!
//! The compiler writes a list of all functions and closures that it finds in a crate (`--emit mir`):
//! generic and private ones too, those out of macros, and default methods. But it compiles a
//! generic one only where it is used with real types. So the two lists are compared: what stands in
//! the first and was never compiled is code about which nothing is known.

use crate::{graph::Graph, symbol::Symbol};
use std::collections::{BTreeMap, BTreeSet};

/// A function or closure in the compiler's list.
#[derive(Debug, PartialEq, Eq)]
struct Body {
    /// The name in the source of the function in which it stands, or its own.
    name: String,
    /// `::{closure#0}` for the first closure in that function, and so on.
    closures: String,
    /// Whether all it does is to copy what it is given, as the `clone` of a type that is `Copy`.
    copies: bool,
    /// The whole line, for people.
    line: String,
}

/// What can be said of the two lists: what was not compiled, and how many functions were left out
/// for a reason.
pub struct Compared {
    pub faults: Vec<String>,
    pub bodies: usize,
    pub derived: usize,
}

/// Compares the compiler's list with what stands in the compiled code of the crate `name`.
pub fn compare(list: &str, graph: &Graph, name: &str) -> Compared {
    let bodies = bodies(list);
    let mut listed: BTreeMap<(&str, &str), Vec<&Body>> = BTreeMap::new();
    for body in &bodies {
        listed.entry((&body.name, &body.closures)).or_default().push(body);
    }
    // Each definition once, however many types it was compiled for, with the name of one.
    let mut compiled: BTreeMap<(&str, &str), BTreeMap<&str, &str>> = BTreeMap::new();
    for node in graph.nodes.iter().filter(|node| node.is_function && node.is_inside) {
        if let Some(symbol) = node.symbol.as_ref().filter(|symbol| symbol.home == name && !symbol.is_shim) {
            compiled.entry((&symbol.name, &symbol.closures)).or_default().entry(&symbol.definition).or_insert(&node.name);
        }
    }
    let (mut faults, mut derived) = (Vec::new(), 0);
    for (key, bodies) in &listed {
        let there = compiled.remove(key).unwrap_or_default();
        let types: BTreeSet<&str> = there.values().map(|name| type_of_method(name)).collect();
        let is_there = |body: &Body| types.iter().any(|path| is_type(path, first_type(&body.line)));
        // `derive(Hash)` depends on the hasher. What it writes only hands each part on to it, so
        // there is nothing to be seen but a type that holds itself, which `check lints` refuses.
        // `derive(Eq)` makes a function without code that no one can call. One assignment is safe.
        // A closure does not show its type, so one that is there could not be told from one that is not.
        let is_safe = |body: &Body| body.copies || is_derived_hash(&body.line) || body.name == "assert_fields_are_eq";
        // If the type of one that is there was not found among them, it could be any of them.
        let is_sure = types.iter().all(|path| bodies.iter().any(|body| is_type(path, first_type(&body.line))));
        let is_left_out = |body: &Body| is_sure && body.closures.is_empty() && !is_there(body) && is_safe(body);
        let (left_out, asked): (Vec<&Body>, Vec<&Body>) = bodies.iter().partition(|body| is_left_out(body));
        derived += left_out.len();
        if there.len() > bodies.len() {
            faults.push(format!("{}{}: more are compiled than the compiler lists, so the lists were not understood", key.0, key.1));
        }
        let missing = asked.len().saturating_sub(there.len());
        if missing > 0 {
            // A method without `self` does not show its type; then all of this name are told.
            let unseen: Vec<&&Body> = asked.iter().filter(|body| !is_there(body)).collect();
            let lines: Vec<&str> = unseen.iter().map(|body| body.line.as_str()).collect();
            let of = if missing < unseen.len() { format!(", {missing} of these {}", unseen.len()) } else { String::new() };
            faults.push(format!(
                "{}{} is not compiled, so nothing is known about it{of}; check/reach/lib.rs has to lead to it:\n{}",
                key.0,
                key.1,
                lines.join("\n")
            ));
        }
    }
    for name in compiled.values().flat_map(BTreeMap::values) {
        faults.push(format!("{name} is compiled, but does not stand in the compiler's list, so the lists were not understood"));
    }
    if bodies.is_empty() {
        faults.push("the compiler lists no function".to_owned());
    }
    Compared { faults, bodies: bodies.len(), derived }
}

/// The functions and closures in the compiler's list. A `const fn` stands in it twice. What only
/// makes a value of a tuple or a variant is left out: it is one assignment.
fn bodies(list: &str) -> Vec<Body> {
    let mut bodies = Vec::new();
    let (mut lines, mut before) = (list.lines(), "");
    while let Some(line) = lines.next() {
        let is_second = before == "// MIR FOR CTFE";
        before = line;
        let Some((path, _)) = line.strip_prefix("fn ").filter(|_| !is_second).and_then(|rest| rest.split_once('(')) else { continue };
        let mut parts = Vec::new();
        let (mut depth, mut start, mut last) = (0_usize, 0, ' ');
        for (at, c) in path.char_indices() {
            match c {
                '<' | '{' => depth += 1,
                '>' | '}' => depth = depth.saturating_sub(1),
                ':' if last == ':' && depth == 0 => {
                    parts.push(&path[start..at - 1]);
                    start = at + 1;
                }
                _ => {}
            }
            last = c;
        }
        parts.push(&path[start..]);
        let of = parts.iter().rposition(|part| !part.starts_with('{')).unwrap_or(0);
        let closures: String = parts[of + 1..].iter().map(|part| format!("::{part}")).collect();
        let name = parts[of];
        let inside = lines.clone().take_while(|line| *line != "}").map(str::trim);
        let mut inside = inside.filter(|line| !line.is_empty() && !line.starts_with("let ") && !line.starts_with("debug "));
        let assigned = (inside.next() == Some("bb0: {")).then(|| inside.next()).flatten().filter(|_| inside.next() == Some("return;"));
        if name.starts_with(char::is_uppercase) && closures.is_empty() && assigned.is_some_and(|line| line.starts_with("_0 = ")) {
            continue;
        }
        let copies = assigned == Some("_0 = copy (*_1);");
        bodies.push(Body { name: name.to_owned(), closures, copies, line: line.trim_end_matches(" {").to_owned() });
    }
    bodies
}

/// The type of the first parameter: `List` of `_1: &mut List<'_, T>`, and `a::List` if a second type has that name.
fn first_type(line: &str) -> &str {
    let of = without_reference(line.split_once("(_1: ").map_or("", |(_, rest)| rest));
    let end = of.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':')).unwrap_or(of.len());
    of[..end].trim_end_matches(':')
}

/// The type behind any number of `&`, `&mut ` and `&'a `.
fn without_reference(of: &str) -> &str {
    let mut rest = of;
    while let Some(behind) = rest.strip_prefix('&').or_else(|| rest.strip_prefix("mut ")) {
        rest = if behind.starts_with('\'') { behind.split_once(' ').map_or("", |(_, behind)| behind) } else { behind };
    }
    rest
}

/// The same for a compiled method, with its whole path: `a::b::List` of `<a::b::List<u8> as core::fmt::Debug>::fmt`,
/// and `<a::List>::len::Local` for a type that stands in a method.
fn type_of_method(name: &str) -> &str {
    let Some(of) = name.strip_prefix('<').map(without_reference) else { return "" };
    let (mut depth, mut last) = (0_usize, ':');
    let end = of.find(|c: char| {
        let before = std::mem::replace(&mut last, c);
        match c {
            // Behind a name stand its arguments, elsewhere a type in a path.
            '<' if depth > 0 || before == ':' => depth += 1,
            '>' if depth > 0 && before != '-' => depth -= 1,
            _ if depth == 0 => return !(c.is_alphanumeric() || c == '_' || c == ':'),
            _ => {}
        }
        false
    });
    of[..end.unwrap_or(of.len())].trim_end_matches(':')
}

/// How the sources name a compiled function, or that in which a closure stands.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Called {
    /// The module of the `impl`, trait or function, without the crate: `smf::write`.
    pub module: String,
    /// `Type::name`, `Trait::name`, or `module::name` for one outside both.
    pub name: String,
    /// The whole path of the trait whose method it is.
    pub of_trait: Option<String>,
    /// Whether it stands inside another function.
    pub is_local: bool,
}

pub fn called(symbol: &Symbol, name: &str) -> Option<Called> {
    let parts: Vec<&str> = symbol.definition.split("::").collect();
    let own = parts.iter().rposition(|part| part.starts_with('v') && part.ends_with(&symbol.name))?;
    let modules = parts[1..own].iter().filter_map(|part| part.strip_prefix('t')).map(|part| part.trim_start_matches(|c: char| c.is_ascii_digit()));
    let mut module = modules.collect::<Vec<_>>().join("::");
    let is_local = parts[1..own].iter().any(|part| part.starts_with('v'));
    let of_trait = trait_of(name).map(str::to_owned);
    if let Some(path) = &of_trait {
        let path: Vec<&str> = path.split("::").collect();
        module = path[1..path.len().max(2) - 1].join("::");
    }
    let of = of_trait.as_deref().unwrap_or(if name.starts_with('<') { type_of_method(name) } else { &module });
    let name = format!("{}::{}", of.rsplit("::").next().unwrap_or_default(), symbol.name);
    Some(Called { module, name, of_trait, is_local })
}

/// The path of the trait in `<a::List<u8> as core::fmt::Debug>::fmt`.
fn trait_of(name: &str) -> Option<&str> {
    let of = name.strip_prefix('<')?;
    let (mut depth, mut before) = (0_usize, ' ');
    for (at, c) in of.char_indices() {
        match c {
            '<' | '(' | '[' | '{' => depth += 1,
            '>' if before == '-' => {}
            '>' if depth == 0 => return None,
            '>' | ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ' ' if depth == 0 && of[at..].starts_with(" as ") => {
                let path = &of[at + 4..];
                return path.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':')).map(|end| &path[..end]);
            }
            _ => {}
        }
        before = c;
    }
    None
}

/// Whether a type with this path is meant by a name of the list, which leaves out the front of a path.
fn is_type(path: &str, name: &str) -> bool {
    path.strip_suffix(name).is_some_and(|front| front.is_empty() || front.ends_with("::"))
}

/// Whether `derive(Hash)` made it: its `impl` stands where the word `Hash` stands, 4 letters long,
/// and the type of the hasher has the name that only the compiler gives.
fn is_derived_hash(line: &str) -> bool {
    let Some((_, place)) = line.split_once("<impl at ") else { return false };
    let Some((place, rest)) = place.split_once(">::") else { return false };
    let mut numbers = place.rsplit(':').map(|number| number.trim().parse::<usize>().ok());
    let [Some(end), Some(end_line), Some(start), Some(line)] = [(); 4].map(|()| numbers.next().flatten()) else { return false };
    rest.starts_with("hash(") && rest.contains("&mut __H)") && line == end_line && end == start + 4
}

/// The compiled functions that depend on types or numbers, each with those for which it was compiled.
pub fn instances(graph: &Graph, name: &str) -> BTreeMap<String, BTreeSet<String>> {
    let mut found: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for node in graph.nodes.iter().filter(|node| node.is_function && node.is_inside) {
        if let Some(symbol) = node.symbol.as_ref().filter(|symbol| symbol.home == name && symbol.is_generic && !symbol.is_shim) {
            let of = if symbol.closures.is_empty() { &symbol.definition } else { continue };
            found.entry(of.clone()).or_default().insert(node.name.clone());
        }
    }
    found
}

/// Public types with types or numbers as parameters: each method must be compiled for all that the
/// type was seen with, or the check of one says nothing about the others.
/// One that only the crate itself can call is compiled for all that it is called with.
pub fn unequal(graph: &Graph, name: &str, public: &BTreeSet<String>, private: &BTreeSet<(String, String)>) -> Vec<String> {
    let instances = instances(graph, name);
    let mut seen: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut methods: Vec<(&str, BTreeSet<&str>, &str)> = Vec::new();
    for names in instances.values() {
        let mut of = "";
        let mut with = BTreeSet::new();
        for name in names {
            let Some((path, arguments)) = arguments(name) else { continue };
            if public.contains(path.rsplit("::").next().unwrap_or_default()) {
                of = path;
                with.insert(arguments);
                seen.entry(path).or_default().insert(arguments);
            }
        }
        let is_private = |name: &&String| {
            let ends = |(one, method): &&(String, String)| of.rsplit("::").next() == Some(one) && name.rsplit("::").next() == Some(method);
            !name.contains(" as ") && private.iter().any(|one| ends(&one))
        };
        if let Some(first) = names.first().filter(|_| !of.is_empty()).filter(|name| !is_private(name)) {
            methods.push((of, with, first));
        }
    }
    let mut faults = Vec::new();
    for (of, with, name) in methods {
        let missing: Vec<&str> = seen[of].difference(&with).copied().collect();
        if !missing.is_empty() {
            faults.push(format!("{name}: check/reach/lib.rs has to call it for these too: {}", missing.join(", ")));
        }
    }
    faults
}

/// The type of a method and its arguments: `a::List` and `u8` of `<a::List<u8>>::len`.
fn arguments(name: &str) -> Option<(&str, &str)> {
    let of = without_reference(name.strip_prefix('<')?);
    let start = of.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':'))?;
    let inner = of[start..].strip_prefix('<')?;
    let (mut depth, mut before) = (1_usize, ' ');
    let end = inner.find(|c| {
        match c {
            '<' => depth += 1,
            '>' if before != '-' => depth -= 1,
            _ => {}
        }
        before = c;
        depth == 0
    })?;
    Some((&of[..start], &inner[..end]))
}
