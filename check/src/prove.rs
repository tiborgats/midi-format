//! Proves the other checks: what they must refuse is refused, each example alone, and what the
//! crate is built of passes.

use crate::{
    Outcome,
    compile::{self, Config, Folder, Machine, PLAIN, Refusal, project, read},
    crash, graph, library, lints, memory, source,
};

struct Example {
    name: &'static str,
    source: &'static str,
    /// A second crate that calls it, for what is compiled only where it is used.
    calls: Option<&'static str>,
    /// For what it is compiled.
    config: Config,
    /// What the check of the compiled code must name; `None` if it cannot see the fault.
    found: Option<&'static str>,
    /// The lint that must refuse it; `None` if clippy passes it.
    lint: Option<&'static str>,
    /// What the check of the source text must name; `None` if it passes it.
    text: Option<&'static str>,
}

const fn example(
    name: &'static str,
    found: &'static str,
    lint: Option<&'static str>,
    source: &'static str,
) -> Example {
    Example {
        name,
        source,
        calls: None,
        config: PLAIN,
        found: Some(found),
        lint,
        text: None,
    }
}

/// One that the check of the source text must refuse, whatever the others see.
const fn written(name: &'static str, text: &'static str, source: &'static str) -> Example {
    Example {
        name,
        source,
        calls: None,
        config: PLAIN,
        found: None,
        lint: None,
        text: Some(text),
    }
}

/// One that only clippy can see.
const fn lint_only(
    name: &'static str,
    lint: Option<&'static str>,
    source: &'static str,
) -> Example {
    Example {
        name,
        source,
        calls: None,
        config: PLAIN,
        found: None,
        lint,
        text: None,
    }
}

impl Example {
    const fn with(self, calls: &'static str) -> Self {
        Self {
            calls: Some(calls),
            ..self
        }
    }

    const fn on(self, config: Config) -> Self {
        Self { config, ..self }
    }

    /// The check of the source text must refuse it too.
    const fn and(self, text: &'static str) -> Self {
        Self {
            text: Some(text),
            ..self
        }
    }
}

const ARM: Config = Config {
    machine: Machine::Arm64,
    guarded: false,
};
const METHOD: Option<&str> = Some("clippy::disallowed_methods");
const MACRO: Option<&str> = Some("clippy::disallowed_macros");
const ARITHMETIC: Option<&str> = Some("clippy::arithmetic_side_effects");
/// An error that is thrown away.
const UNHEARD: Option<&str> = Some("clippy::let_underscore_must_use");
const ITSELF: &str = "a function can come back to itself";
const MISSING: &str = "is not compiled, so nothing is known about it";
const DYN: &str = "`dyn` is refused";
const HOLDS: &str = "can hold another one";
/// What stands in an unoptimised build only.
const TAKES: &str = "takes memory past src/mem.rs";

const EXAMPLES: &[Example] = &[
    example("panic", "core::panicking::", Some("clippy::panic"), "pub fn f(a: u32) { if a > 3 { panic!() } }"),
    example("assert", "core::panicking::", MACRO, "pub fn f(a: u32) { assert!(a > 3) }"),
    example("unwrap", "core::option::unwrap_failed", Some("clippy::unwrap_used"), "pub fn f(a: Option<u32>) -> u32 { a.unwrap() }"),
    example("index", "panic_bounds_check", Some("clippy::indexing_slicing"), "pub fn f(a: &[u8], i: usize) -> u8 { a[i] }"),
    example("add", "panic_const_add_overflow", ARITHMETIC, "pub fn f(a: u32, b: u32) -> u32 { a + b }"),
    // Clippy has no lint that sees this.
    example("shift", "panic_const_shl_overflow", None, "pub fn f(a: u32, b: u32) -> u32 { a << b }"),
    example("divide", "panic_const_div_by_zero", ARITHMETIC, "pub fn f(a: u32, b: u32) -> u32 { a / b }"),
    example("push", "alloc::raw_vec::", METHOD, "pub fn f(a: &mut Vec<u32>) { a.push(1) }"),
    example("new_box", "handle_alloc_error", METHOD, "pub fn f(a: u32) -> Box<u32> { Box::new(a) }"),
    example("abort", "std::process::abort", METHOD, "pub fn f(a: u32) { if a > 3 { std::process::abort() } }"),
    example("repeat", "alloc::", METHOD, "pub fn f(a: &str, n: usize) -> String { a.repeat(n) }"),
    example("sort_unstable", "core::", METHOD, "pub fn f(a: &mut [u32]) { a.sort_unstable() }"),
    // Not called in its own crate, and compiled there only because dead code is kept.
    example("inline", "panic_bounds_check", Some("clippy::indexing_slicing"), "#[inline]\npub fn f(a: &[u8], i: usize) -> u8 { a[i] }"),
    // The mark keeps the compiler from working out the 7 by itself.
    example(
        "parse",
        "core::num::from_ascii_bytes_radix_panic",
        METHOD,
        "pub fn f() -> Option<i16> { core::hint::black_box(\"7\").parse::<i16>().ok() }",
    ),
    // No call that stands in the code: only a table of functions leads to it.
    example(
        "behind_a_table",
        "panic_bounds_check",
        Some("clippy::indexing_slicing"),
        "pub trait At { fn at(&self, i: usize) -> u8; }
        impl At for [u8; 9] { fn at(&self, i: usize) -> u8 { self[i] } }
        pub fn f(a: &[u8; 9]) -> &dyn At { a }",
    )
    .and(DYN),
    // The library's own counting, which takes over the checks of the crate that uses it.
    example(
        "enumerate",
        "panic_const_add_overflow",
        METHOD,
        "pub fn f(a: &mut [u8], b: &[u8]) { for (i, (a, b)) in a.iter_mut().zip(b).enumerate() { if i & 1 == 0 { *a ^= *b } } }",
    ),
    example("count", "panic_const_add_overflow", METHOD, "pub fn f(a: &str) -> usize { a.split(',').count() }"),
    // No lint can name this one.
    example(
        "count_from",
        "panic_const_add_overflow",
        None,
        "pub fn f(a: &[u8], each: fn(u8, u32)) { for (x, n) in a.iter().zip(0_u32..) { each(*x, n) } }",
    ),
    example(
        "recursion_direct",
        ITSELF,
        None,
        "fn f(a: &[u8]) -> u32 { match a { [x, rest @ ..] => f(rest) ^ u32::from(*x), [] => 0 } }
        pub fn g(a: &[u8]) -> u32 { f(a) }",
    ),
    example(
        "recursion_mutual",
        ITSELF,
        None,
        "pub fn even(a: &[u8]) -> bool { match a { [_, rest @ ..] => odd(rest), [] => true } }
        pub fn odd(a: &[u8]) -> bool { match a { [_, rest @ ..] => even(rest), [] => false } }",
    ),
    example(
        "recursion_generic",
        ITSELF,
        None,
        "pub fn f<F: FnMut(u8)>(a: &[u8], each: &mut F) { if let [x, rest @ ..] = a { each(*x); f(rest, each) } }",
    )
    .with("pub fn g(a: &[u8]) -> u8 { let mut n = 0; example::f(a, &mut |x| n ^= x); n }"),
    example(
        "recursion_trait_object",
        ITSELF,
        None,
        "pub trait Node { fn depth(&self, a: &[u8]) -> u32; }
        pub struct A;
        impl Node for A { fn depth(&self, a: &[u8]) -> u32 { match a { [_, rest @ ..] => via(self, rest) ^ 1, [] => 0 } } }
        pub fn via(node: &dyn Node, a: &[u8]) -> u32 { node.depth(a) }",
    )
    .and(DYN),
    // The function is named where it is handed over, not where it is called.
    example(
        "recursion_pointer",
        ITSELF,
        None,
        "pub fn go(a: &[u8], to: fn(&[u8]) -> u32) -> u32 { to(a) ^ 1 }
        pub fn f(a: &[u8]) -> u32 { match a { [_, rest @ ..] => go(rest, f), [] => 0 } }",
    ),
    // The table of functions is named where the value is made, not where it is used.
    example(
        "recursion_stored_object",
        ITSELF,
        None,
        "pub trait Node { fn depth(&self) -> u32; }
        pub struct Leaf;
        impl Node for Leaf { fn depth(&self) -> u32 { 0 } }
        pub struct Knot<'a>(pub &'a dyn Node);
        impl Node for Knot<'_> { fn depth(&self) -> u32 { self.0.depth() ^ 1 } }
        pub fn make<'a>(knot: &'a Knot<'a>) -> &'a dyn Node { knot }",
    )
    .and(DYN),
    // The table of a type of the library, around one of the crate.
    example(
        "recursion_stored_iterator",
        ITSELF,
        None,
        "pub struct Walk<'a>(pub &'a mut dyn Iterator<Item = u32>);
        impl Iterator for Walk<'_> {
            type Item = u32;
            // Ends: with the one inside.
            fn next(&mut self) -> Option<u32> { self.0.next() }
            fn count(self) -> usize { 0 }
        }
        pub fn make<'a>(walk: &'a mut core::iter::Map<Walk<'a>, fn(u32) -> u32>) -> &'a mut dyn Iterator<Item = u32> { walk }",
    )
    .and(DYN),
    // The library calls what stands behind the pointer, not the crate.
    example(
        "recursion_shown",
        ITSELF,
        None,
        "use core::fmt;
        pub struct Chain<'a>(pub Option<&'a dyn fmt::Debug>);
        impl fmt::Debug for Chain<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                match self.0 { Some(inner) => f.debug_tuple(\"Chain\").field(inner).finish(), None => f.write_str(\"end\") }
            }
        }
        pub fn make<'a>(chain: &'a Chain<'a>) -> &'a dyn fmt::Debug { chain }",
    )
    .and(DYN),
    example(
        "recursion_shown_derived",
        ITSELF,
        None,
        "#[derive(Debug)] pub struct Link<'a>(pub Option<&'a dyn core::fmt::Debug>);
        pub fn make<'a>(link: &'a Link<'a>) -> &'a dyn core::fmt::Debug { link }",
    )
    .and(DYN),
    example(
        "recursion_written",
        ITSELF,
        None,
        "use core::fmt::{self, Write};
        pub struct Out(pub u32);
        impl fmt::Write for Out {
            fn write_str(&mut self, text: &str) -> fmt::Result { if text.len() > 3 { write!(self, \"{}\", Name(text)) } else { Ok(()) } }
        }
        pub struct Name<'a>(pub &'a str);
        impl fmt::Display for Name<'_> { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(self.0) } }",
    ),
    example(
        "recursion_closure",
        ITSELF,
        None,
        "pub fn go(a: &[u8], to: fn(&[u8]) -> u32) -> u32 { to(a) ^ 1 }
        pub fn f(a: &[u8]) -> u32 { go(a, |a| match a { [_, rest @ ..] => f(rest), [] => 0 }) }",
    ),
    // Only the user makes the table: no compiled code shows it, so the word is refused.
    written(
        "recursion_table_of_the_user",
        DYN,
        "pub trait Node { fn depth(&self) -> u32; }
        pub struct Knot<'a>(pub &'a dyn Node);
        impl Node for Knot<'_> { fn depth(&self) -> u32 { self.0.depth() ^ 1 } }",
    ),
    // What the compiler makes to drop a value goes down as deep as the value is.
    example(
        "recursion_drop",
        ITSELF,
        METHOD,
        "pub struct Tree { pub below: Vec<Tree>, pub number: u32 }
        pub fn add(tree: &mut Tree, below: Tree) { tree.below.push(below) }",
    )
    .and(HOLDS),
    example("recursion_drop_by_the_user", ITSELF, None, "pub struct Tree { pub below: Vec<Tree>, pub number: u32 }").and(HOLDS),
    written("recursion_drop_borrowed", HOLDS, "pub struct Tree<'a> { pub below: Vec<Tree<'a>>, pub name: &'a str }"),
    written(
        "recursion_hash",
        HOLDS,
        "#[derive(Hash)] pub struct List<'a> { pub next: Next<'a> } #[derive(Hash)] pub enum Next<'a> { End, More(&'a List<'a>) }",
    ),
    // Methods that a type gets from a trait without writing them.
    example("default_of_ord", "Ord>::clamp", None, "#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)] pub struct Level(pub u8);")
        .and("`Ord` is refused"),
    example(
        "default_of_iterator",
        "Iterator>::count",
        None,
        "pub struct Walk<'a>(pub &'a [u8]);
        impl Iterator for Walk<'_> {
            type Item = u8;
            // Ends: with the list, which gets shorter.
            fn next(&mut self) -> Option<u8> { let (one, rest) = self.0.split_first()?; self.0 = rest; Some(*one) }
        }",
    )
    .and("without a `count` of its own"),
    example(
        "default_taken",
        "panic_const_shl_overflow",
        None,
        "pub trait Shape { fn sides(&self) -> u32; fn spread(&self, by: u32) -> u32 { self.sides() << by } }
        pub struct Square;
        impl Shape for Square { fn sides(&self) -> u32 { 4 } }",
    ),
    example(
        "default_in_itself",
        ITSELF,
        None,
        "pub trait Shape {
            fn sides(&self) -> u32;
            fn deep(&self, a: &[u8]) -> u32 { match a { [_, rest @ ..] => self.deep(rest) ^ self.sides(), [] => 0 } }
        }
        pub struct Square;
        impl Shape for Square { fn sides(&self) -> u32 { 4 } }",
    ),
    // Code that is compiled only by the user, and that nothing calls here.
    example(
        "default_left_out",
        MISSING,
        None,
        "pub trait Shape { fn sides(&self) -> u32; fn spread(&self, by: u32) -> u32 { self.sides() << by } }
        pub fn g(a: u32) -> u32 { a ^ 1 }",
    ),
    example(
        "generic_in_a_trait",
        MISSING,
        None,
        "pub struct Key { pub number: u32, pub by: u32 }
        impl core::hash::Hash for Key { fn hash<H: core::hash::Hasher>(&self, state: &mut H) { state.write_u32(self.number << self.by) } }
        #[derive(Hash)] pub struct Other(pub u32);
        pub fn g(a: u32) -> u32 { a ^ 1 }",
    ),
    example(
        "generic_private",
        MISSING,
        None,
        "fn f<T: Into<u32>>(a: u32, by: T) -> u32 { a << by.into() }
        pub fn g(a: u32) -> u32 { a ^ 1 }",
    ),
    // The word stands in the calls, but for something else.
    example("generic_by_name_only", MISSING, None, "pub fn text<T: Into<u32>>(a: u32, by: T) -> u32 { a << by.into() }")
        .with("pub fn text(a: u32) -> u32 { a ^ 1 }"),
    example("closure_given_out", "panic_const_shl_overflow", None, "pub fn f() -> impl Fn(u32, u32) -> u32 { |a, by| a << by }"),
    example("async_function", "panic_bounds_check", Some("clippy::indexing_slicing"), "pub async fn f(a: &[u8], i: usize) -> u8 { a[i] }"),
    example("made_by_a_macro", MISSING, None, "macro_rules! make { ($name:ident) => { pub fn $name<T: Into<u32>>(a: T) -> u32 { 1 << a.into() } } } make!(f);"),
    written("macro_for_the_user", "`macro_export`", "#[macro_export] macro_rules! first { ($list:expr) => { $list[0] }; }"),
    // Right for the number with which it is called here, but not for others.
    written("number_chosen_freely", "choose N freely", "pub fn high<const N: usize>(_of: &[u8; N]) -> u8 { 1 << u32::try_from(N).unwrap_or(0) }"),
    written(
        "number_in_a_trait",
        "has a constant that the user may choose",
        "pub trait Wide { const BY: u32; fn up(&self, a: u32) -> u32 { a << Self::BY } }",
    ),
    example(
        "number_not_called",
        "has to call it for these too: 9",
        None,
        "mod sealed { pub trait Sealed {} }
        pub trait Room: sealed::Sealed {}
        impl sealed::Sealed for [u8; 7] {} impl Room for [u8; 7] {} impl sealed::Sealed for [u8; 9] {} impl Room for [u8; 9] {}
        pub struct Bytes<const N: usize>(pub [u8; N]) where [u8; N]: Room;
        impl<const N: usize> Bytes<N> where [u8; N]: Room {
            pub fn high(&self) -> u8 { 1 << u32::try_from(N).unwrap_or(0) }
            pub fn first(&self) -> Option<&u8> { self.0.first() }
        }",
    )
    .with(
        "use example::Bytes;
        pub fn a(b: &Bytes<7>) -> u8 { b.high() }
        pub fn b(b: &Bytes<7>) -> bool { b.first().is_some() }
        pub fn c(b: &Bytes<9>) -> bool { b.first().is_some() }",
    ),
    // Other numbers of bits, other builds.
    example("wide", "panic_const_shl_overflow", None, "pub fn f(a: usize, by: u8) -> usize { a << (by & 63) }").on(Config { machine: Machine::Pc32, guarded: false }),
    example(
        "only_guarded",
        "core::num::",
        None,
        "pub fn f(a: u32) -> u32 { if cfg!(debug_assertions) { a.ilog2() } else { a.checked_ilog2().unwrap_or(0) } }",
    )
    .on(Config { machine: Machine::Pc64, guarded: true })
    .and("`cfg`"),
    written("only_there", "`cfg`", "#[cfg(target_pointer_width = \"32\")] pub fn f(a: &[u8], i: usize) -> u8 { a[i] }"),
    written("only_without_alloc", "`cfg`", "#[cfg(not(feature = \"alloc\"))]\npub fn f(a: &[u8], i: usize) -> u8 { a[i] }"),
    written("other_feature", "`cfg`", "#[cfg(feature = \"other\")]\npub fn f(a: &[u8], i: usize) -> u8 { a[i] }"),
    written("gone_without_alloc", "`cfg`", "pub fn f(a: &[u8], i: usize) -> u8 {\n#[cfg(feature = \"alloc\")]\nif i >= a.len() { return 0; }\na[i] }"),
    written("not_in_tests", "`cfg`", "#[cfg(not(test))] pub fn f(a: &[u8], i: usize) -> u8 { a[i] }"),
    example("stack", "bytes of the stack", Some("clippy::large_stack_arrays"), "pub fn f(a: &[u8], i: usize) -> Option<u8> { let mut b = [0_u8; 16 << 20]; for (b, a) in b.iter_mut().zip(a) { *b = *a; } b.get(i).copied() }"),
    example(
        "stack_in_a_chain",
        "bytes of the stack",
        None,
        "pub fn f(a: &[u8; 9000]) -> u32 { let mut a = *a; a[3] = 7; g(&a) ^ u32::from(a[1]) }
        pub fn g(a: &[u8; 9000]) -> u32 { let mut a = *a; a[5] = 7; h(&a) ^ u32::from(a[2]) }
        pub fn h(a: &[u8; 9000]) -> u32 { let mut a = *a; a[7] = 7; a.iter().fold(0, |sum, a| sum ^ u32::from(*a)) }",
    ),
    // An instruction that ends the program, without a call: a count of owners that is too high.
    example(
        "large_value",
        "moves a value of 4194304 bytes",
        None,
        "pub struct Room { pub bytes: [[u8; 1024]; 4096] }
        pub const EMPTY: Room = Room { bytes: [[0; 1024]; 4096] };
        pub fn f() -> Room { EMPTY }",
    ),
    example("abort_instruction", "instruction that ends the program", METHOD, "pub fn f(a: &std::sync::Arc<u32>) -> std::sync::Arc<u32> { a.clone() }"),
    // Loops that do not end, and lists.
    written("endless_while", "`while` without", "pub fn f(mut a: u32) -> u32 { while a & 1 == 1 { a |= 3; } a }"),
    written("endless_loop", "`loop` without", "// Ends: never, but this comment stands above the function's head.\n\npub fn f() -> ! {\n loop {} }"),
    written("endless_iterator", "`fn next` without", "pub struct One;\nimpl Iterator for One { type Item = u8; fn next(&mut self) -> Option<u8> { Some(1) } }"),
    written("endless_numbers", "`)` without", "pub fn f(a: u64) -> u64 { let mut sum = a; for n in (0_u64..).filter(|n| n & 1 == 2) { sum ^= n; } sum }"),
    written("endless_list", "`repeat(` without", "pub fn f(a: u8) -> bool { core::iter::repeat(a).all(|a| a == 0) }"),
    written("counted_repeats", "`repeat_n(` without", "pub fn f(a: u8, n: usize) -> bool { core::iter::repeat_n(a, n).all(|a| a == 0) }"),
    written("counted_freely", "`a..b` without", "pub fn f(ticks: u64) -> u64 { let mut sum = 0; for tick in 0..ticks { sum ^= tick; } sum }"),
    // What goes wrong only in the user's code.
    written(
        "error_of_its_own",
        "`Error` is refused",
        "pub struct Name(pub u8);
        impl core::fmt::Display for Name {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result { if self.0 > 7 { Err(core::fmt::Error) } else { f.write_str(\"name\") } }
        }",
    ),
    written(
        "wrong_size",
        "`size_hint` is refused",
        "pub struct Few(pub u8);
        impl Iterator for Few {
            type Item = u8;
            // Ends: at 0.
            fn next(&mut self) -> Option<u8> { self.0 = self.0.checked_sub(1)?; Some(self.0) }
            fn size_hint(&self) -> (usize, Option<usize>) { (usize::MAX, None) }
        }",
    ),
    written(
        "no_order",
        "`Ord` is refused",
        "use core::cmp::Ordering;
        #[derive(Clone, Copy, PartialEq, Eq)] pub struct Key(pub u8, pub u8);
        impl Ord for Key {
            fn cmp(&self, other: &Self) -> Ordering { if self.0 > other.0 { Ordering::Greater } else { Ordering::Less } }
            fn clamp(self, _: Self, _: Self) -> Self { self }
        }
        impl PartialOrd for Key { fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) } }",
    ),
    // The way to the end of the program stands in the library, each of another kind.
    example("sum", "panic_const_add_overflow", METHOD, "pub fn f(a: &[u32]) -> u32 { a.iter().sum() }"),
    example("clamp_of_floats", "core::panicking::panic_fmt", None, "pub fn f(a: f32, low: f32, high: f32) -> f32 { a.clamp(low, high) }"),
    example(
        "borrowed_twice",
        "core::cell::panic_already_borrowed",
        Some("clippy::disallowed_types"),
        "pub fn f(a: &core::cell::RefCell<u32>, each: fn(u32)) { let one = a.borrow_mut(); each(*one); }",
    ),
    example("chunks_of_nothing", "core::panicking::panic_fmt", METHOD, "pub fn f(a: &[u8], width: usize) -> usize { a.chunks(width).len() }"),
    example("radix", "core::panicking::panic_fmt", None, "pub fn f(a: char, radix: u32) -> Option<u32> { a.to_digit(radix) }"),
    // Memory that the optimised build does not take, because nothing uses it: the user's build may.
    example("list_from_array", TAKES, None, "pub fn f(a: u8) -> u8 { let v = Vec::from([a, 1, 2, 3]); v.iter().fold(0, |sum, a| sum ^ a) }"),
    example("text_from", TAKES, None, "pub fn f(a: usize) -> Option<u8> { let t = String::from(\"abc\"); t.as_bytes().get(a).copied() }"),
    example("box_from", TAKES, None, "pub fn f(a: u32) -> u32 { let b = Box::from(a); *b ^ 1 }"),
    example("box_into", TAKES, None, "pub fn f(a: u8) -> u8 { let b: Box<[u8]> = [a; 4].into(); b.iter().fold(0, |sum, a| sum ^ a) }"),
    example("from_iter", TAKES, METHOD, "pub fn f(a: &[u8]) -> u8 { let v = Vec::from_iter(a.iter().copied()); v.iter().fold(0, |sum, a| sum ^ a) }"),
    // Too little memory that no one hears of: the list only ends early.
    example(
        "memory_in_silence",
        "takes memory, but",
        UNHEARD,
        "pub fn f(a: usize) -> Vec<u8> { let mut all = Vec::new(); let _ = all.try_reserve(a); all }",
    ),
    // Default methods of the library on a type for which `check/reach` calls none.
    written("default_of_generic_ord", "`Ord` is refused", "#[derive(PartialEq, Eq, PartialOrd, Ord)] pub struct Order<T>(pub T);"),
    written("derived_partly", "`PartialOrd` is refused", "#[derive(Debug, PartialEq, core::cmp::PartialOrd)] pub struct Order<T>(pub T);"),
    written(
        "default_of_generic_iterator",
        "without a `count` of its own",
        "pub struct Again<T>(pub T);
        impl<T: Copy> Iterator for Again<T> {
            type Item = T;
            // Ends: never; the user takes as many as he wants.
            fn next(&mut self) -> Option<T> { Some(self.0) }
        }",
    ),
    written("default_of_exact_size", "`ExactSizeIterator` is refused", "pub struct Few<I>(pub I); impl<I: Iterator> ExactSizeIterator for Few<I> {}"),
    // A pointer to a function that is not written as one.
    written("hidden_dyn", "`Arguments` is refused", "pub struct Say<'a>(pub core::fmt::Arguments<'a>);"),
    // The error of a writer under other names.
    written("error_in_braces", "`Error` is refused", "use core::fmt::{self, Error as Oops}; pub fn f() -> fmt::Result { Err(Oops) }"),
    written("error_in_deep_braces", "`Error` is refused", "use core::{cmp, fmt::{Error, Formatter}}; pub fn f() -> Result<(), Error> { Err(Error) }"),
    written("error_of_all", "`*` is refused", "use core::fmt::*; pub fn f() -> Result { Err(Error) }"),
    written("error_of_a_renamed_module", "`as` is refused", "use core::fmt as f; pub fn f() -> f::Result { Err(f::Error) }"),
    written(
        "error_by_default",
        "`default` is refused",
        "pub struct Name(pub u8);
        impl core::fmt::Display for Name { fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result { Err(Default::default()) } }",
    ),
    // Loops in another dress.
    written("endless_list_imported", "`repeat(` without", "use core::iter::{once, repeat};\npub fn f(a: u8) -> bool { repeat(a).chain(once(a)).all(|a| a == 0) }"),
    written("endless_steps_imported", "`successors(` without", "use core::iter::{once, successors};\npub fn f(a: u8) -> bool { successors(Some(a), |a| Some(a ^ 1)).chain(once(a)).all(|a| a == a) }"),
    written("endless_list_renamed", "`repeat` without", "use core::iter::repeat as again;\npub fn f(a: u8) -> bool { again(a).all(|a| a == 0) }"),
    written("counted_by_name", "`a..b` without", "pub fn f(ticks: u64) -> u64 { let mut sum = 0; let all = 0..ticks; for t in all { sum ^= t; } sum }"),
    written("counted_by_name_and_method", "`a..b` without", "pub fn f(ticks: u64) -> u64 { let all: core::ops::Range<u64> = 0..ticks; all.fold(0, |sum, t| sum ^ t) }"),
    written("counted_to_the_last", "`a..b` without", "pub fn f() -> u64 { let mut sum = 0; for t in 0..u64::MAX { sum ^= t; } sum }"),
    // A second method of that name, on a type inside a method, is no stand-in for this one.
    example(
        "generic_behind_a_local_copy",
        MISSING,
        METHOD,
        "pub struct Outer(pub u8);
        impl Outer {
            pub fn f(&self) -> u8 {
                pub struct Local(pub u8);
                impl Clone for Local { fn clone(&self) -> Self { *self } }
                impl Copy for Local {}
                Local(self.0).clone().0
            }
        }
        pub struct Key<T>(pub T, pub u32);
        impl<T: Copy + Into<u32>> Clone for Key<T> { fn clone(&self) -> Self { Key(self.0, 1 << self.0.into()) } }",
    ),
    // Nor is one on a type with parameters, or on a reference.
    example(
        "generic_behind_a_copy",
        MISSING,
        None,
        "pub struct Place<T>(pub T);
        impl<T: Copy> Clone for Place<T> { fn clone(&self) -> Self { *self } }
        impl<T: Copy> Copy for Place<T> {}
        pub struct Key<T>(pub T, pub u32);
        impl<T: Copy + Into<u32>> Clone for Key<T> { fn clone(&self) -> Self { Key(self.0, 1 << self.0.into()) } }",
    )
    .with("pub fn a(p: &example::Place<u8>) -> example::Place<u8> { p.clone() }"),
    example(
        "generic_behind_a_reference",
        MISSING,
        Some("clippy::indexing_slicing"),
        "pub trait Get { type Out; fn get(&self) -> Self::Out; }
        pub struct Foo(pub u8);
        impl<'a> Get for &'a Foo { type Out = &'a Foo; fn get(&self) -> &'a Foo { *self } }
        pub struct Key<'a, T>(pub &'a [T]);
        impl<T: Copy> Get for Key<'_, T> { type Out = T; fn get(&self) -> T { self.0[0] } }",
    ),
    // Memory that is lost in silence, where the function is hard to find in the source.
    example(
        "silence_of_a_generic_type",
        "Rows::f takes memory, but",
        UNHEARD,
        "pub struct Rows<T>(pub T);
        impl<T: Copy> Rows<T> { pub fn f(&self, a: usize) -> Vec<u8> { let mut all = Vec::new(); let _ = all.try_reserve(a); all } }",
    )
    .with("pub fn a(rows: &example::Rows<u8>) -> Vec<u8> { rows.f(3) }"),
    example(
        "silence_in_a_module",
        "inner::f takes memory, but",
        UNHEARD,
        "pub mod inner {
            extern crate alloc;
            pub fn f(a: usize) -> alloc::vec::Vec<u8> { let mut all = alloc::vec::Vec::new(); let _ = all.try_reserve(a); all }
        }",
    ),
    example(
        "silence_by_a_macro",
        "::f takes memory, but",
        UNHEARD,
        "macro_rules! make { ($name:ident) => { pub fn $name(a: usize) -> Vec<u8> { let mut all = Vec::new(); let _ = all.try_reserve(a); all } } }
        make!(f);",
    ),
    example(
        "silence_by_a_macro_for_a_type",
        "List::f takes memory, but",
        UNHEARD,
        "macro_rules! make {
            ($t:ident) => { impl $t { pub fn f(&self, a: usize) -> Vec<u8> { let mut all = Vec::new(); let _ = all.try_reserve(a); all } } }
        }
        pub struct List;
        make!(List);",
    ),
    example(
        "silence_beside_a_namesake",
        "List::copy takes memory, but",
        UNHEARD,
        "pub struct OutOfMemory;
        pub mod a {
            extern crate alloc;
            use alloc::vec::Vec;
            pub struct List;
            impl List {
                pub fn copy(&self, a: usize) -> Result<Vec<u8>, super::OutOfMemory> {
                    let mut all = Vec::new();
                    all.try_reserve(a).map_err(|_| super::OutOfMemory)?;
                    Ok(all)
                }
            }
        }
        pub mod b {
            extern crate alloc;
            use alloc::vec::Vec;
            pub struct List;
            impl List { pub fn copy(&self, a: usize) -> Vec<u8> { let mut all = Vec::new(); let _ = all.try_reserve(a); all } }
        }",
    ),
    example("silence_for_one_type", "::all takes memory, but", None, GROW).with(
        "pub fn a(of: &example::One) -> usize { example::all(of) }
        pub fn b(of: &example::None) -> usize { example::all(of) }",
    ),
    // Loops in a third dress.
    written("counted_in_brackets", "`a..b` without", "pub fn f(ticks: u64) -> u64 { let mut sum = 0; for t in (0..ticks) { sum ^= t; } sum }"),
    written("counted_by_name_in_brackets", "`a..b` without", "pub fn f(ticks: u64) -> u64 { let mut sum = 0; let all = (0..ticks); for t in all { sum ^= t; } sum }"),
    written("counted_from_a_call", "`a..b` without", "pub fn f(a: &[u8], ticks: usize) -> usize { let mut sum = 0; for t in a.len()..ticks { sum ^= t; } sum }"),
    written(
        "counted_by_a_field",
        "`a..b` without",
        "struct Walk { all: core::ops::Range<u64> }
        pub fn f(ticks: u64) -> u64 { let walk = Walk { all: 0..ticks }; let mut sum = 0; for t in walk.all { sum ^= t; } sum }",
    ),
    written("counted_by_more_than_the_length", "`a..b` without", "pub fn f(a: &[u8], ticks: usize) -> usize { let mut sum = 0; for t in 0..a.len().saturating_mul(ticks) { sum ^= t; } sum }"),
    written("counted_by_a_stated_length", "`a..b` without", "pub fn f(len: usize) -> usize { let mut sum = 0; for t in 0..len { sum ^= t; } sum }"),
    written("endless_by_its_path", "`cycle(` without", "pub fn f(a: &[u8]) -> bool { Iterator::cycle(a.iter()).all(|a| *a == 0) }"),
    written("counted_by_a_made_range", "`RangeInclusive` without", "pub fn f(ticks: u64) -> u64 { let mut sum = 0; for t in core::ops::RangeInclusive::new(0, ticks) { sum ^= t; } sum }"),
    written("counted_by_a_written_range", "`Range` without", "pub fn f(ticks: u64) -> u64 { let mut sum = 0; for t in (core::ops::Range { start: 0, end: ticks }) { sum ^= t; } sum }"),
    written("counted_by_a_parameter", "`Range` without", "pub fn f(all: core::ops::Range<u64>) -> u64 { let mut sum = 0; for t in all { sum ^= t; } sum }"),
    // The error of a writer that a type parameter stands for.
    written(
        "error_by_a_parameter",
        "`default` is refused",
        "pub struct Name(pub u8);
        fn no<T: Default>() -> Result<(), T> { Err(T::default()) }
        impl core::fmt::Display for Name { fn fmt(&self, _: &mut core::fmt::Formatter<'_>) -> core::fmt::Result { no() } }",
    ),
    // The same on 64-bit ARM, whose instructions are read in another way.
    example("arm_index", "panic_bounds_check", Some("clippy::indexing_slicing"), "pub fn f(a: &[u8], i: usize) -> u8 { a[i] }").on(ARM),
    example("arm_abort", "instruction that ends the program", METHOD, "pub fn f(a: &std::sync::Arc<u32>) -> std::sync::Arc<u32> { a.clone() }").on(ARM),
    example("arm_box", TAKES, None, "pub fn f(a: u32) -> u32 { let b = Box::from(a); *b ^ 1 }").on(ARM),
    example(
        "arm_recursion",
        ITSELF,
        None,
        "pub fn even(a: &[u8]) -> bool { match a { [_, rest @ ..] => odd(rest), [] => true } }
        pub fn odd(a: &[u8]) -> bool { match a { [_, rest @ ..] => even(rest), [] => false } }",
    )
    .on(ARM),
    example(
        "arm_recursion_pointer",
        ITSELF,
        None,
        "pub fn go(a: &[u8], to: fn(&[u8]) -> u32) -> u32 { to(a) ^ 1 }
        pub fn f(a: &[u8]) -> u32 { match a { [_, rest @ ..] => go(rest, f), [] => 0 } }",
    )
    .on(ARM),
    // The end of the stack goes down in a loop, page by page; and in one step.
    example(
        "arm_stack",
        "takes 90",
        None,
        "pub fn f(a: &[u8; 90_000]) -> u32 { let mut a = *a; a[3] = 7; a.iter().fold(0, |sum, a| sum ^ u32::from(*a)) }",
    )
    .on(ARM),
    example(
        "arm_stack_in_a_chain",
        "takes 18",
        None,
        "pub fn f(a: &[u8; 9000]) -> u32 { let mut a = *a; a[3] = 7; g(&a) ^ u32::from(a[1]) }
        pub fn g(a: &[u8; 9000]) -> u32 { let mut a = *a; a[7] = 7; a.iter().fold(0, |sum, a| sum ^ u32::from(*a)) }",
    )
    .on(ARM),
    example(
        "arm_stack_at_a_round_address",
        "takes 36",
        None,
        "#[repr(align(64))] pub struct Row(pub [u8; 18_048]);
        pub fn f(a: &[u8; 18_048]) -> u32 { let mut a = Row(*a); a.0[3] = 7; a.0.iter().fold(0, |sum, a| sum ^ u32::from(*a)) }",
    )
    .on(ARM),
    example(
        "arm_large_value",
        "moves a value of 4194304 bytes",
        None,
        "pub struct Room { pub bytes: [[u8; 1024]; 4096] }
        pub const EMPTY: Room = Room { bytes: [[0; 1024]; 4096] };
        pub fn f() -> Room { EMPTY }",
    )
    .on(ARM),
    // What the text may not hold, and lints that are lifted.
    example("unsafe_read", "", Some("unsafe_code"), "pub fn f(a: &[u8], i: usize) -> u8 { unsafe { *a.get_unchecked(i) } }").and("`unsafe`"),
    written("safe_extern", "`extern`", "unsafe extern \"C\" { safe fn memset(to: *mut u8, with: i32, count: usize) -> *mut u8; }"),
    written("other_file", "`path`", "#[path = \"../../more.rs\"] pub mod more;"),
    written("brought_in", "`include`", "include!(\"../more.rs\");"),
    written(
        "behind_a_raw_text",
        "`cfg`",
        "pub const MARK: &core::ffi::CStr = cr#\"a\"b\"#; #[cfg(debug_assertions)] pub fn f() {} pub const END: &str = \"\";",
    ),
    // Errors of which no one hears.
    lint_only("result_unused", Some("unused_must_use"), "pub fn f(a: &[u8]) { core::str::from_utf8(a); }"),
    lint_only("result_let_go", UNHEARD, "pub fn f(a: &[u8]) { let _ = core::str::from_utf8(a); }"),
    lint_only("result_made_an_option", Some("clippy::unused_result_ok"), "pub fn f(a: &[u8]) { core::str::from_utf8(a).ok(); }"),
    lint_only("lifted_here", METHOD, "#[allow(clippy::disallowed_methods)] pub fn f(a: &mut Vec<u32>) { a.push(1) }"),
    lint_only("lifted_as", Some("clippy::as_conversions"), "#[allow(clippy::as_conversions)] pub fn f(a: u8) -> u32 { a as u32 }"),
];

/// For one type it takes memory, for the other none, and it never says that there is none.
const GROW: &str = "pub struct OutOfMemory;
    pub trait Grow { fn grow(&self) -> Result<usize, OutOfMemory>; }
    pub struct One;
    impl Grow for One {
        fn grow(&self) -> Result<usize, OutOfMemory> { let mut all = Vec::<u8>::new(); all.try_reserve(9).map_err(|_| OutOfMemory)?; Ok(all.capacity()) }
    }
    pub struct None;
    impl Grow for None { fn grow(&self) -> Result<usize, OutOfMemory> { Ok(0) } }
    pub fn all<T: Grow>(of: &T) -> usize { of.grow().unwrap_or_default() }";

/// Attributes that try to lift a lint that is forbidden from outside. Each stands in a crate of its
/// own: the compiler goes no further behind such an error.
const LIFTING: [(&str, &str); 3] = [
    (
        "lifted",
        "#[allow(clippy::indexing_slicing)] pub fn f(a: &[u8]) -> u8 { a[0] }",
    ),
    (
        "lifted_group",
        "#[allow(clippy::restriction)] pub fn f(a: &[u8]) -> u8 { a[0] }",
    ),
    (
        "lifted_by_a_macro",
        "macro_rules! quiet { ($lint:meta; $one:item) => { #[$lint] $one }; } quiet! { allow(clippy::indexing_slicing); pub fn f(a: &[u8]) -> u8 { a[0] } }",
    ),
];

pub fn check() -> Result<Outcome, String> {
    let folder = Folder::new("self")?;
    let (mut faults, compiled) = std::thread::scope(|scope| {
        let linted = scope.spawn(|| linted(&folder));
        let allowed = scope.spawn(|| allowed(&folder));
        let running: Vec<_> = EXAMPLES
            .iter()
            .map(|example| scope.spawn(|| compiled(&folder, example)))
            .collect();
        let compiled: Vec<_> = running
            .into_iter()
            .map(|one| {
                one.join()
                    .unwrap_or_else(|_| Err("the check panicked".to_owned()))
            })
            .collect();
        let joined = |one: std::thread::ScopedJoinHandle<'_, Result<Vec<String>, String>>| {
            one.join()
                .unwrap_or_else(|_| Err("the check panicked".to_owned()))
                .unwrap_or_else(|reason| vec![reason])
        };
        let mut faults = joined(linted);
        faults.extend(joined(allowed));
        (faults, compiled)
    });
    faults.extend(compiled.into_iter().filter_map(Result::err));
    faults.extend(
        EXAMPLES
            .iter()
            .filter_map(|example| read_as_text(example).err()),
    );
    faults.extend(own_rules(&folder)?);

    let count = |has: fn(&Example) -> bool| EXAMPLES.iter().filter(|example| has(example)).count();
    let summary = format!(
        "{} examples and {} attributes; {} have to be refused in the compiled code, {} by clippy, {} in the source text; the allowed forms pass",
        EXAMPLES.len(),
        LIFTING.len(),
        count(|example| example.found.is_some()),
        count(|example| example.lint.is_some()) + LIFTING.len(),
        count(|example| example.text.is_some())
    );
    Ok(Outcome {
        summary,
        faults,
        notes: Vec::new(),
    })
}

/// The compiled code of an example must be refused for its own reason.
fn compiled(folder: &Folder, example: &Example) -> Result<(), String> {
    let Some(found) = example.found else {
        return Ok(());
    };
    let at = |file: &str| format!("{}/{file}", example.name);
    let own = folder.write(&at("lib.rs"), example.source)?;
    let calls = example
        .calls
        .map(|calls| folder.write(&at("calls.rs"), calls))
        .transpose()?;
    let faults = crash::faults(
        &folder.path().join(example.name),
        "example",
        &own,
        calls.as_deref(),
        example.config,
        true,
    )
    .map_err(|reason| format!("{}: {reason}", example.name))?;
    match (found, faults.iter().any(|fault| fault.contains(found))) {
        // No fault to be seen there; the others have to refuse it.
        ("", _) | (_, true) => Ok(()),
        _ => Err(format!(
            "{}: the check of the compiled code does not report {found}, but: {faults:?}",
            example.name
        )),
    }
}

/// The text of an example must be refused for its own reason, or pass.
fn read_as_text(example: &Example) -> Result<(), String> {
    let mut faults: Vec<String> = source::refused_forms(example.source)
        .into_iter()
        .map(|(_, why)| why)
        .collect();
    faults.extend(
        source::loops_without_end(example.source)
            .1
            .into_iter()
            .map(|(_, why)| why),
    );
    faults.extend(source::types_in_themselves(&[source::plain(
        example.source,
    )]));
    match example.text {
        Some(text) if !faults.iter().any(|fault| fault.contains(text)) => Err(format!(
            "{}: the check of the source text does not report {text}, but: {faults:?}",
            example.name
        )),
        None if !faults.is_empty() => Err(format!(
            "{}: the check of the source text refuses it: name why in the example: {faults:?}",
            example.name
        )),
        _ => Ok(()),
    }
}

/// The machine code of the library, as `objdump` writes it: whether a call through a pointer is in it.
const JUMPS: &[(&str, Machine, bool, &str)] = &[
    (
        " 0:\tcall   *0x18(%rax)\n",
        Machine::Pc64,
        true,
        "a call through a table of functions is seen",
    ),
    (
        " 0:\tcall   *0x0(%rip)\n\t\t2: R_X86_64_GOTPCREL\tmemcpy-0x4\n",
        Machine::Pc64,
        false,
        "the linker names what this one calls",
    ),
    (
        " 0:\tcall   *0x0(%rip)\n\t\t2: R_X86_64_PC32\t.data.rel.ro.table-0x4\n",
        Machine::Pc64,
        true,
        "a table of functions names none",
    ),
    (
        " 0:\tjmp    *0x18(%rax)\n",
        Machine::Pc64,
        true,
        "a jump into another function is a call",
    ),
    (
        " 0:\tmov    0x18(%rcx),%rax\n 4:\tnotrack jmp *%rax\n",
        Machine::Pc64,
        true,
        "one through a register too",
    ),
    (
        " 0:\tmovslq (%rcx,%rax,4),%rax\n 4:\tadd    %rcx,%rax\n 7:\tjmp    *%rax\n",
        Machine::Pc64,
        false,
        "a table of places in a function is no pointer",
    ),
    (
        " 0:\tmovslq (%rcx,%rax,4),%rax\n 4:\tadd    %rcx,%rax\n 7:\tmov    (%rdi),%rax\n a:\tjmp    *%rax\n",
        Machine::Pc64,
        true,
        "but only as long as the register holds it",
    ),
    (
        " 0:\tmov    0x0(%ebx,%eax,4),%ecx\n\t\t3: R_386_GOTOFF\t.rodata.f\n 7:\tadd    %ebx,%ecx\n 9:\tjmp    *%ecx\n",
        Machine::Pc32,
        false,
        "the same on i686",
    ),
    (
        " 0:\tmov    0x0(%ebx,%eax,4),%ecx\n 7:\tadd    %ebx,%ecx\n 9:\tjmp    *%ecx\n",
        Machine::Pc32,
        true,
        "where the linker has to name the table",
    ),
    (
        " 0:\tldr\tx3, [x8, #24]\n 4:\tbr\tx3\n",
        Machine::Arm64,
        true,
        "a jump into another function on ARM",
    ),
    (
        " 0:\tadr\tx9, 10 <f+0x10>\n 4:\tadd\tx9, x9, x8, lsl #2\n 8:\tbr\tx9\n",
        Machine::Arm64,
        false,
        "a table of places on ARM",
    ),
    (
        " 0:\tldr\tx8, [x8]\n\t\t0: R_AARCH64_LD64_GOT_LO12_NC\tmemcpy\n 4:\tblr\tx8\n",
        Machine::Arm64,
        false,
        "a name from the linker on ARM",
    ),
    (
        " 0:\tldr\tx8, [x8]\n 4:\tblr\tx8\n",
        Machine::Arm64,
        true,
        "a call through a pointer on ARM",
    ),
    (
        " 0:\tmov    (%rdi),%rax\n 3:\tje     c <f+0xc>\n 5:\tmovslq (%rcx,%rdx,4),%rax\n 9:\tadd    %rcx,%rax\n c:\tjmp    *%rax\n",
        Machine::Pc64,
        true,
        "where two ways meet, a register can hold what either brings",
    ),
    (
        " 0:\tmov    (%rdi),%rax\n 3:\tje     5 <f+0x5>\n 5:\tmovslq (%rcx,%rdx,4),%rax\n 9:\tadd    %rcx,%rax\n c:\tjmp    *%rax\n",
        Machine::Pc64,
        false,
        "but behind that place it is known again",
    ),
    (
        " 0:\tldr\tx9, [x0]\n 4:\tcbz\tx1, 10 <f+0x10>\n 8:\tadr\tx9, 20 <f+0x20>\n c:\tadd\tx9, x9, x8, lsl #2\n 10:\tbr\tx9\n",
        Machine::Arm64,
        true,
        "where two ways meet on ARM",
    ),
    (
        " 0:\tldr\tx8, [x0]\n 4:\ttbz\tw1, #0, c <f+0xc>\n 8:\tldr\tx8, [x9]\n\t\t8: R_AARCH64_LD64_GOT_LO12_NC\tmemcpy\n c:\tblr\tx8\n",
        Machine::Arm64,
        true,
        "a name from the linker on one of two ways",
    ),
    (
        " 0:\tcbz\tx1, 8 <f+0x8>\n 4:\tnop\n 8:\tadr\tx9, 20 <f+0x20>\n c:\tadd\tx9, x9, x8, lsl #2\n 10:\tbr\tx9\n",
        Machine::Arm64,
        false,
        "but behind that place it is known again on ARM",
    ),
];

/// Functions, and how many bytes of the stack each takes.
const FRAMES: &[(&str, Machine, u64, &str)] = &[
    (
        "\tretq\n",
        Machine::Pc64,
        8,
        "a function that does nothing has the place to go on",
    ),
    ("\tretl\n", Machine::Pc32, 4, "the same with 32 bits"),
    (
        "\tmovq\t%rdi, -8(%rsp)\n\tmovq\t%rsi, -24(%rsp)\n\tretq\n",
        Machine::Pc64,
        32,
        "a function that writes below the end of the stack",
    ),
    (
        "\tmovb\t$0, -16(%rsp,%rax)\n\tretq\n",
        Machine::Pc64,
        24,
        "the same at a place that is counted",
    ),
    (
        "\tmovq\t%rdi, 8(%rsp)\n\tretq\n",
        Machine::Pc64,
        8,
        "what is above the end of the stack was taken before",
    ),
    (
        "\tmovq\t$0, -4096(%rsp)\n\tretq\n",
        Machine::Pc64,
        136,
        "no more than 128 bytes may be used below it",
    ),
    (
        "\tpushq\t%rax\n\t.cfi_def_cfa_offset 16\n\tmovq\t%rdi, -40(%rsp)\n\tpopq\t%rax\n\t.cfi_def_cfa_offset 8\n\tretq\n",
        Machine::Pc64,
        56,
        "what was taken and what is below it",
    ),
];

/// An instruction, and what is then known of the third argument, in which 7 was before.
const THIRD: &[(&str, &str, u64)] = &[
    ("movl", "$4194304, %edx", 4_194_304),
    ("movq", "$4194304, %rdx", 4_194_304),
    ("movabsq", "$4294967296, %rdx", 4_294_967_296),
    ("movl", "%ecx, %edx", 0),
    ("movq", "8(%rsp), %rdx", 0),
    ("movb", "$5, %dl", 0),
    ("leaq", "(%rax,%rcx), %rdx", 0),
    ("addq", "$8, %rdx", 0),
    ("xorl", "%edx, %edx", 0),
    ("popq", "%rdx", 0),
    ("xchgq", "%rdx, %rax", 0),
    ("mulq", "%rcx", 0),
    ("cqto", "", 0),
    ("callq", "f@PLT", 0),
    ("imulq", "%rcx, %rax", 7),
    ("cmpq", "$8, %rdx", 7),
    ("testq", "%rdx, %rdx", 7),
    ("movq", "%rdx, 8(%rsp)", 7),
    ("movq", "%rax, (%rdx)", 7),
    ("movl", "$5, %ecx", 7),
];

/// The rules of the tool itself that no example can show.
fn own_rules(folder: &Folder) -> Result<Vec<String>, String> {
    let mut faults = Vec::new();
    let mut must = |is_so: bool, what: &str| {
        if !is_so {
            faults.push(format!("not so: {what}"));
        }
    };
    let refused = crash::refused_entries(
        &["memcpy", "core::option::unwrap_failed"]
            .map(str::to_owned)
            .into(),
    );
    must(
        refused.len() == 1,
        "a list of allowed symbols with core::option in it is refused",
    );
    for (name, is_of_derive) in [
        ("<core::fmt::Formatter>::debug_struct_field1_finish", true),
        ("<core::fmt::Formatter>::debug_struct_fields_finish", true),
        ("<core::fmt::Formatter>::debug_tuple_field3_finish", true),
        ("<core::fmt::Formatter>::debug_c_like_enum_write_str", true),
        ("<core::fmt::Formatter>::debug_struct", false),
        ("<core::fmt::builders::DebugList>::finish", false),
        ("core::panicking::panic_fmt", false),
    ] {
        must(
            crash::is_of_derive(name) == is_of_derive,
            &format!("whether only `derive(Debug)` calls {name}"),
        );
    }
    let of_derive = "<core::fmt::Formatter>::debug_struct_fields_finish";
    for (name, end, is_known) in [
        (of_derive, "core::option::unwrap_failed", true),
        (
            of_derive,
            "core::panicking::assert_failed::<usize, usize>",
            true,
        ),
        (of_derive, "core::panicking::panic_bounds_check", false),
        ("core::fmt::write", "core::option::unwrap_failed", false),
    ] {
        must(
            library::is_of_derive(name, end) == is_known,
            &format!("whether {name} may lead to {end}"),
        );
    }
    must(
        lints::may_lift("src/mem.rs", "clippy::disallowed_methods"),
        "src/mem.rs may take memory",
    );
    must(
        !lints::may_lift("src/mem.rs", "clippy::as_conversions"),
        "src/mem.rs may not use `as`",
    );
    must(
        !lints::may_lift("src/read.rs", "clippy::disallowed_methods"),
        "no other file may take memory",
    );
    must(
        memory::refuses_silence()?,
        "a failed allocation of which no error tells is refused",
    );
    for (instructions, machine, is_pointer, what) in JUMPS {
        must(
            library::calls_pointer(instructions, *machine)? == *is_pointer,
            what,
        );
    }
    for (lines, machine, bytes, what) in FRAMES {
        let found = graph::frame(lines, *machine)?;
        must(
            found == *bytes,
            &format!("{what}: {bytes} bytes of the stack, but {found} were found"),
        );
    }
    for (operation, operands, known) in THIRD {
        let found = graph::third_after(operation, operands, 7);
        must(
            found == *known,
            &format!(
                "`{operation} {operands}`: {known} is known of the third argument, but {found} was found"
            ),
        );
    }
    for (instruction, is_end) in [
        ("ud2", true),
        ("ud1    (%eax),%eax", true),
        ("int3", true),
        ("int    $0x29", true),
        ("hlt", true),
        ("nop", false),
    ] {
        must(
            library::stops(instruction)? == is_end,
            &format!("whether `{instruction}` ends the program"),
        );
    }
    let pointer = "0 <core::fmt::write>:\n 0:\tcall   *0x18(%rax)\n";
    must(
        !library::leads_to_an_end(pointer, "core::fmt::write")?,
        "what writes a text may call the caller's output",
    );
    let deeper = "0 <core::fmt::write>:\n 0:\tcall   5 <f+0x5>\n\t\t1: R_X86_64_PLT32\tcore::other-0x4\n\n0 <core::other>:\n 0:\tcall   *0x18(%rax)\n";
    must(
        library::leads_to_an_end(deeper, "core::fmt::write")?,
        "but not through a function that has nothing to do with texts",
    );
    for operation in [
        "frobnicate x8, x9",
        "blraaz x8",
        "blraa x8, x9",
        "braa x8, x9",
        "retaa",
        "svc #0",
    ] {
        let line = format!(" 0:\t{}\n", operation.replacen(' ', "\t", 1));
        must(
            library::calls_pointer(&line, Machine::Arm64).is_err(),
            &format!("`{operation}` is an instruction that is not known"),
        );
    }
    folder.write("tree/src/lib.rs", "")?;
    let other = folder.write("tree/check/reach/lib.rs", "")?;
    must(
        compile::project_around(&other, project()).is_err(),
        "a tool that was built in another tree is refused",
    );
    must(
        compile::project_around(&project().join("src/smf"), project()).as_deref() == Ok(project()),
        "the project is found from inside",
    );
    must(
        compile::files_of("a.s: src/lib.rs\n\nsrc/lib.rs:\n\n# env-dep:HOME=/\n").is_err(),
        "a crate that depends on the environment is refused",
    );
    let test = "#[cfg(test)]\n#[path = \"../../tests/unit/pairs.rs\"]\nmod tests;\n";
    must(
        source::refused_forms(test).is_empty(),
        "a test that needs what is private is allowed",
    );
    must(
        !source::refused_forms(&test.replace("tests/unit", "more")).is_empty(),
        "but only from tests/",
    );
    must(
        source::refused_forms(&test.replace("../../", "../")).is_empty(),
        "a file directly in src/ stands one folder nearer to tests/",
    );
    must(
        !source::refused_forms(&test.replace("../../", "")).is_empty(),
        "but no folder of src/ may be called tests",
    );
    let alloc = "#[cfg(feature = \"alloc\")]\n#[derive(Clone)]\npub struct A;\n";
    must(
        source::refused_forms(alloc).is_empty(),
        "what needs an allocator may say so",
    );
    must(
        source::refused_forms("#[cfg(feature = \"alloc\")]\nextern crate alloc;").is_empty(),
        "the allocator's crate too",
    );
    for other in [
        "#[cfg(not(feature = \"alloc\"))]",
        "#[cfg(feature = \"other\")]",
        "#[cfg(feature = \"other\")] #[cfg(feature = \"alloc\")]",
        "#[cfg(feature = /* \"alloc\" */ \"other\")]",
        "#[cfg(any(feature = \"alloc\"))]",
        "#[cfg(all(feature = \"alloc\", unix))]",
        "#[cfg_attr(feature = \"alloc\", inline)]",
        "#![cfg(feature = \"alloc\")]",
        "#[cfg(target_os = \"linux\")]",
        "#[cfg(debug_assertions)]",
    ] {
        must(
            !source::refused_forms(&alloc.replace("#[cfg(feature = \"alloc\")]", other)).is_empty(),
            &format!("`{other}` is refused"),
        );
    }
    for part in [
        "return 0;",
        "Some(a) => 0,",
        "{ return 0; }",
        "let a = 0;",
        "#[allow(unused)]\nlet a = 0;",
        "if a { return 0; }",
        "a!();",
    ] {
        let part = format!("#[cfg(feature = \"alloc\")]\n{part}");
        must(
            !source::refused_forms(&part).is_empty(),
            &format!("only a whole item may need an allocator, not:\n{part}"),
        );
    }
    for nested in [
        "const N: usize = 9;\nfn f() -> usize {\n#[cfg(feature = \"alloc\")]\nconst N: usize = 4;\nN\n}",
        "struct A {\n#[cfg(feature = \"alloc\")]\npub x: u8,\n}",
        "impl Trait for A {\n#[cfg(feature = \"alloc\")]\nfn f(&self) {}\n}",
        "#[cfg(feature = \"alloc\")]\nimpl Trait for A {}",
        "#[cfg(feature = \"alloc\")]\nimpl Trait<{ N }> for A {}",
        "#[cfg(feature = \"alloc\")]\nuse foo::*;",
    ] {
        must(
            !source::refused_forms(nested).is_empty(),
            &format!("nested, trait-impl, or glob alloc gate is refused:\n{nested}"),
        );
    }
    must(
        source::refused_forms("#[cfg(feature = \"alloc\")]\nimpl A {\n    fn f(&self) {}\n}")
            .is_empty(),
        "a top-level inherent impl may need an allocator",
    );
    must(
        !source::refused_forms("const A: bool = cfg!(feature = \"alloc\");").is_empty(),
        "nor may the code ask for it",
    );
    must(
        source::refused_forms("// cfg unsafe\nconst A: &str = \"#[cfg(all())] dyn\";").is_empty(),
        "comments and texts are not read as code",
    );
    must(
        source::loops_without_end("// Why.\n// Ends: with the list.\nwhile a {}")
            .1
            .is_empty(),
        "a comment above a loop is found",
    );
    must(
        !source::loops_without_end("// Ends:\nwhile a {}")
            .1
            .is_empty(),
        "a comment that says nothing is refused",
    );
    must(
        source::loops_without_end("for a in 0..16 * 2 {} for b in 0..c.len() {} d.get(e..f);")
            .1
            .is_empty(),
        "numbers written down are few",
    );
    must(
        source::loops_without_end("(0..n).fold(0, f)").1.len() == 1,
        "but not those that a file states",
    );
    must(source::loops_without_end("let a = b..c; d.get(a.clone()); f.before = b..c; if a.contains(&e) && f.before.start == a.end {}").1.is_empty(), "a stretch of the file is no loop");
    must(
        source::loops_without_end("f.all = b..c; for a in &mut f.all {}")
            .1
            .len()
            == 1,
        "but it is one if something goes through it",
    );
    must(
        source::loops_without_end("use core::iter::repeat; use a::{b, successors};")
            .1
            .is_empty(),
        "to bring a name in is no loop",
    );
    must(
        source::refused_forms("pub(crate) struct A<T>(T); impl<T> Iterator for A<T> {}").is_empty(),
        "what only the crate can name needs no count",
    );
    must(
        source::refused_forms("use core::{fmt::{self, Display}, error::Error};").is_empty(),
        "the trait of all errors is not the error of a writer",
    );
    must(
        source::loops_without_end("(a..b).contains(&c)")
            .1
            .is_empty(),
        "to ask whether a range holds a number is no loop",
    );
    must(
        source::loops_without_end(
            "for a in (0..b.c.len()) {} for a in 0..=9 {} for a in 0..b.get(c).len() {}",
        )
        .1
        .is_empty(),
        "the length of a list is its whole end",
    );
    must(
        source::loops_without_end("let a = A { all: b..c, d: (e..f) }; g(a.all.start, &a.d);")
            .1
            .is_empty(),
        "a field that holds a stretch of the file is no loop",
    );
    must(
        source::loops_without_end(
            "fn f(all: &Range<u64>) -> bool { all.contains(&3) } fn g(b: u8) { for a in all {} }",
        )
        .1
        .is_empty(),
        "nor is a parameter that is only asked",
    );
    must(
        source::refused_forms("fn f() -> Result<A, OutOfMemory> { let a = A::default(); Ok(a) }")
            .is_empty(),
        "a value by default is no error",
    );
    must(
        source::loops_without_end("a.get(1..); let [x, rest @ ..] = b;")
            .1
            .is_empty(),
        "a part of a list is no loop",
    );
    let may_lack = |text: &str| {
        source::functions_of(&[("src/a.rs".to_owned(), text.to_owned())])
            .into_values()
            .next()
            .flatten()
    };
    must(
        may_lack("pub fn f(a: [u8; 4]) -> Result<(), OutOfMemory> {}") == Some(true),
        "an array among the parameters hides no error of memory",
    );
    must(
        may_lack("pub const fn f(a: [u8; 4]) -> [u8; 4] { a }") == Some(false),
        "a function without such an error is told apart",
    );
    must(
        may_lack("pub(crate) fn f() {}").is_none(),
        "what only the crate can call is not public",
    );
    must(
        source::types_in_themselves(&[
            "struct A(B); enum B { A(u8), C { a: Vec<u8> } } struct C(A);".to_owned(),
        ])
        .is_empty(),
        "a variant is no type",
    );
    Ok(faults)
}

/// The allowed forms, with the crate's own `mem.rs` and `numbered.rs`, must pass the check of the compiled code.
fn allowed(folder: &Folder) -> Result<Vec<String>, String> {
    folder.write("allowed/mem.rs", &read(&project().join("src/mem.rs"))?)?;
    folder.write(
        "allowed/numbered.rs",
        &read(&project().join("src/numbered.rs"))?,
    )?;
    folder.write("allowed/forms.rs", FORMS)?;
    let own = folder.write(
        "allowed/lib.rs",
        "#![no_std]\nextern crate alloc;\npub mod forms;\npub mod mem;\nmod numbered;\n",
    )?;
    let faults = crash::faults(
        &folder.path().join("allowed"),
        "allowed",
        &own,
        None,
        PLAIN,
        false,
    )?;
    let mut faults: Vec<String> = faults
        .into_iter()
        .map(|fault| format!("the allowed forms are refused: {fault}"))
        .collect();
    for (name, what, source, calls) in PASSES {
        let own = folder.write(&format!("{name}/lib.rs"), source)?;
        let calls = calls
            .map(|calls| folder.write(&format!("{name}/calls.rs"), calls))
            .transpose()?;
        let refused = crash::faults(
            &folder.path().join(name),
            name,
            &own,
            calls.as_deref(),
            PLAIN,
            true,
        )?;
        faults.extend(refused.into_iter().map(|fault| format!("{what}: {fault}")));
    }
    faults.extend(
        source::refused_forms(FORMS)
            .into_iter()
            .map(|(line, why)| format!("the allowed forms are refused, line {line}: {why}")),
    );
    faults.extend(
        source::loops_without_end(FORMS)
            .1
            .into_iter()
            .map(|(line, why)| format!("the allowed forms are refused, line {line}: {why}")),
    );
    Ok(faults)
}

const FORMS: &str = include_str!("../self/forms.rs");

/// Small crates that must pass: the name, what is wrong if one does not, the source, and a crate that calls it.
const PASSES: [(&str, &str, &str, Option<&str>); 5] = [
    // The `clone` of the first type is compiled for no one and only copies; that of the second is compiled.
    (
        "same_name",
        "two types of one name are not told apart",
        "pub mod one {
            pub struct Place<T>(pub T);
            impl<T: Copy> Clone for Place<T> { fn clone(&self) -> Self { *self } }
            impl<T: Copy> Copy for Place<T> {}
            pub fn f(place: Place<u8>) -> u8 { place.0 }
        }
        pub mod other { #[derive(Clone, Copy)] pub struct Place(pub u8); }",
        None,
    ),
    // The first in the first, the second in the first.
    (
        "nested",
        "closures in closures are not told apart",
        "pub struct Outer(pub u8);
        impl Outer {
            pub fn f(&self, a: u8) -> u8 {
                let all = |a: u8| {
                    let inner = |b: u8| { let (one, two) = (|c: u8| c ^ b, |c: u8| c & self.0); two(one(a)) };
                    inner(a ^ 1)
                };
                all(a)
            }
        }",
        None,
    ),
    (
        "referred",
        "a method on a reference is not known again",
        "pub trait Get { type Out; fn get(&self) -> Self::Out; }
        pub struct Foo(pub u8);
        impl<'a> Get for &'a Foo { type Out = &'a Foo; fn get(&self) -> &'a Foo { *self } }
        pub struct Key<'a, T>(pub &'a mut [T]);
        impl<T: Copy> Get for &mut Key<'_, T> { type Out = Option<T>; fn get(&self) -> Option<T> { self.0.first().copied() } }",
        Some("use referred::Get; pub fn a(key: &&mut referred::Key<'_, u8>) -> Option<u8> { key.get() }"),
    ),
    (
        "told",
        "a function that says that there is no memory is refused",
        "#![no_std]
        extern crate alloc;
        use alloc::vec::Vec;
        pub struct OutOfMemory;
        fn room(a: usize) -> Option<Vec<u8>> {
            fn local(a: usize) -> Option<Vec<u8>> { let mut all = Vec::new(); all.try_reserve(a).ok()?; Some(all) }
            local(a)
        }
        pub mod inner { pub fn f(a: usize) -> Result<super::Vec<u8>, super::OutOfMemory> { super::room(a).ok_or(super::OutOfMemory) } }
        pub struct Rows<T>(pub T);
        impl<T: Copy> Rows<T> {
            pub fn f(&self, a: usize) -> Result<Vec<u8>, OutOfMemory> { self.own(a).ok_or(OutOfMemory) }
            fn own(&self, a: usize) -> Option<Vec<u8>> { room(a) }
        }",
        Some("#![no_std] pub fn a(rows: &told::Rows<u8>) -> bool { rows.f(3).is_ok() }"),
    ),
    (
        "taken_by_the_caller",
        "the memory that a closure or type of the caller takes is laid to the crate",
        "#![no_std]
        pub trait Grow { fn grow(&self) -> usize; }
        pub fn all<T: Grow>(of: &T) -> usize { of.grow() }
        pub fn each<F: FnMut(u8)>(a: &[u8], mut to: F) { for a in a { to(*a) } }",
        Some(
            "#![no_std]
            extern crate alloc;
            use alloc::vec::Vec;
            pub struct One;
            impl taken_by_the_caller::Grow for One { fn grow(&self) -> usize { let mut all = Vec::<u8>::new(); let _ = all.try_reserve(9); all.capacity() } }
            pub fn a(a: &[u8]) -> usize {
                let mut all = Vec::<u8>::new();
                taken_by_the_caller::each(a, |_| { let _ = all.try_reserve(9); });
                taken_by_the_caller::all(&One)
            }",
        ),
    ),
];

/// Clippy, with the lints of the tool, must refuse each example that has a lint, and nothing in the
/// allowed forms. The examples stand in a crate without `std`, as `src/lib.rs` is: there clippy
/// passes over a path of `clippy.toml` that begins with `std`. What needs `std` stands in a second
/// crate that has it.
fn linted(folder: &Folder) -> Result<Vec<String>, String> {
    let all: Vec<&Example> = EXAMPLES
        .iter()
        .filter(|example| example.found.is_some() || example.lint.is_some())
        .collect();
    let (with, without): (Vec<&Example>, Vec<&Example>) = all
        .into_iter()
        .partition(|example| example.source.contains("std::"));
    let mut faults = linted_crate(folder, "lint", "#![no_std]\n", &without)?;
    faults.extend(linted_crate(folder, "lint_std", "", &with)?);
    for (name, source) in LIFTING {
        let refusals = clippy_over(folder, name, &[("lib", source.to_owned())])?;
        if !refusals.iter().any(|refusal| refusal.lint == "E0453") {
            faults.push(format!("{name}: the lint could be lifted: {refusals:?}"));
        }
    }
    Ok(faults)
}

fn linted_crate(
    folder: &Folder,
    name: &str,
    head: &str,
    examples: &[&Example],
) -> Result<Vec<String>, String> {
    let modules: String = examples
        .iter()
        .map(|example| format!("pub mod {};\n", example.name))
        .collect();
    let mut files = vec![
        (
            "lib",
            format!(
                "{head}\nextern crate alloc;\npub mod forms;\npub mod mem;\nmod numbered;\n{modules}"
            ),
        ),
        ("mem", read(&project().join("src/mem.rs"))?),
        ("numbered", read(&project().join("src/numbered.rs"))?),
        ("forms", FORMS.to_owned()),
    ];
    let uses = "use alloc::{boxed::Box, string::String, vec::Vec};\n";
    files.extend(
        examples
            .iter()
            .map(|example| (example.name, format!("{uses}{}", example.source))),
    );
    Ok(judge(&clippy_over(folder, name, &files)?, examples))
}

/// Runs clippy over a package with these files in `src/`.
fn clippy_over(
    folder: &Folder,
    name: &str,
    files: &[(&str, String)],
) -> Result<Vec<Refusal>, String> {
    folder.write(
        &format!("{name}/Cargo.toml"),
        "[package]\nname = \"example\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
    )?;
    for (file, text) in files {
        folder.write(&format!("{name}/src/{file}.rs"), text)?;
    }
    let package = folder.path().join(name);
    let refusals = compile::clippy_isolated(&package);
    let _ = std::fs::remove_dir_all(package.join("target"));
    refusals
}

fn judge(refusals: &[Refusal], examples: &[&Example]) -> Vec<String> {
    let mut faults = Vec::new();
    for example in examples {
        let file = format!("{}.rs", example.name);
        let by: Vec<&str> = refusals
            .iter()
            .filter(|r| r.file == file)
            .map(|r| r.lint.as_str())
            .collect();
        match example.lint {
            Some(lint) if !by.contains(&lint) => {
                faults.push(format!(
                    "{}: clippy does not refuse it by {lint}, but by {by:?}",
                    example.name
                ));
            }
            None if !by.is_empty() => faults.push(format!(
                "{}: clippy refuses it by {by:?}: name the lint in the example",
                example.name
            )),
            _ => {}
        }
    }
    let is_allowed = |file: &str| ["mem.rs", "numbered.rs", "forms.rs", "lib.rs"].contains(&file);
    let known = refusals.iter().filter(|refusal| {
        is_allowed(&refusal.file)
            && !lints::may_lift(&format!("src/{}", refusal.file), &refusal.lint)
    });
    faults.extend(known.map(|refusal| {
        format!(
            "clippy refuses {}:{} by {}",
            refusal.file, refusal.line, refusal.lint
        )
    }));
    faults
}
