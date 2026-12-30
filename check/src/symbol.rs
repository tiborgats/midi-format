//! Reads the mangled names (`v0`) of the compiled code: which definition a function comes from.
//!
//! The grammar stands in the compiler's book, "v0 Symbol Format". Parts that say nothing about the
//! definition are read over, but none is guessed: a name that does not fit gives `None`.

/// What a mangled name says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Symbol {
    /// The crate that defines it: for a method that of its `impl`, for a generic function that of
    /// the function, not of its types, for a default method that of the trait.
    pub home: String,
    /// For a default method that a type takes over: the crate of the type, seen through references.
    pub taken_by: Option<String>,
    /// The same for all functions that come from one place in the source, whatever their types.
    pub definition: String,
    /// The name in the source of the function in which it stands, or its own.
    pub name: String,
    /// `::{closure#0}` for the first closure in that function, and so on.
    pub closures: String,
    /// Whether the compiler made it, without a place in the source.
    pub is_shim: bool,
    /// Whether it stands in an `impl`.
    pub in_impl: bool,
    /// Whether its code depends on types or numbers.
    pub is_generic: bool,
}

impl Symbol {
    pub fn read(symbol: &str) -> Option<Self> {
        let text = symbol.strip_prefix("_R")?;
        let mut parser = Parser { text: text.as_bytes(), at: 0, depth: 0 };
        parser.path()
    }

    /// Whether a crate answers for it: it is defined there, or one of its types took it over.
    pub fn is_of(&self, name: &str) -> bool {
        self.home == name || self.taken_by.as_deref() == Some(name)
    }
}

struct Parser<'a> {
    text: &'a [u8],
    at: usize,
    depth: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    fn next(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.at += 1;
        Some(byte)
    }

    fn take(&mut self, wanted: u8) -> bool {
        let is_there = self.peek() == Some(wanted);
        self.at += usize::from(is_there);
        is_there
    }

    /// `_` is 0, `0_` is 1, and so on.
    fn base62(&mut self) -> Option<usize> {
        let mut value = 0_usize;
        if self.take(b'_') {
            return Some(0);
        }
        loop {
            let digit = match self.next()? {
                b'_' => return value.checked_add(1),
                digit @ b'0'..=b'9' => digit - b'0',
                digit @ b'a'..=b'z' => digit - b'a' + 10,
                digit @ b'A'..=b'Z' => digit - b'A' + 36,
                _ => return None,
            };
            value = value.checked_mul(62)?.checked_add(usize::from(digit))?;
        }
    }

    /// 0 where none is written.
    fn disambiguator(&mut self) -> Option<usize> {
        if self.take(b's') { self.base62()?.checked_add(1) } else { Some(0) }
    }

    fn word(&mut self) -> Option<String> {
        self.take(b'u');
        let mut len = 0_usize;
        // No number begins with a 0 but 0 itself: two closures, one in the other, are `00`.
        if !self.take(b'0') {
            while let Some(digit @ b'0'..=b'9') = self.peek() {
                len = len.checked_mul(10)?.checked_add(usize::from(digit - b'0'))?;
                self.at += 1;
            }
        }
        self.take(b'_');
        let word = self.text.get(self.at..self.at.checked_add(len)?)?;
        self.at += len;
        String::from_utf8(word.to_vec()).ok()
    }

    /// Reads what stands at an earlier place, then goes on here.
    fn back<T>(&mut self, read: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        let start = self.at - 1;
        let to = self.base62()?;
        // Only backwards, so that no name leads round in a circle.
        if to >= start {
            return None;
        }
        let here = std::mem::replace(&mut self.at, to);
        let read = read(self);
        self.at = here;
        read
    }

    /// Any depth that a real name has.
    fn deeper<T>(&mut self, read: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        self.depth += 1;
        let read = if self.depth < 500 { read(self) } else { None };
        self.depth -= 1;
        read
    }

    fn path(&mut self) -> Option<Symbol> {
        self.deeper(Self::path_here)
    }

    fn path_here(&mut self) -> Option<Symbol> {
        match self.next()? {
            b'C' => {
                self.disambiguator()?;
                let name = self.word()?;
                Some(Symbol { home: name.clone(), definition: name, ..Symbol::default() })
            }
            kind @ (b'M' | b'X') => {
                let number = self.disambiguator()?;
                let place = self.path()?;
                let (_, is_generic) = self.of_type()?;
                if kind == b'X' {
                    self.path()?;
                }
                let definition = format!("{}::<impl {number}>", place.definition);
                Some(Symbol { definition, in_impl: true, is_generic: is_generic || place.is_generic, ..place })
            }
            b'Y' => {
                let (home, _) = self.of_type()?;
                let of = self.path()?;
                Some(Symbol { taken_by: Some(home), is_generic: true, ..of })
            }
            b'N' => {
                let space = self.next()?;
                let mut path = self.path()?;
                let number = self.disambiguator()?;
                let word = self.word()?;
                match space {
                    b'C' => path.closures.push_str(&format!("::{{closure#{number}}}")),
                    b'S' => path.is_shim = true,
                    // What makes a value of a tuple or a variant: one assignment.
                    b'c' => path.is_shim = true,
                    b'A'..=b'Z' => path.closures.push_str(&format!("::{{{}#{number}}}", char::from(space))),
                    _ => {
                        path.name = word.clone();
                        path.closures.clear();
                    }
                }
                path.definition.push_str(&format!("::{}{number}{word}", char::from(space)));
                Some(path)
            }
            b'I' => {
                let mut path = self.path()?;
                path.is_generic |= self.arguments()?;
                Some(path)
            }
            b'B' => self.back(Self::path),
            _ => None,
        }
    }

    /// Reads the arguments in `<>`, and says whether one is no lifetime.
    fn arguments(&mut self) -> Option<bool> {
        let mut is_generic = false;
        while !self.take(b'E') {
            match self.peek()? {
                b'L' => {
                    self.at += 1;
                    self.base62()?;
                }
                b'K' => {
                    self.at += 1;
                    self.constant()?;
                    is_generic = true;
                }
                _ => {
                    self.of_type()?;
                    is_generic = true;
                }
            }
        }
        Some(is_generic)
    }

    /// The crate of a type, seen through references and pointers, empty for the types that no crate
    /// defines; and whether it has arguments that are no lifetimes.
    fn of_type(&mut self) -> Option<(String, bool)> {
        self.deeper(Self::of_type_here)
    }

    fn of_type_here(&mut self) -> Option<(String, bool)> {
        let nothing = Some((String::new(), false));
        match self.peek()? {
            b'a'..=b'z' => {
                self.at += 1;
                nothing
            }
            b'O'..=b'R' => {
                self.at += 1;
                if self.take(b'L') {
                    self.base62()?;
                }
                self.of_type()
            }
            b'A' => {
                self.at += 1;
                self.of_type()?;
                self.constant()?;
                nothing
            }
            b'S' => {
                self.at += 1;
                self.of_type()?;
                nothing
            }
            b'T' => {
                self.at += 1;
                self.until_end(|parser| parser.of_type().map(drop))?;
                nothing
            }
            b'F' => {
                self.at += 1;
                self.binder()?;
                self.take(b'U');
                if self.take(b'K') && !self.take(b'C') {
                    self.word()?;
                }
                self.until_end(|parser| parser.of_type().map(drop))?;
                self.of_type()?;
                nothing
            }
            b'D' => {
                self.at += 1;
                self.binder()?;
                self.until_end(|parser| {
                    parser.path()?;
                    while parser.take(b'p') {
                        parser.word()?;
                        if parser.take(b'K') { parser.constant()? } else { parser.of_type().map(drop)? }
                    }
                    Some(())
                })?;
                if self.take(b'L') {
                    self.base62()?;
                }
                nothing
            }
            b'B' => {
                self.at += 1;
                self.back(Self::of_type)
            }
            _ => self.path().map(|path| (path.home, path.is_generic)),
        }
    }

    fn until_end(&mut self, mut each: impl FnMut(&mut Self) -> Option<()>) -> Option<()> {
        while !self.take(b'E') {
            each(self)?;
        }
        Some(())
    }

    fn binder(&mut self) -> Option<()> {
        if self.take(b'G') {
            self.base62()?;
        }
        Some(())
    }

    fn constant(&mut self) -> Option<()> {
        self.deeper(|parser| match parser.next()? {
            b'p' => Some(()),
            b'B' => parser.back(Self::constant),
            b'R' | b'Q' => parser.constant(),
            b'A' | b'T' => parser.until_end(Self::constant),
            b'V' => {
                parser.path()?;
                match parser.next()? {
                    b'U' => Some(()),
                    b'T' => parser.until_end(Self::constant),
                    b'S' => parser.until_end(|parser| {
                        parser.disambiguator()?;
                        parser.word()?;
                        parser.constant()
                    }),
                    _ => None,
                }
            }
            b'a'..=b'z' => {
                parser.take(b'n');
                while parser.next()? != b'_' {}
                Some(())
            }
            _ => None,
        })
    }
}
