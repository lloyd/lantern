use crate::{Span, SyntaxError};
use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Eof,
    Name(Vec<u8>),
    Str(Vec<u8>),
    Int(i64),
    Float(f64),
    And,
    Break,
    Do,
    Else,
    ElseIf,
    End,
    False,
    For,
    Function,
    If,
    In,
    Local,
    Nil,
    Not,
    Or,
    Repeat,
    Return,
    Then,
    True,
    Until,
    While,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    Hash,
    Eq,
    NotEq,
    Lt,
    Gt,
    LtEq,
    GtEq,
    Assign,
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Semicolon,
    Colon,
    Comma,
    Dot,
    DotDot,
    DotDotDot,
}

/// A numeral as `tonumber` reads it: optional surrounding whitespace and sign,
/// then exactly one numeric literal. Integers come back as `Tok::Int`.
pub fn parse_numeral(s: &[u8]) -> Option<Tok> {
    let is_space = |c: &u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c);
    let start = s.iter().position(|c| !is_space(c))?;
    let end = s.iter().rposition(|c| !is_space(c))? + 1;
    let mut body = &s[start..end];
    let neg = match body.first() {
        Some(b'-') => true,
        Some(b'+') => false,
        _ => return parse_unsigned(body),
    };
    body = &body[1..];
    match parse_unsigned(body)? {
        Tok::Int(i) if neg => Some(Tok::Int(i.wrapping_neg())),
        Tok::Float(f) if neg => Some(Tok::Float(-f)),
        t => Some(t),
    }
}

fn parse_unsigned(body: &[u8]) -> Option<Tok> {
    if !body.first().is_some_and(|c| c.is_ascii_digit() || *c == b'.') || !body.iter().any(u8::is_ascii_digit) {
        return None;
    }
    let mut lx = Lexer::new(body);
    let tok = lx.number().ok()?;
    (lx.pos == body.len()).then_some(tok)
}

fn keyword(b: &[u8]) -> Option<Tok> {
    Some(match b {
        b"and" => Tok::And,
        b"break" => Tok::Break,
        b"do" => Tok::Do,
        b"else" => Tok::Else,
        b"elseif" => Tok::ElseIf,
        b"end" => Tok::End,
        b"false" => Tok::False,
        b"for" => Tok::For,
        b"function" => Tok::Function,
        b"if" => Tok::If,
        b"in" => Tok::In,
        b"local" => Tok::Local,
        b"nil" => Tok::Nil,
        b"not" => Tok::Not,
        b"or" => Tok::Or,
        b"repeat" => Tok::Repeat,
        b"return" => Tok::Return,
        b"then" => Tok::Then,
        b"true" => Tok::True,
        b"until" => Tok::Until,
        b"while" => Tok::While,
        _ => return None,
    })
}

impl fmt::Display for Tok {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Tok::Eof => return f.write_str("end of input"),
            Tok::Name(n) => return write!(f, "identifier '{}'", String::from_utf8_lossy(n)),
            Tok::Str(s) => return write!(f, "string \"{}\"", String::from_utf8_lossy(s)),
            Tok::Int(i) => return write!(f, "number {i}"),
            Tok::Float(x) => return write!(f, "number {x:?}"),
            Tok::And => "and",
            Tok::Break => "break",
            Tok::Do => "do",
            Tok::Else => "else",
            Tok::ElseIf => "elseif",
            Tok::End => "end",
            Tok::False => "false",
            Tok::For => "for",
            Tok::Function => "function",
            Tok::If => "if",
            Tok::In => "in",
            Tok::Local => "local",
            Tok::Nil => "nil",
            Tok::Not => "not",
            Tok::Or => "or",
            Tok::Repeat => "repeat",
            Tok::Return => "return",
            Tok::Then => "then",
            Tok::True => "true",
            Tok::Until => "until",
            Tok::While => "while",
            Tok::Plus => "+",
            Tok::Minus => "-",
            Tok::Star => "*",
            Tok::Slash => "/",
            Tok::Percent => "%",
            Tok::Caret => "^",
            Tok::Hash => "#",
            Tok::Eq => "==",
            Tok::NotEq => "~=",
            Tok::Lt => "<",
            Tok::Gt => ">",
            Tok::LtEq => "<=",
            Tok::GtEq => ">=",
            Tok::Assign => "=",
            Tok::LParen => "(",
            Tok::RParen => ")",
            Tok::LBrace => "{",
            Tok::RBrace => "}",
            Tok::LBracket => "[",
            Tok::RBracket => "]",
            Tok::Semicolon => ";",
            Tok::Colon => ":",
            Tok::Comma => ",",
            Tok::Dot => ".",
            Tok::DotDot => "..",
            Tok::DotDotDot => "...",
        };
        write!(f, "'{s}'")
    }
}

pub struct Lexer<'a> {
    src: &'a [u8],
    pos: usize,
    line: u32,
}

fn is_name_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_'
}

fn is_name_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

impl<'a> Lexer<'a> {
    pub fn new(src: &'a [u8]) -> Self {
        let mut lx = Lexer { src, pos: 0, line: 1 };
        // A first-line `#` (shebang) is skipped, as the reference interpreter does.
        if src.first() == Some(&b'#') {
            while lx.pos < src.len() && src[lx.pos] != b'\n' {
                lx.pos += 1;
            }
        }
        lx
    }

    fn peek(&self, off: usize) -> u8 {
        *self.src.get(self.pos + off).unwrap_or(&0)
    }

    fn at_end(&self, off: usize) -> bool {
        self.pos + off >= self.src.len()
    }

    fn err(&self, msg: impl Into<String>, start: usize, end: usize) -> SyntaxError {
        SyntaxError { message: msg.into(), span: Span { start: start as u32, end: end as u32, line: self.line } }
    }

    pub fn next_token(&mut self) -> Result<(Tok, Span), SyntaxError> {
        self.skip_space()?;
        let start = self.pos;
        let line = self.line;
        let tok = self.scan()?;
        Ok((tok, Span { start: start as u32, end: self.pos as u32, line }))
    }

    fn skip_space(&mut self) -> Result<(), SyntaxError> {
        loop {
            match self.peek(0) {
                b'\n' if !self.at_end(0) => {
                    self.line += 1;
                    self.pos += 1;
                }
                b' ' | b'\t' | b'\r' | 0x0b | 0x0c if !self.at_end(0) => self.pos += 1,
                b'-' if self.peek(1) == b'-' => {
                    let start = self.pos;
                    self.pos += 2;
                    if self.peek(0) == b'[' {
                        if let Some(level) = self.long_bracket_level() {
                            let line = self.line;
                            if self.long_body(level).is_none() {
                                return Err(SyntaxError {
                                    message: "unfinished long comment".into(),
                                    span: Span { start: start as u32, end: self.src.len() as u32, line },
                                });
                            }
                            continue;
                        }
                    }
                    while !self.at_end(0) && self.peek(0) != b'\n' {
                        self.pos += 1;
                    }
                }
                _ => return Ok(()),
            }
        }
    }

    /// At `[`: if a valid long-bracket opener follows, consume it and return its level.
    fn long_bracket_level(&mut self) -> Option<usize> {
        let mut i = 1;
        while self.peek(i) == b'=' {
            i += 1;
        }
        if self.peek(i) == b'[' && !self.at_end(i) {
            self.pos += i + 1;
            Some(i - 1)
        } else {
            None
        }
    }

    /// Consumes a long string body after the opener; None if unterminated.
    fn long_body(&mut self, level: usize) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        match self.peek(0) {
            b'\r' if !self.at_end(0) => {
                self.pos += 1;
                if self.peek(0) == b'\n' {
                    self.pos += 1;
                }
                self.line += 1;
            }
            b'\n' if !self.at_end(0) => {
                self.pos += 1;
                self.line += 1;
            }
            _ => {}
        }
        loop {
            if self.at_end(0) {
                return None;
            }
            let c = self.src[self.pos];
            if c == b']' {
                let mut i = 1;
                while self.peek(i) == b'=' {
                    i += 1;
                }
                if i - 1 == level && self.peek(i) == b']' && !self.at_end(i) {
                    self.pos += i + 1;
                    return Some(out);
                }
                out.push(c);
                self.pos += 1;
            } else if c == b'\r' {
                self.pos += 1;
                if self.peek(0) == b'\n' && !self.at_end(0) {
                    self.pos += 1;
                }
                self.line += 1;
                out.push(b'\n');
            } else if c == b'\n' {
                self.pos += 1;
                self.line += 1;
                out.push(b'\n');
            } else {
                out.push(c);
                self.pos += 1;
            }
        }
    }

    fn scan(&mut self) -> Result<Tok, SyntaxError> {
        if self.at_end(0) {
            return Ok(Tok::Eof);
        }
        let c = self.src[self.pos];
        let start = self.pos;
        if is_name_start(c) {
            while is_name_char(self.peek(0)) && !self.at_end(0) {
                self.pos += 1;
            }
            let word = &self.src[start..self.pos];
            return Ok(keyword(word).unwrap_or_else(|| Tok::Name(word.to_vec())));
        }
        if c.is_ascii_digit() || (c == b'.' && self.peek(1).is_ascii_digit() && !self.at_end(1)) {
            return self.number();
        }
        self.pos += 1;
        let two = |lx: &mut Self, next: u8, yes: Tok, no: Tok| {
            if lx.peek(0) == next && !lx.at_end(0) {
                lx.pos += 1;
                yes
            } else {
                no
            }
        };
        Ok(match c {
            b'+' => Tok::Plus,
            b'-' => Tok::Minus,
            b'*' => Tok::Star,
            b'/' => Tok::Slash,
            b'%' => Tok::Percent,
            b'^' => Tok::Caret,
            b'#' => Tok::Hash,
            b'(' => Tok::LParen,
            b')' => Tok::RParen,
            b'{' => Tok::LBrace,
            b'}' => Tok::RBrace,
            b']' => Tok::RBracket,
            b';' => Tok::Semicolon,
            b':' => Tok::Colon,
            b',' => Tok::Comma,
            b'=' => two(self, b'=', Tok::Eq, Tok::Assign),
            b'<' => two(self, b'=', Tok::LtEq, Tok::Lt),
            b'>' => two(self, b'=', Tok::GtEq, Tok::Gt),
            b'~' => {
                if self.peek(0) == b'=' && !self.at_end(0) {
                    self.pos += 1;
                    Tok::NotEq
                } else {
                    return Err(self.err("unexpected character '~'", start, start + 1));
                }
            }
            b'.' => {
                if self.peek(0) == b'.' && !self.at_end(0) {
                    self.pos += 1;
                    if self.peek(0) == b'.' && !self.at_end(0) {
                        self.pos += 1;
                        Tok::DotDotDot
                    } else {
                        Tok::DotDot
                    }
                } else {
                    Tok::Dot
                }
            }
            b'[' => {
                self.pos -= 1;
                if let Some(level) = self.long_bracket_level() {
                    let line = self.line;
                    match self.long_body(level) {
                        Some(s) => Tok::Str(s),
                        None => {
                            return Err(SyntaxError {
                                message: "unfinished long string".into(),
                                span: Span { start: start as u32, end: self.src.len() as u32, line },
                            })
                        }
                    }
                } else {
                    self.pos += 1;
                    Tok::LBracket
                }
            }
            b'"' | b'\'' => self.short_string(c)?,
            _ => {
                return Err(self.err(format!("unexpected character '{}'", char::from(c)), start, start + 1));
            }
        })
    }

    fn number(&mut self) -> Result<Tok, SyntaxError> {
        let start = self.pos;
        let hex = self.peek(0) == b'0' && matches!(self.peek(1), b'x' | b'X');
        let (e1, e2) = if hex { (b'p', b'P') } else { (b'e', b'E') };
        if hex {
            self.pos += 2;
        }
        // Read greedily, as the reference does, so `3abc` and `1..2` are malformed
        // rather than silently split into several tokens.
        loop {
            let c = self.peek(0);
            if self.at_end(0) {
                break;
            }
            if (c == e1 || c == e2) && matches!(self.peek(1), b'+' | b'-') {
                self.pos += 2;
            } else if c.is_ascii_alphanumeric() || c == b'.' || c == b'_' {
                self.pos += 1;
            } else {
                break;
            }
        }
        let text = &self.src[start..self.pos];
        let s = std::str::from_utf8(text).unwrap_or("");
        let bad = || self.err(format!("malformed number near '{}'", String::from_utf8_lossy(text)), start, self.pos);
        if hex {
            let digits = &s[2..];
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(bad());
            }
            let mut v: u64 = 0;
            for b in digits.bytes() {
                v = v.wrapping_mul(16).wrapping_add((b as char).to_digit(16).unwrap() as u64);
            }
            return Ok(Tok::Int(v as i64));
        }
        if s.bytes().all(|b| b.is_ascii_digit()) {
            return Ok(match s.parse::<i64>() {
                Ok(i) => Tok::Int(i),
                Err(_) => Tok::Float(s.parse::<f64>().map_err(|_| bad())?),
            });
        }
        if s.bytes().any(|b| b.is_ascii_alphabetic() && b != b'e' && b != b'E') || s.contains("..") {
            return Err(bad());
        }
        let norm = if s.ends_with('.') { format!("{s}0") } else { s.replace(".e", ".0e").replace(".E", ".0E") };
        let norm = if norm.starts_with('.') { format!("0{norm}") } else { norm };
        match norm.parse::<f64>() {
            Ok(f) => Ok(Tok::Float(f)),
            Err(_) => Err(bad()),
        }
    }

    fn short_string(&mut self, quote: u8) -> Result<Tok, SyntaxError> {
        let mut out = Vec::new();
        loop {
            if self.at_end(0) {
                return Err(self.err("unfinished string", self.pos, self.pos));
            }
            let c = self.src[self.pos];
            if c == quote {
                self.pos += 1;
                return Ok(Tok::Str(out));
            }
            match c {
                b'\n' => return Err(self.err("unfinished string", self.pos, self.pos)),
                b'\\' => {
                    let esc_start = self.pos;
                    self.pos += 1;
                    if self.at_end(0) {
                        return Err(self.err("unfinished string", self.pos, self.pos));
                    }
                    let e = self.src[self.pos];
                    self.pos += 1;
                    match e {
                        b'a' => out.push(7),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'v' => out.push(11),
                        b'\\' => out.push(b'\\'),
                        b'"' => out.push(b'"'),
                        b'\'' => out.push(b'\''),
                        b'\n' => {
                            self.line += 1;
                            out.push(b'\n');
                            if self.peek(0) == b'\r' && !self.at_end(0) {
                                self.pos += 1;
                            }
                        }
                        b'\r' => {
                            self.line += 1;
                            out.push(b'\n');
                            if self.peek(0) == b'\n' && !self.at_end(0) {
                                self.pos += 1;
                            }
                        }
                        b'x' => {
                            let h = |b: u8| (b as char).to_digit(16);
                            match (h(self.peek(0)), h(self.peek(1))) {
                                (Some(a), Some(b)) if !self.at_end(1) => {
                                    out.push((a * 16 + b) as u8);
                                    self.pos += 2;
                                }
                                _ => return Err(self.err("invalid hex escape", esc_start, self.pos)),
                            }
                        }
                        b'z' => {
                            while !self.at_end(0) && matches!(self.peek(0), b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c) {
                                if self.peek(0) == b'\n' {
                                    self.line += 1;
                                }
                                self.pos += 1;
                            }
                        }
                        b'0'..=b'9' => {
                            let mut v = (e - b'0') as u32;
                            for _ in 0..2 {
                                if self.peek(0).is_ascii_digit() && !self.at_end(0) {
                                    v = v * 10 + (self.peek(0) - b'0') as u32;
                                    self.pos += 1;
                                } else {
                                    break;
                                }
                            }
                            if v > 255 {
                                return Err(self.err("decimal escape too large", esc_start, self.pos));
                            }
                            out.push(v as u8);
                        }
                        _ => return Err(self.err("invalid escape sequence", esc_start, self.pos)),
                    }
                }
                _ => {
                    out.push(c);
                    self.pos += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toks(src: &str) -> Result<Vec<Tok>, String> {
        let mut lx = Lexer::new(src.as_bytes());
        let mut v = Vec::new();
        loop {
            let (t, _) = lx.next_token().map_err(|e| e.message)?;
            if t == Tok::Eof {
                return Ok(v);
            }
            v.push(t);
        }
    }

    #[test]
    fn numbers() {
        assert_eq!(
            toks("3 0x10 1.5 5. .5 1e2 1.e5 007").unwrap(),
            vec![
                Tok::Int(3),
                Tok::Int(16),
                Tok::Float(1.5),
                Tok::Float(5.0),
                Tok::Float(0.5),
                Tok::Float(100.0),
                Tok::Float(1e5),
                Tok::Int(7)
            ]
        );
        assert_eq!(toks("99999999999999999999").unwrap(), vec![Tok::Float(1e20)]);
        assert_eq!(toks("0xffffffffffffffff").unwrap(), vec![Tok::Int(-1)]);
        assert!(toks("3abc").unwrap_err().starts_with("malformed number"));
        assert!(toks("1..2").unwrap_err().starts_with("malformed number"));
        assert!(toks("0x").unwrap_err().starts_with("malformed number"));
        assert!(toks("0x1.8").unwrap_err().starts_with("malformed number"));
        assert!(toks("1e").unwrap_err().starts_with("malformed number"));
    }

    #[test]
    fn strings() {
        assert_eq!(toks(r#""a\tb\x41\65\z   c""#).unwrap(), vec![Tok::Str(b"a\tbAAc".to_vec())]);
        assert_eq!(toks("[==[\nx]]y]==]").unwrap(), vec![Tok::Str(b"x]]y".to_vec())]);
        assert_eq!(toks("\"\\u{41}\"").unwrap_err(), "invalid escape sequence");
        assert_eq!(toks("\"\\256\"").unwrap_err(), "decimal escape too large");
        assert_eq!(toks("\"abc").unwrap_err(), "unfinished string");
        assert_eq!(toks("[[abc").unwrap_err(), "unfinished long string");
    }

    #[test]
    fn operators_and_comments() {
        assert_eq!(
            toks("a ~= b -- c\n--[[ x\n]] ...").unwrap(),
            vec![Tok::Name(b"a".to_vec()), Tok::NotEq, Tok::Name(b"b".to_vec()), Tok::DotDotDot]
        );
        assert_eq!(toks("~").unwrap_err(), "unexpected character '~'");
        assert_eq!(toks("&").unwrap_err(), "unexpected character '&'");
        assert_eq!(toks("//").unwrap(), vec![Tok::Slash, Tok::Slash]);
        assert_eq!(toks("#!/usr/bin/lantern\nx").unwrap(), vec![Tok::Name(b"x".to_vec())]);
        assert_eq!(toks("goto").unwrap(), vec![Tok::Name(b"goto".to_vec())]);
    }
}
