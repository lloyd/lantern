//! The canonical layout for Lantern source: 2-space indents, 120 columns,
//! calls always parenthesised, literals and comments kept as written.
//!
//! ```
//! let out = lantern_fmt::format(b"local t={a=1,b=2} if t.a then print'x' end", &Default::default()).unwrap();
//! assert_eq!(out, "local t = {a = 1, b = 2}\nif t.a then\n  print('x')\nend\n");
//! ```

use lantern_syntax::ast::{BinOp, Block, Expr, ExprKind, FuncBody, Stat, StatKind, TableField, UnOp};
use lantern_syntax::lexer::{Lexer, Tok};
use lantern_syntax::{parse, Span, SyntaxError};

/// How the layout is measured.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Style {
    /// Spaces per level.
    pub indent: usize,
    /// The column a line should stay within. Literals and long `..` chains
    /// are never broken, so a line can still pass it.
    pub width: usize,
}

impl Default for Style {
    fn default() -> Self {
        Style { indent: 2, width: 120 }
    }
}

/// `src` in the canonical layout. The result parses to the same program with
/// the same comments, or this returns an error and the source should be kept.
pub fn format(src: &[u8], style: &Style) -> Result<String, SyntaxError> {
    let tree = parse(src)?;
    let toks = tokens(src)?;
    let comments = comments(src, &toks);
    let lines = src.iter().enumerate().filter(|(_, &c)| c == b'\n').map(|(i, _)| i as u32).collect();
    let mut p = Printer {
        src,
        lines,
        style,
        toks: &toks,
        comments: &comments,
        next: 0,
        level: 0,
        fresh: true,
        last_end: 0,
        flat: false,
    };
    let mut out = String::new();
    if src.first() == Some(&b'#') {
        let end = src.iter().position(|&c| c == b'\n').unwrap_or(src.len());
        out.push_str(&text(&src[..end]));
        out.push('\n');
        p.last_end = end as u32;
    }
    out.push_str(&p.block(&tree, src.len() as u32 + 1));
    check(src, &tree, &comments, &out)?;
    Ok(out)
}

fn fail(message: &str) -> SyntaxError {
    SyntaxError { message: message.into(), span: Span::default() }
}

/// The formatted text must be the same program with the same comments, or
/// the formatter has a bug and the source is better left as it was.
fn check(src: &[u8], tree: &Block, comments: &[Comment], out: &str) -> Result<(), SyntaxError> {
    let again = parse(out.as_bytes()).map_err(|e| fail(&format!("formatting broke the program: {e}")))?;
    if shape(tree) != shape(&again) {
        return Err(fail("formatting would change the program"));
    }
    let toks = tokens(out.as_bytes())?;
    let mut before: Vec<String> = comments.iter().map(|c| text(&src[c.start as usize..c.end as usize])).collect();
    let mut after: Vec<String> =
        self::comments(out.as_bytes(), &toks).iter().map(|c| text(&out.as_bytes()[c.start as usize..c.end as usize])).collect();
    before.sort();
    after.sort();
    if before != after {
        return Err(fail("formatting would lose a comment"));
    }
    Ok(())
}

/// The tree with every position left out, to compare two parses.
fn shape(b: &Block) -> String {
    let full = format!("{b:?}");
    let mut out = String::with_capacity(full.len());
    let mut rest = full.as_str();
    while let Some(i) = rest.find("span: Span {") {
        out.push_str(&rest[..i]);
        let close = rest[i..].find('}').map_or(rest.len(), |j| i + j + 1);
        rest = &rest[close..];
    }
    out.push_str(rest);
    out
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn tokens(src: &[u8]) -> Result<Vec<(Tok, Span)>, SyntaxError> {
    let mut lx = Lexer::new(src);
    let mut out = Vec::new();
    loop {
        let (t, s) = lx.next_token()?;
        let eof = t == Tok::Eof;
        out.push((t, s));
        if eof {
            return Ok(out);
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Comment {
    start: u32,
    end: u32,
}

/// The comments are what isn't space between one token and the next.
fn comments(src: &[u8], toks: &[(Tok, Span)]) -> Vec<Comment> {
    let mut out = Vec::new();
    let mut from = if src.first() == Some(&b'#') { src.iter().position(|&c| c == b'\n').unwrap_or(src.len()) } else { 0 };
    for (_, s) in toks {
        let mut i = from;
        let to = s.start as usize;
        while i < to {
            if src[i] == b'-' && src.get(i + 1) == Some(&b'-') {
                let start = i;
                i += 2;
                match long_level(&src[i..to]) {
                    Some(level) => {
                        let close = format!("]{}]", "=".repeat(level));
                        let body = i + level + 2;
                        i = find(&src[body..to], close.as_bytes()).map_or(to, |j| body + j + close.len());
                    }
                    None => {
                        while i < to && src[i] != b'\n' {
                            i += 1;
                        }
                    }
                }
                let mut end = i;
                while end > start && matches!(src[end - 1], b' ' | b'\t' | b'\r') {
                    end -= 1;
                }
                out.push(Comment { start: start as u32, end: end as u32 });
            } else {
                i += 1;
            }
        }
        from = s.end as usize;
    }
    out
}

/// The level of a long bracket opening `s`: `[[` is 0, `[==[` is 2.
fn long_level(s: &[u8]) -> Option<usize> {
    if s.first() != Some(&b'[') {
        return None;
    }
    let eq = s[1..].iter().take_while(|&&c| c == b'=').count();
    (s.get(1 + eq) == Some(&b'[')).then_some(eq)
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

struct Printer<'a> {
    src: &'a [u8],
    /// Where each line break is, to tell which line a place is on.
    lines: Vec<u32>,
    style: &'a Style,
    toks: &'a [(Tok, Span)],
    comments: &'a [Comment],
    /// The first comment not yet written.
    next: usize,
    level: usize,
    /// Nothing written yet in this block, so no blank line goes first.
    fresh: bool,
    /// Where the last statement or comment written ended in the source.
    last_end: u32,
    /// Lists stay on one line, to see whether something fits.
    flat: bool,
}

impl Printer<'_> {
    fn pad(&self) -> String {
        " ".repeat(self.level * self.style.indent)
    }

    fn col(&self) -> usize {
        self.level * self.style.indent
    }

    fn line_of(&self, at: u32) -> usize {
        self.lines.partition_point(|&n| n < at)
    }

    fn blank_before(&mut self, at: u32) -> &'static str {
        let gap = &self.src[(self.last_end as usize).min(self.src.len())..(at as usize).min(self.src.len())];
        let blank = !self.fresh && gap.iter().filter(|&&c| c == b'\n').count() >= 2;
        self.fresh = false;
        if blank {
            "\n"
        } else {
            ""
        }
    }

    /// Lines for the comments before `at`, at this level.
    fn flush(&mut self, at: u32) -> String {
        let mut out = String::new();
        while let Some(c) = self.comments.get(self.next).copied().filter(|c| c.start < at) {
            self.next += 1;
            out.push_str(self.blank_before(c.start));
            out.push_str(&self.pad());
            out.push_str(&text(&self.src[c.start as usize..c.end as usize]));
            out.push('\n');
            self.last_end = c.end;
        }
        out
    }

    /// ` -- why`, for a comment on the line where `end` is with nothing but a
    /// separator between them.
    fn trailing(&mut self, end: u32) -> String {
        let mut i = self.toks.partition_point(|(_, s)| s.start < end);
        if matches!(self.toks.get(i), Some((Tok::Comma | Tok::Semicolon, _))) {
            i += 1;
        }
        let before = self.toks.get(i).map_or(u32::MAX, |(_, s)| s.start);
        match self.comments.get(self.next).copied() {
            Some(c)
                if c.start >= end
                    && c.start < before
                    && self.line_of(c.start) == self.line_of(end.saturating_sub(1))
                    && !c_multiline(self.src, c) =>
            {
                self.next += 1;
                self.last_end = c.end;
                format!(" {}", text(&self.src[c.start as usize..c.end as usize]))
            }
            _ => String::new(),
        }
    }

    fn has_comment(&self, span: Span) -> bool {
        let rest = &self.comments[self.next..];
        rest.get(rest.partition_point(|c| c.start < span.start)).is_some_and(|c| c.start < span.end)
    }

    /// Where the token closing a block starts: `end`, `else`, `elseif`, `until` or the end of input.
    fn closer(&self, b: &Block) -> u32 {
        let after = if b.stats.is_empty() { b.span.start } else { b.span.end };
        self.toks
            .iter()
            .find(|(t, s)| s.start >= after && matches!(t, Tok::End | Tok::Else | Tok::ElseIf | Tok::Until | Tok::Eof))
            .map_or(self.src.len() as u32, |(_, s)| s.start)
    }

    /// A block's lines, one level in from the caller.
    fn body(&mut self, b: &Block) -> String {
        self.level += 1;
        let close = self.closer(b);
        let out = self.block(b, close);
        self.level -= 1;
        out
    }

    fn block(&mut self, b: &Block, close: u32) -> String {
        let fresh = std::mem::replace(&mut self.fresh, true);
        let mut out = String::new();
        for s in &b.stats {
            out.push_str(&self.flush(s.span.start));
            out.push_str(self.blank_before(s.span.start));
            out.push_str(&self.pad());
            let line = self.stat(s);
            // A statement starting with `(` would join the line before it.
            if line.starts_with('(') {
                out.push(';');
            }
            out.push_str(&line);
            self.last_end = s.span.end;
            out.push_str(&self.trailing(s.span.end));
            out.push('\n');
        }
        out.push_str(&self.flush(close));
        self.fresh = fresh && b.stats.is_empty();
        out
    }

    fn stat(&mut self, s: &Stat) -> String {
        let col = self.col();
        match &s.kind {
            StatKind::Local { names, values } => {
                let head = format!("local {}", names_list(names));
                self.assign(head, values, col)
            }
            StatKind::LocalFunction { name, func } => self.func(&format!("local function {}", text(name)), func, false),
            StatKind::Assign { targets, values } => {
                let mut head = String::new();
                for (i, t) in targets.iter().enumerate() {
                    if i > 0 {
                        head.push_str(", ");
                    }
                    let c = col + head.len();
                    head.push_str(&self.expr(t, c));
                }
                self.assign(head, values, col)
            }
            StatKind::Function { path, method, func } => {
                let mut name = path.iter().map(|p| text(p)).collect::<Vec<_>>().join(".");
                if let Some(m) = method {
                    name.push(':');
                    name.push_str(&text(m));
                }
                self.func(&format!("function {name}"), func, method.is_some())
            }
            StatKind::Call(e) => self.expr(e, col),
            StatKind::Do(b) => format!("do\n{}{}end", self.body(b), self.pad()),
            StatKind::While { cond, body } => {
                let c = self.expr(cond, col + 6);
                format!("while {c} do\n{}{}end", self.body(body), self.pad())
            }
            StatKind::Repeat { body, cond } => {
                let b = self.body(body);
                let c = self.expr(cond, col + 6);
                format!("repeat\n{b}{}until {c}", self.pad())
            }
            StatKind::If { arms, orelse } => {
                let mut out = String::new();
                for (i, (cond, body)) in arms.iter().enumerate() {
                    let kw = if i == 0 { "if" } else { "elseif" };
                    if i > 0 {
                        out.push_str(&self.pad());
                    }
                    let c = self.expr(cond, col + kw.len() + 1);
                    out.push_str(&format!("{kw} {c} then\n{}", self.body(body)));
                }
                if let Some(b) = orelse {
                    out.push_str(&format!("{}else\n{}", self.pad(), self.body(b)));
                }
                out.push_str(&self.pad());
                out.push_str("end");
                out
            }
            StatKind::NumFor { var, start, limit, step, body } => {
                let mut head = format!("for {} = ", text(var));
                let c = col + head.len();
                head.push_str(&self.expr(start, c));
                head.push_str(", ");
                let c = col + head.len();
                head.push_str(&self.expr(limit, c));
                if let Some(st) = step {
                    head.push_str(", ");
                    let c = col + head.len();
                    head.push_str(&self.expr(st, c));
                }
                format!("{head} do\n{}{}end", self.body(body), self.pad())
            }
            StatKind::GenFor { names, exprs, body } => {
                let head = format!("for {} in ", names_list(names));
                let list = self.list(exprs, col + head.len());
                format!("{head}{list} do\n{}{}end", self.body(body), self.pad())
            }
            StatKind::Return(values) => {
                if values.is_empty() {
                    "return".into()
                } else {
                    format!("return {}", self.list(values, col + 7))
                }
            }
            StatKind::Break => "break".into(),
        }
    }

    fn assign(&mut self, head: String, values: &[Expr], col: usize) -> String {
        if values.is_empty() {
            return head;
        }
        let at = col + head.len() + 3;
        format!("{head} = {}", self.list(values, at))
    }

    /// `a, b, c` for a statement's expressions, each laid out from its column.
    fn list(&mut self, es: &[Expr], mut col: usize) -> String {
        let mut out = String::new();
        for (i, e) in es.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
                col += 2;
            }
            let s = self.expr(e, col);
            col = last_width(&s, col);
            out.push_str(&s);
        }
        out
    }

    /// A function from `head` on; a method's `self` is implied by its `:`.
    fn func(&mut self, head: &str, f: &FuncBody, method: bool) -> String {
        let mut params: Vec<String> = f.params.iter().skip(method as usize).map(|p| text(p)).collect();
        if f.vararg {
            params.push("...".into());
        }
        let head = format!("{head}({})", params.join(", "));
        if f.body.stats.is_empty() && !self.has_comment(f.span) {
            return format!("{head} end");
        }
        format!("{head}\n{}{}end", self.body(&f.body), self.pad())
    }

    /// One line if it fits from `col` and holds no comment or function body.
    fn try_flat(&mut self, e: &Expr, col: usize) -> Option<String> {
        if self.has_comment(e.span) {
            return None;
        }
        let saved = (self.next, self.fresh, self.last_end, self.flat);
        self.flat = true;
        let s = self.expr(e, col);
        (self.next, self.fresh, self.last_end, self.flat) = saved;
        (!s.contains('\n') && col + s.chars().count() <= self.style.width).then_some(s)
    }

    fn expr(&mut self, e: &Expr, col: usize) -> String {
        match &e.kind {
            ExprKind::Nil => "nil".into(),
            ExprKind::True => "true".into(),
            ExprKind::False => "false".into(),
            ExprKind::VarArg => "...".into(),
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) => {
                text(&self.src[e.span.start as usize..e.span.end as usize])
            }
            ExprKind::Name(n) => text(n),
            ExprKind::Binary(op, l, r) => {
                let ls = self.expr(l, col);
                let o = binop(*op);
                let rcol = last_width(&ls, col) + o.len() + 2;
                let rs = self.expr(r, rcol);
                format!("{ls} {o} {rs}")
            }
            ExprKind::Unary(op, x) => {
                let o = match op {
                    UnOp::Neg => "-",
                    UnOp::Not => "not ",
                    UnOp::Len => "#",
                };
                let xs = self.expr(x, col + o.len());
                // `- -x` must not become `--x`, a comment.
                if *op == UnOp::Neg && xs.starts_with('-') {
                    format!("- {xs}")
                } else {
                    format!("{o}{xs}")
                }
            }
            ExprKind::Paren(x) => format!("({})", self.expr(x, col + 1)),
            ExprKind::Field(o, name) => {
                let os = self.expr(o, col);
                format!("{os}.{}", text(name))
            }
            ExprKind::Index(o, k) => {
                let os = self.expr(o, col);
                let kc = last_width(&os, col) + 1;
                let ks = self.expr(k, kc);
                format!("{os}[{ks}]")
            }
            ExprKind::Call(f, args) => {
                let fs = self.expr(f, col);
                let at = last_width(&fs, col);
                let a = self.args(args, at, e.span.end);
                format!("{fs}{a}")
            }
            ExprKind::Method(o, name, args) => {
                let os = self.expr(o, col);
                let head = format!("{os}:{}", text(name));
                let at = last_width(&head, col);
                let a = self.args(args, at, e.span.end);
                format!("{head}{a}")
            }
            ExprKind::Function(f) => self.func("function", f, false),
            ExprKind::Table(fields) => self.table(fields, e.span, col),
        }
    }

    /// `(a, b)` from `col`: on one line if it fits, else hugging a last table
    /// or function, else one argument a line.
    fn args(&mut self, args: &[Expr], col: usize, end: u32) -> String {
        if args.is_empty() {
            return "()".into();
        }
        let mut flat = Vec::new();
        let mut c = col + 1;
        for a in args {
            match self.try_flat(a, c) {
                Some(s) => {
                    c += s.chars().count() + 2;
                    flat.push(s);
                }
                None => break,
            }
        }
        if flat.len() == args.len() && c - 2 < self.style.width || self.flat {
            if flat.len() < args.len() {
                // Only reached when a caller wants one line and this can't be.
                return format!("({})", args.iter().map(|a| self.expr(a, col)).collect::<Vec<_>>().join(", "));
            }
            return format!("({})", flat.join(", "));
        }
        let last = args.last().map(|a| &a.kind);
        if flat.len() + 1 >= args.len() && matches!(last, Some(ExprKind::Table(_) | ExprKind::Function(_))) {
            let mut head = String::from("(");
            for s in &flat[..args.len() - 1] {
                head.push_str(s);
                head.push_str(", ");
            }
            let lc = col + head.chars().count();
            if lc < self.style.width {
                let ls = self.expr(&args[args.len() - 1], lc);
                return format!("{head}{ls})");
            }
        }
        self.level += 1;
        let fresh = std::mem::replace(&mut self.fresh, true);
        let mut out = String::from("(\n");
        for (i, a) in args.iter().enumerate() {
            out.push_str(&self.flush(a.span.start));
            out.push_str(&self.pad());
            let s = self.expr(a, self.col());
            out.push_str(&s);
            self.last_end = a.span.end;
            if i + 1 < args.len() {
                out.push(',');
            }
            out.push_str(&self.trailing(a.span.end));
            out.push('\n');
        }
        out.push_str(&self.flush(end.saturating_sub(1)));
        self.level -= 1;
        self.fresh = fresh;
        out.push_str(&self.pad());
        out.push(')');
        out
    }

    fn field(&mut self, f: &TableField, col: usize) -> String {
        match f {
            TableField::Positional(v) => self.expr(v, col),
            TableField::Named(n, v) => {
                let head = format!("{} = ", text(n));
                let vs = self.expr(v, col + head.len());
                format!("{head}{vs}")
            }
            TableField::Keyed(k, v) => {
                let ks = self.expr(k, col + 1);
                let vc = last_width(&ks, col + 1) + 4;
                let vs = self.expr(v, vc);
                format!("[{ks}] = {vs}")
            }
        }
    }

    fn table(&mut self, fields: &[TableField], span: Span, col: usize) -> String {
        if fields.is_empty() && !self.has_comment(span) {
            return "{}".into();
        }
        if !self.has_comment(span) {
            let saved = (self.next, self.fresh, self.last_end, self.flat);
            self.flat = true;
            let mut parts = Vec::new();
            let mut c = col + 1;
            for f in fields {
                let s = self.field(f, c);
                c += s.chars().count() + 2;
                parts.push(s);
            }
            (self.next, self.fresh, self.last_end, self.flat) = saved;
            let s = format!("{{{}}}", parts.join(", "));
            if self.flat || !s.contains('\n') && col + s.chars().count() <= self.style.width {
                return s;
            }
        }
        self.level += 1;
        let fresh = std::mem::replace(&mut self.fresh, true);
        let mut out = String::from("{\n");
        for f in fields {
            let (start, end) = field_span(f);
            out.push_str(&self.flush(start));
            out.push_str(&self.pad());
            let s = self.field(f, self.col());
            out.push_str(&s);
            out.push(',');
            self.last_end = end;
            out.push_str(&self.trailing(end));
            out.push('\n');
        }
        out.push_str(&self.flush(span.end.saturating_sub(1)));
        self.level -= 1;
        self.fresh = fresh;
        out.push_str(&self.pad());
        out.push('}');
        out
    }
}

/// A long comment that runs over lines can't sit at a line's end.
fn c_multiline(src: &[u8], c: Comment) -> bool {
    src[c.start as usize..c.end as usize].contains(&b'\n')
}

fn field_span(f: &TableField) -> (u32, u32) {
    match f {
        TableField::Positional(v) | TableField::Named(_, v) => (v.span.start, v.span.end),
        TableField::Keyed(k, v) => (k.span.start, v.span.end),
    }
}

fn names_list(names: &[Vec<u8>]) -> String {
    names.iter().map(|n| text(n)).collect::<Vec<_>>().join(", ")
}

/// The column after `s` laid out from `col`: its last line's width.
fn last_width(s: &str, col: usize) -> usize {
    match s.rfind('\n') {
        Some(i) => s[i + 1..].chars().count(),
        None => col + s.chars().count(),
    }
}

fn binop(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Mod => "%",
        BinOp::Pow => "^",
        BinOp::Concat => "..",
        BinOp::Eq => "==",
        BinOp::Ne => "~=",
        BinOp::Lt => "<",
        BinOp::Le => "<=",
        BinOp::Gt => ">",
        BinOp::Ge => ">=",
        BinOp::And => "and",
        BinOp::Or => "or",
    }
}
