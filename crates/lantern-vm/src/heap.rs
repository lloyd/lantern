//! Arenas for collectable objects. A value refers to an object by slot index;
//! slots are reused after collection, deterministically (LIFO free list).

use crate::table::Table;
use crate::value::Value;
use lantern_compiler::{Proto, UpvalDesc};
use std::cell::Cell;
use std::rc::Rc;

pub struct Arena<T> {
    pub items: Vec<T>,
    pub alive: Vec<u64>,
    pub marked: Vec<u64>,
    pub free: Vec<u32>,
    pub live: usize,
}

impl<T> Default for Arena<T> {
    fn default() -> Self {
        Arena { items: Vec::new(), alive: Vec::new(), marked: Vec::new(), free: Vec::new(), live: 0 }
    }
}

impl<T> Arena<T> {
    pub fn alloc(&mut self, v: T) -> u32 {
        self.live += 1;
        let id = match self.free.pop() {
            Some(id) => {
                self.items[id as usize] = v;
                id
            }
            None => {
                self.items.push(v);
                let id = (self.items.len() - 1) as u32;
                if id as usize / 64 >= self.alive.len() {
                    self.alive.push(0);
                    self.marked.push(0);
                }
                id
            }
        };
        self.alive[id as usize / 64] |= 1 << (id % 64);
        id
    }

    /// Sets the mark bit; returns true if it was clear.
    #[inline]
    pub fn mark(&mut self, id: u32) -> bool {
        let (w, b) = (id as usize / 64, 1u64 << (id % 64));
        // Stale stack slots may name freed objects; those must stay free.
        if w >= self.alive.len() || self.alive[w] & b == 0 || self.marked[w] & b != 0 {
            return false;
        }
        self.marked[w] |= b;
        true
    }

    pub fn is_alive(&self, id: u32) -> bool {
        let w = id as usize / 64;
        w < self.alive.len() && self.alive[w] & (1 << (id % 64)) != 0
    }

    /// Frees unmarked live slots, calling `reset` on each; clears marks.
    pub fn sweep(&mut self, mut reset: impl FnMut(u32, &mut T)) -> usize {
        let mut freed = 0;
        for w in 0..self.alive.len() {
            let mut dead = self.alive[w] & !self.marked[w];
            while dead != 0 {
                let bit = dead.trailing_zeros();
                dead &= dead - 1;
                let id = (w * 64) as u32 + bit;
                reset(id, &mut self.items[id as usize]);
                self.free.push(id);
                freed += 1;
            }
            self.alive[w] &= self.marked[w];
            self.marked[w] = 0;
        }
        self.live -= freed;
        freed
    }
}

/// A captured variable. While open it aliases a stack slot; closing copies the
/// value into `closed` and points `v` at it. Boxed, so `closed` never moves.
pub struct Upval {
    pub v: *mut Value,
    pub closed: Value,
    pub slot: usize,
    pub marked: bool,
}

/// A prototype loaded into one VM: constants resolved to values and one
/// inline-cache cell per instruction.
pub struct LProto {
    pub code: Box<[u32]>,
    pub k: Box<[Value]>,
    pub ic: Box<[Cell<u32>]>,
    pub children: Box<[Rc<LProto>]>,
    pub upvals: Box<[UpvalDesc]>,
    pub nparams: usize,
    pub is_vararg: bool,
    pub max_stack: usize,
    pub src: Rc<Proto>,
}

pub struct Closure {
    pub proto: *const LProto,
    pub proto_rc: Option<Rc<LProto>>,
    pub upvals: Vec<*mut Upval>,
}

impl Closure {
    pub fn dead() -> Closure {
        Closure { proto: std::ptr::null(), proto_rc: None, upvals: Vec::new() }
    }
}

/// Freed objects' buffers kept for reuse, so steady-state allocation of
/// closures and upvalues needs no malloc. Bounded so a burst of garbage does
/// not pin memory.
pub const POOL_MAX: usize = 4096;

pub struct NClosure {
    pub f: u32,
    pub upvals: Vec<Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoStatus {
    Suspended,
    Running,
    Normal,
    Dead,
}

pub const F_FRESH: u8 = 1;
pub const F_PCALL: u8 = 2;

/// One activation of a script function.
#[derive(Clone, Copy)]
pub struct Frame {
    pub cl: u32,
    pub proto: *const LProto,
    /// The closure's upvalue array. Its buffer never moves: the vector is
    /// fixed once the closure exists and the frame keeps the closure alive.
    pub upv: *const *mut Upval,
    pub base: usize,
    /// Where results go.
    pub ret: usize,
    pub pc: usize,
    /// Results wanted; -1 for all.
    pub nresults: i32,
    pub flags: u8,
    /// Extra arguments of a vararg call, stored just below `base`.
    pub nvar: u32,
}

/// Execution state of a thread: the live one sits in the VM, the others here.
#[derive(Default)]
pub struct ThreadState {
    pub stack: Vec<Value>,
    pub frames: Vec<Frame>,
    pub open: Vec<*mut Upval>,
    pub top: usize,
    /// Nested dispatch loops running inside this thread (yield is refused when > 0).
    pub nested: u32,
}

pub struct Coroutine {
    pub st: ThreadState,
    pub status: CoStatus,
    pub entry: Value,
    pub started: bool,
    /// Where the next resume's values go: (slot, wanted).
    pub yield_dest: (usize, i32),
    /// Suspended by a host yield; only the host may resume it.
    pub host_wait: bool,
    /// The coroutine this one resumed when a host yield passed through it, and
    /// whether that resume was a `wrap` call (true) or `coroutine.resume`.
    pub awaiting: Option<(u32, bool)>,
}

impl Coroutine {
    pub fn dead() -> Coroutine {
        Coroutine {
            st: ThreadState::default(),
            status: CoStatus::Dead,
            entry: Value::NIL,
            started: true,
            yield_dest: (0, 0),
            host_wait: false,
            awaiting: None,
        }
    }
}

pub struct Heap {
    pub tables: Arena<Table>,
    pub closures: Arena<Closure>,
    pub nclosures: Arena<NClosure>,
    pub coroutines: Arena<Coroutine>,
    pub upvals: Vec<*mut Upval>,
    /// Freed upvalue boxes, ready for `new_upval`.
    pub upval_pool: Vec<*mut Upval>,
    /// Emptied upvalue arrays of freed closures.
    pub upvec_pool: Vec<Vec<*mut Upval>>,
    /// Allocations since the last collection that count toward the threshold.
    pub threshold: usize,
    pub gc_due: bool,
    pub gc_paused: u32,
    /// Approximate bytes in use by tables, closures and coroutines.
    pub mem: usize,
}

impl Default for Heap {
    fn default() -> Self {
        Heap {
            tables: Arena::default(),
            closures: Arena::default(),
            nclosures: Arena::default(),
            coroutines: Arena::default(),
            upvals: Vec::new(),
            upval_pool: Vec::new(),
            upvec_pool: Vec::new(),
            threshold: INITIAL_THRESHOLD,
            gc_due: false,
            gc_paused: 0,
            mem: 0,
        }
    }
}

pub const INITIAL_THRESHOLD: usize = 256;

impl Heap {
    pub fn live_count(&self) -> usize {
        self.tables.live + self.closures.live + self.nclosures.live + self.coroutines.live + self.upvals.len()
    }

    #[inline]
    pub fn note_alloc(&mut self) {
        if self.live_count() >= self.threshold {
            self.gc_due = true;
        }
    }

    pub fn alloc_table(&mut self, narr: usize, nhash: usize) -> u32 {
        let id = match self.tables.free.pop() {
            Some(id) => {
                self.tables.live += 1;
                self.tables.alive[id as usize / 64] |= 1 << (id % 64);
                self.tables.items[id as usize].reuse(narr, nhash);
                id
            }
            None => self.tables.alloc(Table::new(narr, nhash)),
        };
        let tb = &mut self.tables.items[id as usize];
        tb.accounted = tb.size_bytes();
        self.mem += tb.accounted;
        self.note_alloc();
        id
    }

    /// An empty upvalue array, reused when one is pooled.
    #[inline]
    pub fn upvec(&mut self, n: usize) -> Vec<*mut Upval> {
        match self.upvec_pool.pop() {
            Some(mut v) => {
                v.reserve(n);
                v
            }
            None => Vec::with_capacity(n),
        }
    }

    /// Releases a dead upvalue box: pooled, or freed when the pool is full.
    ///
    /// # Safety
    /// `u` must be a box from `new_upval` that nothing refers to any more.
    pub unsafe fn release_upval(&mut self, u: *mut Upval) {
        if self.upval_pool.len() < POOL_MAX {
            self.upval_pool.push(u);
        } else {
            drop(Box::from_raw(u));
        }
    }

    /// Re-measures a table after it grew; returns the new memory total.
    #[inline]
    pub fn table_grew(&mut self, id: u32) -> usize {
        let t = &mut self.tables.items[id as usize];
        let now = t.size_bytes();
        self.mem = (self.mem + now).saturating_sub(t.accounted);
        t.accounted = now;
        self.mem
    }

    pub fn new_upval(&mut self, v: *mut Value, slot: usize) -> *mut Upval {
        let fresh = Upval { v, closed: Value::NIL, slot, marked: false };
        let u = match self.upval_pool.pop() {
            Some(u) => {
                // SAFETY: pooled pointers are boxes no closure or list refers to.
                unsafe { *u = fresh };
                u
            }
            None => Box::into_raw(Box::new(fresh)),
        };
        self.upvals.push(u);
        u
    }
}

impl Drop for Heap {
    fn drop(&mut self) {
        for &u in self.upvals.iter().chain(self.upval_pool.iter()) {
            // SAFETY: every pointer in `upvals` and `upval_pool` came from
            // Box::into_raw in new_upval, and each is in exactly one of them.
            unsafe { drop(Box::from_raw(u)) };
        }
    }
}
