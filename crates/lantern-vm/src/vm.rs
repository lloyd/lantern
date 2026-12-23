use crate::error::{Error, ErrorKind};
use crate::fmt::fmt_number;
use crate::heap::*;
use crate::ints::{Ints, Num};
use crate::strings::Interner;
use crate::table::{KeyError, Table};
use crate::value::*;
use lantern_compiler::opcode::{self, Op};
use lantern_compiler::{Const, Proto};
use std::cell::Cell;
use std::rc::Rc;

/// Resource limits. Zero means unlimited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Instructions a script may execute before `refuel`.
    pub fuel: u64,
    /// Script call depth per thread.
    pub max_call_depth: u32,
    /// Approximate bytes of heap: tables, closures, coroutines, strings, stacks.
    pub max_memory: usize,
    /// Instructions between calls to the host's check (`Vm::set_check`), which
    /// can interrupt the run.  Zero means no check.
    pub slice: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { fuel: 10_000_000, max_call_depth: 256, max_memory: 0, slice: 0 }
    }
}

impl Limits {
    pub fn unlimited() -> Self {
        Limits { fuel: 0, max_call_depth: 256, max_memory: 0, slice: 0 }
    }
}

/// Native re-entrancy bound (metamethods, pcall from natives, nested resumes):
/// keeps the host's own stack safe whatever the script does.
pub const MAX_NATIVE_DEPTH: u32 = 200;
/// Bytes of the host's own stack that nested native re-entry may use. Checked
/// as well as the depth because frame sizes differ between builds.
pub const MAX_NATIVE_STACK: usize = 512 * 1024;
/// Hard cap on any single string.
pub const MAX_STR_LEN: usize = 1 << 30;
/// Bytes a string operation may copy, hash or compare for one unit of fuel.
/// Measured: an instruction costs about 2 ns and building a string about 0.25
/// to 0.6 ns per byte, so 8 bytes keep byte work near the instruction rate.
pub const BYTES_PER_FUEL: u64 = 8;
/// Hops through `__index` / `__newindex` tables before giving up.
const MAX_META_CHAIN: usize = 100;
/// Free registers kept above every frame for natives' convenience.
pub(crate) const STACK_SLACK: usize = 8;

/// Arguments of a native call; they live on the VM stack at `base..base+n`.
#[derive(Clone, Copy, Debug)]
pub struct Args {
    pub base: usize,
    pub n: usize,
    /// The function value being called (a native closure reads its upvalues through it).
    pub callee: Value,
}

/// A native function: reads its arguments through `Args`, pushes results with
/// `Vm::ret`, and returns `Err` to raise.
pub type NativeFn<H> = fn(&mut Vm<H>, Args) -> Result<(), Error>;

pub(crate) struct NativeEntry<H> {
    pub f: NativeFn<H>,
    pub name: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Outcome {
    Return,
    Yield,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mm {
    Index,
    NewIndex,
    Call,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Unm,
    Len,
    Concat,
    Eq,
    Lt,
    Le,
    ToString,
}

const MM_NAMES: [&str; 16] = [
    "__index",
    "__newindex",
    "__call",
    "__add",
    "__sub",
    "__mul",
    "__div",
    "__mod",
    "__pow",
    "__unm",
    "__len",
    "__concat",
    "__eq",
    "__lt",
    "__le",
    "__tostring",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arith {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
}

impl Arith {
    fn mm(self) -> Mm {
        match self {
            Arith::Add => Mm::Add,
            Arith::Sub => Mm::Sub,
            Arith::Mul => Mm::Mul,
            Arith::Div => Mm::Div,
            Arith::Mod => Mm::Mod,
            Arith::Pow => Mm::Pow,
        }
    }
}

/// A Lantern virtual machine. Self-contained: no global state; many may coexist.
/// `H` is the host state every native can reach through `host()` / `host_mut()`.
pub struct Vm<H = ()> {
    pub(crate) ints: Ints,
    pub(crate) stack: Vec<Value>,
    pub(crate) frames: Vec<Frame>,
    pub(crate) open: Vec<*mut Upval>,
    pub(crate) top: usize,
    pub(crate) nested: u32,
    pub(crate) current_co: Option<u32>,
    pub(crate) main_saved: ThreadState,
    pub(crate) co_chain: Vec<u32>,
    pub(crate) yield_vals: Vec<Value>,
    /// The yield in flight was asked for by `request_host_yield`.
    pub(crate) host_yield: bool,

    pub heap: Heap,
    pub strings: Interner,
    pub(crate) globals: u32,
    pub(crate) string_meta: Value,
    pub(crate) natives: Vec<NativeEntry<H>>,
    pub(crate) ret_buf: Vec<Value>,
    pub limits: Limits,
    /// Fuel the dispatch loop counts down: at most one slice of the budget.
    pub(crate) fuel: i64,
    /// The rest of the budget, moved into `fuel` a slice at a time.
    pub(crate) fuel_reserve: i64,
    pub(crate) check: Option<fn(&mut H) -> bool>,
    pub(crate) interrupted: bool,
    pub(crate) c_depth: u32,
    pub(crate) stack_base: usize,
    pub(crate) peak_memory: usize,
    pub(crate) fmt_buf: Vec<u8>,
    pub(crate) fmt_out: Vec<u8>,
    /// `limits.max_call_depth` as a frame count, `usize::MAX` when unlimited.
    pub(crate) max_frames: usize,
    pub(crate) rng: u64,
    pub(crate) output: Vec<Vec<u8>>,
    pub(crate) host: H,
    pub(crate) mm: [Value; 16],
    pub(crate) roots: Vec<Value>,
    pub(crate) pcall_fn: Value,
    pub(crate) next_fn: Value,
    pub(crate) ipairs_fn: Value,
    pub(crate) gmatch_iter: Value,
    pub(crate) wrap_call: Value,
    pub(crate) by_native: bool,
    pub(crate) scratch: Vec<u8>,
    pub(crate) closure_bytes: usize,
}

impl Vm<()> {
    /// A VM with default limits and no host state.
    pub fn new_default() -> Self {
        Vm::new(Limits::default(), ())
    }
}

impl<H> Vm<H> {
    /// Creates a VM. Nothing is registered: call `open_stdlib` for the standard library.
    pub fn new(limits: Limits, host: H) -> Self {
        let mut vm = Vm {
            stack: vec![Value::NIL; 64],
            frames: Vec::with_capacity(16),
            open: Vec::new(),
            top: 0,
            nested: 0,
            current_co: None,
            main_saved: ThreadState::default(),
            co_chain: Vec::new(),
            yield_vals: Vec::new(),
            host_yield: false,
            heap: Heap::default(),
            strings: Interner::new(),
            globals: 0,
            string_meta: Value::NIL,
            natives: Vec::new(),
            ret_buf: Vec::with_capacity(16),
            limits,
            fuel: 0,
            fuel_reserve: 0,
            check: None,
            interrupted: false,
            c_depth: 0,
            stack_base: 0,
            peak_memory: 0,
            fmt_buf: Vec::new(),
            fmt_out: Vec::new(),
            max_frames: usize::MAX,
            ints: Ints::default(),
            rng: 12345,
            output: Vec::new(),
            host,
            mm: [Value::NIL; 16],
            roots: Vec::new(),
            pcall_fn: Value::NIL,
            next_fn: Value::NIL,
            ipairs_fn: Value::NIL,
            gmatch_iter: Value::NIL,
            wrap_call: Value::NIL,
            by_native: false,
            scratch: Vec::new(),
            closure_bytes: 0,
        };
        vm.refuel();
        vm.globals = vm.heap.alloc_table(0, 32);
        for (i, n) in MM_NAMES.iter().enumerate() {
            vm.mm[i] = Value::str(vm.strings.intern(n.as_bytes()).0);
        }
        vm
    }

    // ---- host state, limits ----

    pub fn host(&self) -> &H {
        &self.host
    }
    pub fn host_mut(&mut self) -> &mut H {
        &mut self.host
    }
    /// Replaces the host state, returning the old one.
    pub fn replace_host(&mut self, h: H) -> H {
        std::mem::replace(&mut self.host, h)
    }

    /// Restores the instruction budget to `limits.fuel`.
    /// Restores the instruction budget to `limits.fuel` and clears an interrupt.
    pub fn refuel(&mut self) {
        let total = if self.limits.fuel == 0 { i64::MAX } else { self.limits.fuel.min(i64::MAX as u64) as i64 };
        self.interrupted = false;
        self.fuel = total;
        self.fuel_reserve = 0;
        self.split_fuel();
    }

    /// Moves all but one slice of the budget into the reserve.
    fn split_fuel(&mut self) {
        let slice = self.limits.slice.min(i64::MAX as u64) as i64;
        if slice > 0 && self.fuel > slice {
            self.fuel_reserve = self.fuel_reserve.saturating_add(self.fuel - slice);
            self.fuel = slice;
        }
    }

    /// Sets the host's check, called every `limits.slice` instructions.  It
    /// returns false to end the run with `ErrorKind::Interrupted`.  It sees only
    /// host state, so nothing a script can observe depends on it.
    pub fn set_check(&mut self, f: fn(&mut H) -> bool) {
        self.check = Some(f);
    }

    /// The cold path for fuel below zero: start the next slice and ask the host
    /// whether to go on, or report the budget spent.
    #[cold]
    #[inline(never)]
    pub(crate) fn next_slice(&mut self) -> Result<(), Error> {
        if self.interrupted {
            self.fuel = -1;
            return Err(self.interrupt_error());
        }
        if self.fuel_reserve <= 0 || self.fuel.saturating_add(self.fuel_reserve) < 0 {
            self.fuel = self.fuel.saturating_add(self.fuel_reserve.max(0)).min(-1);
            self.fuel_reserve = 0;
            return Err(self.fuel_error());
        }
        self.fuel = self.fuel.saturating_add(self.fuel_reserve);
        self.fuel_reserve = 0;
        self.split_fuel();
        if let Some(check) = self.check {
            if !check(&mut self.host) {
                // Sticky like fuel: a pcall that catches it fails again at the
                // next loop back-edge or call.
                self.interrupted = true;
                self.fuel_reserve = self.fuel_reserve.saturating_add(self.fuel);
                self.fuel = -1;
                return Err(self.interrupt_error());
            }
        }
        Ok(())
    }

    /// Instructions left before `fuel exhausted` (None if unlimited).
    pub fn fuel_left(&self) -> Option<u64> {
        if self.limits.fuel == 0 {
            None
        } else {
            Some((self.fuel.max(0) + self.fuel_reserve) as u64)
        }
    }

    /// Charges natives' work against the budget (pattern steps, sort comparisons, bytes built).
    #[inline]
    pub fn charge(&mut self, n: u64) -> Result<(), Error> {
        self.fuel = self.fuel.saturating_sub(n.min(i64::MAX as u64) as i64);
        if self.fuel < 0 {
            return self.next_slice();
        }
        Ok(())
    }

    pub(crate) fn fuel_error(&mut self) -> Error {
        let mut e = self.rt_error("fuel exhausted");
        e.0.kind = ErrorKind::Fuel;
        e
    }

    // ---- numbers ----

    /// An integer value; any i64.
    #[inline]
    pub fn int(&mut self, i: i64) -> Value {
        self.ints.int(i)
    }

    /// An integer value, checking the memory limit if it had to be added to
    /// the big-integer table.
    #[cold]
    pub(crate) fn int_checked(&mut self, i: i64) -> Result<Value, Error> {
        let before = self.ints.vals.len();
        let v = self.ints.int(i);
        if self.ints.vals.len() != before && self.limits.max_memory != 0 {
            self.check_memory()?;
        }
        Ok(v)
    }

    /// The integer a value holds: an integer, or a float with an exact
    /// integer value in the i64 range.
    pub fn to_int(&self, v: Value) -> Option<i64> {
        self.ints.to_int(v)
    }

    /// Any number as a float.
    pub fn to_number(&self, v: Value) -> Option<f64> {
        self.ints.to_f64(v)
    }

    /// A number as integer or float.
    pub fn number(&self, v: Value) -> Option<Num> {
        self.ints.num(v)
    }

    /// Raw equality: numbers by value across subtypes, everything else by identity.
    pub fn raw_equal(&self, a: Value, b: Value) -> bool {
        self.ints.raw_eq(a, b)
    }

    pub(crate) fn interrupt_error(&mut self) -> Error {
        let mut e = self.rt_error("interrupted");
        e.0.kind = ErrorKind::Interrupted;
        e
    }

    // ---- strings ----

    /// Interns bytes, charging fuel for them; checks the memory limit when the
    /// string is new.
    pub fn new_str(&mut self, b: &[u8]) -> Result<Value, Error> {
        if b.len() > MAX_STR_LEN {
            return Err(self.error_msg("resulting string too large"));
        }
        self.charge(b.len() as u64 / BYTES_PER_FUEL)?;
        let (id, added) = self.strings.intern(b);
        if added && self.limits.max_memory != 0 {
            self.check_memory()?;
        }
        Ok(Value::str(id))
    }

    /// Bytes `a..b` of string `s` as a string, without an intermediate copy.
    pub fn sub_str(&mut self, s: Value, a: usize, b: usize) -> Result<Value, Error> {
        self.charge(b.saturating_sub(a) as u64 / BYTES_PER_FUEL)?;
        let (id, added) = self.strings.intern_sub(s.as_index(), a, b);
        if added && self.limits.max_memory != 0 {
            self.check_memory()?;
        }
        Ok(Value::str(id))
    }

    /// Interns without a memory check (for short, bounded text).
    pub fn intern(&mut self, b: &[u8]) -> Value {
        Value::str(self.strings.intern(b).0)
    }

    pub fn str_bytes(&self, v: Value) -> Option<&[u8]> {
        if v.is_str() {
            Some(self.strings.get(v.as_index()))
        } else {
            None
        }
    }

    /// Text of a string value, invalid UTF-8 replaced.
    pub fn str_lossy(&self, v: Value) -> Option<String> {
        self.str_bytes(v).map(|b| String::from_utf8_lossy(b).into_owned())
    }

    // ---- tables ----

    pub fn new_table(&mut self) -> Value {
        Value::table(self.heap.alloc_table(0, 0))
    }

    pub fn new_table_with(&mut self, narr: usize, nhash: usize) -> Value {
        Value::table(self.heap.alloc_table(narr, nhash))
    }

    #[inline]
    pub fn table(&self, v: Value) -> &Table {
        &self.heap.tables.items[v.as_index() as usize]
    }

    #[inline]
    pub fn table_mut(&mut self, v: Value) -> &mut Table {
        &mut self.heap.tables.items[v.as_index() as usize]
    }

    pub fn raw_get(&self, t: Value, k: Value) -> Value {
        match self.ints.lookup_norm(k) {
            Some(k) => self.table(t).get(k),
            None => Value::NIL,
        }
    }

    /// Raw set; errors on nil or NaN keys and on the memory limit.
    pub fn raw_set(&mut self, t: Value, k: Value, v: Value) -> Result<(), Error> {
        let k = self.ints.key_norm(k);
        match self.table_mut(t).set(k, v) {
            Ok(false) => Ok(()),
            Ok(true) => self.table_grew(t),
            Err(KeyError::Nil) => Err(self.error_msg("index is nil")),
            Err(KeyError::NaN) => Err(self.error_msg("index is NaN")),
        }
    }

    pub fn raw_get_str(&mut self, t: Value, k: &str) -> Value {
        match self.strings.find(k.as_bytes()) {
            Some(id) => self.table(t).get_hash(Value::str(id)),
            None => Value::NIL,
        }
    }

    pub fn raw_set_str(&mut self, t: Value, k: &str, v: Value) -> Result<(), Error> {
        let key = self.intern(k.as_bytes());
        self.raw_set(t, key, v)
    }

    pub(crate) fn table_grew(&mut self, t: Value) -> Result<(), Error> {
        self.heap.table_grew(t.as_index());
        if self.limits.max_memory != 0 {
            self.check_memory()?;
        }
        Ok(())
    }

    /// Next entry in deterministic iteration order; Err if `k` is not in the table.
    pub fn next(&mut self, t: Value, k: Value) -> Result<Option<(Value, Value)>, Error> {
        let k = self.ints.key_norm(k);
        match self.heap.tables.items[t.as_index() as usize].next(k, &self.ints.vals) {
            Ok(r) => Ok(r),
            Err(()) => Err(self.error_msg("invalid key to 'next'")),
        }
    }

    pub fn metatable(&self, v: Value) -> Value {
        if v.is_table() {
            self.table(v).meta
        } else {
            Value::NIL
        }
    }

    pub fn set_metatable(&mut self, t: Value, mt: Value) {
        self.table_mut(t).meta = mt;
    }

    // ---- globals ----

    pub fn globals(&self) -> Value {
        Value::table(self.globals)
    }

    pub fn set_global(&mut self, name: &str, v: Value) {
        let k = self.intern(name.as_bytes());
        let g = self.globals();
        let _ = self.raw_set(g, k, v);
    }

    /// Reads a global without interning the name.
    pub fn get_global(&self, name: &str) -> Value {
        match self.strings.find(name.as_bytes()) {
            Some(id) => self.table(self.globals()).get_hash(Value::str(id)),
            None => Value::NIL,
        }
    }

    /// Names of every global, in iteration order.
    pub fn global_names(&mut self) -> Vec<String> {
        let g = self.globals();
        self.heap.tables.items[g.as_index() as usize]
            .entries(&self.ints.vals)
            .into_iter()
            .filter_map(|(k, _)| self.str_lossy(k))
            .collect()
    }

    /// The table whose `__index` serves method calls on strings.
    pub fn set_string_metatable(&mut self, mt: Value) {
        self.string_meta = mt;
    }

    pub fn string_metatable(&self) -> Value {
        self.string_meta
    }

    // ---- natives ----

    /// Adds a native to the registry and returns its value (does not set a global).
    pub fn native(&mut self, name: &str, f: NativeFn<H>) -> Value {
        self.natives.push(NativeEntry { f, name: name.to_string() });
        Value::native((self.natives.len() - 1) as u32)
    }

    /// Registers a native and sets the global `name` to it.
    pub fn register(&mut self, name: &str, f: NativeFn<H>) -> Value {
        let v = self.native(name, f);
        self.set_global(name, v);
        v
    }

    /// A native closure: `f` with upvalues it reads via `upvalue(args, i)`.
    pub fn native_closure(&mut self, f: Value, upvals: Vec<Value>) -> Value {
        debug_assert!(f.is_native() && f.payload() & NCLOSURE_BIT == 0);
        let id = self.heap.nclosures.alloc(NClosure { f: f.as_index(), upvals });
        self.heap.note_alloc();
        Value::nclosure(id)
    }

    pub fn upvalue(&self, a: &Args, i: usize) -> Value {
        if a.callee.payload() & NCLOSURE_BIT != 0 {
            let c = &self.heap.nclosures.items[(a.callee.payload() & !NCLOSURE_BIT) as usize];
            c.upvals.get(i).copied().unwrap_or(Value::NIL)
        } else {
            Value::NIL
        }
    }

    pub fn set_upvalue(&mut self, a: &Args, i: usize, v: Value) {
        if a.callee.payload() & NCLOSURE_BIT != 0 {
            let c = &mut self.heap.nclosures.items[(a.callee.payload() & !NCLOSURE_BIT) as usize];
            if i < c.upvals.len() {
                c.upvals[i] = v;
            }
        }
    }

    pub(crate) fn native_fn(&self, v: Value) -> NativeFn<H> {
        let p = v.payload();
        if p & NCLOSURE_BIT != 0 {
            self.natives[self.heap.nclosures.items[(p & !NCLOSURE_BIT) as usize].f as usize].f
        } else {
            self.natives[p as usize].f
        }
    }

    pub(crate) fn native_name(&self, v: Value) -> &str {
        let p = v.payload();
        let i = if p & NCLOSURE_BIT != 0 { self.heap.nclosures.items[(p & !NCLOSURE_BIT) as usize].f } else { p as u32 };
        &self.natives[i as usize].name
    }

    // ---- arguments and results for natives ----

    #[inline]
    pub fn arg(&self, a: &Args, i: usize) -> Value {
        if i < a.n {
            self.stack[a.base + i]
        } else {
            Value::NIL
        }
    }

    #[inline]
    pub fn ret(&mut self, v: Value) {
        self.ret_buf.push(v);
    }

    #[inline]
    pub fn ret1(&mut self, v: Value) -> Result<(), Error> {
        self.ret_buf.push(v);
        Ok(())
    }

    /// Lines printed by `print`, oldest first; drains the buffer.
    pub fn take_output(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.output)
    }

    pub(crate) fn push_output(&mut self, line: Vec<u8>) {
        self.output.push(line);
    }

    // ---- RNG ----

    /// xorshift64 (13, 7, 17); the new state is the output.
    pub fn rng_next(&mut self) -> u64 {
        let mut s = self.rng;
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        self.rng = s;
        s
    }
    pub fn rng_seed(&mut self, seed: u64) {
        self.rng = if seed == 0 { 1 } else { seed };
    }
    pub fn rng_state(&self) -> u64 {
        self.rng
    }
    pub fn set_rng_state(&mut self, s: u64) {
        self.rng_seed(s);
    }

    // ---- roots ----

    /// Keeps a value alive across collections until `unpin`.
    pub fn pin(&mut self, v: Value) {
        self.roots.push(v);
    }

    pub fn unpin(&mut self, v: Value) {
        if let Some(i) = self.roots.iter().rposition(|x| *x == v) {
            self.roots.swap_remove(i);
        }
    }

    // ---- loading ----

    /// Parses and compiles `src` and returns it as a function value, not yet run.
    pub fn load(&mut self, src: &[u8], chunk: Option<&str>) -> Result<Value, Error> {
        let name = match chunk {
            Some(n) => n.to_string(),
            None => lantern_compiler::default_chunk_name(src),
        };
        let tree = lantern_syntax::parse(src).map_err(|e| self.syntax_error(&name, e.span.line, &e.message))?;
        let proto = lantern_compiler::compile(&tree, &name).map_err(|e| self.syntax_error(&name, e.line, &e.message))?;
        self.load_proto(&proto)
    }

    /// Loads an already-compiled prototype as a function value.
    pub fn load_proto(&mut self, p: &Rc<Proto>) -> Result<Value, Error> {
        let lp = self.link(p)?;
        if !lp.upvals.is_empty() {
            return Err(self.error_msg("main chunk cannot have upvalues"));
        }
        let id = self.heap.closures.alloc(Closure { proto: Rc::as_ptr(&lp), proto_rc: Some(lp), upvals: Vec::new() });
        self.heap.note_alloc();
        Ok(Value::func(id))
    }

    /// Compiles, loads and runs `src`, returning the values of its `return`.
    pub fn exec(&mut self, src: &[u8], chunk: Option<&str>) -> Result<Vec<Value>, Error> {
        let f = self.load(src, chunk)?;
        self.call(f, &[])
    }

    fn syntax_error(&mut self, chunk: &str, line: u32, msg: &str) -> Error {
        let text = format!("{chunk}:{line}: {msg}");
        let v = self.intern(text.as_bytes());
        let mut e = Error::new(ErrorKind::Syntax, v);
        e.0.message = text;
        e
    }

    /// Resolves constants and verifies operands so the dispatch loop may
    /// index registers, constants and code without bounds checks.
    fn link(&mut self, p: &Rc<Proto>) -> Result<Rc<LProto>, Error> {
        let k: Vec<Value> = p
            .consts
            .iter()
            .map(|c| match c {
                Const::Int(i) => self.ints.int(*i),
                Const::Float(f) => Value::float(*f),
                Const::Str(s) => Value::str(self.strings.intern(s).0),
            })
            .collect();
        let children = p.protos.iter().map(|c| self.link(c)).collect::<Result<Vec<_>, _>>()?;
        if let Err(m) = verify(p, &children) {
            return Err(self.error_msg(&format!("invalid bytecode: {m}")));
        }
        let ic = (0..p.code.len()).map(|_| Cell::new(0)).collect();
        Ok(Rc::new(LProto {
            code: p.code.clone().into_boxed_slice(),
            k: k.into_boxed_slice(),
            ic,
            children: children.into_boxed_slice(),
            upvals: p.upvals.clone().into_boxed_slice(),
            nparams: p.nparams as usize,
            is_vararg: p.is_vararg,
            max_stack: p.max_stack as usize,
            src: p.clone(),
        }))
    }

    // ---- errors ----

    /// A runtime error with a string message and no position.
    pub fn error_msg(&mut self, msg: &str) -> Error {
        let v = self.intern(msg.as_bytes());
        Error::new(ErrorKind::Runtime, v)
    }

    /// A runtime error with any error value.
    pub fn error_value(&mut self, v: Value) -> Error {
        Error::new(ErrorKind::Runtime, v)
    }

    /// `bad argument #i to 'f' (msg)`.
    pub fn arg_error(&mut self, i: usize, fname: &str, msg: &str) -> Error {
        self.rt_error(&format!("bad argument #{i} to '{fname}' ({msg})"))
    }

    /// "chunk:line:" of the script frame `level` frames up (1 = innermost), if any.
    pub fn where_(&self, level: usize) -> Option<String> {
        let level = if self.by_native { level.checked_sub(1)? } else { level };
        if level == 0 || level > self.frames.len() {
            return None;
        }
        let f = &self.frames[self.frames.len() - level];
        // SAFETY: frame protos are kept alive by the closure in the frame's function slot.
        let p = unsafe { &*f.proto };
        let line = p.src.lines.get(f.pc.saturating_sub(1)).copied().unwrap_or(0);
        Some(format!("{}:{}:", p.src.chunk, line))
    }

    /// A runtime error at the current script position.
    pub(crate) fn rt_error(&mut self, msg: &str) -> Error {
        let text = match self.where_(1) {
            Some(w) => format!("{w} {msg}"),
            None => msg.to_string(),
        };
        let v = self.intern(text.as_bytes());
        Error::new(ErrorKind::Runtime, v)
    }

    pub(crate) fn overflow_error(&mut self) -> Error {
        let mut e = self.rt_error("stack overflow");
        e.0.kind = ErrorKind::StackOverflow;
        e
    }

    pub(crate) fn memory_error(&mut self) -> Error {
        let mut e = self.error_msg("not enough memory");
        e.0.kind = ErrorKind::Memory;
        e
    }

    /// Approximate bytes in use.
    pub fn memory_used(&self) -> usize {
        self.heap.mem
            + self.strings.byte_size()
            + self.strings.count() * 16
            + self.stack.capacity() * 8
            + self.ints.byte_size()
            + self.closure_bytes
            + self.heap.closures.live * std::mem::size_of::<Closure>()
            + self.heap.upvals.len() * std::mem::size_of::<Upval>()
            + self.heap.coroutines.live * std::mem::size_of::<Coroutine>()
    }

    /// The highest `memory_used` seen at a collection or now, whichever is more.
    pub fn memory_peak(&self) -> usize {
        self.peak_memory.max(self.memory_used())
    }

    pub(crate) fn check_memory(&mut self) -> Result<(), Error> {
        let max = self.limits.max_memory;
        if max == 0 || self.memory_used() <= max {
            return Ok(());
        }
        if self.heap.gc_paused == 0 {
            self.heap.gc_due = true;
        }
        Err(self.memory_error())
    }

    /// Finishes an error leaving the VM: renders text and records a traceback.
    pub(crate) fn finish_error(&mut self, mut e: Error) -> Error {
        if e.0.message.is_empty() {
            e.0.message = self.display_string(e.0.value);
        }
        e
    }

    pub(crate) fn traceback_here(&self, max: usize) -> Vec<(String, u32)> {
        let mut out = Vec::new();
        for f in self.frames.iter().rev().take(max) {
            // SAFETY: as in where_.
            let p = unsafe { &*f.proto };
            let line = p.src.lines.get(f.pc.saturating_sub(1)).copied().unwrap_or(0);
            out.push((p.src.chunk.to_string(), line));
        }
        out
    }

    /// Up to `max` (chunk, line) pairs of the running thread, innermost first.
    pub fn stack_trace(&self, max: usize) -> Vec<(String, u32)> {
        self.traceback_here(max)
    }

    // ---- display ----

    /// The display form of a value, ignoring `__tostring`.
    pub fn display(&self, v: Value, out: &mut Vec<u8>) {
        use std::io::Write;
        if fmt_number(v, &self.ints, out) {
            return;
        }
        match v.kind() {
            Kind::Nil => out.extend_from_slice(b"nil"),
            Kind::Bool => out.extend_from_slice(if v == Value::TRUE { b"true" } else { b"false" }),
            Kind::Str => out.extend_from_slice(self.strings.get(v.as_index())),
            Kind::Table => {
                let _ = write!(out, "table: 0x{:x}", v.payload());
            }
            Kind::Func => {
                let _ = write!(out, "function: 0x{:x}", v.payload());
            }
            Kind::Native => {
                if v.payload() & NCLOSURE_BIT != 0 {
                    let _ =
                        write!(out, "function: native#{}", self.heap.nclosures.items[(v.payload() & !NCLOSURE_BIT) as usize].f);
                } else {
                    let _ = write!(out, "function: native#{}", v.payload());
                }
            }
            Kind::Thread => {
                let _ = write!(out, "thread: 0x{:x}", v.payload());
            }
            Kind::Int | Kind::Float => {}
        }
    }

    pub fn display_string(&self, v: Value) -> String {
        let mut out = Vec::new();
        self.display(v, &mut out);
        String::from_utf8_lossy(&out).into_owned()
    }

    /// `tostring` semantics: `__tostring` if present (it must return a string).
    pub fn tostring(&mut self, v: Value) -> Result<Value, Error> {
        if v.is_str() {
            return Ok(v);
        }
        let h = self.get_mm(v, Mm::ToString);
        if !h.is_nil() {
            let r = self.call1(h, &[v])?;
            if !r.is_str() {
                return Err(self.error_msg("'__tostring' must return a string"));
            }
            return Ok(r);
        }
        let mut out = std::mem::take(&mut self.scratch);
        out.clear();
        self.display(v, &mut out);
        let r = self.intern(&out);
        self.scratch = out;
        Ok(r)
    }

    // ---- stack and frames ----

    #[inline]
    pub(crate) fn ensure_stack(&mut self, n: usize) {
        if n > self.stack.len() {
            self.grow_stack(n);
        }
    }

    #[cold]
    pub(crate) fn grow_stack(&mut self, n: usize) {
        let old = self.stack.as_ptr();
        let new_len = n.max(self.stack.len() * 2);
        self.stack.resize(new_len, Value::NIL);
        if self.stack.as_ptr() != old {
            let base = self.stack.as_mut_ptr();
            for &u in &self.open {
                // SAFETY: open upvalues of the live thread point into this stack at
                // `slot`, which is below the old length and so inside the new buffer.
                unsafe { (*u).v = base.add((*u).slot) };
            }
        }
    }

    /// The open upvalue for stack slot `slot`, created if needed.
    pub(crate) fn find_upval(&mut self, slot: usize) -> *mut Upval {
        let mut i = self.open.len();
        while i > 0 {
            let u = self.open[i - 1];
            // SAFETY: entries of `open` are live upvalues (they are GC roots).
            let s = unsafe { (*u).slot };
            if s == slot {
                return u;
            }
            if s < slot {
                break;
            }
            i -= 1;
        }
        // SAFETY: slot < stack.len() (callers pass a register of a live frame).
        let p = unsafe { self.stack.as_mut_ptr().add(slot) };
        let u = self.heap.new_upval(p, slot);
        self.open.insert(i, u);
        u
    }

    /// Closes every open upvalue at or above `level`.
    #[inline]
    pub(crate) fn close_upvals(&mut self, level: usize) {
        while let Some(&u) = self.open.last() {
            // SAFETY: open upvalues point at live slots of the live stack; closing
            // copies the value into the boxed upvalue and repoints at that copy.
            unsafe {
                if (*u).slot < level {
                    break;
                }
                (*u).closed = *(*u).v;
                (*u).v = &mut (*u).closed;
            }
            self.open.pop();
        }
    }

    /// Pushes a frame for the script closure at `func`.
    #[inline]
    pub(crate) fn push_frame(&mut self, func: usize, nargs: usize, nresults: i32, flags: u8, ret: usize) -> Result<(), Error> {
        let cl_id = self.stack[func].as_index();
        let cl = &self.heap.closures.items[cl_id as usize];
        let proto = cl.proto;
        let upv = cl.upvals.as_ptr();
        // SAFETY: a live closure's proto is kept alive by its Rc.
        let p = unsafe { &*proto };
        if self.frames.len() >= self.max_frames {
            return Err(self.overflow_error());
        }
        let mut base = func + 1;
        let mut nvar = 0;
        if p.is_vararg && nargs > p.nparams {
            // Lua 5.4's layout: the fixed parameters move above the arguments,
            // leaving the extra ones just below the new base for `VarArg`.
            nvar = nargs - p.nparams;
            self.charge(p.nparams as u64)?;
            let fixed = base;
            base += nargs;
            self.ensure_stack(base + p.max_stack + STACK_SLACK);
            self.stack.copy_within(fixed..fixed + p.nparams, base);
        } else {
            self.ensure_stack(base + p.max_stack + STACK_SLACK);
            for i in nargs..p.nparams {
                self.stack[base + i] = Value::NIL;
            }
        }
        self.frames.push(Frame { cl: cl_id, proto, upv, base, ret, pc: 0, nresults, flags, nvar: nvar as u32 });
        Ok(())
    }

    /// Calls the native at `func` with `nargs` arguments; results land at `func..`.
    /// `by_native`: the caller is a native or the host, not a script frame, so
    /// error positions at level 1 name no script line.
    pub(crate) fn call_native(&mut self, func: usize, nargs: usize, by_native: bool) -> Result<usize, Error> {
        let f = self.stack[func];
        let fp = self.native_fn(f);
        self.top = func + 1 + nargs;
        let start = self.ret_buf.len();
        let saved = std::mem::replace(&mut self.by_native, by_native);
        let nints = self.ints.vals.len();
        let mut r = fp(self, Args { base: func + 1, n: nargs, callee: f });
        self.by_native = saved;
        // Natives make integers with the infallible `int`; account for any
        // new big ones here.
        if r.is_ok() && self.ints.vals.len() != nints && self.limits.max_memory != 0 {
            r = self.check_memory();
        }
        let n = self.ret_buf.len() - start;
        match r {
            Ok(()) => {
                self.ensure_stack(func + n + STACK_SLACK);
                self.stack[func..func + n].copy_from_slice(&self.ret_buf[start..]);
                self.ret_buf.truncate(start);
                Ok(n)
            }
            Err(e) => {
                self.ret_buf.truncate(start);
                Err(e)
            }
        }
    }

    /// Replaces a callable table at `func` by its `__call` handler, shifting arguments.
    pub(crate) fn prep_call_meta(&mut self, func: usize, nargs: usize) -> Result<(), Error> {
        let f = self.stack[func];
        let h = self.get_mm(f, Mm::Call);
        if h.is_nil() {
            return Err(self.call_error(f, None));
        }
        self.ensure_stack(func + nargs + 2 + STACK_SLACK);
        self.stack.copy_within(func..func + nargs + 1, func + 1);
        self.stack[func] = h;
        Ok(())
    }

    pub(crate) fn call_error(&mut self, f: Value, name: Option<String>) -> Error {
        let msg = match name {
            Some(n) => format!("attempt to call a {} value ({n})", f.type_name()),
            None => format!("attempt to call a {} value", f.type_name()),
        };
        self.rt_error(&msg)
    }

    /// Calls `f` with arguments; returns all results. Re-entrant: natives may use it.
    pub fn call(&mut self, f: Value, args: &[Value]) -> Result<Vec<Value>, Error> {
        let outermost = self.c_depth == 0;
        let r = self.call_inner(f, args, |vm, func, n| vm.stack[func..func + n].to_vec());
        if outermost {
            return r.map_err(|e| self.finish_error(e));
        }
        r
    }

    /// Calls `f` and returns its first result.
    pub fn call1(&mut self, f: Value, args: &[Value]) -> Result<Value, Error> {
        self.call_inner(f, args, |vm, func, n| if n > 0 { vm.stack[func] } else { Value::NIL })
    }

    fn call_inner<R>(
        &mut self,
        f: Value,
        args: &[Value],
        collect: impl FnOnce(&mut Self, usize, usize) -> R,
    ) -> Result<R, Error> {
        self.check_native_stack()?;
        let func = self.top.max(
            self.frames
                .last()
                .map(|fr| {
                    // SAFETY: as in where_.
                    fr.base + unsafe { (*fr.proto).max_stack }
                })
                .unwrap_or(0),
        );
        self.ensure_stack(func + args.len() + 1 + STACK_SLACK);
        self.stack[func] = f;
        self.stack[func + 1..func + 1 + args.len()].copy_from_slice(args);
        let saved_frames = self.frames.len();
        let saved_top = self.top;
        self.c_depth += 1;
        self.nested += 1;
        let r = self.call_at(func, args.len());
        self.nested -= 1;
        self.c_depth -= 1;
        let out = match r {
            Ok(n) => Ok(collect(self, func, n)),
            Err(e) => {
                self.close_upvals(func);
                self.frames.truncate(saved_frames);
                Err(e)
            }
        };
        self.top = saved_top;
        out
    }

    /// Runs the callable at `func` to completion; results at `func..func+n`.
    pub(crate) fn call_at(&mut self, func: usize, mut nargs: usize) -> Result<usize, Error> {
        for _ in 0..MAX_META_CHAIN {
            let f = self.stack[func];
            if f.is_func() {
                let entry = self.frames.len();
                self.push_frame(func, nargs, -1, F_FRESH, func)?;
                match self.execute(entry)? {
                    Outcome::Return => return Ok(self.top - func),
                    Outcome::Yield => unreachable!("yield is refused in nested calls"),
                }
            } else if f.is_native() {
                return match self.call_native(func, nargs, true) {
                    Err(e) if e.kind() == ErrorKind::Yield => Err(self.yield_refused()),
                    r => r,
                };
            } else {
                self.prep_call_meta(func, nargs)?;
                nargs += 1;
            }
        }
        Err(self.rt_error("'__call' chain too long; possible loop"))
    }

    /// Guards a nested entry into the VM (re-entrant call or resume).
    #[inline]
    fn check_native_stack(&mut self) -> Result<(), Error> {
        let marker = 0u8;
        let sp = &marker as *const u8 as usize;
        if self.c_depth == 0 {
            self.stack_base = sp;
            // `limits` is a public field: pick up changes at each outermost entry.
            self.max_frames = match self.limits.max_call_depth {
                0 => usize::MAX,
                d => d as usize,
            };
        } else if self.c_depth >= MAX_NATIVE_DEPTH || self.stack_base.saturating_sub(sp) > MAX_NATIVE_STACK {
            return Err(self.overflow_error());
        }
        Ok(())
    }

    pub(crate) fn yield_refused(&mut self) -> Error {
        self.host_yield = false;
        if let Some(co) = self.current_co {
            self.heap.coroutines.items[co as usize].awaiting = None;
        }
        if self.current_co.is_none() {
            self.error_msg("attempt to yield from outside a coroutine")
        } else {
            self.error_msg("attempt to yield across a native-call boundary")
        }
    }

    /// Runs frames from `entry` up, catching errors in protected (pcall) frames.
    pub(crate) fn execute(&mut self, entry: usize) -> Result<Outcome, Error> {
        let saved = std::mem::replace(&mut self.by_native, false);
        let r = self.execute_inner(entry);
        self.by_native = saved;
        r
    }

    fn execute_inner(&mut self, entry: usize) -> Result<Outcome, Error> {
        loop {
            match self.run(entry) {
                Ok(o) => return Ok(o),
                Err(e) => {
                    if e.kind() == ErrorKind::Yield {
                        return Err(e);
                    }
                    if let Some(o) = self.catch(entry, e)? {
                        return Ok(o);
                    }
                }
            }
        }
    }

    /// Unwinds `e` to the innermost pcall frame at or above `entry`, leaving
    /// `false, e` as its results.  Err(e) if none catches it; Some(outcome) if
    /// the catching frame was the entry's own.
    pub(crate) fn catch(&mut self, entry: usize, e: Error) -> Result<Option<Outcome>, Error> {
        let Some(i) = (entry..self.frames.len()).rev().find(|&i| self.frames[i].flags & F_PCALL != 0) else {
            return Err(e);
        };
        let fr = self.frames[i];
        self.close_upvals(fr.ret);
        self.frames.truncate(i);
        let dest = fr.ret;
        self.ensure_stack(dest + 2 + STACK_SLACK);
        self.stack[dest] = Value::FALSE;
        self.stack[dest + 1] = e.value();
        self.finish_results(dest, 2, fr.nresults);
        if fr.flags & F_FRESH != 0 {
            return Ok(Some(Outcome::Return));
        }
        Ok(None)
    }

    /// Adjusts `n` results at `dest` to `wanted` (-1: keep all and set top).
    #[inline]
    pub(crate) fn finish_results(&mut self, dest: usize, n: usize, wanted: i32) {
        if wanted < 0 {
            self.top = dest + n;
        } else {
            let w = wanted as usize;
            if n < w {
                self.ensure_stack(dest + w + STACK_SLACK);
                for v in &mut self.stack[dest + n..dest + w] {
                    *v = Value::NIL;
                }
            }
        }
    }

    // ---- metamethods ----

    #[inline]
    pub(crate) fn mt_get(&self, mt: Value, mm: Mm) -> Value {
        if !mt.is_table() {
            return Value::NIL;
        }
        let t = self.table(mt);
        let bit = 1u32 << mm as u32;
        if t.mm_absent.get() & bit != 0 {
            return Value::NIL;
        }
        let v = t.get_hash(self.mm[mm as usize]);
        if v.is_nil() {
            t.mm_absent.set(t.mm_absent.get() | bit);
        }
        v
    }

    #[inline]
    pub fn get_mm(&self, v: Value, mm: Mm) -> Value {
        if v.is_table() {
            self.mt_get(self.table(v).meta, mm)
        } else {
            Value::NIL
        }
    }

    /// `obj[key]` with `__index`. `desc` names the object for error messages.
    pub(crate) fn index_meta(&mut self, obj: Value, key: Value, reg: Option<usize>) -> Result<Value, Error> {
        let mut o = obj;
        // The raw lookups use the normalised key; metamethods see the original.
        let nk = self.ints.lookup_norm(key).unwrap_or(Value::NIL);
        for _ in 0..MAX_META_CHAIN {
            if o.is_table() {
                let t = self.table(o);
                let v = if nk.is_nil() { Value::NIL } else { t.get(nk) };
                if !v.is_nil() {
                    return Ok(v);
                }
                let h = self.mt_get(t.meta, Mm::Index);
                if h.is_nil() {
                    return Ok(Value::NIL);
                }
                if h.is_table() {
                    o = h;
                    continue;
                }
                return self.call1(h, &[o, key]);
            } else if o.is_str() && self.string_meta.is_table() {
                let h = self.mt_get(self.string_meta, Mm::Index);
                if h.is_table() {
                    return Ok(if nk.is_nil() { Value::NIL } else { self.table(h).get(nk) });
                }
                if h.is_nil() {
                    break;
                }
                return self.call1(h, &[o, key]);
            } else {
                break;
            }
        }
        if o.is_table() {
            return Err(self.rt_error("'__index' chain too long; possible loop"));
        }
        let desc = if o == obj { reg.and_then(|r| self.describe_reg(r)) } else { None };
        let msg = match desc {
            Some(d) => format!("attempt to index a {} value ({d})", o.type_name()),
            None => format!("attempt to index a {} value", o.type_name()),
        };
        Err(self.rt_error(&msg))
    }

    /// Public `obj[key]` honouring metamethods.
    pub fn index(&mut self, obj: Value, key: Value) -> Result<Value, Error> {
        self.index_meta(obj, key, None)
    }

    /// `obj[key] = val` with `__newindex`.
    pub(crate) fn newindex_meta(&mut self, obj: Value, key: Value, val: Value, reg: Option<usize>) -> Result<(), Error> {
        let mut o = obj;
        let nk = self.ints.key_norm(key);
        for _ in 0..MAX_META_CHAIN {
            if !o.is_table() {
                let desc = if o == obj { reg.and_then(|r| self.describe_reg(r)) } else { None };
                let msg = match desc {
                    Some(d) => format!("attempt to index a {} value ({d})", o.type_name()),
                    None => format!("attempt to index a {} value", o.type_name()),
                };
                return Err(self.rt_error(&msg));
            }
            let t = self.table(o);
            let h = if t.meta.is_nil() || !t.get(nk).is_nil() { Value::NIL } else { self.mt_get(t.meta, Mm::NewIndex) };
            if h.is_nil() {
                return match self.table_mut(o).set(nk, val) {
                    Ok(false) => Ok(()),
                    Ok(true) => self.table_grew(o),
                    Err(KeyError::Nil) => Err(self.rt_error("index is nil")),
                    Err(KeyError::NaN) => Err(self.rt_error("index is NaN")),
                };
            }
            if h.is_table() {
                o = h;
                continue;
            }
            self.call(h, &[o, key, val])?;
            return Ok(());
        }
        Err(self.rt_error("'__newindex' chain too long; possible loop"))
    }

    /// Public `obj[key] = val` honouring metamethods.
    pub fn set_index(&mut self, obj: Value, key: Value, val: Value) -> Result<(), Error> {
        self.newindex_meta(obj, key, val, None)
    }

    /// Arithmetic on numbers; None if either operand is not a number.
    #[inline]
    pub(crate) fn arith_num(&mut self, op: Arith, a: Value, b: Value) -> Option<Result<Value, Error>> {
        let (na, nb) = (self.ints.num(a)?, self.ints.num(b)?);
        if let (Num::Int(x), Num::Int(y)) = (na, nb) {
            return Some(Ok(match op {
                Arith::Add => return Some(self.int_checked(x.wrapping_add(y))),
                Arith::Sub => return Some(self.int_checked(x.wrapping_sub(y))),
                Arith::Mul => return Some(self.int_checked(x.wrapping_mul(y))),
                Arith::Div => Value::float(x as f64 / y as f64),
                Arith::Mod => {
                    if y == 0 {
                        return Some(Err(self.rt_error("attempt to perform 'n%0'")));
                    }
                    // wrapping_rem: MIN % -1 is 0, not an overflow.
                    let r = x.wrapping_rem(y);
                    return Some(self.int_checked(if r != 0 && (r ^ y) < 0 { r + y } else { r }));
                }
                Arith::Pow => Value::float((x as f64).powf(y as f64)),
            }));
        }
        let (x, y) = (na.to_f64(), nb.to_f64());
        Some(Ok(Value::float(match op {
            Arith::Add => x + y,
            Arith::Sub => x - y,
            Arith::Mul => x * y,
            Arith::Div => x / y,
            Arith::Mod => fmod_floor(x, y),
            Arith::Pow => x.powf(y),
        })))
    }

    pub(crate) fn arith_meta(
        &mut self,
        op: Arith,
        a: Value,
        b: Value,
        regs: (Option<usize>, Option<usize>),
    ) -> Result<Value, Error> {
        if let Some(r) = self.arith_num(op, a, b) {
            return r;
        }
        let mut h = self.get_mm(a, op.mm());
        if h.is_nil() {
            h = self.get_mm(b, op.mm());
        }
        if h.is_nil() {
            let culprit_is_a = !a.is_number();
            let bad = if culprit_is_a { a } else { b };
            let reg = if culprit_is_a { regs.0 } else { regs.1 };
            let msg = match reg.and_then(|r| self.describe_reg(r)) {
                Some(d) => format!("attempt to perform arithmetic on a {} value ({d})", bad.type_name()),
                None => format!("attempt to perform arithmetic on a {} value", bad.type_name()),
            };
            return Err(self.rt_error(&msg));
        }
        self.call1(h, &[a, b])
    }

    /// Public arithmetic with metamethods.
    pub fn arith(&mut self, op: Arith, a: Value, b: Value) -> Result<Value, Error> {
        self.arith_meta(op, a, b, (None, None))
    }

    pub(crate) fn unm_meta(&mut self, a: Value, reg: Option<usize>) -> Result<Value, Error> {
        if let Some(i) = self.ints.get(a) {
            return self.int_checked(i.wrapping_neg());
        }
        if a.is_float() {
            return Ok(Value::float(-a.as_float()));
        }
        let h = self.get_mm(a, Mm::Unm);
        if h.is_nil() {
            let msg = match reg.and_then(|r| self.describe_reg(r)) {
                Some(d) => format!("attempt to perform arithmetic on a {} value ({d})", a.type_name()),
                None => format!("attempt to perform arithmetic on a {} value", a.type_name()),
            };
            return Err(self.rt_error(&msg));
        }
        self.call1(h, &[a, a])
    }

    pub(crate) fn len_meta(&mut self, a: Value, reg: Option<usize>) -> Result<Value, Error> {
        if a.is_str() {
            return Ok(Value::int(self.strings.len_of(a.as_index()) as i64));
        }
        if a.is_table() {
            let h = self.get_mm(a, Mm::Len);
            if h.is_nil() {
                return Ok(Value::int(self.table(a).len() as i64));
            }
            return self.call1(h, &[a]);
        }
        let msg = match reg.and_then(|r| self.describe_reg(r)) {
            Some(d) => format!("attempt to get length of a {} value ({d})", a.type_name()),
            None => format!("attempt to get length of a {} value", a.type_name()),
        };
        Err(self.rt_error(&msg))
    }

    /// `#v` honouring `__len`.
    pub fn len(&mut self, a: Value) -> Result<Value, Error> {
        self.len_meta(a, None)
    }

    pub fn equals(&mut self, a: Value, b: Value) -> Result<bool, Error> {
        if self.ints.raw_eq(a, b) {
            return Ok(true);
        }
        if !(a.is_table() && b.is_table()) {
            return Ok(false);
        }
        let mut h = self.get_mm(a, Mm::Eq);
        if h.is_nil() {
            h = self.get_mm(b, Mm::Eq);
        }
        if h.is_nil() {
            return Ok(false);
        }
        Ok(self.call1(h, &[a, b])?.truthy())
    }

    fn compare_error(&mut self, a: Value, b: Value) -> Error {
        let (ta, tb) = (a.type_name(), b.type_name());
        if ta == tb {
            self.rt_error(&format!("attempt to compare two {ta} values"))
        } else {
            self.rt_error(&format!("attempt to compare {ta} with {tb}"))
        }
    }

    pub fn less_than(&mut self, a: Value, b: Value) -> Result<bool, Error> {
        if a.is_number() && b.is_number() {
            return Ok(self.ints.cmp(a, b) == Some(std::cmp::Ordering::Less));
        }
        if a.is_str() && b.is_str() {
            return Ok(self.strings.get(a.as_index()) < self.strings.get(b.as_index()));
        }
        let mut h = self.get_mm(a, Mm::Lt);
        if h.is_nil() {
            h = self.get_mm(b, Mm::Lt);
        }
        if h.is_nil() {
            return Err(self.compare_error(a, b));
        }
        Ok(self.call1(h, &[a, b])?.truthy())
    }

    pub fn less_equal(&mut self, a: Value, b: Value) -> Result<bool, Error> {
        if a.is_number() && b.is_number() {
            return Ok(self.ints.cmp(a, b).is_some_and(|o| o.is_le()));
        }
        if a.is_str() && b.is_str() {
            return Ok(self.strings.get(a.as_index()) <= self.strings.get(b.as_index()));
        }
        let mut h = self.get_mm(a, Mm::Le);
        if h.is_nil() {
            h = self.get_mm(b, Mm::Le);
        }
        if h.is_nil() {
            return Err(self.compare_error(a, b));
        }
        Ok(self.call1(h, &[a, b])?.truthy())
    }

    /// Concatenates stack[base..base+n] into stack[base], right to left.
    pub(crate) fn concat(&mut self, base: usize, n: usize) -> Result<Value, Error> {
        let strnum = |v: Value| v.is_str() || v.is_number();
        let mut top = base + n;
        while top - base > 1 {
            let (a, b) = (self.stack[top - 2], self.stack[top - 1]);
            if strnum(a) && strnum(b) {
                let mut i = top - 2;
                while i > base && strnum(self.stack[i - 1]) {
                    i -= 1;
                }
                let mut buf = std::mem::take(&mut self.scratch);
                buf.clear();
                for j in i..top {
                    let v = self.stack[j];
                    if v.is_str() {
                        buf.extend_from_slice(self.strings.get(v.as_index()));
                    } else {
                        fmt_number(v, &self.ints, &mut buf);
                    }
                }
                let r = self.new_str(&buf);
                self.scratch = buf;
                self.stack[i] = r?;
                top = i + 1;
            } else {
                let mut h = self.get_mm(a, Mm::Concat);
                if h.is_nil() {
                    h = self.get_mm(b, Mm::Concat);
                }
                if h.is_nil() {
                    let bad = if strnum(a) { b } else { a };
                    return Err(self.rt_error(&format!("attempt to concatenate a {} value", bad.type_name())));
                }
                let r = self.call1(h, &[a, b])?;
                self.stack[top - 2] = r;
                top -= 1;
            }
        }
        Ok(self.stack[base])
    }

    // ---- coroutines ----

    /// Creates a suspended coroutine running `f`.
    pub fn new_coroutine(&mut self, f: Value) -> Value {
        let id = self.heap.coroutines.alloc(Coroutine {
            st: ThreadState::default(),
            status: CoStatus::Suspended,
            entry: f,
            started: false,
            yield_dest: (0, -1),
            host_wait: false,
            awaiting: None,
        });
        self.heap.note_alloc();
        Value::thread(id)
    }

    pub fn coroutine_status(&self, co: Value) -> CoStatus {
        self.heap.coroutines.items[co.as_index() as usize].status
    }

    /// The running coroutine, or None on the main thread.
    pub fn running(&self) -> Option<Value> {
        self.current_co.map(Value::thread)
    }

    /// True when a native may ask to yield right now.
    pub fn is_yieldable(&self) -> bool {
        self.current_co.is_some() && self.nested == 0
    }

    /// From a native: suspend the running coroutine with `vals`, as if the script
    /// had called `coroutine.yield(...)` at this native's call site. Return the
    /// result with `?`; the next resume's arguments become this native's results.
    pub fn request_yield(&mut self, vals: &[Value]) -> Result<(), Error> {
        if self.current_co.is_none() {
            return Err(self.error_msg("attempt to yield from outside a coroutine"));
        }
        self.yield_vals.clear();
        self.yield_vals.extend_from_slice(vals);
        Err(Error::new(ErrorKind::Yield, Value::NIL))
    }

    /// From a native: suspend every coroutine from the running one out to the
    /// one the host resumed, handing `vals` to the host.  The host's next resume
    /// of that coroutine continues this native, with its arguments as the
    /// native's results.  Script coroutines in between can't tell: their
    /// `coroutine.resume` or `wrap` call simply hasn't returned yet.
    pub fn request_host_yield(&mut self, vals: &[Value]) -> Result<(), Error> {
        if !self.is_yieldable() {
            return Err(self.yield_refused());
        }
        self.yield_vals.clear();
        self.yield_vals.extend_from_slice(vals);
        self.host_yield = true;
        Err(Error::new(ErrorKind::Yield, Value::NIL))
    }

    /// True after `resume` returns because of `request_host_yield`, false after
    /// a script's own `coroutine.yield`.
    pub fn host_yield_pending(&self) -> bool {
        self.host_yield
    }

    /// True when `co` is suspended on a host yield, which only the host resumes.
    pub fn waiting_on_host(&self, co: Value) -> bool {
        self.heap.coroutines.items[co.as_index() as usize].host_wait
    }

    /// From `coroutine.resume` or `wrap`, after `inner` stopped on a host
    /// yield: suspend the running coroutine too, remembering to resume `inner`
    /// first when the host answers.
    pub(crate) fn pass_host_yield(&mut self, inner: Value, wrap: bool, vals: Vec<Value>) -> Result<(), Error> {
        self.host_yield = false;
        if !self.is_yieldable() {
            return Err(self.yield_refused());
        }
        self.yield_vals = vals;
        let co = self.current_co.unwrap();
        self.heap.coroutines.items[co as usize].awaiting = Some((inner.as_index(), wrap));
        self.host_yield = true;
        Err(Error::new(ErrorKind::Yield, Value::NIL))
    }

    /// Resumes the coroutine `id` was waiting on with the host's answer, then
    /// hands its outcome to `id`'s `coroutine.resume` or `wrap` call site.
    fn continue_awaiting(
        &mut self,
        id: u32,
        inner: u32,
        wrap: bool,
        args: &[Value],
        slot: usize,
        wanted: i32,
    ) -> Result<Outcome, Error> {
        self.heap.coroutines.items[inner as usize].host_wait = false;
        let r = self.resume(Value::thread(inner), args)?;
        if self.host_yield {
            self.yield_vals = r.unwrap_or_default();
            self.heap.coroutines.items[id as usize].awaiting = Some((inner, wrap));
            return Ok(Outcome::Yield);
        }
        let vals = match (r, wrap) {
            (Ok(vals), false) => std::iter::once(Value::TRUE).chain(vals).collect(),
            (Err(e), false) => vec![Value::FALSE, e],
            (Ok(vals), true) => vals,
            (Err(e), true) => {
                let err = self.wrap_error(e)?;
                return match self.catch(0, err)? {
                    Some(o) => Ok(o),
                    None => self.execute(0),
                };
            }
        };
        self.ensure_stack(slot + vals.len() + STACK_SLACK);
        self.stack[slot..slot + vals.len()].copy_from_slice(&vals);
        self.finish_results(slot, vals.len(), wanted);
        self.execute(0)
    }

    /// The error a `wrap` call raises for a failed coroutine: its message with
    /// the caller's position in front, as Lua does.
    pub(crate) fn wrap_error(&mut self, e: Value) -> Result<Error, Error> {
        if let (Some(msg), Some(w)) = (self.str_bytes(e), self.where_(1)) {
            let mut text = w.into_bytes();
            text.push(b' ');
            text.extend_from_slice(msg);
            let s = self.new_str(&text)?;
            return Ok(self.error_value(s));
        }
        Ok(self.error_value(e))
    }

    fn swap_thread(&mut self, st: &mut ThreadState) {
        std::mem::swap(&mut self.stack, &mut st.stack);
        std::mem::swap(&mut self.frames, &mut st.frames);
        std::mem::swap(&mut self.open, &mut st.open);
        std::mem::swap(&mut self.top, &mut st.top);
        std::mem::swap(&mut self.nested, &mut st.nested);
    }

    /// Resumes `co`. Ok(Ok(values)) on yield or return, Ok(Err(error value)) if
    /// the coroutine failed or cannot be resumed.
    pub fn resume(&mut self, co: Value, args: &[Value]) -> Result<Result<Vec<Value>, Value>, Error> {
        let id = co.as_index();
        match self.heap.coroutines.items[id as usize].status {
            CoStatus::Suspended => {}
            CoStatus::Dead => return Ok(Err(self.intern(b"cannot resume dead coroutine"))),
            _ => return Ok(Err(self.intern(b"cannot resume non-suspended coroutine"))),
        }
        self.check_native_stack()?;
        self.host_yield = false;
        self.c_depth += 1;
        let prev = self.current_co;
        if let Some(p) = prev {
            self.heap.coroutines.items[p as usize].status = CoStatus::Normal;
            self.co_chain.push(p);
        }
        let mut st = std::mem::take(&mut self.heap.coroutines.items[id as usize].st);
        self.swap_thread(&mut st);
        match prev {
            None => self.main_saved = st,
            Some(p) => self.heap.coroutines.items[p as usize].st = st,
        }
        self.current_co = Some(id);
        let c = &mut self.heap.coroutines.items[id as usize];
        c.status = CoStatus::Running;
        let first = !c.started;
        c.started = true;
        let entry = c.entry;
        let dest = c.yield_dest;

        let r = if first {
            self.ensure_stack(args.len() + 1 + STACK_SLACK);
            self.stack[0] = entry;
            self.stack[1..1 + args.len()].copy_from_slice(args);
            self.start_coroutine(args.len())
        } else if let Some((inner, wrap)) = self.heap.coroutines.items[id as usize].awaiting.take() {
            self.continue_awaiting(id, inner, wrap, args, dest.0, dest.1)
        } else {
            let (slot, wanted) = dest;
            self.ensure_stack(slot + args.len() + STACK_SLACK);
            self.stack[slot..slot + args.len()].copy_from_slice(args);
            self.finish_results(slot, args.len(), wanted);
            self.execute(0)
        };

        let result = match r {
            Ok(Outcome::Return) => {
                let vals = self.stack[0..self.top].to_vec();
                self.heap.coroutines.items[id as usize].status = CoStatus::Dead;
                Ok(Ok(vals))
            }
            Ok(Outcome::Yield) => {
                let c = &mut self.heap.coroutines.items[id as usize];
                c.status = CoStatus::Suspended;
                c.host_wait = self.host_yield;
                Ok(Ok(std::mem::take(&mut self.yield_vals)))
            }
            Err(e) => {
                self.host_yield = false;
                self.close_upvals(0);
                self.frames.clear();
                self.heap.coroutines.items[id as usize].status = CoStatus::Dead;
                self.heap.coroutines.items[id as usize].awaiting = None;
                match e.kind() {
                    ErrorKind::Runtime
                    | ErrorKind::StackOverflow
                    | ErrorKind::Memory
                    | ErrorKind::Fuel
                    | ErrorKind::Interrupted => Ok(Err(e.value())),
                    _ => Err(e),
                }
            }
        };

        let mut st = match prev {
            None => std::mem::take(&mut self.main_saved),
            Some(p) => std::mem::take(&mut self.heap.coroutines.items[p as usize].st),
        };
        self.swap_thread(&mut st);
        let dead = self.heap.coroutines.items[id as usize].status == CoStatus::Dead;
        if dead {
            st = ThreadState::default();
        }
        self.heap.coroutines.items[id as usize].st = st;
        self.current_co = prev;
        if let Some(p) = prev {
            self.co_chain.pop();
            self.heap.coroutines.items[p as usize].status = CoStatus::Running;
        }
        self.c_depth -= 1;
        result
    }

    fn start_coroutine(&mut self, nargs: usize) -> Result<Outcome, Error> {
        let mut nargs = nargs;
        for _ in 0..MAX_META_CHAIN {
            let f = self.stack[0];
            if f.is_func() {
                self.push_frame(0, nargs, -1, F_FRESH, 0)?;
                return self.execute(0);
            } else if f.is_native() {
                return match self.call_native(0, nargs, true) {
                    Ok(n) => {
                        self.top = n;
                        Ok(Outcome::Return)
                    }
                    Err(e) if e.kind() == ErrorKind::Yield => {
                        let c = &mut self.heap.coroutines.items[self.current_co.unwrap() as usize];
                        c.yield_dest = (0, -1);
                        Ok(Outcome::Yield)
                    }
                    Err(e) => Err(e),
                };
            } else {
                self.prep_call_meta(0, nargs)?;
                nargs += 1;
            }
        }
        Err(self.rt_error("'__call' chain too long; possible loop"))
    }

    // ---- diagnostics for error messages ----

    /// Names what loaded register `reg` before `pc` in the current function.
    pub(crate) fn describe_reg(&self, reg: usize) -> Option<String> {
        let f = self.frames.last()?;
        // SAFETY: as in where_.
        let p = unsafe { &*f.proto };
        let code = &p.code;
        let mut pc = f.pc.checked_sub(1)?;
        let at = pc as u32;
        if let Some(l) = p.src.locals.iter().rev().find(|l| l.reg as usize == reg && l.start <= at && at < l.end) {
            return Some(format!("local '{}'", String::from_utf8_lossy(&l.name)));
        }
        while pc > 0 {
            pc -= 1;
            let i = code[pc];
            let o = Op::from_u8(opcode::op(i))?;
            if o == Op::SetList {
                continue;
            }
            if opcode::a(i) != reg {
                if matches!(o, Op::Jmp | Op::ForLoop | Op::TForLoop | Op::ForPrep) {
                    return None;
                }
                continue;
            }
            let kname = |k: usize| p.k.get(k).and_then(|v| self.str_lossy(*v));
            return match o {
                Op::GetGlobal => kname(opcode::bx(i)).map(|n| format!("global '{n}'")),
                Op::GetField => kname(opcode::c(i)).map(|n| format!("field '{n}'")),
                Op::SelfOp => kname(opcode::c(i)).map(|n| format!("method '{n}'")),
                Op::GetUpval => p.upvals.get(opcode::b(i)).map(|u| format!("upvalue '{}'", String::from_utf8_lossy(&u.name))),
                _ => None,
            };
        }
        None
    }
}

/// Floored float modulo, as `%` defines it.
pub(crate) fn fmod_floor(a: f64, b: f64) -> f64 {
    let m = a % b;
    if m != 0.0 && (m < 0.0) != (b < 0.0) {
        m + b
    } else {
        m
    }
}

/// Checks every operand the dispatch loop trusts.
fn verify(p: &Proto, children: &[Rc<LProto>]) -> Result<(), String> {
    use opcode::*;
    let n = p.code.len();
    let ms = p.max_stack as usize;
    let nk = p.consts.len();
    if n == 0 || !matches!(Op::from_u8(op(p.code[n - 1])), Some(Op::Return0 | Op::Return | Op::Return1 | Op::Jmp)) {
        return Err("function does not end in a return".into());
    }
    if ms < p.nparams as usize || p.max_stack > 250 {
        return Err("bad frame size".into());
    }
    let reg = |r: usize| if r < ms { Ok(()) } else { Err(format!("register {r} out of range")) };
    let kidx = |k: usize| if k < nk { Ok(()) } else { Err(format!("constant {k} out of range")) };
    let target = |t: i64| if t >= 0 && (t as usize) < n { Ok(()) } else { Err("jump out of range".to_string()) };
    let mut pc = 0;
    while pc < n {
        let i = p.code[pc];
        let o = Op::from_u8(op(i)).ok_or("unknown opcode")?;
        let (ra, rb, rc) = (a(i), b(i), c(i));
        if matches!(
            o,
            Op::Eq | Op::Lt | Op::Le | Op::EqK | Op::EqI | Op::LtI | Op::LeI | Op::GtI | Op::GeI | Op::Test | Op::TestSet
        ) && p.code.get(pc + 1).and_then(|&j| Op::from_u8(op(j))) != Some(Op::Jmp)
        {
            return Err("test not followed by a jump".into());
        }
        match o {
            Op::Move | Op::Unm | Op::Not | Op::Len => {
                reg(ra)?;
                reg(rb)?;
            }
            Op::LoadK => {
                reg(ra)?;
                kidx(bx(i))?;
            }
            Op::LoadI | Op::LoadTrue | Op::LoadFalse | Op::Close => reg(ra)?,
            Op::LoadFalseSkip => {
                reg(ra)?;
                target(pc as i64 + 2)?;
            }
            Op::LoadNil => reg(ra + rb)?,
            Op::GetUpval | Op::SetUpval => {
                reg(ra)?;
                if rb >= p.upvals.len() {
                    return Err("upvalue out of range".into());
                }
            }
            Op::GetGlobal | Op::SetGlobal => {
                reg(ra)?;
                kidx(bx(i))?;
                if !matches!(p.consts[bx(i)], Const::Str(_)) {
                    return Err("global name is not a string".into());
                }
            }
            Op::GetField | Op::SelfOp => {
                reg(ra + if o == Op::SelfOp { 1 } else { 0 })?;
                reg(rb)?;
                kidx(rc)?;
            }
            Op::SetField => {
                reg(ra)?;
                kidx(rb)?;
                reg(rc)?;
            }
            Op::GetTable
            | Op::SetTable
            | Op::Add
            | Op::Sub
            | Op::Mul
            | Op::Div
            | Op::Mod
            | Op::Pow
            | Op::Eq
            | Op::Lt
            | Op::Le => {
                reg(ra)?;
                reg(rb)?;
                reg(rc)?;
            }
            Op::GetIndex | Op::AddI => {
                reg(ra)?;
                reg(rb)?;
            }
            Op::SetIndex => {
                reg(ra)?;
                reg(rc)?;
            }
            Op::AddK | Op::SubK | Op::MulK | Op::DivK | Op::ModK | Op::PowK => {
                reg(ra)?;
                reg(rb)?;
                kidx(rc)?;
                if matches!(p.consts[rc], Const::Str(_)) {
                    return Err("arithmetic constant is not a number".into());
                }
            }
            Op::NewTable => reg(ra)?,
            Op::SetList => {
                reg(ra + rb)?;
                pc += 1;
                if pc >= n {
                    return Err("truncated SetList".into());
                }
            }
            Op::Concat => {
                if rb < 2 {
                    return Err("bad concat".into());
                }
                reg(ra + rb - 1)?;
            }
            Op::Jmp => target(pc as i64 + 1 + sj(i) as i64)?,
            Op::EqK => {
                reg(ra)?;
                kidx(rb)?;
            }
            Op::EqI | Op::LtI | Op::LeI | Op::GtI | Op::GeI | Op::Test => {
                reg(ra)?;
                target(pc as i64 + 2)?;
            }
            Op::TestSet => {
                reg(ra)?;
                reg(rb)?;
                target(pc as i64 + 2)?;
            }
            Op::Call => {
                reg(ra)?;
                if rb > 0 {
                    reg(ra + rb - 1)?;
                }
                if rc > 1 {
                    reg(ra + rc - 2)?;
                }
            }
            Op::Return => {
                if rb > 1 {
                    reg(ra + rb - 2)?;
                } else if rb == 0 {
                    reg(ra).or_else(|_| if ra == ms { Ok(()) } else { Err("return range".to_string()) })?;
                }
            }
            Op::Return0 => {}
            Op::VarArg => {
                if !p.is_vararg {
                    return Err("'...' in a fixed-arity function".into());
                }
                reg(ra)?;
                if rc > 1 {
                    reg(ra + rc - 2)?;
                }
            }
            Op::Return1 => reg(ra)?,
            Op::ForPrep => {
                reg(ra + 3)?;
                target(pc as i64 + bx(i) as i64 + 2)?;
            }
            Op::ForLoop | Op::TForLoop => {
                reg(ra + 3)?;
                target(pc as i64 + 1 - bx(i) as i64)?;
            }
            Op::TForCall => {
                reg(ra + 2 + rc.max(1))?;
                reg(ra + 5)?;
            }
            Op::Closure => {
                reg(ra)?;
                let child = children.get(bx(i)).ok_or("closure index out of range")?;
                for u in child.upvals.iter() {
                    if u.in_stack {
                        reg(u.index as usize)?;
                    } else if u.index as usize >= p.upvals.len() {
                        return Err("upvalue out of range".into());
                    }
                }
            }
        }
        pc += 1;
    }
    Ok(())
}
