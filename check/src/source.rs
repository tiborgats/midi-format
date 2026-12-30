//! Reads the source text, as far as the checks need it.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

/// The path from the project's folder on.
pub fn short(file: &Path) -> String {
    file.strip_prefix(crate::compile::project())
        .unwrap_or(file)
        .display()
        .to_string()
}

/// The text with spaces in place of comments and of what stands in strings and characters. Lines
/// stay lines.
pub fn plain(text: &str) -> String {
    let (mut plain, mut rest) = (String::with_capacity(text.len()), text);
    while let Some(first) = rest.chars().next() {
        let is_name = |c: char| c.is_alphanumeric() || c == '_';
        let len = if rest.starts_with("//") {
            rest.find('\n').unwrap_or(rest.len())
        } else if rest.starts_with("/*") {
            comment(rest)
        } else if let Some(len) = raw_string(rest).filter(|_| !plain.ends_with(is_name)) {
            len
        } else if first == '"' {
            quoted(rest, '"')
        } else if first == '\'' && is_character(rest) {
            quoted(rest, '\'')
        } else {
            plain.push(first);
            rest = &rest[first.len_utf8()..];
            continue;
        };
        plain.extend(
            rest[..len]
                .chars()
                .map(|c| if c == '\n' { '\n' } else { ' ' }),
        );
        rest = &rest[len..];
    }
    plain
}

fn comment(text: &str) -> usize {
    let (mut depth, mut at) = (0_usize, 0);
    while at < text.len() {
        let rest = &text.as_bytes()[at..];
        at += if rest.starts_with(b"/*") {
            depth += 1;
            2
        } else if rest.starts_with(b"*/") {
            depth -= 1;
            2
        } else {
            1
        };
        if depth == 0 {
            break;
        }
    }
    at
}

fn raw_string(text: &str) -> Option<usize> {
    let inner = ["br", "cr", "r"]
        .iter()
        .find_map(|begin| text.strip_prefix(begin))?;
    let marks = inner.bytes().take_while(|b| *b == b'#').count();
    let body = inner[marks..].strip_prefix('"')?;
    let end = format!("\"{}", "#".repeat(marks));
    Some(text.len() - body.len() + body.find(&end)? + end.len())
}

fn quoted(text: &str, end: char) -> usize {
    let mut is_escaped = false;
    for (at, c) in text.char_indices().skip(1) {
        match c {
            _ if is_escaped => is_escaped = false,
            '\\' => is_escaped = true,
            _ if c == end => return at + 1,
            _ => {}
        }
    }
    text.len()
}

/// Whether the mark begins a character, not a lifetime.
fn is_character(text: &str) -> bool {
    let mut next = text.chars().skip(1);
    next.next() == Some('\\') || next.next() == Some('\'')
}

/// A word, a number or a single mark of a plain text, and the line in which it stands.
#[derive(Clone, Copy, Debug)]
pub struct Token<'a> {
    pub text: &'a str,
    /// Counted from 0.
    pub line: usize,
}

impl Token<'_> {
    fn is_word(&self) -> bool {
        self.text
            .starts_with(|c: char| c.is_alphanumeric() || c == '_')
    }
}

pub fn tokens(plain: &str) -> Vec<Token<'_>> {
    let (mut tokens, mut rest, mut line) = (Vec::new(), plain, 0);
    while let Some(first) = rest.chars().next() {
        let is_part = |c: char| c.is_alphanumeric() || c == '_';
        let len = if is_part(first) {
            rest.find(|c| !is_part(c)).unwrap_or(rest.len())
        } else {
            first.len_utf8()
        };
        line += usize::from(first == '\n');
        if !first.is_whitespace() {
            tokens.push(Token {
                text: &rest[..len],
                line,
            });
        }
        rest = &rest[len..];
    }
    tokens
}

/// Whether the `..` whose second point stands here goes through numbers up to one that is neither
/// written down nor the length of a list: it ends, but a file that states the number says when. The
/// largest number of a type is not written down either.
fn is_counted_freely(tokens: &[Token<'_>], at: usize) -> bool {
    let mut depth = 0_usize;
    let len = tokens[at + 1..].iter().position(|token| {
        match token.text {
            "(" | "[" => depth += 1,
            ")" | "]" if depth > 0 => depth -= 1,
            ")" | "]" | "{" | "," | ";" => return depth == 0,
            _ => {}
        }
        false
    });
    let mut behind = len.map_or(tokens.len(), |len| at + 1 + len);
    if is_known_end(&tokens[at + 1..behind]) {
        return false;
    }
    let is_call = |at: usize| {
        at.checked_sub(1).is_some_and(|call| {
            tokens[call].is_word() && !["in", "return", "match"].contains(&tokens[call].text)
        })
    };
    let text = |at: usize| tokens.get(at).map_or("", |token| token.text);
    let mut first = in_front(tokens, at - 1);
    // `(a..b)` is as good as `a..b`.
    while let Some(open) = first.filter(|open| {
        text(*open) == "(" && !is_call(*open) && text(behind) == ")" && text(behind + 1) != "."
    }) {
        first = in_front(tokens, open);
        behind += 1;
    }
    let Some(first) = first else { return false };
    match text(first) {
        "in" => true,
        // The end of the range before this one, in `0..=1 | 3..=4`.
        "=" if before(tokens, first, 1) == "." => false,
        "=" => match name_before(tokens, first) {
            Some((name, true)) => is_gone_through(
                &tokens[behind..behind + rest_of_block(&tokens[behind..])],
                name,
            ),
            Some((name, false)) => is_gone_through(tokens, name),
            None => false,
        },
        // `Walk { all: a..b }`
        "{" | "," if text(first + 2) == ":" && text(first + 3) != ":" => {
            is_field_gone_through(tokens, text(first + 1))
        }
        // `(a..b).map(…)`, but not `get(a..b)`; and `(a..b).contains(…)` only compares.
        "(" => !is_call(first) && text(behind + 1) == "." && text(behind + 2) != "contains",
        _ => false,
    }
}

/// The place of what stands in front of the value that ends here: `in`, `=`, a bracket and the like.
fn in_front(tokens: &[Token<'_>], end: usize) -> Option<usize> {
    let mut depth = 0_usize;
    tokens[..end].iter().rposition(|token| {
        match token.text {
            ")" | "]" => depth += 1,
            "}" if depth > 0 => depth += 1,
            "(" | "[" | "{" if depth > 0 => depth -= 1,
            text => {
                return depth == 0
                    && [
                        "(", "[", "{", "}", "in", "=", ",", ";", ">", "let", "return", "match",
                    ]
                    .contains(&text);
            }
        }
        false
    })
}

/// Whether the end of a range is a number that is written down, or the length of a list and nothing more.
fn is_known_end(end: &[Token<'_>]) -> bool {
    let is_number = |token: &Token<'_>| {
        token.text.starts_with(|c: char| c.is_ascii_digit()) || ["=", "*"].contains(&token.text)
    };
    let mut depth = 0_usize;
    let is_path = end
        .iter()
        .skip_while(|token| token.text == "=")
        .all(|token| {
            match token.text {
                "(" | "[" => depth += 1,
                ")" | "]" => depth = depth.saturating_sub(1),
                text => return depth > 0 || token.is_word() || [".", ":", "&"].contains(&text),
            }
            true
        });
    !end.is_empty() && end.iter().all(is_number)
        || is_path && end.len() > 4 && begins(&end[end.len() - 4..], ". len ( )")
}

/// Whether a `Range` or `RangeInclusive` is made here by its name, or comes in under a name by which
/// something goes through it: a parameter, a field, or what a function gave.
fn is_range_gone_through(tokens: &[Token<'_>], at: usize) -> bool {
    let next = tokens.get(at + 1).map_or("", |next| next.text);
    if next != "<" {
        // `let Range { start, end } = …` takes one apart.
        return next == "{" && before(tokens, at, 1) != "let" || begins(&tokens[at + 1..], ": :");
    }
    let mut start = at;
    while before(tokens, start, 1) == ":" && before(tokens, start, 2) == ":" {
        start = start.saturating_sub(3);
    }
    while ["&", "mut", "'"].contains(&before(tokens, start, 1)) || before(tokens, start, 2) == "'" {
        start -= 1;
    }
    if before(tokens, start, 1) != ":" {
        return false;
    }
    let scope = match tokens[..at]
        .iter()
        .rev()
        .map(|token| token.text)
        .find(|text| ["fn", "let", "struct", "enum"].contains(text))
    {
        Some("fn") => &tokens[at..at + block(&tokens[at..])],
        Some("let") => &tokens[at..at + rest_of_block(&tokens[at..])],
        _ => return is_field_gone_through(tokens, before(tokens, start, 2)),
    };
    is_gone_through(scope, before(tokens, start, 2))
}

/// What a value is given to, and whether it is new there: `all` in `let all: Range<u32> = …`, and in
/// `self.all = …`, which other functions may use too.
fn name_before<'a>(tokens: &[Token<'a>], equals: usize) -> Option<(&'a str, bool)> {
    let start = tokens[..equals]
        .iter()
        .rposition(|token| ["let", ";", "{", "}"].contains(&token.text))
        .map_or(0, |at| at + 1);
    let is_new = before(tokens, start, 1) == "let";
    let mut names = tokens[start..equals]
        .iter()
        .filter(|token| token.text != "mut")
        .map(|token| token.text);
    let name = if is_new {
        names.next()
    } else {
        names.next_back()
    };
    Some((name?, is_new))
}

/// How many tokens there are up to the end of the block in which these stand.
fn rest_of_block(tokens: &[Token<'_>]) -> usize {
    let mut depth = 0_usize;
    let end = tokens.iter().position(|token| {
        match token.text {
            "{" => depth += 1,
            "}" if depth == 0 => return true,
            "}" => depth -= 1,
            _ => {}
        }
        false
    });
    end.unwrap_or(tokens.len())
}

/// Whether something goes through the range of this name: `for a in all`, or a method that does more
/// than to ask for its ends. Most ranges are stretches of the file, which nothing goes through.
fn is_gone_through(tokens: &[Token<'_>], name: &str) -> bool {
    places_gone_through(tokens, name).next().is_some()
}

/// The same for a field, of which other things can have the name.
fn is_field_gone_through(tokens: &[Token<'_>], name: &str) -> bool {
    places_gone_through(tokens, name).any(|at| before(tokens, at, 1) == ".")
}

fn places_gone_through(tokens: &[Token<'_>], name: &str) -> impl Iterator<Item = usize> {
    // The last two are methods of other things with the same name.
    const ASKS: [&str; 8] = [
        "contains", "start", "end", "is_empty", "clone", "len", "get", "at",
    ];
    (0..tokens.len())
        .filter(move |at| tokens[*at].text == name)
        .filter(|&at| {
            // `in all`, `in &mut self.all`.
            let is_path = |token: &&Token<'_>| {
                token.is_word() && token.text != "in" || [".", "&"].contains(&token.text)
            };
            let is_in = tokens[..at]
                .iter()
                .rev()
                .find(|token| !is_path(token))
                .is_some_and(|token| token.text == "in");
            let method = |dot: usize| {
                tokens
                    .get(dot)
                    .filter(|dot| dot.text == ".")
                    .and_then(|_| tokens.get(dot + 1))
                    .map(|method| method.text)
            };
            // Behind `clone()` the next method counts.
            let asked = if method(at + 1) == Some("clone") {
                method(at + 5)
            } else {
                method(at + 1)
            };
            is_in || asked.is_some_and(|method| method != "." && !ASKS.contains(&method))
        })
}

/// Whether the tokens begin with these.
fn begins(tokens: &[Token<'_>], with: &str) -> bool {
    let mut left = tokens.iter();
    with.split(' ')
        .all(|wanted| left.next().is_some_and(|token| token.text == wanted))
}

/// The token `back` places before another.
fn before<'a>(tokens: &[Token<'a>], at: usize, back: usize) -> &'a str {
    at.checked_sub(back)
        .and_then(|at| tokens.get(at))
        .map_or("", |token| token.text)
}

/// What a file may not hold because the other checks could not see it, or what it leads to: the line
/// from 1, and why.
pub fn refused_forms(text: &str) -> Vec<(usize, String)> {
    let plain = plain(text);
    let (tokens, lines) = (tokens(&plain), text.lines().collect::<Vec<_>>());
    let mut refused = Vec::new();
    let writers_errors = writers_errors(&tokens);
    let (mut at, mut shows_until, mut depth) = (0, 0, 0_usize);
    // The type of the error that a function gives, and where it ends.
    let mut fails = ("", 0);
    while let Some(token) = tokens.get(at) {
        if token.text == "{" {
            depth += 1;
        } else if token.text == "}" {
            depth = depth.saturating_sub(1);
        }
        let rest = &tokens[at..];
        // The one way to a test that needs what is private: a file of `tests/`.
        let tests = "# [ cfg ( test ) ] # [ path = ] mod";
        let end = rest
            .get(14)
            .filter(|end| begins(rest, tests) && end.text == ";");
        let is_test = |line: &&str| {
            line.split('"').nth(1).is_some_and(|path| {
                path.starts_with("../") && path.trim_start_matches("../").starts_with("tests/")
            })
        };
        if end.is_some_and(|end| lines[token.line..=end.line].iter().any(is_test)) {
            at += 15;
            continue;
        }
        if is_for_alloc(rest, &lines, depth) {
            at += ALLOC.split(' ').count();
            continue;
        }
        let next = rest.get(1).map_or("", |next| next.text);
        let is_attribute =
            before(&tokens, at, 1) == "[" && ["#", "!"].contains(&before(&tokens, at, 2));
        if token.text == "fn" {
            let head = head(rest);
            let body_end = at + head + block(&rest[head..]);
            if let [error, ">"] = error_of(&rest[..head])[..]
                && body_end > fails.1
            {
                fails = (error, body_end);
            }
            if rest[..head]
                .iter()
                .any(|token| ["fmt", "Formatter"].contains(&token.text))
            {
                shows_until = shows_until.max(body_end);
            }
        }
        let why = match token.text {
            word if word.starts_with("cfg") => "the checks see one of its ways only",
            "path" if is_attribute => "a file of the crate stands in its own place",
            "include" | "include_str" | "include_bytes" if next == "!" => {
                "what it brings in is not looked at"
            }
            "env" | "option_env" if next == "!" => "what is compiled depends on the environment",
            "macro_export" => "its code is compiled only by the user",
            "unsafe" => "nothing here may be unsafe",
            "extern" if next != "crate" => "what stands elsewhere cannot be followed",
            "size_hint" if before(&tokens, at, 1) == "fn" => {
                "a number that is too large panics in the user's `collect`"
            }
            "Error" if before(&tokens, at, 3) == "fmt" => WRITERS,
            "Error" | "*" | "as" if writers_errors.contains(&at) => WRITERS,
            "default" if at < shows_until => WRITERS,
            // `T::default()`, `Default::default()`, `<T as Default>::default()`: a caller can choose the writer's error for `T`.
            "default"
                if at < fails.1 && [fails.0, "Default", ">"].contains(&before(&tokens, at, 3)) =>
            {
                WRITERS
            }
            "Arguments" => "it holds pointers to functions, as `dyn` does",
            "Ord" | "PartialOrd" if is_derived(&tokens, at) => {
                "its `clamp` panics with the ends the wrong way round: `ordered!` writes an order"
            }
            "ExactSizeIterator" if next == "for" => {
                "its `len` panics if the size that the iterator tells is no single number"
            }
            // What `ordered!` in src/value.rs writes orders by a key.
            "Ord" | "PartialOrd"
                if ["for", "<"].contains(&next)
                    && rest.get(2).is_none_or(|name| name.text != "$") =>
            {
                "an order that contradicts itself panics in the user's `sort`: `ordered!` makes none"
            }
            "dyn" => {
                "only the user may make what stands behind it, so no check sees where it leads"
            }
            _ => {
                at += 1;
                continue;
            }
        };
        refused.push((
            token.line + 1,
            format!("`{}` is refused: {why}", token.text),
        ));
        at += 1;
    }
    refused.extend(open_numbers(&tokens));
    refused.extend(iterators_without_count(&tokens));
    refused
}

/// The attribute of what needs an allocator, without the text in it.
const ALLOC: &str = "# [ cfg ( feature = ) ]";

/// Whether the tokens begin with the only `cfg` that the crate itself may have, before a top-level item. The checks see the crate
/// with `alloc`; restricting `#[cfg(feature = "alloc")]` to standalone top-level items (no nested gates, glob imports, or trait
/// `impl`s) keeps `--no-default-features` a clean syntactic subset of the audited source. The attribute stands alone in its line.
fn is_for_alloc(tokens: &[Token<'_>], lines: &[&str], depth: usize) -> bool {
    const ITEMS: [&str; 12] = [
        "pub", "mod", "use", "extern", "fn", "const", "static", "struct", "enum", "trait", "type",
        "impl",
    ];
    if depth != 0
        || !begins(tokens, ALLOC)
        || lines[tokens[0].line].trim() != "#[cfg(feature = \"alloc\")]"
    {
        return false;
    }
    let mut rest = &tokens[ALLOC.split(' ').count()..];
    while begins(rest, "# [") {
        rest = &rest[(attribute(rest) + 1).min(rest.len())..];
    }
    let Some(first) = rest.first().filter(|word| ITEMS.contains(&word.text)) else {
        return false;
    };
    let item = if first.text == "pub" {
        let mut after = &rest[1..];
        if after.first().is_some_and(|token| token.text == "(") {
            let close = after
                .iter()
                .position(|token| token.text == ")")
                .map_or(after.len(), |end| end + 1);
            after = &after[close..];
        }
        after
    } else {
        rest
    };
    let Some(kind) = item
        .first()
        .filter(|word| ITEMS.contains(&word.text) && word.text != "pub")
    else {
        return false;
    };
    if kind.text == "use" {
        return !item
            .iter()
            .take_while(|token| token.text != ";")
            .any(|token| token.text == "*");
    }
    if kind.text == "impl" {
        let mut inner = 0_usize;
        for token in item.iter().skip(1) {
            match token.text {
                "<" => inner += 1,
                ">" => inner = inner.saturating_sub(1),
                "{" if inner == 0 => return true,
                "for" if inner == 0 => return false,
                _ => {}
            }
        }
        return false;
    }
    true
}

/// How many tokens there are up to the `]` that ends an attribute.
fn attribute(tokens: &[Token<'_>]) -> usize {
    let mut depth = 0_usize;
    let end = tokens.iter().position(|token| {
        match token.text {
            "[" => depth += 1,
            "]" => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth == 0 && token.text == "]"
    });
    end.unwrap_or(tokens.len())
}

/// The error of `Result<A, B>` that a function gives, up to the end of its head: `B >`. Empty if it gives none.
fn error_of<'a>(head: &[Token<'a>]) -> Vec<&'a str> {
    let before_where = head
        .iter()
        .position(|token| token.text == "where")
        .map_or(head, |at| &head[..at]);
    let given = (0..before_where.len())
        .rev()
        .find(|at| begins(&before_where[*at..], "- >"))
        .map_or(&[][..], |arrow| &before_where[arrow..]);
    let given = given.iter().map(|token| token.text).collect::<Vec<_>>();
    let start = given
        .iter()
        .rposition(|text| *text == ",")
        .map_or(given.len(), |comma| comma + 1);
    if given.contains(&"Result") {
        given[start..].to_vec()
    } else {
        Vec::new()
    }
}

const WRITERS: &str = "an error that is not the writer's panics in the user's `to_string`";

/// Whether a word stands in the brackets of `derive( )`.
fn is_derived(tokens: &[Token<'_>], at: usize) -> bool {
    let start = tokens[..at]
        .iter()
        .rposition(|token| !token.is_word() && ![",", ":"].contains(&token.text));
    start.is_some_and(|start| tokens[start].text == "(" && before(tokens, start, 1) == "derive")
}

/// The places in `use …;` that bring in the error of a writer: by its name, with all of its module,
/// or with the module under another name.
fn writers_errors(tokens: &[Token<'_>]) -> BTreeSet<usize> {
    let mut found = BTreeSet::new();
    let starts = tokens.iter().enumerate().filter(|(at, token)| {
        token.text == "use" && tokens.get(at + 1).is_some_and(|next| next.text != "<")
    });
    for (start, _) in starts {
        // The path up to here, and how much of it stands before each open brace.
        let (mut path, mut outside) = (Vec::new(), Vec::new());
        for (at, token) in tokens
            .iter()
            .enumerate()
            .skip(start + 1)
            .take_while(|(_, token)| token.text != ";")
        {
            match token.text {
                "{" => outside.push(path.len()),
                "}" => path.truncate(outside.pop().unwrap_or(0)),
                "," => path.truncate(outside.last().copied().unwrap_or(0)),
                ":" | "self" => {}
                word => {
                    if path.last() == Some(&"fmt") && ["Error", "*", "as"].contains(&word) {
                        found.insert(at);
                    }
                    path.push(word);
                }
            }
        }
    }
    found
}

/// Each `impl Iterator for` that leaves the counting to the library, whose sum may panic. For a type
/// with parameters no compiled code shows it. A type of this file that is not `pub` is passed over:
/// the user cannot name it, and what the crate itself calls on it is compiled and seen.
fn iterators_without_count(tokens: &[Token<'_>]) -> Vec<(usize, String)> {
    let is_hidden = |name: &str| {
        (1..tokens.len()).any(|at| {
            begins(&tokens[at..], &format!("struct {name}")) && before(tokens, at, 1) != "pub"
        })
    };
    let mut silent = Vec::new();
    for (at, token) in tokens
        .iter()
        .enumerate()
        .filter(|(_, token)| token.text == "impl")
    {
        let head = head(&tokens[at..]);
        let Some(of) = (at..at + head).find(|at| begins(&tokens[*at..], "Iterator for")) else {
            continue;
        };
        let body = &tokens[at + head..at + head + block(&tokens[at + head..])];
        let has_count = (0..body.len()).any(|at| begins(&body[at..], "fn count ("));
        if !has_count && !tokens.get(of + 2).is_some_and(|name| is_hidden(name.text)) {
            silent.push((
                token.line + 1,
                "an iterator without a `count` of its own: that of the library may panic"
                    .to_owned(),
            ));
        }
    }
    silent
}

/// The loops of a file, and what else may go on for ever, that no comment `// Ends: …` stands above;
/// and the number of those that have one.
pub fn loops_without_end(text: &str) -> (usize, Vec<(usize, String)>) {
    let plain = plain(text);
    let (tokens, lines) = (tokens(&plain), text.lines().collect::<Vec<_>>());
    let (mut told, mut silent) = (BTreeSet::new(), BTreeMap::new());
    let (mut iterator_until, mut imports_until) = (0, 0);
    for (at, token) in tokens.iter().enumerate() {
        let (one_before, next) = (
            before(&tokens, at, 1),
            tokens.get(at + 1).map_or("", |next| next.text),
        );
        if token.text == "impl" {
            let head = tokens[at..].iter().take_while(|token| token.text != "{");
            let len = head.clone().count();
            if head
                .map(|token| token.text)
                .collect::<Vec<_>>()
                .windows(2)
                .any(|pair| pair == ["Iterator", "for"])
            {
                iterator_until = at + len + block(&tokens[at + len..]);
            }
        }
        if token.text == "use" && next != "<" {
            imports_until = at
                + tokens[at..]
                    .iter()
                    .position(|token| token.text == ";")
                    .unwrap_or(0);
        }
        let is_endless = match token.text {
            "while" | "loop" => one_before != "#",
            // A list without a last one: `(0..)`, but not `get(1..)`.
            ")" => {
                let is_open = one_before == "."
                    && before(&tokens, at, 2) == "."
                    && before(&tokens, at, 4) == "(";
                let call = tokens.get(at.wrapping_sub(5)).filter(|token| {
                    token.is_word() && !["in", "return", "match"].contains(&token.text)
                });
                is_open && call.is_none()
            }
            "{" => {
                one_before == "." && before(&tokens, at, 2) == "." && before(&tokens, at, 4) == "in"
            }
            "." => one_before == "." && is_counted_freely(&tokens, at),
            // Brought in without another name they are found where they are called.
            "from_fn" | "successors" | "repeat" | "repeat_n" | "repeat_with" => {
                ![".", "fn"].contains(&one_before) && (at >= imports_until || next == "as")
            }
            "cycle" => [".", ":"].contains(&one_before),
            "Range" | "RangeInclusive" => is_range_gone_through(&tokens, at),
            "next" => one_before == "fn" && at < iterator_until,
            _ => false,
        };
        if !is_endless {
            continue;
        }
        let above = lines[..token.line]
            .iter()
            .rev()
            .map(|line| line.trim_start())
            .take_while(|line| line.starts_with("//"));
        if above
            .filter_map(|line| line.strip_prefix("// Ends:"))
            .any(|why| !why.trim().is_empty())
        {
            told.insert(token.line);
        } else {
            let what = if token.text == "next" {
                "fn next".to_owned()
            } else if token.text == "." {
                "a..b".to_owned()
            } else {
                format!("{}{}", token.text, if next == "(" { "(" } else { "" })
            };
            silent.insert(
                token.line + 1,
                format!("`{what}` without a comment `// Ends: …` above it"),
            );
        }
    }
    (told.len(), silent.into_iter().collect())
}

/// How many tokens there are up to the end of the first `{}`.
fn block(tokens: &[Token<'_>]) -> usize {
    let mut depth = 0_usize;
    for (at, token) in tokens.iter().enumerate() {
        match token.text {
            "{" => depth += 1,
            "}" if depth <= 1 => return at,
            "}" => depth -= 1,
            _ => {}
        }
    }
    tokens.len()
}

/// How many tokens there are up to the body of an item, or to its end if it has none. The `;` of
/// `[u8; 4]` ends nothing.
fn head(tokens: &[Token<'_>]) -> usize {
    let mut depth = 0_usize;
    let end = tokens.iter().position(|token| {
        match token.text {
            "[" => depth += 1,
            "]" => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth == 0 && ["{", ";"].contains(&token.text)
    });
    end.unwrap_or(tokens.len())
}

/// Numbers as parameters that the user may choose freely: the checks see only those that are called.
/// A public item must hold them to a trait that no one else can implement, as in
/// `where [u8; N]: Room`. The same goes for a public trait with a constant.
fn open_numbers(tokens: &[Token<'_>]) -> Vec<(usize, String)> {
    let mut open = Vec::new();
    let is_sealed = |name: &str| {
        let traits =
            (0..tokens.len()).filter(|at| begins(&tokens[*at..], &format!("trait {name} :")));
        traits.into_iter().any(|at| {
            tokens[at..]
                .iter()
                .take_while(|token| token.text != "{")
                .any(|token| token.text == "Sealed")
        })
    };
    let is_private = (0..tokens.len())
        .any(|at| begins(&tokens[at..], "mod sealed {") && before(tokens, at, 1) != "pub");
    for (at, token) in tokens.iter().enumerate() {
        let is_public = {
            let words = (1..5)
                .map(|back| before(tokens, at, back))
                .take_while(|word| ["pub", "const", "async", "unsafe"].contains(word));
            words.into_iter().any(|word| word == "pub")
        };
        let name = tokens.get(at + 1).map_or("", |name| name.text);
        match token.text {
            "trait" if is_public => {
                let len = block(&tokens[at..]);
                let has_constant = (at..at + len).any(|at| {
                    tokens[at].text == "const"
                        && tokens.get(at + 2).is_some_and(|mark| mark.text == ":")
                });
                if has_constant && !(is_private && is_sealed(name)) {
                    open.push((
                        token.line + 1,
                        format!(
                            "the trait {name} has a constant that the user may choose: seal it"
                        ),
                    ));
                }
            }
            "fn" | "struct" | "enum" | "trait" | "type" | "impl"
                if is_public || token.text == "impl" =>
            {
                let head = &tokens[at..at + head(&tokens[at..])];
                for (place, _) in head
                    .iter()
                    .enumerate()
                    .filter(|(_, token)| token.text == "const")
                {
                    if !["<", ","].contains(&before(head, place, 1))
                        || head.get(place + 2).is_none_or(|mark| mark.text != ":")
                    {
                        continue;
                    }
                    let number = head[place + 1].text;
                    let bounds = head
                        .iter()
                        .position(|token| token.text == "where")
                        .map_or(&[][..], |at| &head[at + 1..]);
                    let is_closed = is_private && is_held(bounds, number, is_sealed);
                    let word = head
                        .iter()
                        .position(|token| token.text == "where")
                        .unwrap_or(head.len());
                    if !is_closed && !is_known(&head[..word]) {
                        open.push((head[place].line + 1, format!("the user may choose {number} freely: hold it to a sealed trait, as in `where [u8; N]: Room`, or keep the item private")));
                    }
                }
            }
            _ => {}
        }
    }
    open
}

/// Whether one of the bounds behind `where` holds a type with this number in it to a sealed trait.
fn is_held(bounds: &[Token<'_>], number: &str, is_sealed: impl Fn(&str) -> bool) -> bool {
    let is_mark = |at: &usize| {
        bounds[*at].text == ":"
            && before(bounds, *at, 1) != ":"
            && bounds.get(at + 1).is_some_and(|next| next.text != ":")
    };
    (0..bounds.len()).filter(is_mark).any(|at| {
        let of = bounds[..at]
            .iter()
            .rev()
            .take_while(|token| ![",", ":"].contains(&token.text))
            .any(|token| token.text == number);
        of && bounds[at + 1..]
            .iter()
            .take_while(|token| token.text != ",")
            .any(|token| is_sealed(token.text))
    })
}

/// Whether an `impl` is that of a type whose own parameters are looked at where it stands. An `impl`
/// for a list or for all types is not.
fn is_known(head: &[Token<'_>]) -> bool {
    let mut depth = 0_usize;
    let mut outside = Vec::new();
    for (at, token) in head.iter().enumerate() {
        match token.text {
            "<" => depth += 1,
            ">" if before(head, at, 1) != "-" => depth = depth.saturating_sub(1),
            text if depth == 0 => outside.push(text),
            _ => {}
        }
    }
    let of = outside
        .iter()
        .rposition(|text| *text == "for")
        .map_or(1, |at| at + 1);
    head[0].text == "impl"
        && outside
            .get(of)
            .is_some_and(|name| name.starts_with(char::is_uppercase))
}

/// The types of all files that can hold themselves, directly or through others. What the compiler
/// makes for them (to drop, compare, show or hash) would call itself.
pub fn types_in_themselves(plains: &[String]) -> Vec<String> {
    let mut holds: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for plain in plains {
        let tokens = tokens(plain);
        // In an `impl` or a trait, `type` names no type of its own.
        let mut until = 0;
        for (at, token) in tokens.iter().enumerate() {
            if ["impl", "trait"].contains(&token.text) && at >= until {
                until = at + block(&tokens[at..]);
            }
            if !["struct", "enum", "union", "type"].contains(&token.text)
                || before(&tokens, at, 1) == "$"
                || token.text == "type" && at < until
            {
                continue;
            }
            let Some(name) = tokens.get(at + 1).filter(|name| name.is_word()) else {
                continue;
            };
            let end = at + head(&tokens[at..]);
            let end = if tokens.get(end).is_some_and(|token| token.text == "{") {
                end + block(&tokens[end..])
            } else {
                end
            };
            holds
                .entry(name.text)
                .or_default()
                .extend(parts(&tokens[at + 2..end], token.text == "enum"));
        }
    }
    let mut faults = Vec::new();
    for name in holds.keys() {
        let (mut seen, mut open) = (BTreeSet::new(), vec![*name]);
        while let Some(at) = open.pop() {
            open.extend(
                holds
                    .get(at)
                    .into_iter()
                    .flatten()
                    .filter(|part| holds.contains_key(*part))
                    .filter(|part| seen.insert(**part)),
            );
        }
        if seen.contains(name) {
            let through: Vec<&str> = seen.iter().filter(|one| *one != name).copied().collect();
            faults.push(format!(
                "a value of the type {name} can hold another one, by {}",
                if through.is_empty() {
                    "itself".to_owned()
                } else {
                    through.join(", ")
                }
            ));
        }
    }
    faults
}

/// The names of types in the body of a type: not those of its fields and variants.
fn parts<'a>(body: &[Token<'a>], is_enum: bool) -> Vec<&'a str> {
    let (mut depth, mut parts) = (0_usize, Vec::new());
    for (at, token) in body.iter().enumerate() {
        match token.text {
            "{" | "(" | "[" | "<" => depth += 1,
            "}" | ")" | "]" => depth = depth.saturating_sub(1),
            ">" if before(body, at, 1) != "-" => depth = depth.saturating_sub(1),
            word if word.starts_with(char::is_uppercase) => {
                let is_variant =
                    is_enum && depth == 1 && ["{", ",", "]"].contains(&before(body, at, 1));
                if !is_variant {
                    parts.push(word);
                }
            }
            _ => {}
        }
    }
    parts
}

/// The names of the public types with a type or number as parameter.
pub fn public_types(plain: &str) -> BTreeSet<String> {
    let tokens = tokens(plain);
    let is_type = |at: &usize| {
        ["struct", "enum"].contains(&tokens[*at].text) && before(&tokens, *at, 1) == "pub"
    };
    let names = (0..tokens.len())
        .filter(is_type)
        .filter(|at| tokens.get(at + 2).is_some_and(|mark| mark.text == "<"));
    names
        .filter_map(|at| tokens.get(at + 1))
        .map(|name| name.text.to_owned())
        .collect()
}

/// The methods that only the crate itself can call: the type, and the name.
pub fn private_methods(plain: &str) -> BTreeSet<(String, String)> {
    let tokens = tokens(plain);
    let is_public = |at: usize| {
        before(&tokens, at, 1) == "pub"
            || before(&tokens, at, 1) == "const" && before(&tokens, at, 2) == "pub"
    };
    let private = functions(&tokens)
        .into_iter()
        .filter(|function| !is_public(function.at));
    private
        .filter_map(|function| {
            Some((
                function.of?.to_owned(),
                tokens.get(function.at + 1)?.text.to_owned(),
            ))
        })
        .collect()
}

/// A `fn`.
struct Function<'a> {
    at: usize,
    /// The type in whose `impl` it stands, or the trait.
    of: Option<&'a str>,
    /// The modules inside the file in which it stands: `::a::b`.
    modules: String,
}

/// Each `fn`, but not those inside another function, and not those of an `impl` of a trait, which are
/// called by the name of the trait.
fn functions<'a>(tokens: &[Token<'a>]) -> Vec<Function<'a>> {
    let (mut found, mut of, mut until, mut inside_until) = (Vec::new(), None, 0, 0);
    let mut modules: Vec<(&str, usize)> = Vec::new();
    let mut is_of_trait = false;
    for (at, token) in tokens.iter().enumerate() {
        if at < inside_until {
            continue;
        }
        modules.retain(|(_, end)| at < *end);
        if token.text == "mod" && tokens.get(at + 2).is_some_and(|open| open.text == "{") {
            modules.push((tokens[at + 1].text, at + block(&tokens[at..])));
        }
        if token.text == "impl" && at >= until {
            let len = tokens[at..]
                .iter()
                .position(|token| token.text == "{")
                .unwrap_or(0);
            until = at + len + block(&tokens[at + len..]);
            let mut depth = 0_usize;
            let mut names = Vec::new();
            is_of_trait = false;
            for token in tokens[at + 1..at + len]
                .iter()
                .take_while(|token| token.text != "where")
            {
                match token.text {
                    "<" => depth += 1,
                    ">" => depth = depth.saturating_sub(1),
                    "for" if depth == 0 => is_of_trait = true,
                    text if depth == 0 && text.starts_with(char::is_uppercase) => names.push(text),
                    _ => {}
                }
            }
            of = names.last().copied();
        }
        if token.text == "trait" && at >= until {
            until = at + block(&tokens[at..]);
            of = tokens.get(at + 1).map(|name| name.text);
            is_of_trait = false;
        }
        // Not `fn(u8)`, the type of a pointer.
        if token.text == "fn" && tokens.get(at + 1).is_some_and(|name| name.text != "(") {
            let head = head(&tokens[at..]);
            inside_until = at + head;
            if tokens.get(at + head).is_some_and(|open| open.text == "{") {
                inside_until += block(&tokens[at + head..]);
            }
            if !(is_of_trait && at < until) {
                let modules = modules
                    .iter()
                    .map(|(name, _)| format!("::{name}"))
                    .collect();
                found.push(Function {
                    at,
                    of: of.filter(|_| at < until),
                    modules,
                });
            }
        }
    }
    found
}

/// The functions of all files: the module, and `Type::name`, `Trait::name`, or `module::name` for one
/// outside both. `None` for one that only the crate can call; else whether it can fail for want of
/// memory. An error can say so if it is `OutOfMemory`, has a variant `Memory`, or holds one of these.
pub fn functions_of(files: &[(String, String)]) -> BTreeMap<(String, String), Option<bool>> {
    let files: Vec<(&str, Vec<Token<'_>>)> = files
        .iter()
        .map(|(name, plain)| (name.as_str(), tokens(plain)))
        .collect();
    let (mut errors, mut holds, mut public) = (
        BTreeSet::from(["OutOfMemory"]),
        BTreeMap::new(),
        BTreeSet::new(),
    );
    let mut traits = BTreeSet::new();
    for (_, tokens) in &files {
        for at in
            (0..tokens.len()).filter(|at| ["struct", "enum", "trait"].contains(&tokens[*at].text))
        {
            let Some(name) = tokens.get(at + 1).filter(|name| name.is_word()) else {
                continue;
            };
            let is_public = before(tokens, at, 1) == "pub";
            if tokens[at].text == "trait" {
                if is_public {
                    traits.insert(name.text);
                }
                continue;
            }
            if is_public {
                public.insert(name.text);
            }
            let start = at + head(&tokens[at..]);
            if tokens.get(start).is_some_and(|token| token.text == "{") {
                let body = &tokens[start..start + block(&tokens[start..])];
                if body
                    .windows(2)
                    .any(|pair| pair[0].text == "Memory" && [",", "}"].contains(&pair[1].text))
                {
                    errors.insert(name.text);
                }
                holds.insert(name.text, parts(body, tokens[at].text == "enum"));
            }
        }
    }
    while let Some(more) = holds.iter().find(|(name, parts)| {
        !errors.contains(*name) && parts.iter().any(|part| errors.contains(part))
    }) {
        errors.insert(more.0);
    }
    let mut found = BTreeMap::new();
    for (file, tokens) in &files {
        let is_public = |at: usize| {
            (1..5)
                .map(|back| before(tokens, at, back))
                .take_while(|word| ["pub", "const", "async"].contains(word))
                .any(|word| word == "pub")
        };
        let module = file
            .trim_start_matches("src/")
            .trim_end_matches("lib.rs")
            .trim_end_matches("/mod.rs")
            .trim_end_matches(".rs")
            .replace('/', "::");
        for Function { at, of, modules } in functions(tokens) {
            let module = format!("{module}{modules}")
                .trim_start_matches(':')
                .to_owned();
            let is_public = match of {
                Some(of) => traits.contains(of) || public.contains(of) && is_public(at),
                None => is_public(at),
            };
            // A `const fn` takes no memory, whatever its error is for.
            let error = error_of(&tokens[at..at + head(&tokens[at..])]);
            let says = is_public.then(|| {
                before(tokens, at, 1) != "const" && error.iter().any(|text| errors.contains(text))
            });
            let of = of.unwrap_or_else(|| module.rsplit("::").next().unwrap_or_default());
            let name = format!("{of}::{}", tokens[at + 1].text);
            // Of two with one name each has to say it.
            let known = found.entry((module, name)).or_insert(says);
            *known = match (*known, says) {
                (Some(one), Some(other)) => Some(one && other),
                (one, other) => one.or(other),
            };
        }
    }
    found
}
