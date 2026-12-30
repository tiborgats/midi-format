//! Reads the instructions of 64-bit ARM: what each names, where it goes, what it takes of the stack.
//!
//! Here a register stands without a mark, so that a name could be taken for one. So every word of
//! an instruction has to be known: one that is no register, number or known word is an error. The
//! names of functions and data stand only in a jump, in `adr` and `adrp`, and behind `:lo12:`.

use std::collections::BTreeMap;

/// What one instruction does.
#[derive(Default)]
pub struct Step<'a> {
    pub names: Vec<&'a str>,
    /// Whether it goes to what it names, now or when a condition holds.
    pub goes_there: bool,
    /// Whether it goes to a place that only a register holds, and that is no place in this function.
    pub calls_pointer: bool,
    /// Whether it ends the program.
    pub stops: bool,
    /// How many bytes `memcpy` and its like are asked to copy, if the number is written down.
    pub moves: u64,
}

/// What is known of a register.
#[derive(Clone, Copy)]
enum Known {
    Number(u64),
    /// An address to which the end of the stack is about to go: what is taken when it is there.
    Down(u64),
    /// A place in this function: from `adr`, with a number out of a table added.
    Place,
    /// What the linker fills in for a name.
    Named,
}

/// What is known at one place in a function.
#[derive(Default)]
pub struct Function {
    registers: BTreeMap<u8, Known>,
    /// The register that the last instruction wrote.
    written: Option<u8>,
    /// All that is ever taken off the end of the stack: at least as much as is taken at one time. A
    /// place to return to is among it, since the function itself stores that.
    pub frame: u64,
    /// The largest distance that the compiler notes from the end of the stack to the caller's part.
    noted: u64,
}

const BRANCHES: [&str; 6] = ["b", "bl", "cbz", "cbnz", "tbz", "tbnz"];
/// `brk` is what the compiler sets for an abort.
const STOPS: [&str; 3] = ["brk", "udf", "hlt"];
/// All other instructions that were met in the crate and in the library. None but `blr`, `br`, `ret` and those of `STOPS`
/// goes elsewhere; one that does has to be handled below before it may stand here.
const KNOWN: [&str; 176] = [
    "adc", "adcs", "add", "addp", "adds", "addv", "adr", "adrp", "and", "ands", "asr", "bfc",
    "bfi", "bfxil", "bic", "bics", "bif", "bit", "blr", "br", "brk", "bsl", "ccmn", "ccmp", "cinc",
    "cinv", "clz", "cmeq", "cmge", "cmgt", "cmhi", "cmlt", "cmn", "cmp", "cmtst", "cneg", "cnt",
    "csel", "cset", "csetm", "csinc", "csinv", "csneg", "dup", "eor", "ext", "extr", "fabd",
    "fabs", "fadd", "fccmp", "fcmeq", "fcmp", "fcsel", "fcvt", "fcvtl", "fcvtn", "fdiv", "fmadd",
    "fmov", "fmul", "fneg", "fnmsub", "frintn", "fsqrt", "fsub", "hlt", "ld1", "ld1r", "ld2",
    "ld4", "ldar", "ldaxp", "ldaxr", "ldaxrb", "ldaxrh", "ldp", "ldr", "ldrb", "ldrh", "ldrsb",
    "ldrsh", "ldrsw", "ldur", "ldurb", "ldurh", "ldursb", "ldursh", "ldxp", "ldxr", "ldxrb",
    "ldxrh", "lsl", "lsr", "madd", "mneg", "mov", "movi", "movk", "msub", "mul", "mvn", "mvni",
    "neg", "negs", "ngc", "ngcs", "nop", "orn", "orr", "rbit", "ret", "rev", "rev16", "rev32",
    "rev64", "ror", "sbc", "sbcs", "sbfx", "sdiv", "shl", "smaddl", "smulh", "smull", "sshll",
    "st1", "st2", "stlr", "stlxp", "stlxr", "stlxrb", "stlxrh", "stp", "str", "strb", "strh",
    "stur", "sturb", "sturh", "stxp", "stxr", "stxrb", "stxrh", "sub", "subs", "sxtb", "sxth",
    "sxtw", "tbl", "tst", "uaddlv", "ubfiz", "ubfx", "ucvtf", "udf", "udiv", "umaddl", "umax",
    "umaxv", "umin", "umov", "umulh", "umull", "uqadd", "ushl", "ushll", "ushll2", "ushr", "uxtb",
    "uxth", "uxtl", "uxtl2", "uzp1", "xtn", "zip1",
];
/// These change memory in one step, and come with `a`, `l` or `al` for the order, then with `b` or `h` for the width.
const ATOMIC: [&str; 7] = ["cas", "casp", "ldadd", "ldclr", "ldeor", "ldset", "swp"];
/// Words in operands that are neither registers nor names.
const WORDS: [&str; 46] = [
    "sp",
    "wsp",
    "xzr",
    "wzr",
    "lsl",
    "lsr",
    "asr",
    "ror",
    "msl",
    "uxtb",
    "uxth",
    "uxtw",
    "uxtx",
    "sxtb",
    "sxth",
    "sxtw",
    "sxtx",
    "eq",
    "ne",
    "cs",
    "hs",
    "cc",
    "lo",
    "mi",
    "pl",
    "vs",
    "vc",
    "hi",
    "ls",
    "ge",
    "lt",
    "gt",
    "le",
    "al",
    "nv",
    "ish",
    "ishld",
    "ishst",
    "sy",
    "nzcv",
    "fpcr",
    "fpsr",
    "tpidr_el0",
    "pldl1keep",
    "pstl1keep",
    "pldl1strm",
];

impl Function {
    pub fn run<'a>(&mut self, operation: &str, operands: &'a str) -> Result<Step<'a>, String> {
        let mut step = Step {
            stops: STOPS.contains(&operation),
            ..Step::default()
        };
        let parts: Vec<&str> = split(operands);
        let last = parts.last().copied().unwrap_or_default();
        if !(is_branch(operation) || is_known(operation)) {
            return Err(format!("an instruction not known: {operation} {operands}"));
        }
        if is_branch(operation) {
            step.names.push(name(last));
            step.goes_there = true;
            if operation == "bl" {
                if ["memcpy", "memmove", "memset"].contains(&last) {
                    step.moves = self.number("w2").unwrap_or(0);
                }
                self.registers.clear();
            }
            return Ok(step);
        }
        if ["blr", "br"].contains(&operation) {
            step.calls_pointer = match self.register(last) {
                Some(Known::Place) => operation != "br",
                Some(Known::Named) => false,
                _ => true,
            };
            self.registers.clear();
            return Ok(step);
        }
        self.stack(operation, &parts)?;
        if ["adr", "adrp"].contains(&operation) {
            step.names
                .push(name(last.rsplit(':').next().unwrap_or_default()));
        } else {
            for word in operands
                .split([',', '[', ']', '{', '}', '!', ' ', '\t'])
                .filter(|word| !word.is_empty())
            {
                if let Some((_, of)) = word.strip_prefix(':').and_then(|word| word.split_once(':'))
                {
                    step.names.push(name(of));
                } else if !(word.starts_with('#')
                    || word.bytes().all(|b| b.is_ascii_digit())
                    || WORDS.contains(&word)
                    || is_register(word))
                {
                    return Err(format!("an operand not known: {operation} {operands}"));
                }
            }
        }
        self.know(operation, &parts);
        Ok(step)
    }

    /// Forgets what is known, at a place to which a branch goes: on the other way it may not be so. But not
    /// where the end of the stack is about to go: the loop that touches each page asks for that behind such
    /// a place. How much is taken is compared with what the compiler notes, see `is_understood`.
    pub fn meet(&mut self) {
        self.registers
            .retain(|_, known| matches!(known, Known::Down(_)));
    }

    /// Takes down that the linker puts the address of a function into what the last instruction loaded.
    pub fn fill_in(&mut self) {
        self.registers
            .extend(self.written.map(|index| (index, Known::Named)));
    }

    /// Takes down what the compiler notes for debuggers.
    pub fn note(&mut self, directive: &str, operands: &str) -> Result<(), String> {
        let number = |text: &str| {
            text.trim()
                .parse::<u64>()
                .map_err(|_| format!("a place on the stack not understood: {directive} {operands}"))
        };
        let distance = match directive {
            ".cfi_def_cfa_offset" => number(operands)?,
            ".cfi_def_cfa" => number(
                operands
                    .split_once(',')
                    .ok_or_else(|| format!("not understood: {directive} {operands}"))?
                    .1,
            )?,
            ".cfi_adjust_cfa_offset" => {
                return Err(format!("not understood: {directive} {operands}"));
            }
            _ => return Ok(()),
        };
        self.noted = self.noted.max(distance);
        Ok(())
    }

    /// To be asked at the end of the function: whether the instructions took what the compiler notes.
    pub fn is_understood(&self) -> bool {
        self.noted <= self.frame
    }

    /// Follows the end of the stack.
    fn stack(&mut self, operation: &str, parts: &[&str]) -> Result<(), String> {
        let unknown = || {
            Err(format!(
                "the end of the stack is moved in a way that is not known: {operation} {}",
                parts.join(", ")
            ))
        };
        let mut take = |bytes: u64| self.frame = self.frame.saturating_add(bytes);
        // `[sp, #-32]!` takes, `[sp], #32` gives back.
        if let Some(at) = parts
            .iter()
            .position(|part| part.starts_with("[sp") && part.ends_with("]!"))
        {
            let by = parts[at]
                .trim_end_matches("]!")
                .split_once('#')
                .and_then(|(_, number)| number.parse::<i64>().ok());
            return match by {
                Some(by) if by < 0 => {
                    take(by.unsigned_abs());
                    Ok(())
                }
                _ => unknown(),
            };
        }
        if let Some(at) = parts
            .iter()
            .position(|part| *part == "[sp]")
            .filter(|at| at + 1 < parts.len())
        {
            return if immediate(&parts[at + 1..]).is_some() {
                Ok(())
            } else {
                unknown()
            };
        }
        match (operation, parts) {
            // A loop that touches each page lowers the end by one page in each round, down to a register. The
            // last step can be to that itself.
            ("cmp", ["sp", to]) | ("mov", ["sp", to]) if *to != "x29" => match self.register(to) {
                Some(Known::Down(taken)) => self.frame = self.frame.max(taken),
                _ => return unknown(),
            },
            ("sub", ["sp", "sp", by @ ..]) => match immediate(by) {
                Some(bytes) => take(bytes),
                None => return unknown(),
            },
            ("and", ["sp", from, mask]) => match (self.register(from), immediate(&[mask])) {
                (Some(Known::Down(taken)), Some(mask)) => {
                    self.frame = self.frame.max(taken.saturating_add(!mask))
                }
                _ => return unknown(),
            },
            // Back to where it was.
            ("add", ["sp", "sp", by @ ..]) if immediate(by).is_some() => {}
            ("mov", ["sp", "x29"]) => {}
            ("add" | "sub", ["sp", "x29", by @ ..]) if immediate(by).is_some() => {}
            ("cmp" | "cmn" | "tst", _) => {}
            (_, ["sp" | "wsp", ..]) => return unknown(),
            _ => {}
        }
        Ok(())
    }

    /// Takes down what is known of the registers after an instruction.
    fn know(&mut self, operation: &str, parts: &[&str]) {
        let [to, from @ ..] = parts else { return };
        self.written = index(to);
        let known = match (operation, from) {
            ("mov", [from]) => immediate(&[from])
                .map(Known::Number)
                .or_else(|| self.register(from)),
            ("movk", by) => match (self.register(to), immediate(by)) {
                (Some(Known::Number(number)), Some(by)) => Some(Known::Number(number | by)),
                _ => None,
            },
            ("sub", ["sp", by @ ..]) => {
                immediate(by).map(|bytes| Known::Down(self.frame.saturating_add(bytes)))
            }
            ("sub", [from, by @ ..]) => match (self.register(from), immediate(by)) {
                (Some(Known::Down(taken)), Some(bytes)) => {
                    Some(Known::Down(taken.saturating_add(bytes)))
                }
                _ => None,
            },
            // To a round address: at most what the mask can take away comes on top.
            ("and", [from, mask]) => match (self.register(from), immediate(&[mask])) {
                (Some(Known::Down(taken)), Some(mask)) => {
                    Some(Known::Down(taken.saturating_add(!mask)))
                }
                _ => None,
            },
            ("adr", _) => Some(Known::Place),
            ("add", [from, ..]) if matches!(self.register(from), Some(Known::Place)) => {
                Some(Known::Place)
            }
            _ => None,
        };
        // Two registers can be written at once, or a base register updated by pre/post-indexing.
        for (at, part) in parts.iter().enumerate() {
            if at < 2
                && let Some(index) = index(part).filter(|_| {
                    *part == *to
                        || ["ld", "casp", "swp"]
                            .iter()
                            .any(|both| operation.starts_with(both))
                })
            {
                self.registers.remove(&index);
            }
            if part.starts_with('[')
                && (part.ends_with("]!") || (part.ends_with(']') && at + 1 < parts.len()))
            {
                let base = part
                    .trim_start_matches('[')
                    .split([',', ']'])
                    .next()
                    .unwrap_or_default()
                    .trim();
                if let Some(index) = index(base) {
                    self.registers.remove(&index);
                }
            }
        }
        if let (Some(index), Some(known)) = (index(to), known) {
            self.registers.insert(index, known);
        }
    }

    fn register(&self, name: &str) -> Option<Known> {
        self.registers.get(&index(name)?).copied()
    }

    fn number(&self, name: &str) -> Option<u64> {
        if let Some(Known::Number(number)) = self.register(name) {
            Some(number)
        } else {
            None
        }
    }
}

/// Whether an operation goes to the place that its last operand names.
pub fn is_branch(operation: &str) -> bool {
    BRANCHES.contains(&operation) || operation.starts_with("b.")
}

fn is_known(operation: &str) -> bool {
    let is_atomic =
        |rest: &str| ["", "a", "l", "al"].contains(&rest.strip_suffix(['b', 'h']).unwrap_or(rest));
    KNOWN.contains(&operation)
        || ATOMIC
            .iter()
            .any(|base| operation.strip_prefix(base).is_some_and(is_atomic))
}

/// The operands: what stands in `[ ]` or `{ }` is one.
fn split(operands: &str) -> Vec<&str> {
    let (mut parts, mut start, mut depth) = (Vec::new(), 0, 0_usize);
    for (at, c) in operands.char_indices() {
        match c {
            '[' | '{' => depth += 1,
            ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(operands[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    parts.push(operands[start..].trim());
    parts
}

/// The name in `"name"+16`.
fn name(operand: &str) -> &str {
    operand
        .trim_matches('"')
        .split(['+', '-'])
        .next()
        .unwrap_or_default()
}

/// The number of `#21, lsl #12`, or of `#21`.
fn immediate(parts: &[&str]) -> Option<u64> {
    let number = |text: &str| {
        let text = text.strip_prefix('#')?;
        text.strip_prefix("0x").map_or_else(
            || text.parse().ok(),
            |text| u64::from_str_radix(text, 16).ok(),
        )
    };
    match parts {
        [one] => number(one),
        [one, by] => {
            number(one)?.checked_shl(u32::try_from(number(by.strip_prefix("lsl ")?)?).ok()?)
        }
        _ => None,
    }
}

/// The number of a register that holds addresses and numbers, in either width.
fn index(name: &str) -> Option<u8> {
    name.strip_prefix(['x', 'w'])?
        .parse()
        .ok()
        .filter(|number| *number <= 30)
}

/// Whether a word names a register: `x8`, or `v0.16b` for a part of a wide one; or a row of these, `v0.2d-v3.2d`.
fn is_register(word: &str) -> bool {
    if let Some((first, last)) = word.split_once('-') {
        return is_register(first) && is_register(last);
    }
    let (name, part) = word
        .split_once('.')
        .map_or((word, None), |(name, part)| (name, Some(part)));
    let is_part = |part: &str| {
        ["b", "h", "s", "d", "q"].contains(&part.trim_start_matches(|c: char| c.is_ascii_digit()))
    };
    let number = name
        .strip_prefix(['x', 'w', 'v', 'q', 'd', 's', 'h', 'b'])
        .and_then(|number| number.parse::<u8>().ok());
    number.is_some_and(|number| number <= 31) && part.is_none_or(is_part)
}
