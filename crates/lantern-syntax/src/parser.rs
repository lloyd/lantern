use crate::ast::*;
use crate::lexer::{Lexer, Tok};
use crate::{Span, SyntaxError};
use std::rc::Rc;

/// Maximum nesting of blocks and expressions; deeper input is a parse error
/// instead of a native stack overflow.
pub const MAX_DEPTH: u32 = 200;

pub struct Parser<'a> {
    lx: Lexer<'a>,
    tok: Tok,
    span: Span,
    ahead: Option<(Tok, Span)>,
    prev_end: u32,
    depth: u32,
    /// Whether the function being parsed accepts `...`.
    vararg: bool,
}

type PResult<T> = Result<T, SyntaxError>;

const UNARY_PRIORITY: u8 = 12;

fn binop(t: &Tok) -> Option<(BinOp, u8, u8)> {
    Some(match t {
        Tok::Or => (BinOp::Or, 1, 1),
        Tok::And => (BinOp::And, 2, 2),
        Tok::Eq => (BinOp::Eq, 3, 3),
        Tok::NotEq => (BinOp::Ne, 3, 3),
        Tok::Lt => (BinOp::Lt, 3, 3),
        Tok::LtEq => (BinOp::Le, 3, 3),
        Tok::Gt => (BinOp::Gt, 3, 3),
        Tok::GtEq => (BinOp::Ge, 3, 3),
        Tok::DotDot => (BinOp::Concat, 9, 8),
        Tok::Plus => (BinOp::Add, 10, 10),
        Tok::Minus => (BinOp::Sub, 10, 10),
        Tok::Star => (BinOp::Mul, 11, 11),
        Tok::Slash => (BinOp::Div, 11, 11),
        Tok::Percent => (BinOp::Mod, 11, 11),
        Tok::Caret => (BinOp::Pow, 14, 13),
        _ => return None,
    })
}

pub fn parse(src: &[u8]) -> PResult<Block> {
    let mut p = Parser { lx: Lexer::new(src), tok: Tok::Eof, span: Span::default(), ahead: None, prev_end: 0, depth: 0, vararg: true };
    p.advance()?;
    let block = p.block()?;
    if p.tok != Tok::Eof {
        return Err(p.unexpected("end of input"));
    }
    Ok(block)
}

impl<'a> Parser<'a> {
    fn advance(&mut self) -> PResult<()> {
        self.prev_end = self.span.end;
        let (t, s) = match self.ahead.take() {
            Some(x) => x,
            None => self.lx.next_token()?,
        };
        self.tok = t;
        self.span = s;
        Ok(())
    }

    fn peek_ahead(&mut self) -> PResult<&Tok> {
        if self.ahead.is_none() {
            self.ahead = Some(self.lx.next_token()?);
        }
        Ok(&self.ahead.as_ref().unwrap().0)
    }

    fn unexpected(&self, wanted: &str) -> SyntaxError {
        SyntaxError { message: format!("expected {wanted}, got {}", self.tok), span: self.span }
    }

    fn expect(&mut self, t: Tok, wanted: &str) -> PResult<()> {
        if self.tok == t {
            self.advance()
        } else {
            Err(self.unexpected(wanted))
        }
    }

    fn expect_match(&mut self, t: Tok, wanted: &str, opener: &str, line: u32) -> PResult<()> {
        if self.tok == t {
            return self.advance();
        }
        let mut e = self.unexpected(wanted);
        if line != self.span.line {
            e.message.push_str(&format!(" (to close '{opener}' at line {line})"));
        }
        Err(e)
    }

    fn name(&mut self) -> PResult<Name> {
        if let Tok::Name(n) = &mut self.tok {
            let n = std::mem::take(n);
            self.advance()?;
            Ok(n)
        } else {
            Err(self.unexpected("identifier"))
        }
    }

    fn enter(&mut self) -> PResult<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(SyntaxError { message: "chunk has too many syntax levels".into(), span: self.span });
        }
        Ok(())
    }

    fn leave(&mut self) {
        self.depth -= 1;
    }

    fn since(&self, start: Span) -> Span {
        Span { start: start.start, end: self.prev_end.max(start.start), line: start.line }
    }

    fn block_follow(&self) -> bool {
        matches!(self.tok, Tok::Eof | Tok::End | Tok::Else | Tok::ElseIf | Tok::Until)
    }

    fn block(&mut self) -> PResult<Block> {
        self.enter()?;
        let start = self.span;
        let mut stats = Vec::new();
        loop {
            while self.tok == Tok::Semicolon {
                self.advance()?;
            }
            if self.block_follow() {
                break;
            }
            if self.tok == Tok::Return {
                stats.push(self.return_stat()?);
                break;
            }
            stats.push(self.statement()?);
        }
        self.leave();
        let span = match stats.last() {
            Some(s) => start.merge(s.span),
            None => start,
        };
        Ok(Block { stats, span })
    }

    fn return_stat(&mut self) -> PResult<Stat> {
        let start = self.span;
        self.advance()?;
        let values = if self.block_follow() || self.tok == Tok::Semicolon { Vec::new() } else { self.explist()? };
        if self.tok == Tok::Semicolon {
            self.advance()?;
        }
        Ok(Stat { kind: StatKind::Return(values), span: self.since(start) })
    }

    fn statement(&mut self) -> PResult<Stat> {
        let start = self.span;
        let line = start.line;
        let kind = match self.tok {
            Tok::If => {
                self.advance()?;
                let mut arms = Vec::new();
                let cond = self.expr()?;
                self.expect(Tok::Then, "'then'")?;
                arms.push((cond, self.block()?));
                let mut orelse = None;
                loop {
                    match self.tok {
                        Tok::ElseIf => {
                            self.advance()?;
                            let c = self.expr()?;
                            self.expect(Tok::Then, "'then'")?;
                            arms.push((c, self.block()?));
                        }
                        Tok::Else => {
                            self.advance()?;
                            orelse = Some(self.block()?);
                            self.expect_match(Tok::End, "'end'", "if", line)?;
                            break;
                        }
                        _ => {
                            self.expect_match(Tok::End, "'end'", "if", line)?;
                            break;
                        }
                    }
                }
                StatKind::If { arms, orelse }
            }
            Tok::While => {
                self.advance()?;
                let cond = self.expr()?;
                self.expect(Tok::Do, "'do'")?;
                let body = self.block()?;
                self.expect_match(Tok::End, "'end'", "while", line)?;
                StatKind::While { cond, body }
            }
            Tok::Do => {
                self.advance()?;
                let body = self.block()?;
                self.expect_match(Tok::End, "'end'", "do", line)?;
                StatKind::Do(body)
            }
            Tok::For => {
                self.advance()?;
                let first = self.name()?;
                match self.tok {
                    Tok::Assign => {
                        self.advance()?;
                        let s = self.expr()?;
                        self.expect(Tok::Comma, "','")?;
                        let l = self.expr()?;
                        let step = if self.tok == Tok::Comma {
                            self.advance()?;
                            Some(self.expr()?)
                        } else {
                            None
                        };
                        self.expect(Tok::Do, "'do'")?;
                        let body = self.block()?;
                        self.expect_match(Tok::End, "'end'", "for", line)?;
                        StatKind::NumFor { var: first, start: s, limit: l, step, body }
                    }
                    Tok::Comma | Tok::In => {
                        let mut names = vec![first];
                        while self.tok == Tok::Comma {
                            self.advance()?;
                            names.push(self.name()?);
                        }
                        self.expect(Tok::In, "'in'")?;
                        let exprs = self.explist()?;
                        self.expect(Tok::Do, "'do'")?;
                        let body = self.block()?;
                        self.expect_match(Tok::End, "'end'", "for", line)?;
                        StatKind::GenFor { names, exprs, body }
                    }
                    _ => return Err(self.unexpected("'=' or 'in'")),
                }
            }
            Tok::Repeat => {
                self.advance()?;
                let body = self.block()?;
                self.expect_match(Tok::Until, "'until'", "repeat", line)?;
                let cond = self.expr()?;
                StatKind::Repeat { body, cond }
            }
            Tok::Function => {
                self.advance()?;
                let mut path = vec![self.name()?];
                let mut method = None;
                while self.tok == Tok::Dot {
                    self.advance()?;
                    path.push(self.name()?);
                }
                if self.tok == Tok::Colon {
                    self.advance()?;
                    method = Some(self.name()?);
                }
                let fname = method.clone().unwrap_or_else(|| path.last().unwrap().clone());
                let func = self.funcbody(start, Some(fname), method.is_some())?;
                StatKind::Function { path, method, func }
            }
            Tok::Local => {
                self.advance()?;
                if self.tok == Tok::Function {
                    self.advance()?;
                    let name = self.name()?;
                    let func = self.funcbody(start, Some(name.clone()), false)?;
                    StatKind::LocalFunction { name, func }
                } else {
                    let mut names = vec![self.name()?];
                    while self.tok == Tok::Comma {
                        self.advance()?;
                        names.push(self.name()?);
                    }
                    if self.tok == Tok::Lt {
                        return Err(SyntaxError {
                            message: "local attributes are not supported".into(),
                            span: self.span,
                        });
                    }
                    let values = if self.tok == Tok::Assign {
                        self.advance()?;
                        self.explist()?
                    } else {
                        Vec::new()
                    };
                    StatKind::Local { names, values }
                }
            }
            Tok::Break => {
                self.advance()?;
                StatKind::Break
            }
            _ => {
                let e = self.suffixedexp()?;
                if self.tok == Tok::Assign || self.tok == Tok::Comma {
                    let mut targets = vec![e];
                    while self.tok == Tok::Comma {
                        self.advance()?;
                        targets.push(self.suffixedexp()?);
                    }
                    self.expect(Tok::Assign, "'='")?;
                    let values = self.explist()?;
                    for t in &targets {
                        if !matches!(t.kind, ExprKind::Name(_) | ExprKind::Field(..) | ExprKind::Index(..)) {
                            return Err(SyntaxError { message: "cannot assign to this expression".into(), span: t.span });
                        }
                    }
                    StatKind::Assign { targets, values }
                } else if e.is_multi() {
                    StatKind::Call(e)
                } else {
                    return Err(SyntaxError { message: "expected assignment or function call".into(), span: e.span });
                }
            }
        };
        Ok(Stat { kind, span: self.since(start) })
    }

    fn funcbody(&mut self, start: Span, name: Option<Name>, method: bool) -> PResult<Rc<FuncBody>> {
        let line = self.span.line;
        self.expect(Tok::LParen, "'('")?;
        let mut params = Vec::new();
        let mut vararg = false;
        if method {
            params.push(b"self".to_vec());
        }
        if self.tok != Tok::RParen {
            loop {
                if self.tok == Tok::DotDotDot {
                    self.advance()?;
                    vararg = true;
                    break;
                }
                params.push(self.name()?);
                if self.tok != Tok::Comma {
                    break;
                }
                self.advance()?;
            }
        }
        self.expect(Tok::RParen, "')'")?;
        let outer = std::mem::replace(&mut self.vararg, vararg);
        let body = self.block();
        self.vararg = outer;
        let body = body?;
        self.expect_match(Tok::End, "'end'", "function", line)?;
        Ok(Rc::new(FuncBody { params, vararg, body, span: self.since(start), name }))
    }

    fn explist(&mut self) -> PResult<Vec<Expr>> {
        let mut v = vec![self.expr()?];
        while self.tok == Tok::Comma {
            self.advance()?;
            v.push(self.expr()?);
        }
        Ok(v)
    }

    pub fn expr(&mut self) -> PResult<Expr> {
        self.subexpr(0)
    }

    fn subexpr(&mut self, limit: u8) -> PResult<Expr> {
        self.enter()?;
        let start = self.span;
        let unop = match self.tok {
            Tok::Minus => Some(UnOp::Neg),
            Tok::Not => Some(UnOp::Not),
            Tok::Hash => Some(UnOp::Len),
            _ => None,
        };
        let mut e = if let Some(op) = unop {
            self.advance()?;
            let operand = self.subexpr(UNARY_PRIORITY)?;
            let span = start.merge(operand.span);
            Expr { kind: ExprKind::Unary(op, Box::new(operand)), span }
        } else {
            self.suffixedexp()?
        };
        while let Some((op, left, right)) = binop(&self.tok) {
            if left <= limit {
                break;
            }
            self.advance()?;
            let rhs = self.subexpr(right)?;
            let span = e.span.merge(rhs.span);
            e = Expr { kind: ExprKind::Binary(op, Box::new(e), Box::new(rhs)), span };
        }
        self.leave();
        Ok(e)
    }

    fn primary(&mut self) -> PResult<Expr> {
        let start = self.span;
        let kind = match &mut self.tok {
            Tok::Nil => ExprKind::Nil,
            Tok::True => ExprKind::True,
            Tok::False => ExprKind::False,
            Tok::Int(i) => ExprKind::Int(*i),
            Tok::Float(f) => ExprKind::Float(*f),
            Tok::Str(s) => ExprKind::Str(std::mem::take(s)),
            Tok::Name(n) => ExprKind::Name(std::mem::take(n)),
            Tok::LParen => {
                let line = self.span.line;
                self.advance()?;
                let inner = self.expr()?;
                self.expect_match(Tok::RParen, "')'", "(", line)?;
                return Ok(Expr { kind: ExprKind::Paren(Box::new(inner)), span: self.since(start) });
            }
            Tok::LBrace => return self.table(),
            Tok::Function => {
                self.advance()?;
                let f = self.funcbody(start, None, false)?;
                return Ok(Expr { kind: ExprKind::Function(f), span: self.since(start) });
            }
            Tok::DotDotDot => {
                if !self.vararg {
                    return Err(SyntaxError { message: "cannot use '...' outside a vararg function".into(), span: self.span });
                }
                ExprKind::VarArg
            }
            _ => return Err(SyntaxError { message: format!("unexpected {}", self.tok), span: self.span }),
        };
        self.advance()?;
        Ok(Expr { kind, span: start })
    }

    fn suffixedexp(&mut self) -> PResult<Expr> {
        let start = self.span;
        let mut e = self.primary()?;
        loop {
            match self.tok {
                Tok::Dot => {
                    self.advance()?;
                    let n = self.name()?;
                    e = Expr { kind: ExprKind::Field(Box::new(e), n), span: self.since(start) };
                }
                Tok::LBracket => {
                    self.advance()?;
                    let k = self.expr()?;
                    self.expect(Tok::RBracket, "']'")?;
                    e = Expr { kind: ExprKind::Index(Box::new(e), Box::new(k)), span: self.since(start) };
                }
                Tok::Colon => {
                    self.advance()?;
                    let n = self.name()?;
                    let line = self.span.line;
                    let args = self.call_args()?;
                    let mut span = self.since(start);
                    span.line = line.min(span.line);
                    e = Expr { kind: ExprKind::Method(Box::new(e), n, args), span };
                }
                Tok::LParen | Tok::Str(_) | Tok::LBrace => {
                    let line = self.span.line;
                    let args = self.call_args()?;
                    let mut span = self.since(start);
                    span.line = line.min(span.line).max(start.line);
                    e = Expr { kind: ExprKind::Call(Box::new(e), args), span };
                }
                _ => return Ok(e),
            }
        }
    }

    fn call_args(&mut self) -> PResult<Vec<Expr>> {
        match &mut self.tok {
            Tok::Str(s) => {
                let e = Expr { kind: ExprKind::Str(std::mem::take(s)), span: self.span };
                self.advance()?;
                Ok(vec![e])
            }
            Tok::LBrace => Ok(vec![self.table()?]),
            Tok::LParen => {
                let line = self.span.line;
                self.advance()?;
                let args = if self.tok == Tok::RParen { Vec::new() } else { self.explist()? };
                self.expect_match(Tok::RParen, "')'", "(", line)?;
                Ok(args)
            }
            _ => Err(SyntaxError { message: "expected function arguments".into(), span: self.span }),
        }
    }

    fn table(&mut self) -> PResult<Expr> {
        let start = self.span;
        let line = start.line;
        self.expect(Tok::LBrace, "'{'")?;
        let mut fields = Vec::new();
        while self.tok != Tok::RBrace {
            let named = matches!(self.tok, Tok::Name(_)) && *self.peek_ahead()? == Tok::Assign;
            match self.tok {
                Tok::LBracket => {
                    self.advance()?;
                    let k = self.expr()?;
                    self.expect(Tok::RBracket, "']'")?;
                    self.expect(Tok::Assign, "'='")?;
                    fields.push(TableField::Keyed(k, self.expr()?));
                }
                _ if named => {
                    let n = self.name()?;
                    self.advance()?;
                    fields.push(TableField::Named(n, self.expr()?));
                }
                _ => fields.push(TableField::Positional(self.expr()?)),
            }
            if self.tok == Tok::Comma || self.tok == Tok::Semicolon {
                self.advance()?;
            } else {
                break;
            }
        }
        self.expect_match(Tok::RBrace, "'}'", "{", line)?;
        Ok(Expr { kind: ExprKind::Table(fields), span: self.since(start) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err(src: &str) -> String {
        parse(src.as_bytes()).unwrap_err().message
    }

    #[test]
    fn accepts_basic_programs() {
        for src in [
            "local x = 1",
            "local function f(a, b) return a + b end",
            "function a.b.c:m(x) self.x = x end",
            "for i = 1, 10, 2 do end for k, v in pairs(t) do end",
            "repeat local x = 1 until x == 1",
            "if a then elseif b then else end",
            "t = { 1, 2; x = 3, [4] = 5, }",
            "f{1} f'x' f\"y\" a.b:c(1)(2)",
            "local goto = 1",
            "return",
            ";;; x = 1;",
            "x = {a * b + c, a and b or c}",
            "x = -2 ^ 2",
        ] {
            parse(src.as_bytes()).unwrap_or_else(|e| panic!("{src}: {}", e.message));
        }
    }

    #[test]
    fn rejects_removed_and_invalid_syntax() {
        assert_eq!(err("function f(a) return ... end"), "cannot use '...' outside a vararg function");
        assert_eq!(err("function f(..., a) end"), "expected ')', got ','");
        assert!(parse(b"local a, b = ...; function f(x, ...) return function(...) return ... end end").is_ok());
        assert_eq!(err("local x <const> = 1"), "local attributes are not supported");
        assert_eq!(err("x = 1 // 2"), "unexpected '/'");
        assert_eq!(err("x = 1 & 2"), "unexpected character '&'");
        assert_eq!(err("x"), "expected assignment or function call");
        assert_eq!(err("1 + 2"), "expected assignment or function call");
        assert_eq!(err("x = 1 end"), "expected end of input, got 'end'");
        assert_eq!(err("return 1 x = 2"), "expected end of input, got identifier 'x'");
        assert_eq!(err("f() = 1"), "cannot assign to this expression");
        assert_eq!(err("(a) = 1"), "cannot assign to this expression");
        assert!(err("x = {,}").starts_with("unexpected ','"));
        assert!(err("if x then\n\nx = 1").contains("(to close 'if' at line 1)"));
        assert_eq!(err("#!x\n~"), "unexpected character '~'");
    }

    #[test]
    fn depth_limit() {
        let deep = format!("x = {}1{}", "(".repeat(500), ")".repeat(500));
        assert_eq!(err(&deep), "chunk has too many syntax levels");
    }

    #[test]
    fn precedence() {
        let b = parse(b"x = -2 ^ 2").unwrap();
        let StatKind::Assign { values, .. } = &b.stats[0].kind else { panic!() };
        assert!(matches!(values[0].kind, ExprKind::Unary(UnOp::Neg, _)));
        let b = parse(b"x = 1 .. 2 .. 3").unwrap();
        let StatKind::Assign { values, .. } = &b.stats[0].kind else { panic!() };
        let ExprKind::Binary(BinOp::Concat, l, _) = &values[0].kind else { panic!() };
        assert!(matches!(l.kind, ExprKind::Int(1)));
    }
}
