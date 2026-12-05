//! Stop-the-world mark and sweep with an explicit worklist. Collection only
//! runs at safe points in the dispatch loop (or when the host asks), never
//! inside a native, so values a native holds in Rust locals stay valid until
//! it returns.

use crate::heap::*;
use crate::value::*;
use crate::vm::Vm;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GcCounts {
    pub tables: usize,
    pub closures: usize,
    pub native_closures: usize,
    pub coroutines: usize,
    pub upvalues: usize,
}

struct Marker {
    gray: Vec<Value>,
    tmp: Vec<Value>,
    tmp_up: Vec<*mut Upval>,
}

impl Marker {
    #[inline]
    fn push(&mut self, heap: &mut Heap, v: Value) {
        let id = v.as_index();
        let fresh = match v.tag() {
            TAG_TABLE => heap.tables.mark(id),
            TAG_FUNC => heap.closures.mark(id),
            TAG_NATIVE if v.payload() & NCLOSURE_BIT != 0 => heap.nclosures.mark((v.payload() & !NCLOSURE_BIT) as u32),
            TAG_THREAD => heap.coroutines.mark(id),
            _ => false,
        };
        if fresh {
            self.gray.push(v);
        }
    }

    fn mark_upval(&mut self, heap: &mut Heap, u: *mut Upval) {
        // SAFETY: upvalues reachable from live closures or open lists are not freed
        // before this sweep; `v` points at the closed copy or a live stack slot.
        let v = unsafe {
            if (*u).marked {
                return;
            }
            (*u).marked = true;
            *(*u).v
        };
        self.push(heap, v);
    }

    fn mark_thread(&mut self, heap: &mut Heap, st_stack: &[Value], frames: &[Frame], open: &[*mut Upval]) {
        for &v in st_stack {
            self.push(heap, v);
        }
        for f in frames {
            self.push(heap, Value::func(f.cl));
        }
        for &u in open {
            self.mark_upval(heap, u);
        }
    }
}

impl<H> Vm<H> {
    /// Runs a full collection now; returns the number of objects freed.
    pub fn collect(&mut self) -> usize {
        self.peak_memory = self.peak_memory.max(self.memory_used());
        let mut m = Marker { gray: Vec::with_capacity(256), tmp: Vec::new(), tmp_up: Vec::new() };
        let heap = &mut self.heap;
        m.push(heap, Value::table(self.globals));
        m.push(heap, self.string_meta);
        for &v in self.roots.iter().chain(self.ret_buf.iter()).chain(self.yield_vals.iter()) {
            m.push(heap, v);
        }
        for &v in &[self.pcall_fn, self.next_fn, self.ipairs_fn] {
            m.push(heap, v);
        }
        m.mark_thread(heap, &self.stack, &self.frames, &self.open);
        if self.current_co.is_some() {
            let st = &self.main_saved;
            m.mark_thread(heap, &st.stack, &st.frames, &st.open);
        }
        if let Some(c) = self.current_co {
            m.push(heap, Value::thread(c));
        }
        for &c in &self.co_chain {
            m.push(heap, Value::thread(c));
        }

        while let Some(v) = m.gray.pop() {
            match v.tag() {
                TAG_TABLE => {
                    let t = &heap.tables.items[v.as_index() as usize];
                    let mut refs = std::mem::take(&mut m.tmp);
                    refs.clear();
                    t.for_each_ref(|x| {
                        if !x.is_float() && x.tag() >= TAG_TABLE {
                            refs.push(x)
                        }
                    });
                    for &x in &refs {
                        m.push(heap, x);
                    }
                    m.tmp = refs;
                }
                TAG_FUNC => {
                    let mut ups = std::mem::take(&mut m.tmp_up);
                    ups.clear();
                    ups.extend_from_slice(&heap.closures.items[v.as_index() as usize].upvals);
                    for &u in &ups {
                        m.mark_upval(heap, u);
                    }
                    m.tmp_up = ups;
                }
                TAG_NATIVE => {
                    let vals = heap.nclosures.items[(v.payload() & !NCLOSURE_BIT) as usize].upvals.clone();
                    for x in vals {
                        m.push(heap, x);
                    }
                }
                TAG_THREAD => {
                    let c = &heap.coroutines.items[v.as_index() as usize];
                    let stack = c.st.stack[..c.st.stack.len().min(c.st.top.max(stack_extent(&c.st)))].to_vec();
                    let frames = c.st.frames.clone();
                    let open = c.st.open.clone();
                    let entry = c.entry;
                    let awaiting = c.awaiting;
                    m.push(heap, entry);
                    if let Some((inner, _)) = awaiting {
                        m.push(heap, Value::thread(inner));
                    }
                    m.mark_thread(heap, &stack, &frames, &open);
                }
                _ => {}
            }
        }

        let mut freed = 0;
        let mut mem = heap.mem;
        freed += heap.tables.sweep(|_, t| {
            mem = mem.saturating_sub(t.accounted);
            t.recycle();
        });
        heap.mem = mem;
        let mut vecs = std::mem::take(&mut heap.upvec_pool);
        freed += heap.closures.sweep(|_, c| {
            let v = std::mem::take(&mut c.upvals);
            if vecs.len() < POOL_MAX && v.capacity() <= 16 {
                let mut v = v;
                v.clear();
                vecs.push(v);
            }
            *c = Closure::dead();
        });
        heap.upvec_pool = vecs;
        freed += heap.nclosures.sweep(|_, c| c.upvals = Vec::new());
        freed += heap.coroutines.sweep(|_, c| {
            for &u in &c.st.open {
                // SAFETY: an unreachable coroutine's open upvalues still point into
                // its stack, which is alive until this reset; close them first so
                // closures that outlive the coroutine keep their values.
                unsafe {
                    (*u).closed = *(*u).v;
                    (*u).v = &mut (*u).closed;
                }
            }
            *c = Coroutine::dead();
        });
        let before = heap.upvals.len();
        let mut list = std::mem::take(&mut heap.upvals);
        list.retain(|&u| {
            // SAFETY: every pointer in the list is a live Box; unmarked ones are
            // unreachable from any closure or open list, so releasing them is safe.
            unsafe {
                if (*u).marked {
                    (*u).marked = false;
                    true
                } else {
                    heap.release_upval(u);
                    false
                }
            }
        });
        heap.upvals = list;
        freed += before - heap.upvals.len();

        heap.threshold = (heap.live_count() * 2).max(INITIAL_THRESHOLD);
        heap.gc_due = false;
        freed
    }

    /// Collects if the allocation threshold was reached and collection is not paused.
    #[inline]
    pub(crate) fn maybe_collect(&mut self) {
        if self.heap.gc_due && self.heap.gc_paused == 0 {
            self.collect();
        }
    }

    /// Suspends automatic collection until `resume_gc` (nests).
    pub fn pause_gc(&mut self) {
        self.heap.gc_paused += 1;
    }

    pub fn resume_gc(&mut self) {
        self.heap.gc_paused = self.heap.gc_paused.saturating_sub(1);
    }

    /// Runs `f` with automatic collection suspended: a guard region for
    /// natives that hold several fresh objects only in Rust variables.
    pub fn gc_guard<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        self.pause_gc();
        let r = f(self);
        self.resume_gc();
        r
    }

    pub fn gc_counts(&self) -> GcCounts {
        GcCounts {
            tables: self.heap.tables.live,
            closures: self.heap.closures.live,
            native_closures: self.heap.nclosures.live,
            coroutines: self.heap.coroutines.live,
            upvalues: self.heap.upvals.len(),
        }
    }

    pub fn gc_threshold(&self) -> usize {
        self.heap.threshold
    }

    pub fn set_gc_threshold(&mut self, n: usize) {
        self.heap.threshold = n.max(1);
    }
}

/// Highest stack slot a suspended thread's frames can read.
fn stack_extent(st: &ThreadState) -> usize {
    st.frames
        .last()
        .map(|f| {
            // SAFETY: frame protos are kept alive by their closures, which are on this stack.
            f.base + unsafe { (*f.proto).max_stack }
        })
        .unwrap_or(0)
        .max(st.top)
        .min(st.stack.len())
}
