//! The dispatch loop.

use crate::error::{Error, ErrorKind};
use crate::heap::*;
use crate::table::KeyError;
use crate::value::*;
use crate::vm::{Arith, Outcome, Vm};
use lantern_compiler::opcode::*;

/// Marks the iteration count of an integer loop whose indices may leave the
/// inline range; such loops step through `for_step_big`. The marked count
/// reads as a negative float, so the collector never takes it for a reference.
/// The most fuel the dispatch loop holds as an address offset: small enough
/// that four times it fits an isize, large enough never to run out between
/// syncs in practice.
// Tests use a tiny window so the refill path runs constantly.
const FUEL_WINDOW: i64 = if cfg!(test) { 1 << 6 } else { 1 << 60 };

const SLOW_LOOP: u64 = 1 << 63;
/// Counts stay below this, so a count never spells a tag either way.
const MAX_COUNT: u64 = 1 << 62;

mod ops {
    use lantern_compiler::opcode::Op;
    pub const MOVE: u8 = Op::Move as u8;
    pub const LOADK: u8 = Op::LoadK as u8;
    pub const LOADI: u8 = Op::LoadI as u8;
    pub const LOADNIL: u8 = Op::LoadNil as u8;
    pub const LOADTRUE: u8 = Op::LoadTrue as u8;
    pub const LOADFALSE: u8 = Op::LoadFalse as u8;
    pub const LOADFALSESKIP: u8 = Op::LoadFalseSkip as u8;
    pub const GETUPVAL: u8 = Op::GetUpval as u8;
    pub const SETUPVAL: u8 = Op::SetUpval as u8;
    pub const GETGLOBAL: u8 = Op::GetGlobal as u8;
    pub const SETGLOBAL: u8 = Op::SetGlobal as u8;
    pub const GETFIELD: u8 = Op::GetField as u8;
    pub const GETTABLE: u8 = Op::GetTable as u8;
    pub const GETINDEX: u8 = Op::GetIndex as u8;
    pub const SETFIELD: u8 = Op::SetField as u8;
    pub const SETTABLE: u8 = Op::SetTable as u8;
    pub const SETINDEX: u8 = Op::SetIndex as u8;
    pub const SELF: u8 = Op::SelfOp as u8;
    pub const NEWTABLE: u8 = Op::NewTable as u8;
    pub const SETLIST: u8 = Op::SetList as u8;
    pub const ADD: u8 = Op::Add as u8;
    pub const SUB: u8 = Op::Sub as u8;
    pub const MUL: u8 = Op::Mul as u8;
    pub const DIV: u8 = Op::Div as u8;
    pub const MOD: u8 = Op::Mod as u8;
    pub const POW: u8 = Op::Pow as u8;
    pub const ADDK: u8 = Op::AddK as u8;
    pub const SUBK: u8 = Op::SubK as u8;
    pub const MULK: u8 = Op::MulK as u8;
    pub const DIVK: u8 = Op::DivK as u8;
    pub const MODK: u8 = Op::ModK as u8;
    pub const POWK: u8 = Op::PowK as u8;
    pub const ADDI: u8 = Op::AddI as u8;
    pub const UNM: u8 = Op::Unm as u8;
    pub const NOT: u8 = Op::Not as u8;
    pub const LEN: u8 = Op::Len as u8;
    pub const CONCAT: u8 = Op::Concat as u8;
    pub const JMP: u8 = Op::Jmp as u8;
    pub const EQ: u8 = Op::Eq as u8;
    pub const LT: u8 = Op::Lt as u8;
    pub const LE: u8 = Op::Le as u8;
    pub const EQK: u8 = Op::EqK as u8;
    pub const EQI: u8 = Op::EqI as u8;
    pub const LTI: u8 = Op::LtI as u8;
    pub const LEI: u8 = Op::LeI as u8;
    pub const GTI: u8 = Op::GtI as u8;
    pub const GEI: u8 = Op::GeI as u8;
    pub const TEST: u8 = Op::Test as u8;
    pub const TESTSET: u8 = Op::TestSet as u8;
    pub const CALL: u8 = Op::Call as u8;
    pub const RETURN: u8 = Op::Return as u8;
    pub const RETURN0: u8 = Op::Return0 as u8;
    pub const RETURN1: u8 = Op::Return1 as u8;
    pub const VARARG: u8 = Op::VarArg as u8;
    pub const FORPREP: u8 = Op::ForPrep as u8;
    pub const FORLOOP: u8 = Op::ForLoop as u8;
    pub const TFORCALL: u8 = Op::TForCall as u8;
    pub const TFORLOOP: u8 = Op::TForLoop as u8;
    pub const CLOSURE: u8 = Op::Closure as u8;
    pub const CLOSE: u8 = Op::Close as u8;
}

pub(crate) enum CallKind {
    /// A script frame was pushed.
    Frame,
    /// A native ran; its results are in place.
    Done,
    Yield,
}

impl<H> Vm<H> {
    /// Executes until the frame at index `entry` returns or the coroutine yields.
    #[allow(unused_assignments)] // `reload!` before an early return
    pub(crate) fn run(&mut self, entry: usize) -> Result<Outcome, Error> {
        let _ = entry;
        let mut proto: *const LProto;
        let mut k: *const Value;
        // The cache array's pointer, moved back by the code's address so that
        // adding `ip`'s address lands on the slot of the instruction before
        // `ip`: one add, and the pointer keeps the cache array's provenance.
        let mut icb: *const std::cell::Cell<u32>;
        let mut upv: *const *mut Upval;
        let mut base: usize;
        // The next instruction; a pointer rather than an index so dispatch
        // needs one register for it, not two.
        let mut ip: *const u32;
        let mut stack: *mut Value;
        // `stack + base`: the current frame's registers.
        let mut regs: *mut Value;
        // The address `ip` reaches when the budget runs out: fuel left is
        // `(flim - ip) / 4`, so a sequential step charges its instruction
        // without touching anything, and the check is one compare. Every
        // other move of `ip` moves `flim` by the same amount, keeping the
        // count exact. At most `FUEL_WINDOW` of the budget is in `flim`; the
        // rest waits in `fextra`. `self.fuel` is synced whenever the loop
        // calls out.
        let mut flim: usize;
        let mut fextra: i64;

        // SAFETY (whole loop): every prototype was checked by `verify` at load, so
        // each register operand is below its `max_stack`, each constant index is in
        // `k`, each jump lands inside `code`, and the code ends in a return.
        // `push_frame` makes the stack at least `base + max_stack` long, and
        // `stack` is re-read after anything that can reallocate it (every call
        // out of the loop goes through `protect!` or `reload!`). Protos, constant
        // arrays, caches and upvalue arrays are owned by Rc/Box and kept alive by
        // the closure in the frame's function slot, which is on the stack and so
        // a GC root. Upvalue pointers are valid per `Upval`'s contract.
        unsafe {
            macro_rules! load_frame {
                () => {{
                    let f = self.frames.last().unwrap_unchecked();
                    proto = f.proto;
                    base = f.base;
                    let p = &*proto;
                    let code = p.code.as_ptr();
                    ip = code.add(f.pc);
                    set_fuel!();
                    k = p.k.as_ptr();
                    icb = p.ic.as_ptr().wrapping_byte_sub(code.addr() + 4);
                    upv = f.upv;
                    stack = self.stack.as_mut_ptr();
                    regs = stack.add(base);
                }};
            }
            // Loads `self.fuel` into `flim` and `fextra` relative to `ip`.
            macro_rules! set_fuel {
                () => {{
                    let w = self.fuel.clamp(-FUEL_WINDOW, FUEL_WINDOW);
                    fextra = self.fuel - w;
                    flim = ip.addr().wrapping_add_signed(w as isize * 4);
                }};
            }
            macro_rules! sync_fuel {
                () => {
                    self.fuel = (flim.wrapping_sub(ip.addr()) as isize / 4) as i64 + fextra
                };
            }
            macro_rules! save_ip {
                () => {{
                    let n = self.frames.len();
                    self.frames.get_unchecked_mut(n - 1).pc = ip.offset_from((*proto).code.as_ptr()) as usize;
                }};
            }
            macro_rules! savepc {
                () => {{
                    save_ip!();
                    sync_fuel!();
                }};
            }
            // Moves `ip` into another function's code, carrying the budget.
            macro_rules! rebase {
                ($to:expr) => {{
                    let to: *const u32 = $to;
                    flim = flim.wrapping_sub(ip.addr()).wrapping_add(to.addr());
                    ip = to;
                }};
            }
            // After a call out: natives may have charged fuel.
            macro_rules! reload {
                () => {{
                    stack = self.stack.as_mut_ptr();
                    regs = stack.add(base);
                    set_fuel!();
                }};
            }
            // Moves `ip` by `d` instructions without charging for the move.
            macro_rules! jump {
                ($d:expr) => {{
                    let d: isize = $d;
                    ip = ip.offset(d);
                    flim = flim.wrapping_add_signed(d * 4);
                }};
            }
            macro_rules! protect {
                ($e:expr) => {{
                    savepc!();
                    let r = $e;
                    reload!();
                    r?
                }};
            }
            // `protect!` for rare paths. The hint keeps LLVM's block frequencies
            // honest, so registers go to the dispatch state rather than to
            // values live across these calls.
            macro_rules! slow {
                ($e:expr) => {{
                    std::hint::cold_path();
                    protect!($e)
                }};
            }
            macro_rules! r {
                ($i:expr) => {
                    *regs.add($i)
                };
            }
            // The cache slot of the instruction being executed.
            macro_rules! icache {
                () => {
                    &*icb.wrapping_byte_add(ip.addr())
                };
            }
            macro_rules! kst {
                ($i:expr) => {
                    *k.add($i)
                };
            }
            macro_rules! check_fuel {
                () => {
                    if (flim.wrapping_sub(ip.addr()) as isize) < 0 {
                        std::hint::cold_path();
                        // The window ran out; the budget may not have.
                        savepc!();
                        if self.fuel < 0 {
                            self.next_slice()?;
                        }
                        set_fuel!();
                    }
                };
            }
            macro_rules! cond {
                ($i:expr, $res:expr) => {{
                    // The verifier guarantees a Jmp follows every test; take it
                    // here rather than through another dispatch.
                    if $res != (c($i) != 0) {
                        jump!(1);
                    } else {
                        let off = sj(*ip);
                        jump!(1 + off as isize);
                        if off < 0 {
                            check_fuel!();
                        }
                    }
                }};
            }
            macro_rules! gc_point {
                () => {
                    if self.heap.gc_due {
                        savepc!();
                        self.top = base + (*proto).max_stack;
                        self.maybe_collect();
                        reload!();
                    }
                };
            }
            macro_rules! arith {
                ($a:expr, $x:expr, $y:expr, $op:ident, $inl:expr, $flt:expr, $rb:expr, $rc:expr) => {{
                    let (x, y): (Value, Value) = ($x, $y);
                    // Inline results come straight back; an overflow, like big
                    // integers and metamethods, takes the one slow path below.
                    let inl = if x.is_int() && y.is_int() { $inl(x, y) } else { None };
                    if let Some(v) = inl {
                        r!($a) = v;
                    } else if x.is_float() && y.is_float() {
                        r!($a) = Value::float_arith($flt(x.as_float(), y.as_float()));
                    } else if let (true, Some(fx), Some(fy)) = (x.is_float() || y.is_float(), x.fast_f64(), y.fast_f64()) {
                        r!($a) = Value::float_arith($flt(fx, fy));
                    } else {
                        let v = slow!(self.arith_meta(Arith::$op, x, y, ($rb, $rc)));
                        r!($a) = v;
                    }
                }};
            }
            macro_rules! farith {
                ($a:expr, $x:expr, $y:expr, $op:ident, $flt:expr, $rb:expr, $rc:expr) => {{
                    let (x, y): (Value, Value) = ($x, $y);
                    if let (Some(fx), Some(fy)) = (x.fast_f64(), y.fast_f64()) {
                        r!($a) = Value::float($flt(fx, fy));
                    } else {
                        let v = slow!(self.arith_meta(Arith::$op, x, y, ($rb, $rc)));
                        r!($a) = v;
                    }
                }};
            }
            macro_rules! modop {
                ($a:expr, $x:expr, $y:expr, $rb:expr, $rc:expr) => {{
                    let (x, y): (Value, Value) = ($x, $y);
                    if x.is_int() && y.is_int() && y.as_int() != 0 {
                        let (p, q) = (x.as_int(), y.as_int());
                        let m = p % q;
                        r!($a) = Value::int(if m != 0 && (m ^ q) < 0 { m + q } else { m });
                    } else if let (false, Some(fx), Some(fy)) = (x.is_int() && y.is_int(), x.fast_f64(), y.fast_f64()) {
                        // Integer `% 0` falls through to raise in `arith_meta`.
                        r!($a) = Value::float(crate::vm::fmod_floor(fx, fy));
                    } else {
                        let v = slow!(self.arith_meta(Arith::Mod, x, y, ($rb, $rc)));
                        r!($a) = v;
                    }
                }};
            }
            macro_rules! do_return {
                ($src:expr, $n:expr) => {{
                    let src: usize = $src;
                    let n: usize = $n;
                    sync_fuel!();
                    let f = self.frames.pop().unwrap_unchecked();
                    if let Some(&u) = self.open.last() {
                        if (*u).slot >= f.base {
                            self.close_upvals(f.base);
                        }
                    }
                    let mut dest = f.ret;
                    let mut total = n;
                    if f.flags & F_PCALL != 0 {
                        *stack.add(dest) = Value::TRUE;
                        dest += 1;
                        total += 1;
                    }
                    std::ptr::copy(stack.add(src), stack.add(dest), n);
                    self.finish_results(f.ret, total, f.nresults);
                    if f.flags & F_FRESH != 0 {
                        return Ok(Outcome::Return);
                    }
                    load_frame!();
                }};
            }

            load_frame!();
            loop {
                let i = *ip;
                ip = ip.add(1);
                let a = a(i);
                match op(i) {
                    ops::MOVE => r!(a) = r!(b(i)),
                    ops::LOADK => r!(a) = kst!(bx(i)),
                    ops::LOADI => r!(a) = Value::int(sbx(i) as i64),
                    ops::LOADNIL => {
                        for j in 0..=b(i) {
                            r!(a + j) = Value::NIL;
                        }
                    }
                    ops::LOADTRUE => r!(a) = Value::TRUE,
                    ops::LOADFALSE => r!(a) = Value::FALSE,
                    ops::LOADFALSESKIP => {
                        r!(a) = Value::FALSE;
                        jump!(1);
                    }
                    ops::GETUPVAL => r!(a) = *(**upv.add(b(i))).v,
                    ops::SETUPVAL => *(**upv.add(b(i))).v = r!(a),
                    ops::GETGLOBAL => {
                        let key = kst!(bx(i));
                        let g = self.heap.tables.items.get_unchecked(self.globals as usize);
                        r!(a) = g.get_str_cached(key, icache!());
                    }
                    ops::SETGLOBAL => {
                        let key = kst!(bx(i));
                        let v = r!(a);
                        let gid = self.globals;
                        let g = self.heap.tables.items.get_unchecked_mut(gid as usize);
                        if !g.set_str_existing(key, v, icache!()) && g.set_hash(key, v) {
                            slow!(self.table_grew(Value::table(gid)));
                        }
                    }
                    ops::GETFIELD => {
                        let t = r!(b(i));
                        let key = kst!(c(i));
                        if t.is_table() {
                            let tb = &self.heap.tables.items[t.as_index() as usize];
                            let v = tb.get_str_cached(key, icache!());
                            if !v.is_nil() || tb.meta.is_nil() {
                                r!(a) = v;
                                continue;
                            }
                        }
                        let v = slow!(self.index_meta(t, key, Some(b(i))));
                        r!(a) = v;
                    }
                    ops::GETTABLE => {
                        let t = r!(b(i));
                        let key = r!(c(i));
                        // Floats take the slow path, which normalises them as keys.
                        if t.is_table() && (key.is_int() || !key.is_float()) {
                            let tb = &self.heap.tables.items[t.as_index() as usize];
                            let v = if key.is_int() { tb.get_int(key.as_int()) } else { tb.get(key) };
                            if !v.is_nil() || tb.meta.is_nil() {
                                r!(a) = v;
                                continue;
                            }
                        }
                        let v = slow!(self.index_meta(t, key, Some(b(i))));
                        r!(a) = v;
                    }
                    ops::GETINDEX => {
                        let t = r!(b(i));
                        let n = c(i) as i64;
                        if t.is_table() {
                            let tb = &self.heap.tables.items[t.as_index() as usize];
                            let v = tb.get_int(n);
                            if !v.is_nil() || tb.meta.is_nil() {
                                r!(a) = v;
                                continue;
                            }
                        }
                        let v = slow!(self.index_meta(t, Value::int(n), Some(b(i))));
                        r!(a) = v;
                    }
                    ops::SETFIELD => {
                        let t = r!(a);
                        let key = kst!(b(i));
                        let v = r!(c(i));
                        if t.is_table() {
                            let tb = &mut self.heap.tables.items[t.as_index() as usize];
                            if tb.set_str_existing(key, v, icache!()) {
                                continue;
                            }
                            if tb.meta.is_nil() {
                                if tb.set_hash(key, v) {
                                    slow!(self.table_grew(t));
                                }
                                continue;
                            }
                        }
                        slow!(self.newindex_meta(t, key, v, Some(a)));
                    }
                    ops::SETTABLE | ops::SETINDEX => {
                        let t = r!(a);
                        let key = if op(i) == ops::SETTABLE { r!(b(i)) } else { Value::int(b(i) as i64) };
                        let v = r!(c(i));
                        if t.is_table() && (key.is_int() || !key.is_float()) {
                            let tb = &mut self.heap.tables.items[t.as_index() as usize];
                            if tb.meta.is_nil() {
                                let res = if key.is_int() { Ok(tb.set_int(key.as_int(), v)) } else { tb.set(key, v) };
                                match res {
                                    Ok(false) => {}
                                    Ok(true) => slow!(self.table_grew(t)),
                                    Err(e) => {
                                        savepc!();
                                        let msg = if e == KeyError::Nil { "index is nil" } else { "index is NaN" };
                                        return Err(self.rt_error(msg));
                                    }
                                }
                                continue;
                            }
                        }
                        slow!(self.newindex_meta(t, key, v, Some(a)));
                    }
                    ops::SELF => {
                        let obj = r!(b(i));
                        let key = kst!(c(i));
                        r!(a + 1) = obj;
                        if obj.is_table() {
                            let tb = &self.heap.tables.items[obj.as_index() as usize];
                            let v = tb.get_str_cached(key, icache!());
                            if !v.is_nil() || tb.meta.is_nil() {
                                r!(a) = v;
                                continue;
                            }
                        } else if obj.is_str() && self.string_meta.is_table() {
                            let h = self.mt_get(self.string_meta, crate::vm::Mm::Index);
                            if h.is_table() {
                                r!(a) = self.heap.tables.items[h.as_index() as usize].get_str_cached(key, icache!());
                                continue;
                            }
                        }
                        let v = slow!(self.index_meta(obj, key, Some(b(i))));
                        r!(a) = v;
                    }
                    ops::NEWTABLE => {
                        gc_point!();
                        let id = self.heap.alloc_table(b(i), c(i));
                        r!(a) = Value::table(id);
                        if self.limits.max_memory != 0 {
                            protect!(self.check_memory());
                        }
                    }
                    ops::SETLIST => {
                        let n = if b(i) != 0 { b(i) } else { self.top - (base + a) - 1 };
                        let start = *ip as i64;
                        jump!(1);
                        let t = r!(a);
                        let tb = &mut self.heap.tables.items[t.as_index() as usize];
                        let mut grew = false;
                        for j in 1..=n {
                            grew |= tb.set_int(start + j as i64, r!(a + j));
                        }
                        if grew {
                            slow!(self.table_grew(t));
                        }
                    }
                    ops::ADD => {
                        arith!(a, r!(b(i)), r!(c(i)), Add, Value::add_inline, |x: f64, y: f64| x + y, Some(b(i)), Some(c(i)))
                    }
                    ops::SUB => {
                        arith!(a, r!(b(i)), r!(c(i)), Sub, Value::sub_inline, |x: f64, y: f64| x - y, Some(b(i)), Some(c(i)))
                    }
                    ops::MUL => {
                        arith!(a, r!(b(i)), r!(c(i)), Mul, Value::mul_inline, |x: f64, y: f64| x * y, Some(b(i)), Some(c(i)))
                    }
                    ops::DIV => farith!(a, r!(b(i)), r!(c(i)), Div, |x: f64, y: f64| x / y, Some(b(i)), Some(c(i))),
                    ops::POW => farith!(a, r!(b(i)), r!(c(i)), Pow, f64::powf, Some(b(i)), Some(c(i))),
                    ops::MOD => modop!(a, r!(b(i)), r!(c(i)), Some(b(i)), Some(c(i))),
                    ops::ADDK => {
                        arith!(a, r!(b(i)), kst!(c(i)), Add, Value::add_inline, |x: f64, y: f64| x + y, Some(b(i)), None)
                    }
                    ops::SUBK => {
                        arith!(a, r!(b(i)), kst!(c(i)), Sub, Value::sub_inline, |x: f64, y: f64| x - y, Some(b(i)), None)
                    }
                    ops::MULK => {
                        arith!(a, r!(b(i)), kst!(c(i)), Mul, Value::mul_inline, |x: f64, y: f64| x * y, Some(b(i)), None)
                    }
                    ops::DIVK => farith!(a, r!(b(i)), kst!(c(i)), Div, |x: f64, y: f64| x / y, Some(b(i)), None),
                    ops::POWK => farith!(a, r!(b(i)), kst!(c(i)), Pow, f64::powf, Some(b(i)), None),
                    ops::MODK => modop!(a, r!(b(i)), kst!(c(i)), Some(b(i)), None),
                    ops::ADDI => {
                        let x = r!(b(i));
                        let imm = sc(i);
                        let inl = if x.is_int() { x.add_inline(Value::int(imm)) } else { None };
                        if let Some(v) = inl {
                            r!(a) = v;
                        } else if x.is_float() {
                            r!(a) = Value::float(x.as_float() + imm as f64);
                        } else {
                            let v = slow!(self.arith_meta(Arith::Add, x, Value::int(imm), (Some(b(i)), None)));
                            r!(a) = v;
                        }
                    }
                    ops::UNM => {
                        let x = r!(b(i));
                        let inl = if x.is_int() { Value::int(0).sub_inline(x) } else { None };
                        if let Some(v) = inl {
                            r!(a) = v;
                        } else if x.is_float() {
                            r!(a) = Value::float(-x.as_float());
                        } else {
                            let v = slow!(self.unm_meta(x, Some(b(i))));
                            r!(a) = v;
                        }
                    }
                    ops::NOT => r!(a) = Value::bool(r!(b(i)).is_falsy()),
                    ops::LEN => {
                        let x = r!(b(i));
                        if x.is_table() && self.heap.tables.items[x.as_index() as usize].meta.is_nil() {
                            r!(a) = Value::int(self.heap.tables.items[x.as_index() as usize].len() as i64);
                        } else {
                            let v = protect!(self.len_meta(x, Some(b(i))));
                            r!(a) = v;
                        }
                    }
                    ops::CONCAT => {
                        gc_point!();
                        let v = protect!(self.concat(base + a, b(i)));
                        r!(a) = v;
                    }
                    ops::JMP => {
                        let off = sj(i);
                        jump!(off as isize);
                        if off < 0 {
                            check_fuel!();
                        }
                    }
                    ops::EQ => {
                        let (x, y) = (r!(a), r!(b(i)));
                        let eq = if x.0 == y.0 {
                            !(x.is_float() && x.as_float().is_nan())
                        } else if x.is_table() && y.is_table() {
                            slow!(self.equals(x, y))
                        } else {
                            self.ints.raw_eq(x, y)
                        };
                        cond!(i, eq);
                    }
                    ops::LT => {
                        let (x, y) = (r!(a), r!(b(i)));
                        let res = if x.is_int() && y.is_int() {
                            x.as_int() < y.as_int()
                        } else if x.is_float() && y.is_float() {
                            x.as_float() < y.as_float()
                        } else {
                            slow!(self.less_than(x, y))
                        };
                        cond!(i, res);
                    }
                    ops::LE => {
                        let (x, y) = (r!(a), r!(b(i)));
                        let res = if x.is_int() && y.is_int() {
                            x.as_int() <= y.as_int()
                        } else if x.is_float() && y.is_float() {
                            x.as_float() <= y.as_float()
                        } else {
                            slow!(self.less_equal(x, y))
                        };
                        cond!(i, res);
                    }
                    ops::EQK => {
                        cond!(i, self.ints.raw_eq(r!(a), kst!(b(i))));
                    }
                    ops::EQI => {
                        let x = r!(a);
                        let imm = sb(i);
                        let eq = if x.is_int() {
                            x.as_int() == imm
                        } else if x.is_float() {
                            x.as_float() == imm as f64
                        } else {
                            false
                        };
                        cond!(i, eq);
                    }
                    ops::LTI => {
                        let x = r!(a);
                        let imm = sb(i);
                        let res = if x.is_int() {
                            x.as_int() < imm
                        } else if x.is_float() {
                            x.as_float() < imm as f64
                        } else {
                            let m = Value::int(imm);
                            slow!(self.less_than(x, m))
                        };
                        cond!(i, res);
                    }
                    ops::LEI => {
                        let x = r!(a);
                        let imm = sb(i);
                        let res = if x.is_int() {
                            x.as_int() <= imm
                        } else if x.is_float() {
                            x.as_float() <= imm as f64
                        } else {
                            let m = Value::int(imm);
                            slow!(self.less_equal(x, m))
                        };
                        cond!(i, res);
                    }
                    ops::GTI => {
                        let x = r!(a);
                        let imm = sb(i);
                        let res = if x.is_int() {
                            x.as_int() > imm
                        } else if x.is_float() {
                            x.as_float() > imm as f64
                        } else {
                            let m = Value::int(imm);
                            slow!(self.less_than(m, x))
                        };
                        cond!(i, res);
                    }
                    ops::GEI => {
                        let x = r!(a);
                        let imm = sb(i);
                        let res = if x.is_int() {
                            x.as_int() >= imm
                        } else if x.is_float() {
                            x.as_float() >= imm as f64
                        } else {
                            let m = Value::int(imm);
                            slow!(self.less_equal(m, x))
                        };
                        cond!(i, res);
                    }
                    ops::TEST => {
                        cond!(i, r!(a).truthy());
                    }
                    ops::TESTSET => {
                        let v = r!(b(i));
                        if v.truthy() == (c(i) != 0) {
                            r!(a) = v;
                        }
                        cond!(i, v.truthy());
                    }
                    ops::CALL => {
                        check_fuel!();
                        let func = base + a;
                        let nargs = if b(i) != 0 { b(i) - 1 } else { self.top - func - 1 };
                        let wanted = c(i) as i32 - 1;
                        save_ip!();
                        if r!(a).is_func()
                            && !(*self.heap.closures.items.get_unchecked(r!(a).as_index() as usize).proto).is_vararg
                        {
                            // `push_frame` and `load_frame!` fused for the common case.
                            // A raw pointer: growing the value stack below does not touch the arena.
                            let cl: *const Closure = self.heap.closures.items.as_ptr().add(r!(a).as_index() as usize);
                            let p = &*(*cl).proto;
                            if self.frames.len() >= self.max_frames {
                                sync_fuel!();
                                return Err(self.overflow_error());
                            }
                            let nbase = func + 1;
                            if nbase + p.max_stack + crate::vm::STACK_SLACK > self.stack.len() {
                                self.grow_stack(nbase + p.max_stack + crate::vm::STACK_SLACK);
                                stack = self.stack.as_mut_ptr();
                            }
                            for j in nargs..p.nparams {
                                *stack.add(nbase + j) = Value::NIL;
                            }
                            upv = (*cl).upvals.as_ptr();
                            self.frames.push(Frame {
                                cl: r!(a).as_index(),
                                proto: (*cl).proto,
                                upv,
                                base: nbase,
                                ret: func,
                                pc: 0,
                                nresults: wanted,
                                flags: 0,
                                nvar: 0,
                            });
                            proto = (*cl).proto;
                            base = nbase;
                            regs = stack.add(nbase);
                            rebase!(p.code.as_ptr());
                            k = p.k.as_ptr();
                            icb = p.ic.as_ptr().wrapping_byte_sub(ip.addr() + 4);
                            continue;
                        }
                        sync_fuel!();
                        match self.call_slow(func, nargs, wanted)? {
                            CallKind::Frame => load_frame!(),
                            CallKind::Done => reload!(),
                            CallKind::Yield => return Ok(Outcome::Yield),
                        }
                    }
                    ops::RETURN => {
                        let n = if b(i) != 0 { b(i) - 1 } else { self.top - (base + a) };
                        do_return!(base + a, n);
                    }
                    ops::RETURN0 => do_return!(base, 0),
                    ops::RETURN1 => {
                        let n = self.frames.len();
                        let f = self.frames.get_unchecked(n - 1);
                        let no_open = match self.open.last() {
                            Some(&u) => (*u).slot < f.base,
                            None => true,
                        };
                        // The common case: one value back to a script caller that wants one.
                        if f.flags == 0 && f.nresults == 1 && no_open {
                            *stack.add(f.ret) = r!(a);
                            self.frames.set_len(n - 1);
                            let f = self.frames.get_unchecked(n - 2);
                            proto = f.proto;
                            base = f.base;
                            let p = &*proto;
                            let code = p.code.as_ptr();
                            rebase!(code.add(f.pc));
                            k = p.k.as_ptr();
                            icb = p.ic.as_ptr().wrapping_byte_sub(code.addr() + 4);
                            upv = f.upv;
                            regs = stack.add(base);
                        } else {
                            do_return!(base + a, 1)
                        }
                    }
                    ops::VARARG => {
                        let nvar = self.frames.get_unchecked(self.frames.len() - 1).nvar as usize;
                        let src = base - nvar;
                        let want = c(i);
                        if want == 0 {
                            flim = flim.wrapping_sub(nvar * 4);
                            check_fuel!();
                            let end = base + a + nvar;
                            if end + crate::vm::STACK_SLACK > self.stack.len() {
                                self.grow_stack(end + crate::vm::STACK_SLACK);
                                stack = self.stack.as_mut_ptr();
                                regs = stack.add(base);
                            }
                            // The varargs end at `base`, so source and destination never overlap.
                            std::ptr::copy_nonoverlapping(stack.add(src), regs.add(a), nvar);
                            self.top = end;
                        } else {
                            for j in 0..want - 1 {
                                r!(a + j) = if j < nvar { *stack.add(src + j) } else { Value::NIL };
                            }
                        }
                    }
                    ops::FORPREP => {
                        let skip = protect!(self.for_prep(base + a));
                        if skip {
                            jump!(bx(i) as isize + 1);
                        }
                    }
                    ops::FORLOOP => {
                        let step = r!(a + 2);
                        let cnt = r!(a + 1).0;
                        if step.is_int() && (cnt as i64) > 0 {
                            // for_prep marked this loop inline: every index lies
                            // between two inline integers, so the add cannot leave the range.
                            r!(a + 1) = Value(cnt - 1);
                            let idx = Value::int(r!(a).as_int() + step.as_int());
                            r!(a) = idx;
                            r!(a + 3) = idx;
                            jump!(-(bx(i) as isize));
                            check_fuel!();
                        } else if !step.is_float() {
                            if cnt & !SLOW_LOOP != 0 {
                                slow!(self.for_step_big(base + a));
                                jump!(-(bx(i) as isize));
                                check_fuel!();
                            }
                        } else {
                            let st = step.as_float();
                            let idx = r!(a).as_float() + st;
                            let lim = r!(a + 1).as_float();
                            if if st > 0.0 { idx <= lim } else { idx >= lim } {
                                r!(a) = Value::float(idx);
                                r!(a + 3) = Value::float(idx);
                                jump!(-(bx(i) as isize));
                                check_fuel!();
                            }
                        }
                    }
                    ops::TFORCALL => {
                        let f = r!(a);
                        let st = r!(a + 1);
                        let nres = c(i);
                        if f == self.next_fn && st.is_table() {
                            let ctl = r!(a + 2);
                            match self.heap.tables.items[st.as_index() as usize].next_hinted(ctl, icache!(), &self.ints.vals) {
                                Ok(Some((kk, vv))) => {
                                    r!(a + 3) = kk;
                                    if nres >= 2 {
                                        r!(a + 4) = vv;
                                    }
                                }
                                Ok(None) => r!(a + 3) = Value::NIL,
                                Err(()) => {
                                    savepc!();
                                    return Err(self.rt_error("invalid key to 'next'"));
                                }
                            }
                            for j in 2..nres {
                                r!(a + 3 + j) = Value::NIL;
                            }
                            continue;
                        }
                        if f == self.ipairs_fn && st.is_table() && self.heap.tables.items[st.as_index() as usize].meta.is_nil() {
                            let n = r!(a + 2).as_int().wrapping_add(1);
                            let v = self.heap.tables.items[st.as_index() as usize].get_int(n);
                            if v.is_nil() {
                                r!(a + 3) = Value::NIL;
                            } else {
                                r!(a + 3) = Value::int(n);
                                if nres >= 2 {
                                    r!(a + 4) = v;
                                }
                                for j in 2..nres {
                                    r!(a + 3 + j) = Value::NIL;
                                }
                            }
                            continue;
                        }
                        r!(a + 3) = f;
                        r!(a + 4) = st;
                        r!(a + 5) = r!(a + 2);
                        check_fuel!();
                        savepc!();
                        match self.call_slow(base + a + 3, 2, nres as i32)? {
                            CallKind::Frame => load_frame!(),
                            CallKind::Done => reload!(),
                            CallKind::Yield => return Ok(Outcome::Yield),
                        }
                    }
                    ops::TFORLOOP => {
                        let v = r!(a + 3);
                        if !v.is_nil() {
                            r!(a + 2) = v;
                            jump!(-(bx(i) as isize));
                            check_fuel!();
                        }
                    }
                    ops::CLOSURE => {
                        gc_point!();
                        let child = (&(*proto).children).get_unchecked(bx(i)).clone();
                        let mut ups = self.heap.upvec(child.upvals.len());
                        for u in child.upvals.iter() {
                            if u.in_stack {
                                ups.push(self.find_upval(base + u.index as usize));
                            } else {
                                ups.push(*upv.add(u.index as usize));
                            }
                        }
                        let p = std::rc::Rc::as_ptr(&child);
                        let id = self.heap.closures.alloc(Closure { proto: p, proto_rc: Some(child), upvals: ups });
                        self.heap.note_alloc();
                        r!(a) = Value::func(id);
                        if self.limits.max_memory != 0 {
                            protect!(self.check_memory());
                        }
                    }
                    ops::CLOSE => {
                        self.close_upvals(base + a);
                    }
                    _ => {
                        savepc!();
                        return Err(self.rt_error("internal: unknown opcode"));
                    }
                }
            }
        }
    }

    /// Calls something that is not a plain script closure, or is pcall.
    pub(crate) fn call_slow(&mut self, func: usize, mut nargs: usize, wanted: i32) -> Result<CallKind, Error> {
        for _ in 0..100 {
            let f = self.stack[func];
            if f.is_func() {
                self.push_frame(func, nargs, wanted, 0, func)?;
                return Ok(CallKind::Frame);
            }
            if f == self.pcall_fn && !f.is_nil() {
                return self.pcall(func, nargs, wanted);
            }
            if f.is_native() {
                return match self.call_native(func, nargs, false) {
                    Ok(n) => {
                        self.finish_results(func, n, wanted);
                        self.maybe_collect();
                        Ok(CallKind::Done)
                    }
                    Err(e) if e.kind() == ErrorKind::Yield => {
                        if let (Some(co), 0) = (self.current_co, self.nested) {
                            self.heap.coroutines.items[co as usize].yield_dest = (func, wanted);
                            Ok(CallKind::Yield)
                        } else {
                            Err(self.yield_refused())
                        }
                    }
                    Err(e) => Err(e),
                };
            }
            if !f.is_table() {
                let name = self.describe_call(func);
                return Err(self.call_error(f, name));
            }
            self.prep_call_meta(func, nargs)?;
            nargs += 1;
        }
        Err(self.rt_error("'__call' chain too long; possible loop"))
    }

    fn describe_call(&self, func: usize) -> Option<String> {
        let f = self.frames.last()?;
        if func < f.base {
            return None;
        }
        self.describe_reg(func - f.base)
    }

    /// pcall without a nested dispatch loop: the callee runs in a protected frame.
    fn pcall(&mut self, func: usize, nargs: usize, wanted: i32) -> Result<CallKind, Error> {
        if nargs == 0 {
            let e = self.arg_error(1, "pcall", "value expected");
            return self.pcall_fail(func, e, wanted);
        }
        let target = func + 1;
        let mut n = nargs - 1;
        for _ in 0..100 {
            let f = self.stack[target];
            if f.is_func() {
                return match self.push_frame(target, n, wanted, F_PCALL, func) {
                    Ok(()) => Ok(CallKind::Frame),
                    Err(e) => self.pcall_fail(func, e, wanted),
                };
            }
            if f.is_native() {
                return match self.call_native(target, n, true) {
                    Ok(cnt) => {
                        self.stack[func] = Value::TRUE;
                        self.finish_results(func, cnt + 1, wanted);
                        self.maybe_collect();
                        Ok(CallKind::Done)
                    }
                    Err(e) if e.kind() == ErrorKind::Yield => {
                        let e = self.yield_refused();
                        self.pcall_fail(func, e, wanted)
                    }
                    Err(e) => self.pcall_fail(func, e, wanted),
                };
            }
            if let Err(e) = self.prep_call_meta(target, n) {
                return self.pcall_fail(func, e, wanted);
            }
            n += 1;
        }
        let e = self.rt_error("'__call' chain too long; possible loop");
        self.pcall_fail(func, e, wanted)
    }

    fn pcall_fail(&mut self, func: usize, e: Error, wanted: i32) -> Result<CallKind, Error> {
        self.ensure_stack(func + 2 + 8);
        self.stack[func] = Value::FALSE;
        self.stack[func + 1] = e.value();
        self.finish_results(func, 2, wanted);
        Ok(CallKind::Done)
    }

    fn for_error(&mut self, what: &str, v: Value) -> Error {
        self.rt_error(&format!("bad 'for' {what} (number expected, got {})", v.type_name()))
    }

    /// One step of an integer loop whose indices may leave the inline range.
    #[cold]
    fn for_step_big(&mut self, ra: usize) -> Result<(), Error> {
        self.stack[ra + 1] = Value(self.stack[ra + 1].0 - 1);
        let (x, st) = (self.ints.get(self.stack[ra]), self.ints.get(self.stack[ra + 2]));
        let idx = self.int_checked(x.unwrap_or(0).wrapping_add(st.unwrap_or(0)))?;
        self.stack[ra] = idx;
        self.stack[ra + 3] = idx;
        Ok(())
    }

    /// Prepares a numeric for loop at `ra`; true if it runs zero times.
    fn for_prep(&mut self, ra: usize) -> Result<bool, Error> {
        let (init, limit, step) = (self.stack[ra], self.stack[ra + 1], self.stack[ra + 2]);
        if let (Some(i0), Some(st)) = (self.ints.get(init), self.ints.get(step)) {
            if st == 0 {
                return Err(self.rt_error("'for' step is zero"));
            }
            let lim = if let Some(l) = self.ints.get(limit) {
                l
            } else if limit.is_float() {
                let f = limit.as_float();
                let f = if st > 0 { f.floor() } else { f.ceil() };
                match crate::ints::float_to_int(f) {
                    Some(l) => l,
                    // Out of range or NaN, as Lua 5.4's forlimit: clip, or skip
                    // when the limit is beyond reach in the step's direction.
                    None if f.is_nan() => return Ok(true),
                    None if f > 0.0 => {
                        if st < 0 {
                            return Ok(true);
                        }
                        i64::MAX
                    }
                    None => {
                        if st > 0 {
                            return Ok(true);
                        }
                        i64::MIN
                    }
                }
            } else {
                return Err(self.for_error("limit", limit));
            };
            if (st > 0 && i0 > lim) || (st < 0 && i0 < lim) {
                return Ok(true);
            }
            let count = if st > 0 {
                (lim as u64).wrapping_sub(i0 as u64) / st as u64
            } else {
                (i0 as u64).wrapping_sub(lim as u64) / ((-(st + 1)) as u64 + 1)
            };
            // The count lives in a register the collector scans; see SLOW_LOOP.
            // No fuel budget reaches 2^62 iterations.
            let count = count.min(MAX_COUNT);
            let inline = step.is_int() && init.is_int() && fits_inline(lim);
            self.stack[ra + 1] = Value(if inline { count } else { count | SLOW_LOOP });
            self.stack[ra + 3] = init;
            return Ok(false);
        }
        let Some(lim) = self.ints.to_f64(limit) else {
            return Err(self.for_error("limit", limit));
        };
        let Some(st) = self.ints.to_f64(step) else {
            return Err(self.for_error("step", step));
        };
        let Some(i0) = self.ints.to_f64(init) else {
            return Err(self.for_error("initial value", init));
        };
        if st == 0.0 {
            return Err(self.rt_error("'for' step is zero"));
        }
        if if st > 0.0 { !(i0 <= lim) } else { !(i0 >= lim) } {
            return Ok(true);
        }
        self.stack[ra] = Value::float(i0);
        self.stack[ra + 1] = Value::float(lim);
        self.stack[ra + 2] = Value::float(st);
        self.stack[ra + 3] = Value::float(i0);
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use crate::vm::{Limits, Vm};

    fn used(src: &str) -> u64 {
        let mut vm = Vm::new(Limits { fuel: 10_000_000, ..Limits::default() }, ());
        vm.open_stdlib();
        vm.exec(src.as_bytes(), None).unwrap();
        10_000_000 - vm.fuel_left().unwrap()
    }

    #[test]
    fn fuel_window_refills_exactly() {
        // The same counts `tests/host.rs` pins with the full window.
        assert_eq!(used("local s = 0 for i = 1, 1000 do if i % 3 == 0 then s = s + i elseif i % 5 == 0 then s = s - 1 else s = s + 1 end end"), 5807);
        assert_eq!(used("local function f(n) if n < 2 then return n end return f(n - 1) + f(n - 2) end local x = f(15)"), 10854);
        assert_eq!(used("local s = string.rep('ab', 1000) local n = 0 for w in s:gmatch('ab') do n = n + 1 end local t = {} for i = 1, 200 do t[i] = (i * 37) % 101 end table.sort(t)"), 7504);
        let mut vm = Vm::new(Limits { fuel: 777, ..Limits::default() }, ());
        vm.open_stdlib();
        let r = vm.exec(b"local n = 0 local ok = pcall(function() while true do n = n + 1 end end) return n, ok", None).unwrap();
        assert_eq!(vm.to_int(r[0]), Some(194));
    }
}
