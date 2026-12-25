use crate::diagnostic::{Diagnostic, Pos};

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum TokenKind {
    /// A name or a reserved word; the parser tells them apart.
    Ident(String),
    Int(i64),
    Float(f64),
    Str(String),
    Symbol(&'static str),
    Eof,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Token {
    pub(crate) kind: TokenKind,
    pub(crate) pos: Pos,
}

/// Two-character symbols come first, so the longest match wins.
const SYMBOLS: [&str; 23] = [
    "+=", "-=", "*=", "/=", "==", "!=", "<=", ">=", "{", "}", "(", ")", ",", ".", "=", "<", ">",
    "+", "-", "*", "/", "%", ":",
];

/// How long a name can be, in bytes.
const MAX_NAME: usize = 200;

/// Splits `src` into tokens. The last token is always `Eof`.
pub(crate) fn lex(src: &str) -> Result<Vec<Token>, Diagnostic> {
    let mut lexer = Lexer {
        // Some editors start files with an invisible byte order mark.
        rest: src.strip_prefix('\u{feff}').unwrap_or(src),
        pos: Pos { line: 1, column: 1 },
    };
    let mut tokens = Vec::new();
    loop {
        lexer.skip_blanks();
        let pos = lexer.pos;
        let kind = lexer.token()?;
        let done = kind == TokenKind::Eof;
        tokens.push(Token { kind, pos });
        if done {
            return Ok(tokens);
        }
    }
}

struct Lexer<'a> {
    rest: &'a str,
    pos: Pos,
}

impl<'a> Lexer<'a> {
    fn peek(&self) -> Option<char> {
        self.rest.chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.rest = &self.rest[c.len_utf8()..];
        if c == '\n' {
            self.pos.line += 1;
            self.pos.column = 1;
        } else {
            self.pos.column += 1;
        }
        Some(c)
    }

    fn take_while(&mut self, accept: impl Fn(char) -> bool) -> &'a str {
        let start = self.rest;
        while self.peek().is_some_and(&accept) {
            self.bump();
        }
        &start[..start.len() - self.rest.len()]
    }

    fn skip_blanks(&mut self) {
        loop {
            self.take_while(char::is_whitespace);
            if !self.rest.starts_with("//") {
                return;
            }
            self.take_while(|c| c != '\n');
        }
    }

    fn token(&mut self) -> Result<TokenKind, Diagnostic> {
        let Some(c) = self.peek() else {
            return Ok(TokenKind::Eof);
        };
        if is_name_start(c) {
            let name = self.take_while(|c| is_name_start(c) || c.is_alphanumeric());
            // Rules and errors repeat names, so long ones could fill the memory.
            if name.len() > MAX_NAME {
                let message = format!("a name can have at most {MAX_NAME} bytes");
                return Err(Diagnostic::new(self.pos, message));
            }
            return Ok(TokenKind::Ident(name.to_owned()));
        }
        if c.is_ascii_digit() {
            return self.number();
        }
        if c == '"' {
            return self.string();
        }
        match SYMBOLS.into_iter().find(|s| self.rest.starts_with(s)) {
            Some(symbol) => {
                for _ in symbol.chars() {
                    self.bump();
                }
                Ok(TokenKind::Symbol(symbol))
            }
            None => Err(Diagnostic::new(
                self.pos,
                format!("unexpected character '{c}'"),
            )),
        }
    }

    fn number(&mut self) -> Result<TokenKind, Diagnostic> {
        let start = self.pos;
        let text = self.rest;
        self.take_while(|c| c.is_ascii_digit());
        let is_float = self.peek() == Some('.');
        if is_float {
            self.bump();
            if self.take_while(|c| c.is_ascii_digit()).is_empty() {
                return Err(Diagnostic::new(self.pos, "expected a digit after '.'"));
            }
        }
        if self.peek().is_some_and(is_name_start) {
            return Err(Diagnostic::new(start, "invalid number"));
        }
        let text = &text[..text.len() - self.rest.len()];
        let kind = if is_float {
            let v = text.parse().ok().filter(|v: &f64| v.is_finite());
            v.map(TokenKind::Float)
        } else {
            text.parse().ok().map(TokenKind::Int)
        };
        kind.ok_or_else(|| Diagnostic::new(start, "number is too large"))
    }

    fn string(&mut self) -> Result<TokenKind, Diagnostic> {
        let start = self.pos;
        self.bump();
        let mut text = String::new();
        loop {
            let pos = self.pos;
            match self.bump() {
                Some('"') => return Ok(TokenKind::Str(text)),
                Some('\\') => text.push(match self.bump() {
                    Some('n') => '\n',
                    Some(c @ ('"' | '\\')) => c,
                    _ => return Err(Diagnostic::new(pos, "unknown escape in string")),
                }),
                None | Some('\n') => {
                    return Err(Diagnostic::new(start, "string is not closed"));
                }
                Some(c) => text.push(c),
            }
        }
    }
}

fn is_name_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<TokenKind> {
        lex(src).unwrap().into_iter().map(|t| t.kind).collect()
    }

    #[test]
    fn lexes_every_token_kind() {
        use TokenKind::*;
        assert_eq!(
            kinds("Can_1.x += 12 1.5 \"a\\\"\\n\" // yorum\n<="),
            [
                Ident("Can_1".into()),
                Symbol("."),
                Ident("x".into()),
                Symbol("+="),
                Int(12),
                Float(1.5),
                Str("a\"\n".into()),
                Symbol("<="),
                Eof,
            ]
        );
    }

    #[test]
    fn names_have_a_limit() {
        let name = "x".repeat(MAX_NAME);
        assert_eq!(lex(&name).unwrap().len(), 2);
        assert!(lex(&format!("{name}x")).is_err());
    }

    #[test]
    fn positions_count_characters() {
        let t = lex("Sağlık x\n  y").unwrap();
        assert_eq!(t[0].kind, TokenKind::Ident("Sağlık".into()));
        assert_eq!(t[1].pos, Pos { line: 1, column: 8 });
        assert_eq!(t[2].pos, Pos { line: 2, column: 3 });
    }

    #[test]
    fn leading_byte_order_mark_is_skipped() {
        let t = lex("\u{feff}a").unwrap();
        assert_eq!(t[0].kind, TokenKind::Ident("a".into()));
        assert_eq!(t[0].pos, Pos { line: 1, column: 1 });
    }

    #[test]
    fn malformed_tokens_are_errors() {
        let huge_float = format!("{}.0", "9".repeat(400));
        for src in [
            "1.",
            "1abc",
            "1e5",
            "9223372036854775808",
            &huge_float,
            "\"open",
            "\"a\nb\"",
            "\"\\q\"",
            "@",
            "!",
        ] {
            assert!(lex(src).is_err(), "{src}");
        }
        assert_eq!(
            lex("a\n @").unwrap_err().to_string(),
            "2:2: unexpected character '@'"
        );
    }
}
