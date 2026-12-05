use crate::opcode::*;
use crate::proto::{Const, LocalInfo, Proto, UpvalDesc};
use lantern_syntax::ast::*;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompileError {
    pub message: String,
    pub line: u32,
}

type CResult<T> = Result<T, CompileError>;

pub const MAX_LOCALS: usize = 200;
pub const MAX_UPVALS: usize = 255;
/// Registers 250..255 are kept free so instruction operands never overflow.
const MAX_REGS: usize = 250;
/// Positional table entries flushed per SetList.
const LIST_BATCH: usize = 50;

#[derive(Clone, Copy, Debug)]
enum Key {
    K(u8),
    R(u8),
    I(u8),
}

/// Where an expression's value is, before it has been put in a register.
#[derive(Clone, Copy, Debug)]
enum Desc {
    Nil,
    True,
    False,
    Int(i64),
    Float(f64),
    Str(u32),
    Local(u8),
    Upval(u8),
    Global(u32),
    Indexed(u8, Key),
    /// Instruction at pc whose A operand is still to be chosen.
    Reloc(usize),
    NonReloc(u8),
    /// Call or VarArg instruction at pc; its result count is still to be
    /// chosen. Both keep the count in C (count + 1, 0 = all) and results at A.
    Call(usize),
}

#[derive(Hash, PartialEq, Eq)]
enum ConstKey {
    Int(i64),
    Float(u64),
    Str(Rc<[u8]>),
}

struct LocalVar {
    name: Vec<u8>,
    reg: u8,
    /// Index of this variable's entry in `FuncState::locals`.
    info: usize,
}

struct BlockScope {
    nactvar: usize,
    is_loop: bool,
    breaks: Vec<usize>,
    /// A local declared in this block is captured by a closure.
    has_upval: bool,
    /// Some block nested inside this one had a captured local.
    inner_upval: bool,
}

struct FuncState {
    code: Vec<u32>,
    lines: Vec<u32>,
    consts: Vec<Const>,
    const_map: HashMap<ConstKey, u32>,
    protos: Vec<Rc<Proto>>,
    upvals: Vec<UpvalDesc>,
    nparams: u8,
    vararg: bool,
    max_stack: usize,
    actvars: Vec<LocalVar>,
    locals: Vec<LocalInfo>,
    blocks: Vec<BlockScope>,
    free_reg: usize,
    name: Option<String>,
    line_defined: u32,
}

impl FuncState {
    fn new(name: Option<String>, line: u32) -> Self {
        FuncState {
            code: Vec::new(),
            lines: Vec::new(),
            consts: Vec::new(),
            const_map: HashMap::new(),
            protos: Vec::new(),
            upvals: Vec::new(),
            nparams: 0,
            vararg: false,
            max_stack: 2,
            actvars: Vec::new(),
            locals: Vec::new(),
            blocks: Vec::new(),
            free_reg: 0,
            name,
            line_defined: line,
        }
    }
}

pub struct Compiler {
    funcs: Vec<FuncState>,
    chunk: Rc<str>,
    line: u32,
}

/// Compiles a parsed chunk. `chunk` names the source in error positions.
pub fn compile(block: &Block, chunk: &str) -> CResult<Rc<Proto>> {
    let mut c = Compiler { funcs: vec![FuncState::new(None, 0)], chunk: Rc::from(chunk), line: 1 };
    c.fs().vararg = true;
    c.open_block(false);
    c.block_stats(block)?;
    c.close_block()?;
    c.emit(abc(Op::Return0, 0, 1, 0));
    let fs = c.funcs.pop().unwrap();
    Ok(c.finish(fs))
}

/// The default chunk name: `[string "<first line>"]`.
pub fn default_chunk_name(src: &[u8]) -> String {
    let first_end = src.iter().position(|&b| b == b'\n').unwrap_or(src.len());
    let mut first = &src[..first_end];
    let mut cut = first_end < src.len();
    if first.len() > 45 {
        let mut n = 45;
        while n > 0 && (first[n] & 0xC0) == 0x80 {
            n -= 1;
        }
        first = &first[..n];
        cut = true;
    }
    let text = String::from_utf8_lossy(first);
    let text = text.trim_end();
    if cut {
        format!("[string \"{text}...\"]")
    } else {
        format!("[string \"{text}\"]")
    }
}

fn is_number_literal(e: &Expr) -> Option<Desc> {
    match &e.kind {
        ExprKind::Int(i) => Some(Desc::Int(*i)),
        ExprKind::Float(f) => Some(Desc::Float(*f)),
        ExprKind::Unary(UnOp::Neg, inner) => match inner.kind {
            ExprKind::Int(i) => Some(Desc::Int(i.wrapping_neg())),
            ExprKind::Float(f) => Some(Desc::Float(-f)),
            _ => None,
        },
        _ => None,
    }
}

fn small_int(e: &Expr) -> Option<i64> {
    match is_number_literal(e) {
        Some(Desc::Int(i)) if (-128..=127).contains(&i) => Some(i),
        _ => None,
    }
}

fn is_cond(e: &Expr) -> bool {
    matches!(
        e.kind,
        ExprKind::Binary(BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge, ..)
            | ExprKind::Unary(UnOp::Not, _)
    )
}

impl Compiler {
    fn fs(&mut self) -> &mut FuncState {
        self.funcs.last_mut().unwrap()
    }

    fn err<T>(&self, msg: impl Into<String>) -> CResult<T> {
        Err(CompileError { message: msg.into(), line: self.line })
    }

    fn finish(&self, mut fs: FuncState) -> Rc<Proto> {
        let end = fs.code.len() as u32;
        for l in fs.locals.iter_mut().filter(|l| l.end == u32::MAX) {
            l.end = end;
        }
        Rc::new(Proto {
            locals: fs.locals,
            code: fs.code,
            lines: fs.lines,
            consts: fs.consts,
            protos: fs.protos,
            upvals: fs.upvals,
            nparams: fs.nparams,
            is_vararg: fs.vararg,
            max_stack: fs.max_stack.min(255) as u8,
            chunk: self.chunk.clone(),
            name: fs.name,
            line_defined: fs.line_defined,
        })
    }

    fn emit(&mut self, i: u32) -> usize {
        let line = self.line;
        let fs = self.fs();
        fs.code.push(i);
        fs.lines.push(line);
        fs.code.len() - 1
    }

    fn pc(&mut self) -> usize {
        self.fs().code.len()
    }

    fn emit_jump(&mut self) -> usize {
        self.emit(sjump(Op::Jmp, 0))
    }

    fn patch_jump(&mut self, at: usize, target: usize) -> CResult<()> {
        let off = target as i64 - (at as i64 + 1);
        if off.abs() > MAX_SJ as i64 {
            return self.err("control structure too long");
        }
        self.fs().code[at] = sjump(Op::Jmp, off as i32);
        Ok(())
    }

    fn patch_here(&mut self, list: Vec<usize>) -> CResult<()> {
        let here = self.pc();
        for j in list {
            self.patch_jump(j, here)?;
        }
        Ok(())
    }

    fn jump_back(&mut self, target: usize) -> CResult<()> {
        let j = self.emit_jump();
        self.patch_jump(j, target)
    }

    // ---- registers ----

    fn nvarstack(&mut self) -> usize {
        self.fs().actvars.len()
    }

    fn reserve(&mut self, n: usize) -> CResult<()> {
        let fs = self.fs();
        fs.free_reg += n;
        if fs.free_reg > MAX_REGS {
            return self.err("function or expression needs too many registers");
        }
        if fs.free_reg > fs.max_stack {
            fs.max_stack = fs.free_reg;
        }
        Ok(())
    }

    fn free_reg(&mut self, r: u8) {
        let r = r as usize;
        if r >= self.nvarstack() {
            let fs = self.fs();
            fs.free_reg -= 1;
            debug_assert_eq!(r, fs.free_reg, "register freed out of order");
        }
    }

    fn free_desc(&mut self, d: Desc) {
        if let Desc::NonReloc(r) = d {
            self.free_reg(r);
        }
    }

    fn free_two(&mut self, d1: Desc, d2: Desc) {
        match (d1, d2) {
            (Desc::NonReloc(r1), Desc::NonReloc(r2)) => {
                if r1 > r2 {
                    self.free_reg(r1);
                    self.free_reg(r2);
                } else {
                    self.free_reg(r2);
                    self.free_reg(r1);
                }
            }
            _ => {
                self.free_desc(d1);
                self.free_desc(d2);
            }
        }
    }

    // ---- constants ----

    fn add_const(&mut self, key: ConstKey, c: Const) -> CResult<u32> {
        if let Some(&i) = self.fs().const_map.get(&key) {
            return Ok(i);
        }
        let fs = self.fs();
        let i = fs.consts.len() as u32;
        if i >= 65536 {
            return self.err("too many constants");
        }
        fs.consts.push(c);
        fs.const_map.insert(key, i);
        Ok(i)
    }

    fn str_const(&mut self, s: &[u8]) -> CResult<u32> {
        let rc: Rc<[u8]> = Rc::from(s);
        self.add_const(ConstKey::Str(rc.clone()), Const::Str(rc))
    }

    fn num_const(&mut self, d: Desc) -> CResult<u32> {
        match d {
            Desc::Int(i) => self.add_const(ConstKey::Int(i), Const::Int(i)),
            Desc::Float(f) => self.add_const(ConstKey::Float(f.to_bits()), Const::Float(f)),
            _ => unreachable!(),
        }
    }

    // ---- scopes ----

    fn open_block(&mut self, is_loop: bool) {
        let nactvar = self.fs().actvars.len();
        self.fs().blocks.push(BlockScope { nactvar, is_loop, breaks: Vec::new(), has_upval: false, inner_upval: false });
    }

    /// Ends a scope: closes captured locals and patches breaks for loops.
    fn close_block(&mut self) -> CResult<()> {
        let bl = self.fs().blocks.pop().unwrap();
        let level = bl.nactvar;
        let captured = bl.has_upval || bl.inner_upval;
        if bl.has_upval && !bl.is_loop {
            self.emit(abc(Op::Close, level, 0, 0));
        }
        if bl.is_loop {
            self.patch_here(bl.breaks)?;
            if captured {
                self.emit(abc(Op::Close, level, 0, 0));
            }
        }
        if captured {
            if let Some(parent) = self.fs().blocks.last_mut() {
                parent.inner_upval = true;
            }
        }
        self.drop_locals(level);
        Ok(())
    }

    fn add_local(&mut self, name: Vec<u8>) -> CResult<u8> {
        let fs = self.fs();
        if fs.actvars.len() >= MAX_LOCALS {
            return self.err(format!("too many local variables (limit is {MAX_LOCALS})"));
        }
        let reg = fs.actvars.len() as u8;
        let info = fs.locals.len();
        fs.locals.push(LocalInfo { name: name.clone(), reg, start: fs.code.len() as u32, end: u32::MAX });
        fs.actvars.push(LocalVar { name, reg, info });
        Ok(reg)
    }

    /// Ends the locals above `level`, recording where they stopped being live.
    fn drop_locals(&mut self, level: usize) {
        let fs = self.fs();
        let pc = fs.code.len() as u32;
        for v in fs.actvars.drain(level..) {
            fs.locals[v.info].end = pc;
        }
        fs.free_reg = level;
    }

    fn resolve(&mut self, name: &[u8]) -> CResult<Desc> {
        let top = self.funcs.len() - 1;
        self.resolve_in(top, name)
    }

    fn resolve_in(&mut self, fi: usize, name: &[u8]) -> CResult<Desc> {
        let fs = &self.funcs[fi];
        if let Some(v) = fs.actvars.iter().rev().find(|v| v.name == name) {
            return Ok(Desc::Local(v.reg));
        }
        if let Some(i) = fs.upvals.iter().position(|u| u.name == name) {
            return Ok(Desc::Upval(i as u8));
        }
        if fi == 0 {
            let k = self.str_const_in(0, name)?;
            return Ok(Desc::Global(k));
        }
        let (in_stack, index) = match self.resolve_in(fi - 1, name)? {
            Desc::Local(reg) => {
                let parent = &mut self.funcs[fi - 1];
                if let Some(b) = parent.blocks.iter_mut().rev().find(|b| b.nactvar <= reg as usize) {
                    b.has_upval = true;
                }
                (true, reg)
            }
            Desc::Upval(i) => (false, i),
            Desc::Global(_) => {
                let k = self.str_const_in(fi, name)?;
                return Ok(Desc::Global(k));
            }
            _ => unreachable!(),
        };
        let fs = &mut self.funcs[fi];
        if fs.upvals.len() >= MAX_UPVALS {
            return self.err(format!("too many upvalues (limit is {MAX_UPVALS})"));
        }
        fs.upvals.push(UpvalDesc { in_stack, index, name: name.to_vec() });
        Ok(Desc::Upval((fs.upvals.len() - 1) as u8))
    }

    fn str_const_in(&mut self, fi: usize, s: &[u8]) -> CResult<u32> {
        let rc: Rc<[u8]> = Rc::from(s);
        let fs = &mut self.funcs[fi];
        if let Some(&i) = fs.const_map.get(&ConstKey::Str(rc.clone())) {
            return Ok(i);
        }
        let i = fs.consts.len() as u32;
        if i >= 65536 {
            return self.err("too many constants");
        }
        fs.consts.push(Const::Str(rc.clone()));
        fs.const_map.insert(ConstKey::Str(rc), i);
        Ok(i)
    }

    // ---- statements ----

    fn block_stats(&mut self, b: &Block) -> CResult<()> {
        for s in &b.stats {
            self.statement(s)?;
            let n = self.nvarstack();
            self.fs().free_reg = n;
        }
        Ok(())
    }

    fn scoped_block(&mut self, b: &Block) -> CResult<()> {
        self.open_block(false);
        self.block_stats(b)?;
        self.close_block()
    }

    fn statement(&mut self, s: &Stat) -> CResult<()> {
        self.line = s.span.line;
        match &s.kind {
            StatKind::Local { names, values } => {
                let base = self.fs().free_reg;
                self.explist_adjust(values, names.len())?;
                for (i, n) in names.iter().enumerate() {
                    let r = self.add_local(n.clone())?;
                    debug_assert_eq!(r as usize, base + i);
                }
            }
            StatKind::LocalFunction { name, func } => {
                let r = self.add_local(name.clone())?;
                self.reserve(1)?;
                self.function(func, r)?;
            }
            StatKind::Function { path, method, func } => {
                let first = self.resolve(&path[0])?;
                let fields: Vec<&Name> = path[1..].iter().chain(method.iter()).collect();
                if fields.is_empty() {
                    let r = self.fs().free_reg as u8;
                    self.reserve(1)?;
                    self.function(func, r)?;
                    self.store(first, Desc::NonReloc(r))?;
                } else {
                    let mut t = self.to_any_reg(first)?;
                    for (i, part) in fields.iter().enumerate() {
                        let key = self.field_key(part)?;
                        if i + 1 == fields.len() {
                            let v = self.fs().free_reg as u8;
                            self.reserve(1)?;
                            self.function(func, v)?;
                            self.store(Desc::Indexed(t, key), Desc::NonReloc(v))?;
                        } else {
                            let d = self.discharge(Desc::Indexed(t, key))?;
                            t = self.to_any_reg(d)?;
                        }
                    }
                }
            }
            StatKind::Call(e) => {
                let d = self.expr(e)?;
                if let Desc::Call(pc) = d {
                    self.set_returns(pc, 0);
                }
            }
            StatKind::Assign { targets, values } => self.assign(targets, values)?,
            StatKind::Do(b) => self.scoped_block(b)?,
            StatKind::While { cond, body } => {
                let start = self.pc();
                let exit = self.cond_jump(cond, false)?;
                self.open_block(true);
                self.block_stats(body)?;
                self.close_loop_body()?;
                self.jump_back(start)?;
                self.patch_here(exit)?;
                self.close_block()?;
            }
            StatKind::Repeat { body, cond } => {
                let start = self.pc();
                self.open_block(true);
                self.open_block(false);
                self.block_stats(body)?;
                self.line = cond.span.line;
                let captured = {
                    let b = self.fs().blocks.last().unwrap();
                    b.has_upval || b.inner_upval
                };
                if captured {
                    let level = self.fs().blocks.last().unwrap().nactvar;
                    let d = self.expr(cond)?;
                    let r = self.to_any_reg(d)?;
                    self.emit(abc(Op::Close, level, 0, 0));
                    self.emit(abc(Op::Test, r as usize, 0, 0));
                    self.jump_back(start)?;
                } else {
                    let back = self.cond_jump(cond, false)?;
                    for j in back {
                        self.patch_jump(j, start)?;
                    }
                }
                let inner = self.fs().blocks.pop().unwrap();
                if inner.has_upval || inner.inner_upval {
                    self.fs().blocks.last_mut().unwrap().inner_upval = true;
                }
                self.close_block()?;
            }
            StatKind::If { arms, orelse } => {
                let mut ends = Vec::new();
                let n = arms.len();
                for (i, (cond, body)) in arms.iter().enumerate() {
                    self.line = cond.span.line;
                    let next = self.cond_jump(cond, false)?;
                    self.scoped_block(body)?;
                    if i + 1 < n || orelse.is_some() {
                        ends.push(self.emit_jump());
                    }
                    self.patch_here(next)?;
                }
                if let Some(b) = orelse {
                    self.scoped_block(b)?;
                }
                self.patch_here(ends)?;
            }
            StatKind::NumFor { var, start, limit, step, body } => {
                let line = self.line;
                self.open_block(true);
                let base = self.fs().free_reg;
                let d = self.expr(start)?;
                self.to_next_reg(d)?;
                let d = self.expr(limit)?;
                self.to_next_reg(d)?;
                match step {
                    Some(st) => {
                        let d = self.expr(st)?;
                        self.to_next_reg(d)?;
                    }
                    None => {
                        let r = self.fs().free_reg;
                        self.reserve(1)?;
                        self.emit(asbx(Op::LoadI, r, 1));
                    }
                }
                for n in [&b"(for state)"[..], b"(for state)", b"(for state)"] {
                    self.add_local(n.to_vec())?;
                }
                self.line = line;
                let prep = self.emit(abx(Op::ForPrep, base, 0));
                self.open_block(false);
                self.add_local(var.clone())?;
                self.reserve(1)?;
                self.block_stats(body)?;
                self.close_loop_iteration()?;
                self.line = line;
                let lp = self.pc();
                let back = lp - prep;
                if back > 65535 {
                    return self.err("control structure too long");
                }
                self.emit(abx(Op::ForLoop, base, back));
                self.fs().code[prep] = abx(Op::ForPrep, base, back - 1);
                self.close_block()?;
            }
            StatKind::GenFor { names, exprs, body } => {
                let line = self.line;
                self.open_block(true);
                let base = self.fs().free_reg;
                self.explist_adjust(exprs, 3)?;
                for n in [&b"(for state)"[..], b"(for state)", b"(for state)"] {
                    self.add_local(n.to_vec())?;
                }
                let j = self.emit_jump();
                let body_start = self.pc();
                self.open_block(false);
                for n in names {
                    self.add_local(n.clone())?;
                }
                self.reserve(names.len())?;
                self.block_stats(body)?;
                self.close_loop_iteration()?;
                self.line = line;
                let call = self.pc();
                self.patch_jump(j, call)?;
                // TForCall copies the iterator triple to base+3..base+5 before calling.
                let fs = self.fs();
                fs.max_stack = fs.max_stack.max(base as usize + 6);
                self.emit(abc(Op::TForCall, base, 0, names.len()));
                let back = self.pc() - body_start + 1;
                if back > 65535 {
                    return self.err("control structure too long");
                }
                self.emit(abx(Op::TForLoop, base, back));
                self.close_block()?;
            }
            StatKind::Return(values) => self.ret(values)?,
            StatKind::Break => {
                let fs = self.fs();
                match fs.blocks.iter_mut().rev().find(|b| b.is_loop) {
                    Some(_) => {
                        let j = self.emit_jump();
                        let fs = self.fs();
                        fs.blocks.iter_mut().rev().find(|b| b.is_loop).unwrap().breaks.push(j);
                    }
                    None => return self.err(format!("break outside a loop at line {}", s.span.line)),
                }
            }
        }
        Ok(())
    }

    /// The loop body's inner scope ends: locals go away, captured ones are closed so
    /// every iteration gets fresh variables.
    fn close_loop_iteration(&mut self) -> CResult<()> {
        let bl = self.fs().blocks.pop().unwrap();
        if bl.has_upval || bl.inner_upval {
            self.emit(abc(Op::Close, bl.nactvar, 0, 0));
            self.fs().blocks.last_mut().unwrap().inner_upval = true;
        }
        self.drop_locals(bl.nactvar);
        Ok(())
    }

    fn close_loop_body(&mut self) -> CResult<()> {
        let bl = self.fs().blocks.last().unwrap();
        if bl.has_upval || bl.inner_upval {
            let level = bl.nactvar;
            self.emit(abc(Op::Close, level, 0, 0));
        }
        let level = self.fs().blocks.last().unwrap().nactvar;
        self.drop_locals(level);
        Ok(())
    }

    fn ret(&mut self, values: &[Expr]) -> CResult<()> {
        if values.is_empty() {
            self.emit(abc(Op::Return0, 0, 1, 0));
            return Ok(());
        }
        if values.len() == 1 {
            let d = self.expr(&values[0])?;
            if let Desc::Call(pc) = d {
                self.set_multret(pc);
                let base = a(self.fs().code[pc]);
                self.emit(abc(Op::Return, base, 0, 0));
            } else {
                let r = self.to_any_reg(d)?;
                self.emit(abc(Op::Return1, r as usize, 2, 0));
            }
            return Ok(());
        }
        let base = self.fs().free_reg;
        let n = self.explist_multi(values)?;
        match n {
            Some(n) => self.emit(abc(Op::Return, base, n + 1, 0)),
            None => self.emit(abc(Op::Return, base, 0, 0)),
        };
        Ok(())
    }

    /// Puts every value in consecutive registers; a trailing call keeps all its
    /// results. Returns the count, or None when it is open (to top).
    fn explist_multi(&mut self, exprs: &[Expr]) -> CResult<Option<usize>> {
        for (i, e) in exprs.iter().enumerate() {
            let d = self.expr(e)?;
            if i + 1 == exprs.len() {
                if let Desc::Call(pc) = d {
                    self.set_multret(pc);
                    return Ok(None);
                }
            }
            self.to_next_reg(d)?;
        }
        Ok(Some(exprs.len()))
    }

    /// Puts exactly `n` values in consecutive registers starting at free_reg.
    fn explist_adjust(&mut self, exprs: &[Expr], n: usize) -> CResult<()> {
        let base = self.fs().free_reg;
        for (i, e) in exprs.iter().enumerate() {
            let d = self.expr(e)?;
            if i + 1 == exprs.len() {
                if let Desc::Call(pc) = d {
                    let want = n.saturating_sub(i);
                    self.set_returns(pc, want);
                    break;
                }
            }
            self.to_next_reg(d)?;
        }
        let have = self.fs().free_reg - base;
        if have < n {
            let r = self.fs().free_reg;
            self.emit(abc(Op::LoadNil, r, n - have - 1, 0));
            self.reserve(n - have)?;
        } else if have > n {
            self.fs().free_reg = base + n;
        }
        Ok(())
    }

    fn set_returns(&mut self, pc: usize, n: usize) {
        let fs = self.fs();
        let i = fs.code[pc];
        fs.code[pc] = set_c(i, n + 1);
        fs.free_reg = a(i) + n;
        if fs.free_reg > fs.max_stack {
            fs.max_stack = fs.free_reg;
        }
    }

    fn set_multret(&mut self, pc: usize) {
        let fs = self.fs();
        let i = fs.code[pc];
        fs.code[pc] = set_c(i, 0);
        fs.free_reg = a(i);
    }

    fn assign(&mut self, targets: &[Expr], values: &[Expr]) -> CResult<()> {
        if targets.len() == 1 && values.len() == 1 {
            let t = &targets[0];
            let v = &values[0];
            match &t.kind {
                ExprKind::Name(n) => match self.resolve(n)? {
                    Desc::Local(r) => self.expr_to_reg(v, r)?,
                    d => {
                        let vd = self.expr(v)?;
                        self.store(d, vd)?;
                    }
                },
                _ => {
                    let td = self.target(t, &[])?;
                    let vd = self.expr(v)?;
                    self.store(td, vd)?;
                }
            }
            return Ok(());
        }
        let mut assigned = Vec::new();
        for t in targets {
            if let ExprKind::Name(n) = &t.kind {
                if let Desc::Local(r) = self.resolve(n)? {
                    assigned.push(r);
                }
            }
        }
        let mut descs = Vec::new();
        for t in targets {
            let d = match &t.kind {
                ExprKind::Name(n) => self.resolve(n)?,
                _ => self.target(t, &assigned)?,
            };
            descs.push(d);
        }
        let vbase = self.fs().free_reg;
        self.explist_adjust(values, targets.len())?;
        for (i, d) in descs.iter().enumerate().rev() {
            self.store_nofree(*d, (vbase + i) as u8)?;
        }
        Ok(())
    }

    /// Evaluates an indexed assignment target's table and key.
    fn target(&mut self, t: &Expr, conflicts: &[u8]) -> CResult<Desc> {
        self.line = t.span.line;
        let (obj, key) = match &t.kind {
            ExprKind::Field(o, n) => (o.as_ref(), KeySrc::Name(n)),
            ExprKind::Index(o, k) => (o.as_ref(), KeySrc::Expr(k)),
            _ => return self.err("cannot assign to this expression"),
        };
        let od = self.expr(obj)?;
        let mut tr = self.to_any_reg(od)?;
        if conflicts.contains(&tr) {
            let nr = self.fs().free_reg as u8;
            self.reserve(1)?;
            self.emit(abc(Op::Move, nr as usize, tr as usize, 0));
            tr = nr;
        }
        let k = match key {
            KeySrc::Name(n) => self.field_key(n)?,
            KeySrc::Expr(k) => self.index_key(k)?,
        };
        let k = match k {
            Key::R(r) if conflicts.contains(&r) => {
                let nr = self.fs().free_reg as u8;
                self.reserve(1)?;
                self.emit(abc(Op::Move, nr as usize, r as usize, 0));
                Key::R(nr)
            }
            k => k,
        };
        Ok(Desc::Indexed(tr, k))
    }

    fn field_key(&mut self, name: &[u8]) -> CResult<Key> {
        let k = self.str_const(name)?;
        if k <= 255 {
            Ok(Key::K(k as u8))
        } else {
            let r = self.fs().free_reg;
            self.reserve(1)?;
            self.emit(abx(Op::LoadK, r, k as usize));
            Ok(Key::R(r as u8))
        }
    }

    fn index_key(&mut self, k: &Expr) -> CResult<Key> {
        match &k.kind {
            ExprKind::Str(s) => self.field_key(s),
            ExprKind::Int(i) if (0..=255).contains(i) => Ok(Key::I(*i as u8)),
            _ => {
                let d = self.expr(k)?;
                Ok(Key::R(self.to_any_reg(d)?))
            }
        }
    }

    /// Stores `v` into the variable or field `target`, freeing both.
    fn store(&mut self, target: Desc, v: Desc) -> CResult<()> {
        match target {
            Desc::Local(r) => {
                self.free_desc(v);
                self.to_reg(v, r)?;
            }
            Desc::Upval(u) => {
                let r = self.to_any_reg(v)?;
                self.emit(abc(Op::SetUpval, r as usize, u as usize, 0));
                self.free_reg(r);
            }
            Desc::Global(k) => {
                let r = self.to_any_reg(v)?;
                self.emit(abx(Op::SetGlobal, r as usize, k as usize));
                self.free_reg(r);
            }
            Desc::Indexed(t, key) => {
                let r = self.to_any_reg(v)?;
                self.emit_set(t, key, r);
                self.free_reg(r);
                self.free_key(t, key);
            }
            _ => return self.err("cannot assign to this expression"),
        }
        Ok(())
    }

    fn store_nofree(&mut self, target: Desc, r: u8) -> CResult<()> {
        match target {
            Desc::Local(l) => {
                self.emit(abc(Op::Move, l as usize, r as usize, 0));
            }
            Desc::Upval(u) => {
                self.emit(abc(Op::SetUpval, r as usize, u as usize, 0));
            }
            Desc::Global(k) => {
                self.emit(abx(Op::SetGlobal, r as usize, k as usize));
            }
            Desc::Indexed(t, key) => self.emit_set(t, key, r),
            _ => return self.err("cannot assign to this expression"),
        }
        Ok(())
    }

    fn emit_set(&mut self, t: u8, key: Key, v: u8) {
        let (t, v) = (t as usize, v as usize);
        match key {
            Key::K(k) => self.emit(abc(Op::SetField, t, k as usize, v)),
            Key::R(r) => self.emit(abc(Op::SetTable, t, r as usize, v)),
            Key::I(i) => self.emit(abc(Op::SetIndex, t, i as usize, v)),
        };
    }

    fn free_key(&mut self, t: u8, key: Key) {
        match key {
            Key::R(r) => self.free_two(Desc::NonReloc(t), Desc::NonReloc(r)),
            _ => self.free_reg(t),
        }
    }

    fn function(&mut self, f: &FuncBody, dest: u8) -> CResult<()> {
        let name = f.name.as_ref().map(|n| String::from_utf8_lossy(n).into_owned());
        self.funcs.push(FuncState::new(name, f.span.line));
        let saved_line = self.line;
        self.open_block(false);
        for p in &f.params {
            self.add_local(p.clone())?;
        }
        let np = f.params.len();
        self.fs().nparams = np as u8;
        self.fs().vararg = f.vararg;
        self.reserve(np)?;
        self.block_stats(&f.body)?;
        self.close_block()?;
        self.line = f.span.end_line();
        self.emit(abc(Op::Return0, 0, 1, 0));
        let fs = self.funcs.pop().unwrap();
        let proto = self.finish(fs);
        self.line = saved_line;
        let parent = self.fs();
        parent.protos.push(proto);
        let idx = parent.protos.len() - 1;
        if idx > 65535 {
            return self.err("too many functions");
        }
        self.emit(abx(Op::Closure, dest as usize, idx));
        Ok(())
    }

    // ---- expressions ----

    fn expr(&mut self, e: &Expr) -> CResult<Desc> {
        let saved = self.line;
        self.line = e.span.line;
        let r = self.expr_inner(e);
        self.line = saved;
        r
    }

    fn expr_inner(&mut self, e: &Expr) -> CResult<Desc> {
        Ok(match &e.kind {
            ExprKind::Nil => Desc::Nil,
            ExprKind::True => Desc::True,
            ExprKind::False => Desc::False,
            ExprKind::Int(i) => Desc::Int(*i),
            ExprKind::Float(f) => Desc::Float(*f),
            ExprKind::Str(s) => Desc::Str(self.str_const(s)?),
            ExprKind::Name(n) => self.resolve(n)?,
            ExprKind::VarArg => {
                let r = self.fs().free_reg;
                self.reserve(1)?;
                Desc::Call(self.emit(abc(Op::VarArg, r, 0, 2)))
            }
            ExprKind::Paren(inner) => {
                let d = self.expr(inner)?;
                match d {
                    Desc::Call(pc) => {
                        self.set_returns(pc, 1);
                        Desc::NonReloc(a(self.fs().code[pc]) as u8)
                    }
                    d => d,
                }
            }
            ExprKind::Field(o, n) => {
                let od = self.expr(o)?;
                let t = self.to_any_reg(od)?;
                let k = self.field_key(n)?;
                Desc::Indexed(t, k)
            }
            ExprKind::Index(o, k) => {
                let od = self.expr(o)?;
                let t = self.to_any_reg(od)?;
                let k = self.index_key(k)?;
                Desc::Indexed(t, k)
            }
            ExprKind::Call(f, args) => {
                let base = self.fs().free_reg;
                let fd = self.expr(f)?;
                self.to_next_reg(fd)?;
                self.call_args(base, args)?
            }
            ExprKind::Method(o, name, args) => {
                let od = self.expr(o)?;
                let obj = self.to_any_reg(od)?;
                self.free_desc(Desc::NonReloc(obj));
                let base = self.fs().free_reg;
                self.reserve(2)?;
                let k = self.str_const(name)?;
                if k <= 255 {
                    self.emit(abc(Op::SelfOp, base, obj as usize, k as usize));
                } else {
                    self.emit(abc(Op::Move, base + 1, obj as usize, 0));
                    self.emit(abx(Op::LoadK, base, k as usize));
                    self.emit(abc(Op::GetTable, base, base + 1, base));
                }
                self.call_args(base, args)?
            }
            ExprKind::Function(f) => {
                let r = self.fs().free_reg as u8;
                self.reserve(1)?;
                self.function(f, r)?;
                Desc::NonReloc(r)
            }
            ExprKind::Unary(op, inner) => {
                if *op == UnOp::Neg {
                    if let Some(d) = is_number_literal(e) {
                        return Ok(d);
                    }
                }
                if *op == UnOp::Not && is_cond(inner) {
                    return self.materialize(e);
                }
                let d = self.expr(inner)?;
                let r = self.to_any_reg(d)?;
                self.free_reg(r);
                let o = match op {
                    UnOp::Neg => Op::Unm,
                    UnOp::Not => Op::Not,
                    UnOp::Len => Op::Len,
                };
                Desc::Reloc(self.emit(abc(o, 0, r as usize, 0)))
            }
            ExprKind::Binary(op, l, r) => match op {
                BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod | BinOp::Pow => self.arith(*op, l, r)?,
                BinOp::Concat => {
                    let base = self.fs().free_reg;
                    let mut parts = vec![l.as_ref()];
                    let mut rest = r.as_ref();
                    while let ExprKind::Binary(BinOp::Concat, l2, r2) = &rest.kind {
                        parts.push(l2);
                        rest = r2;
                    }
                    parts.push(rest);
                    for p in &parts {
                        let d = self.expr(p)?;
                        self.to_next_reg(d)?;
                    }
                    self.emit(abc(Op::Concat, base, parts.len(), 0));
                    self.fs().free_reg = base + 1;
                    Desc::NonReloc(base as u8)
                }
                _ => self.materialize(e)?,
            },
            ExprKind::Table(fields) => self.table(fields)?,
        })
    }

    /// Compiles into a fresh register an expression whose code needs a fixed destination.
    fn materialize(&mut self, e: &Expr) -> CResult<Desc> {
        let r = self.fs().free_reg as u8;
        self.reserve(1)?;
        self.expr_to_fresh(e, r)?;
        Ok(Desc::NonReloc(r))
    }

    /// Like `expr` + `to_reg`, but avoids overwriting a live local before the
    /// expression has finished reading it.
    fn expr_to_reg(&mut self, e: &Expr, dest: u8) -> CResult<()> {
        let complex = matches!(e.kind, ExprKind::Binary(BinOp::And | BinOp::Or, ..)) || is_cond(e);
        if complex {
            let d = self.materialize(e)?;
            self.free_desc(d);
            self.to_reg(d, dest)
        } else {
            let d = self.expr(e)?;
            let d = self.discharge(d)?;
            self.free_desc(d);
            self.to_reg(d, dest)
        }
    }

    /// Compiles `e` into `dest`, a register nothing else reads.
    fn expr_to_fresh(&mut self, e: &Expr, dest: u8) -> CResult<()> {
        let saved = self.line;
        self.line = e.span.line;
        match &e.kind {
            ExprKind::Binary(op @ (BinOp::And | BinOp::Or), l, r) => {
                let jump_when = *op == BinOp::Or;
                let ld = self.expr(l)?;
                let end = match ld {
                    Desc::Local(src) => {
                        self.emit(abc(Op::TestSet, dest as usize, src as usize, jump_when as usize));
                        self.emit_jump()
                    }
                    _ => {
                        self.free_desc(ld);
                        self.to_reg(ld, dest)?;
                        self.emit(abc(Op::Test, dest as usize, 0, jump_when as usize));
                        self.emit_jump()
                    }
                };
                self.expr_to_fresh(r, dest)?;
                self.patch_here(vec![end])?;
            }
            _ if is_cond(e) => {
                let t = self.cond_jump(e, true)?;
                self.emit(abc(Op::LoadFalseSkip, dest as usize, 0, 0));
                self.patch_here(t)?;
                self.emit(abc(Op::LoadTrue, dest as usize, 0, 0));
            }
            _ => {
                let d = self.expr(e)?;
                let d = self.discharge(d)?;
                self.free_desc(d);
                self.to_reg(d, dest)?;
            }
        }
        self.line = saved;
        Ok(())
    }

    fn arith(&mut self, op: BinOp, l: &Expr, r: &Expr) -> CResult<Desc> {
        let ld = self.expr(l)?;
        let lr = self.to_any_reg(ld)?;
        if matches!(op, BinOp::Add | BinOp::Sub) {
            if let Some(n) = small_int(r) {
                let n = if op == BinOp::Sub { -n } else { n };
                if (-128..=127).contains(&n) {
                    self.free_reg(lr);
                    return Ok(Desc::Reloc(self.emit(abc(Op::AddI, 0, lr as usize, (n as i8 as u8) as usize))));
                }
            }
        }
        let (rk, kop) = match op {
            BinOp::Add => (Op::Add, Op::AddK),
            BinOp::Sub => (Op::Sub, Op::SubK),
            BinOp::Mul => (Op::Mul, Op::MulK),
            BinOp::Div => (Op::Div, Op::DivK),
            BinOp::Mod => (Op::Mod, Op::ModK),
            BinOp::Pow => (Op::Pow, Op::PowK),
            _ => unreachable!(),
        };
        if let Some(nd) = is_number_literal(r) {
            let k = self.num_const(nd)?;
            if k <= 255 {
                self.free_reg(lr);
                return Ok(Desc::Reloc(self.emit(abc(kop, 0, lr as usize, k as usize))));
            }
        }
        let rd = self.expr(r)?;
        let rr = self.to_any_reg(rd)?;
        self.free_two(Desc::NonReloc(lr), Desc::NonReloc(rr));
        Ok(Desc::Reloc(self.emit(abc(rk, 0, lr as usize, rr as usize))))
    }

    /// Emits code that jumps when truthiness(e) == `when`; returns the jumps.
    fn cond_jump(&mut self, e: &Expr, when: bool) -> CResult<Vec<usize>> {
        let saved = self.line;
        self.line = e.span.line;
        let r = self.cond_jump_inner(e, when);
        self.line = saved;
        r
    }

    fn cond_jump_inner(&mut self, e: &Expr, when: bool) -> CResult<Vec<usize>> {
        match &e.kind {
            ExprKind::Binary(BinOp::And, l, r) => {
                if !when {
                    let mut a1 = self.cond_jump(l, false)?;
                    a1.extend(self.cond_jump(r, false)?);
                    Ok(a1)
                } else {
                    let skip = self.cond_jump(l, false)?;
                    let t = self.cond_jump(r, true)?;
                    self.patch_here(skip)?;
                    Ok(t)
                }
            }
            ExprKind::Binary(BinOp::Or, l, r) => {
                if when {
                    let mut a1 = self.cond_jump(l, true)?;
                    a1.extend(self.cond_jump(r, true)?);
                    Ok(a1)
                } else {
                    let skip = self.cond_jump(l, true)?;
                    let f = self.cond_jump(r, false)?;
                    self.patch_here(skip)?;
                    Ok(f)
                }
            }
            ExprKind::Unary(UnOp::Not, inner) => self.cond_jump(inner, !when),
            ExprKind::Paren(inner) if !inner.is_multi() => self.cond_jump(inner, when),
            ExprKind::Nil | ExprKind::False => Ok(if when { Vec::new() } else { vec![self.emit_jump()] }),
            ExprKind::True | ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str(_) => {
                Ok(if when { vec![self.emit_jump()] } else { Vec::new() })
            }
            ExprKind::Binary(op @ (BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge), l, r) => {
                self.compare(*op, l, r, when)?;
                Ok(vec![self.emit_jump()])
            }
            _ => {
                let d = self.expr(e)?;
                let r = self.to_any_reg(d)?;
                self.free_reg(r);
                self.emit(abc(Op::Test, r as usize, 0, when as usize));
                Ok(vec![self.emit_jump()])
            }
        }
    }

    /// Emits a compare that skips the following jump unless (l op r) == k.
    fn compare(&mut self, op: BinOp, l: &Expr, r: &Expr, k: bool) -> CResult<()> {
        let (op, k) = if op == BinOp::Ne { (BinOp::Eq, !k) } else { (op, k) };
        let kk = k as usize;
        if let Some(n) = small_int(r) {
            let ld = self.expr(l)?;
            let lr = self.to_any_reg(ld)?;
            self.free_reg(lr);
            let o = match op {
                BinOp::Eq => Op::EqI,
                BinOp::Lt => Op::LtI,
                BinOp::Le => Op::LeI,
                BinOp::Gt => Op::GtI,
                _ => Op::GeI,
            };
            self.emit(abc(o, lr as usize, n as i8 as u8 as usize, kk));
            return Ok(());
        }
        if let Some(n) = small_int(l) {
            let rd = self.expr(r)?;
            let rr = self.to_any_reg(rd)?;
            self.free_reg(rr);
            let o = match op {
                BinOp::Eq => Op::EqI,
                BinOp::Lt => Op::GtI,
                BinOp::Le => Op::GeI,
                BinOp::Gt => Op::LtI,
                _ => Op::LeI,
            };
            self.emit(abc(o, rr as usize, n as i8 as u8 as usize, kk));
            return Ok(());
        }
        if op == BinOp::Eq {
            let kc = match &r.kind {
                ExprKind::Str(s) => Some(self.str_const(s)?),
                _ => match is_number_literal(r) {
                    Some(d) => Some(self.num_const(d)?),
                    None => None,
                },
            };
            if let Some(kc) = kc.filter(|&kc| kc <= 255) {
                let ld = self.expr(l)?;
                let lr = self.to_any_reg(ld)?;
                self.free_reg(lr);
                self.emit(abc(Op::EqK, lr as usize, kc as usize, kk));
                return Ok(());
            }
        }
        let ld = self.expr(l)?;
        let lr = self.to_any_reg(ld)?;
        let rd = self.expr(r)?;
        let rr = self.to_any_reg(rd)?;
        self.free_two(Desc::NonReloc(lr), Desc::NonReloc(rr));
        let (o, x, y) = match op {
            BinOp::Eq => (Op::Eq, lr, rr),
            BinOp::Lt => (Op::Lt, lr, rr),
            BinOp::Le => (Op::Le, lr, rr),
            BinOp::Gt => (Op::Lt, rr, lr),
            _ => (Op::Le, rr, lr),
        };
        self.emit(abc(o, x as usize, y as usize, kk));
        Ok(())
    }

    fn call_args(&mut self, base: usize, args: &[Expr]) -> CResult<Desc> {
        let n = self.explist_multi(args)?;
        let b = match n {
            Some(_) => self.fs().free_reg - base,
            None => 0,
        };
        let pc = self.emit(abc(Op::Call, base, b, 2));
        self.fs().free_reg = base + 1;
        Ok(Desc::Call(pc))
    }

    fn table(&mut self, fields: &[TableField]) -> CResult<Desc> {
        let t = self.fs().free_reg;
        self.reserve(1)?;
        let npos = fields.iter().filter(|f| matches!(f, TableField::Positional(_))).count();
        let nhash = fields.len() - npos;
        self.emit(abc(Op::NewTable, t, npos.min(255), nhash.min(255)));
        let mut pending = 0usize;
        let mut stored = 0usize;
        for (i, f) in fields.iter().enumerate() {
            match f {
                TableField::Positional(e) => {
                    let d = self.expr(e)?;
                    if i + 1 == fields.len() {
                        if let Desc::Call(pc) = d {
                            self.set_multret(pc);
                            self.emit(abc(Op::SetList, t, 0, 0));
                            self.emit(stored as u32);
                            self.fs().free_reg = t + 1;
                            return Ok(Desc::NonReloc(t as u8));
                        }
                    }
                    self.to_next_reg(d)?;
                    pending += 1;
                    if pending == LIST_BATCH {
                        self.flush_list(t, pending, stored);
                        stored += pending;
                        pending = 0;
                    }
                }
                TableField::Named(n, v) => {
                    let k = self.field_key(n)?;
                    let vd = self.expr(v)?;
                    let vr = self.to_any_reg(vd)?;
                    self.emit_set(t as u8, k, vr);
                    self.free_reg(vr);
                    if let Key::R(r) = k {
                        self.free_reg(r);
                    }
                }
                TableField::Keyed(k, v) => {
                    let kd = self.expr(k)?;
                    let kr = self.to_any_reg(kd)?;
                    let vd = self.expr(v)?;
                    let vr = self.to_any_reg(vd)?;
                    self.emit(abc(Op::SetTable, t, kr as usize, vr as usize));
                    self.free_two(Desc::NonReloc(kr), Desc::NonReloc(vr));
                }
            }
        }
        if pending > 0 {
            self.flush_list(t, pending, stored);
        }
        Ok(Desc::NonReloc(t as u8))
    }

    fn flush_list(&mut self, t: usize, n: usize, stored: usize) {
        self.emit(abc(Op::SetList, t, n, 0));
        self.emit(stored as u32);
        self.fs().free_reg = t + 1;
    }

    // ---- descriptors to registers ----

    /// Emits the load for variables and fields; frees their operand registers.
    fn discharge(&mut self, d: Desc) -> CResult<Desc> {
        Ok(match d {
            Desc::Upval(u) => Desc::Reloc(self.emit(abc(Op::GetUpval, 0, u as usize, 0))),
            Desc::Global(k) => Desc::Reloc(self.emit(abx(Op::GetGlobal, 0, k as usize))),
            Desc::Indexed(t, key) => {
                self.free_key(t, key);
                let i = match key {
                    Key::K(k) => abc(Op::GetField, 0, t as usize, k as usize),
                    Key::R(r) => abc(Op::GetTable, 0, t as usize, r as usize),
                    Key::I(n) => abc(Op::GetIndex, 0, t as usize, n as usize),
                };
                Desc::Reloc(self.emit(i))
            }
            Desc::Call(pc) => Desc::NonReloc(a(self.fs().code[pc]) as u8),
            d => d,
        })
    }

    fn to_reg(&mut self, d: Desc, r: u8) -> CResult<()> {
        let d = self.discharge(d)?;
        let r = r as usize;
        match d {
            Desc::Nil => {
                self.emit(abc(Op::LoadNil, r, 0, 0));
            }
            Desc::True => {
                self.emit(abc(Op::LoadTrue, r, 0, 0));
            }
            Desc::False => {
                self.emit(abc(Op::LoadFalse, r, 0, 0));
            }
            Desc::Int(i) if (-32768..=32767).contains(&i) => {
                self.emit(asbx(Op::LoadI, r, i as i32));
            }
            Desc::Int(_) | Desc::Float(_) => {
                let k = self.num_const(d)?;
                self.emit(abx(Op::LoadK, r, k as usize));
            }
            Desc::Str(k) => {
                self.emit(abx(Op::LoadK, r, k as usize));
            }
            Desc::Local(src) | Desc::NonReloc(src) => {
                if src as usize != r {
                    self.emit(abc(Op::Move, r, src as usize, 0));
                }
            }
            Desc::Reloc(pc) => {
                let fs = self.fs();
                fs.code[pc] = set_a(fs.code[pc], r);
            }
            Desc::Upval(_) | Desc::Global(_) | Desc::Indexed(..) | Desc::Call(_) => unreachable!(),
        }
        Ok(())
    }

    fn to_next_reg(&mut self, d: Desc) -> CResult<u8> {
        let d = self.discharge(d)?;
        self.free_desc(d);
        let r = self.fs().free_reg as u8;
        self.reserve(1)?;
        self.to_reg(d, r)?;
        Ok(r)
    }

    fn to_any_reg(&mut self, d: Desc) -> CResult<u8> {
        let d = self.discharge(d)?;
        match d {
            Desc::Local(r) | Desc::NonReloc(r) => Ok(r),
            d => self.to_next_reg(d),
        }
    }
}

enum KeySrc<'a> {
    Name(&'a [u8]),
    Expr(&'a Expr),
}

trait EndLine {
    fn end_line(&self) -> u32;
}

impl EndLine for lantern_syntax::Span {
    fn end_line(&self) -> u32 {
        self.line
    }
}
