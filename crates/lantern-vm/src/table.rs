//! Tables: an array part for keys 1..n and an insertion-ordered hash part for
//! everything else. Iteration order is fully deterministic: array part
//! ascending, then string keys in insertion order, then integer, boolean and
//! float keys in canonical order, then identity keys (tables, functions,
//! threads) in insertion order. Nothing about memory addresses or hashing
//! affects it.

use crate::value::*;
use std::cell::Cell;

/// Below this many hash entries lookups scan linearly; above it an index is kept.
const LINEAR_MAX: usize = 8;

#[derive(Debug, PartialEq, Eq)]
pub enum KeyError {
    Nil,
    NaN,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Order {
    /// Entry order is iteration order.
    Entry,
    /// `order` holds iteration order.
    Built,
    Dirty,
}

pub struct Table {
    /// Keys 1..=len. The last element is never nil, so `len` is always a border.
    pub arr: Vec<Value>,
    keys: Vec<Value>,
    vals: Vec<Value>,
    /// Open-addressed entry index + 1; empty while the hash part is small.
    index: Vec<u32>,
    /// Entries whose value is nil (removed keys awaiting compaction).
    nil_entries: usize,
    order: Vec<u32>,
    rank: Vec<u32>,
    order_state: Order,
    has_str: bool,
    has_content: bool,
    has_ident: bool,
    content_sorted: bool,
    last_content: Value,
    pub meta: Value,
    /// Bit i set: metamethod i is known to be absent from this table.
    pub mm_absent: Cell<u32>,
    /// Bytes last reported to the VM's memory accounting.
    pub accounted: usize,
}

#[inline(always)]
fn hash_key(k: Value) -> usize {
    let h = k.0.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    (h ^ (h >> 32)) as usize
}

/// 0 string, 1 integer/boolean/float, 2 identity.
#[inline]
fn group(k: Value) -> u8 {
    if k.is_str() {
        0
    } else if k.is_int() || k.is_float() || k.tag() == TAG_PRIM {
        1
    } else {
        2
    }
}

/// Order within group 1: integers by value, then false, true, then floats.
/// `ints` resolves big integers.
fn content_cmp(a: Value, b: Value, ints: &[i64]) -> std::cmp::Ordering {
    if a.is_int() && b.is_int() {
        return a.as_int().cmp(&b.as_int());
    }
    fn sub(v: Value, ints: &[i64]) -> (u8, i64, f64) {
        if v.is_int() {
            (0, v.as_int(), 0.0)
        } else if v.is_big() {
            (0, ints[v.big_index()], 0.0)
        } else if v == Value::FALSE {
            (1, 0, 0.0)
        } else if v == Value::TRUE {
            (2, 0, 0.0)
        } else {
            (3, 0, v.as_float())
        }
    }
    let (ga, ia, xa) = sub(a, ints);
    let (gb, ib, xb) = sub(b, ints);
    ga.cmp(&gb).then(ia.cmp(&ib)).then(xa.partial_cmp(&xb).unwrap_or(std::cmp::Ordering::Equal))
}

/// Integral floats within the inline range become integers. Callers
/// normalise every other integral float first (`Ints::key_norm`), since big
/// integers need the VM's table.
#[inline]
fn norm_inline(k: Value) -> Value {
    if k.is_float() {
        let f = k.as_float();
        let i = f as i64;
        if i as f64 == f && crate::value::fits_inline(i) {
            return Value::int(i);
        }
    }
    k
}

impl Default for Table {
    fn default() -> Self {
        Table::new(0, 0)
    }
}

impl Table {
    pub fn new(narr: usize, nhash: usize) -> Table {
        Table {
            arr: Vec::with_capacity(narr),
            keys: Vec::with_capacity(nhash),
            vals: Vec::with_capacity(nhash),
            index: Vec::new(),
            nil_entries: 0,
            order: Vec::new(),
            rank: Vec::new(),
            order_state: Order::Entry,
            has_str: false,
            has_content: false,
            has_ident: false,
            content_sorted: true,
            last_content: Value::NIL,
            meta: Value::NIL,
            mm_absent: Cell::new(0),
            accounted: 0,
        }
    }

    /// Resets to an empty table, keeping no allocations.
    pub fn clear(&mut self) {
        *self = Table::new(0, 0);
    }

    /// Empties a dead table for reuse. Small buffers are kept so the next table
    /// allocated in this slot needs no malloc; large ones are released.
    pub fn recycle(&mut self) {
        const KEEP: usize = 16;
        if self.arr.capacity() > KEEP || self.keys.capacity() > KEEP || !self.index.is_empty() || !self.order.is_empty() {
            self.clear();
            return;
        }
        self.arr.clear();
        self.keys.clear();
        self.vals.clear();
        self.nil_entries = 0;
        self.order_state = Order::Entry;
        self.has_str = false;
        self.has_content = false;
        self.has_ident = false;
        self.content_sorted = true;
        self.last_content = Value::NIL;
        self.meta = Value::NIL;
        self.mm_absent.set(0);
        self.accounted = 0;
    }

    /// Prepares a recycled table for new use with the given size hints.
    pub fn reuse(&mut self, narr: usize, nhash: usize) {
        self.arr.reserve(narr);
        self.keys.reserve(nhash);
        self.vals.reserve(nhash);
    }

    /// Approximate heap bytes owned by this table.
    pub fn size_bytes(&self) -> usize {
        std::mem::size_of::<Table>()
            + self.arr.capacity() * 8
            + self.keys.capacity() * 16
            + self.index.capacity() * 4
            + self.order.capacity() * 8
    }

    #[inline(always)]
    pub fn len(&self) -> usize {
        self.arr.len()
    }

    pub fn is_empty(&self) -> bool {
        self.arr.is_empty() && self.keys.len() == self.nil_entries
    }

    pub fn hash_len(&self) -> usize {
        self.keys.len() - self.nil_entries
    }

    // ---- lookup ----

    #[inline]
    fn find(&self, k: Value) -> Option<usize> {
        if self.index.is_empty() {
            return self.keys.iter().position(|&x| x == k);
        }
        let mask = self.index.len() - 1;
        let mut i = hash_key(k) & mask;
        loop {
            let slot = self.index[i];
            if slot == 0 {
                return None;
            }
            let e = (slot - 1) as usize;
            if self.keys[e] == k {
                return Some(e);
            }
            i = (i + 1) & mask;
        }
    }

    /// Raw get with any key.
    #[inline]
    pub fn get(&self, k: Value) -> Value {
        if k.is_int() {
            return self.get_int(k.as_int());
        }
        if k.is_float() {
            let n = norm_inline(k);
            if n.is_int() {
                return self.get_int(n.as_int());
            }
        }
        self.get_hash(k)
    }

    #[inline]
    pub fn get_int(&self, i: i64) -> Value {
        let u = (i as u64).wrapping_sub(1);
        if u < self.arr.len() as u64 {
            // `u < len` was just checked.
            return self.arr[u as usize];
        }
        if !self.has_content {
            return Value::NIL;
        }
        debug_assert!(crate::value::fits_inline(i), "big integer keys go through get");
        self.get_hash(Value::int(i))
    }

    /// Raw get for a key that is already normalised and not an array index.
    #[inline]
    pub fn get_hash(&self, k: Value) -> Value {
        match self.find(k) {
            Some(e) => self.vals[e],
            None => Value::NIL,
        }
    }

    /// String-key get with a per-instruction cache of the entry position.
    #[inline(always)]
    pub fn get_str_cached(&self, k: Value, hint: &Cell<u32>) -> Value {
        let h = hint.get() as usize;
        if h < self.keys.len() && self.keys[h] == k {
            return self.vals[h];
        }
        match self.find(k) {
            Some(e) => {
                hint.set(e as u32);
                self.vals[e]
            }
            None => Value::NIL,
        }
    }

    /// Overwrites an existing non-nil string field in place, using the cache.
    /// Returns false (doing nothing) when the slow path is needed.
    #[inline(always)]
    pub fn set_str_existing(&mut self, k: Value, v: Value, hint: &Cell<u32>) -> bool {
        let h = hint.get() as usize;
        let e = if h < self.keys.len() && self.keys[h] == k {
            h
        } else {
            match self.find(k) {
                Some(e) => {
                    hint.set(e as u32);
                    e
                }
                None => return false,
            }
        };
        if self.vals[e].is_nil() || v.is_nil() {
            return false;
        }
        self.vals[e] = v;
        true
    }

    // ---- update ----

    /// Raw set. Returns whether storage grew (for memory accounting).
    pub fn set(&mut self, k: Value, v: Value) -> Result<bool, KeyError> {
        if k.is_int() {
            return Ok(self.set_int(k.as_int(), v));
        }
        if k.is_float() {
            let f = k.as_float();
            if f.is_nan() {
                return Err(KeyError::NaN);
            }
            let n = norm_inline(k);
            if n.is_int() {
                return Ok(self.set_int(n.as_int(), v));
            }
        }
        if k.is_nil() {
            return Err(KeyError::Nil);
        }
        Ok(self.set_hash(k, v))
    }

    #[inline]
    pub fn set_int(&mut self, i: i64, v: Value) -> bool {
        let len = self.arr.len();
        let u = (i as u64).wrapping_sub(1);
        if u < len as u64 {
            self.arr[u as usize] = v;
            if v.is_nil() && u as usize == len - 1 {
                while self.arr.last().is_some_and(|x| x.is_nil()) {
                    self.arr.pop();
                }
            }
            return false;
        }
        if u == len as u64 {
            if v.is_nil() {
                return false;
            }
            let cap = self.arr.capacity();
            self.arr.push(v);
            let mut grew = self.arr.capacity() != cap;
            if self.has_content {
                grew |= self.migrate();
            }
            return grew;
        }
        debug_assert!(crate::value::fits_inline(i), "big integer keys go through set");
        self.set_hash(Value::int(i), v)
    }

    /// Inserts `v` at array position `pos` (1..=len+1), shifting up. Returns
    /// whether storage grew.
    pub fn insert_at(&mut self, pos: usize, v: Value) -> bool {
        debug_assert!(pos >= 1 && pos <= self.arr.len() + 1);
        if pos == self.arr.len() + 1 {
            return self.set_int(pos as i64, v);
        }
        let cap = self.arr.capacity();
        self.arr.insert(pos - 1, v);
        let mut grew = self.arr.capacity() != cap;
        if self.has_content {
            grew |= self.migrate();
        }
        grew
    }

    /// Removes array position `pos` (1..=len), shifting down; returns the value.
    pub fn remove_at(&mut self, pos: usize) -> Value {
        let v = self.arr.remove(pos - 1);
        while self.arr.last().is_some_and(|x| x.is_nil()) {
            self.arr.pop();
        }
        v
    }

    /// Moves keys len+1, len+2, ... from the hash part into the array part.
    fn migrate(&mut self) -> bool {
        let mut grew = false;
        loop {
            let next = Value::int(self.arr.len() as i64 + 1);
            match self.find(next) {
                Some(e) if !self.vals[e].is_nil() => {
                    let v = self.vals[e];
                    self.vals[e] = Value::NIL;
                    self.nil_entries += 1;
                    let cap = self.arr.capacity();
                    self.arr.push(v);
                    grew |= self.arr.capacity() != cap;
                }
                _ => return grew,
            }
        }
    }

    pub fn set_hash(&mut self, k: Value, v: Value) -> bool {
        if let Some(e) = self.find(k) {
            let old = self.vals[e];
            if !old.is_nil() {
                self.vals[e] = v;
                if v.is_nil() {
                    self.nil_entries += 1;
                }
                return false;
            }
            if v.is_nil() {
                return false;
            }
            if group(k) == 1 {
                self.vals[e] = v;
                self.nil_entries -= 1;
                return false;
            }
            // A removed string or identity key comes back at the end of its group.
            self.keys[e] = Value::NIL;
        } else if v.is_nil() {
            return false;
        }
        self.insert_new(k, v)
    }

    fn insert_new(&mut self, k: Value, v: Value) -> bool {
        let before = self.keys.capacity() + self.index.capacity();
        if self.nil_entries >= LINEAR_MAX && self.nil_entries * 2 >= self.keys.len() {
            self.compact();
        }
        let e = self.keys.len();
        self.keys.push(k);
        self.vals.push(v);
        match group(k) {
            0 => {
                self.has_str = true;
                self.mm_absent.set(0);
            }
            1 => {
                let last = self.last_content;
                let unsorted = if last.is_int() && k.is_int() {
                    last.as_int() >= k.as_int()
                } else {
                    // Big integers need the VM's table to order; assume unsorted.
                    k.is_big() || last.is_big() || content_cmp(last, k, &[]).is_ge()
                };
                if self.has_content && unsorted {
                    self.content_sorted = false;
                }
                self.has_content = true;
                self.last_content = k;
            }
            _ => self.has_ident = true,
        }
        self.order_state = Order::Dirty;
        if !self.index.is_empty() {
            if self.keys.len() * 2 > self.index.len() {
                self.rebuild_index();
            } else {
                self.index_insert(e);
            }
        } else if self.keys.len() > LINEAR_MAX {
            self.rebuild_index();
        }
        self.keys.capacity() + self.index.capacity() != before
    }

    fn index_insert(&mut self, e: usize) {
        let mask = self.index.len() - 1;
        let mut i = hash_key(self.keys[e]) & mask;
        while self.index[i] != 0 {
            i = (i + 1) & mask;
        }
        self.index[i] = e as u32 + 1;
    }

    fn rebuild_index(&mut self) {
        let n = (self.keys.len() * 2).next_power_of_two().max(16);
        self.index.clear();
        self.index.resize(n, 0);
        for e in 0..self.keys.len() {
            if !self.keys[e].is_nil() {
                self.index_insert(e);
            }
        }
    }

    /// Drops removed entries. Changes entry positions, so only done on insert.
    fn compact(&mut self) {
        let mut w = 0;
        for r in 0..self.keys.len() {
            if !self.keys[r].is_nil() && !self.vals[r].is_nil() {
                self.keys[w] = self.keys[r];
                self.vals[w] = self.vals[r];
                w += 1;
            }
        }
        self.keys.truncate(w);
        self.vals.truncate(w);
        self.nil_entries = 0;
        self.has_str = self.keys.iter().any(|k| group(*k) == 0);
        self.has_ident = self.keys.iter().any(|k| group(*k) == 2);
        if self.keys.len() > LINEAR_MAX {
            self.rebuild_index();
        } else {
            self.index = Vec::new();
        }
        self.order_state = Order::Dirty;
    }

    // ---- iteration ----

    #[inline(always)]
    fn ensure_order(&mut self, ints: &[i64]) {
        if self.order_state == Order::Dirty {
            self.build_order(ints);
        }
    }

    fn build_order(&mut self, ints: &[i64]) {
        let entry_order = if self.has_content {
            !self.has_str && !self.has_ident && self.content_sorted
        } else {
            !(self.has_str && self.has_ident) || {
                let first_ident = self.keys.iter().position(|k| group(*k) == 2).unwrap_or(usize::MAX);
                !self.keys.iter().skip(first_ident).any(|k| group(*k) == 0)
            }
        };
        if entry_order {
            self.order_state = Order::Entry;
            self.order = Vec::new();
            self.rank = Vec::new();
            return;
        }
        let mut order: Vec<u32> = (0..self.keys.len() as u32).collect();
        let keys = &self.keys;
        order.sort_by(|&x, &y| {
            let (kx, ky) = (keys[x as usize], keys[y as usize]);
            let (gx, gy) = (group(kx), group(ky));
            gx.cmp(&gy).then_with(|| if gx == 1 { content_cmp(kx, ky, ints) } else { x.cmp(&y) })
        });
        let mut rank = vec![0u32; order.len()];
        for (pos, &e) in order.iter().enumerate() {
            rank[e as usize] = pos as u32;
        }
        self.order = order;
        self.rank = rank;
        self.order_state = Order::Built;
    }

    #[inline(always)]
    fn entry_at(&self, pos: usize) -> usize {
        if self.order_state == Order::Built {
            self.order[pos] as usize
        } else {
            pos
        }
    }

    /// Hash-part traversal from iteration position `pos`: (position, key, value).
    #[inline]
    fn next_from(&mut self, mut pos: usize, ints: &[i64]) -> Option<(usize, Value, Value)> {
        self.ensure_order(ints);
        while pos < self.keys.len() {
            let e = self.entry_at(pos);
            let (k, v) = (self.keys[e], self.vals[e]);
            if !k.is_nil() && !v.is_nil() {
                return Some((pos, k, v));
            }
            pos += 1;
        }
        None
    }

    /// The entry after `k`, plus its hash-part position if it is in the hash part.
    fn next_pos(&mut self, k: Value, ints: &[i64]) -> Result<Option<(Option<usize>, Value, Value)>, ()> {
        let mut apos = 0usize;
        if !k.is_nil() {
            let k = norm_inline(k);
            let in_array = k.is_int() && k.as_int() >= 1 && (k.as_int() as u64) <= self.arr.len() as u64;
            if in_array {
                apos = k.as_int() as usize;
            } else {
                match self.find(k) {
                    Some(e) => {
                        self.ensure_order(ints);
                        let pos = if self.order_state == Order::Built { self.rank[e] as usize } else { e };
                        return Ok(self.next_from(pos + 1, ints).map(|(p, k, v)| (Some(p), k, v)));
                    }
                    // An integer key popped off the array part while traversing.
                    None if k.is_int() && k.as_int() >= 1 => apos = usize::MAX,
                    None => return Err(()),
                }
            }
        }
        while apos < self.arr.len() {
            let v = self.arr[apos];
            if !v.is_nil() {
                return Ok(Some((None, Value::int(apos as i64 + 1), v)));
            }
            apos += 1;
        }
        Ok(self.next_from(0, ints).map(|(p, k, v)| (Some(p), k, v)))
    }

    /// The entry after `k` in iteration order. Err if `k` is not a key of the table.
    /// The entry after `k` in canonical order; `k` must be normalised and
    /// `ints` is the VM's big-integer table.
    pub fn next(&mut self, k: Value, ints: &[i64]) -> Result<Option<(Value, Value)>, ()> {
        Ok(self.next_pos(k, ints)?.map(|(_, k, v)| (k, v)))
    }

    /// `next` for a traversal loop: `hint` remembers the hash position of the
    /// key returned last time, so the common step needs no lookup. The hint is
    /// trusted only if the key at that position is `k`, which also makes it
    /// right after the order was rebuilt.
    #[inline]
    pub fn next_hinted(&mut self, k: Value, hint: &Cell<u32>, ints: &[i64]) -> Result<Option<(Value, Value)>, ()> {
        let h = hint.get() as usize;
        if h != 0 {
            self.ensure_order(ints);
            let pos = h - 1;
            if pos < self.keys.len() && self.keys[self.entry_at(pos)] == k {
                let r = self.next_from(pos + 1, ints);
                hint.set(r.map_or(0, |(p, _, _)| p as u32 + 1));
                return Ok(r.map(|(_, k, v)| (k, v)));
            }
        }
        let r = self.next_pos(k, ints)?;
        hint.set(match r {
            Some((Some(p), _, _)) => p as u32 + 1,
            _ => 0,
        });
        Ok(r.map(|(_, k, v)| (k, v)))
    }

    /// Every (key, value) in iteration order.
    pub fn entries(&mut self, ints: &[i64]) -> Vec<(Value, Value)> {
        let mut out = Vec::new();
        let mut k = Value::NIL;
        while let Ok(Some((nk, v))) = self.next(k, ints) {
            out.push((nk, v));
            k = nk;
        }
        out
    }

    /// Every value and key held, for the collector.
    pub fn for_each_ref(&self, mut f: impl FnMut(Value)) {
        for &v in &self.arr {
            f(v);
        }
        for e in 0..self.keys.len() {
            if !self.vals[e].is_nil() {
                f(self.keys[e]);
                f(self.vals[e]);
            }
        }
        f(self.meta);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(t: &mut Table) -> Vec<Value> {
        t.entries(&[]).into_iter().map(|(k, _)| k).collect()
    }

    #[test]
    fn array_part_and_border() {
        let mut t = Table::new(0, 0);
        for i in 1..=10 {
            t.set_int(i, Value::int(i));
        }
        assert_eq!(t.len(), 10);
        for i in (1..=10).rev() {
            t.set_int(i, Value::NIL);
        }
        assert_eq!(t.len(), 0);
        t.set_int(3, Value::int(3));
        t.set_int(2, Value::int(2));
        assert_eq!(t.len(), 0);
        t.set_int(1, Value::int(1));
        assert_eq!(t.len(), 3);
        t.set_int(2, Value::NIL);
        assert_eq!(t.len(), 3);
    }

    #[test]
    fn iteration_order_is_canonical() {
        let mut t = Table::new(0, 0);
        let s = Value::str(7);
        for k in [Value::int(10), Value::int(2), Value::int(-1), Value::FALSE, s, Value::float(1.5)] {
            t.set(k, Value::TRUE).unwrap();
        }
        assert_eq!(keys(&mut t), vec![s, Value::int(-1), Value::int(2), Value::int(10), Value::FALSE, Value::float(1.5)]);
    }

    #[test]
    fn removal_during_traversal_continues() {
        let mut t = Table::new(0, 0);
        for i in 0..20 {
            t.set(Value::str(i), Value::int(i as i64)).unwrap();
        }
        let mut seen = 0;
        let mut k = Value::NIL;
        while let Ok(Some((nk, _))) = t.next(k, &[]) {
            t.set(nk, Value::NIL).unwrap();
            seen += 1;
            k = nk;
        }
        assert_eq!(seen, 20);
        assert!(t.is_empty());
    }

    #[test]
    fn readded_string_key_moves_to_end() {
        let mut t = Table::new(0, 0);
        let (a, b) = (Value::str(1), Value::str(2));
        t.set(a, Value::TRUE).unwrap();
        t.set(b, Value::TRUE).unwrap();
        t.set(a, Value::NIL).unwrap();
        t.set(a, Value::TRUE).unwrap();
        assert_eq!(keys(&mut t), vec![b, a]);
    }

    #[test]
    fn nil_and_nan_keys() {
        let mut t = Table::new(0, 0);
        assert_eq!(t.set(Value::NIL, Value::TRUE), Err(KeyError::Nil));
        assert_eq!(t.set(Value::float(f64::NAN), Value::TRUE), Err(KeyError::NaN));
        assert_eq!(t.get(Value::NIL), Value::NIL);
    }

    #[test]
    fn many_keys_use_index() {
        let mut t = Table::new(0, 0);
        for i in 0..1000 {
            t.set(Value::int(i * 7919), Value::int(i)).unwrap();
        }
        for i in 0..1000 {
            assert_eq!(t.get(Value::int(i * 7919)), Value::int(i));
        }
        assert_eq!(t.entries(&[]).len(), 1000);
    }
}
