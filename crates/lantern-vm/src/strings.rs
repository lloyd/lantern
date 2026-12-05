//! The intern pool. Every string the VM makes lives here, once, for the life of
//! the VM; a string value is its index, so string equality is an integer compare.

/// FxHash-style multiplicative hash: fast and deterministic. The pool's hash
/// never influences script-visible order.
#[inline]
pub fn hash_bytes(b: &[u8]) -> u64 {
    const K: u64 = 0x517c_c1b7_2722_0a95;
    let mut h: u64 = b.len() as u64;
    let mut chunks = b.chunks_exact(8);
    for c in &mut chunks {
        h = (h.rotate_left(5) ^ u64::from_le_bytes(c.try_into().unwrap())).wrapping_mul(K);
    }
    for &x in chunks.remainder() {
        h = (h.rotate_left(5) ^ x as u64).wrapping_mul(K);
    }
    h ^ (h >> 29)
}

pub struct Interner {
    bytes: Vec<u8>,
    spans: Vec<(usize, u32)>,
    hashes: Vec<u32>,
    /// Open addressing: string id + 1, 0 = empty.
    slots: Vec<u32>,
}

impl Default for Interner {
    fn default() -> Self {
        Self::new()
    }
}

impl Interner {
    pub fn new() -> Self {
        Interner { bytes: Vec::with_capacity(1024), spans: Vec::with_capacity(128), hashes: Vec::new(), slots: vec![0; 256] }
    }

    #[inline]
    pub fn get(&self, id: u32) -> &[u8] {
        let (off, len) = self.spans[id as usize];
        &self.bytes[off..off + len as usize]
    }

    #[inline]
    pub fn len_of(&self, id: u32) -> usize {
        self.spans[id as usize].1 as usize
    }

    pub fn count(&self) -> usize {
        self.spans.len()
    }

    /// Total bytes of interned text.
    pub fn byte_size(&self) -> usize {
        self.bytes.len()
    }

    pub fn find(&self, s: &[u8]) -> Option<u32> {
        self.lookup(s, hash_bytes(s)).ok()
    }

    /// Returns the id of `s`, adding it if new. The bool is true when added.
    pub fn intern(&mut self, s: &[u8]) -> (u32, bool) {
        let h = hash_bytes(s);
        match self.lookup(s, h) {
            Ok(id) => (id, false),
            Err(i) => {
                let off = self.bytes.len();
                self.bytes.extend_from_slice(s);
                (self.add(off, s.len(), h, i), true)
            }
        }
    }

    /// Interns bytes `a..b` of string `id` without copying them out first.
    pub fn intern_sub(&mut self, id: u32, a: usize, b: usize) -> (u32, bool) {
        let (off, _) = self.spans[id as usize];
        let (lo, hi) = (off + a, off + b);
        let h = hash_bytes(&self.bytes[lo..hi]);
        match self.lookup_in(&self.bytes, &self.bytes[lo..hi], h) {
            Ok(id) => (id, false),
            Err(i) => {
                let off = self.bytes.len();
                self.bytes.extend_from_within(lo..hi);
                (self.add(off, hi - lo, h, i), true)
            }
        }
    }

    fn lookup(&self, s: &[u8], h: u64) -> Result<u32, usize> {
        self.lookup_in(&self.bytes, s, h)
    }

    /// Ok(id) if present, else Err(empty slot index).
    #[inline]
    fn lookup_in(&self, bytes: &[u8], s: &[u8], h: u64) -> Result<u32, usize> {
        let mask = self.slots.len() - 1;
        let mut i = h as usize & mask;
        loop {
            let slot = self.slots[i];
            if slot == 0 {
                return Err(i);
            }
            let id = slot - 1;
            if self.hashes[id as usize] == h as u32 {
                let (off, len) = self.spans[id as usize];
                if &bytes[off..off + len as usize] == s {
                    return Ok(id);
                }
            }
            i = (i + 1) & mask;
        }
    }

    fn add(&mut self, off: usize, len: usize, h: u64, slot: usize) -> u32 {
        let id = self.spans.len() as u32;
        self.spans.push((off, len as u32));
        self.hashes.push(h as u32);
        self.slots[slot] = id + 1;
        // Load factor at most 1/2 keeps probe chains short.
        if self.spans.len() * 2 > self.slots.len() {
            self.grow();
        }
        id
    }

    fn grow(&mut self) {
        let n = self.slots.len() * 2;
        let mut slots = vec![0u32; n];
        let mask = n - 1;
        for id in 0..self.spans.len() as u32 {
            // The low 32 bits are all a mask can use below 2^32 slots.
            let mut i = self.hashes[id as usize] as usize & mask;
            while slots[i] != 0 {
                i = (i + 1) & mask;
            }
            slots[i] = id + 1;
        }
        self.slots = slots;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interning_is_stable() {
        let mut p = Interner::new();
        let mut ids = Vec::new();
        for i in 0..10_000 {
            ids.push(p.intern(format!("s{i}").as_bytes()).0);
        }
        for i in 0..10_000 {
            assert_eq!(p.intern(format!("s{i}").as_bytes()), (ids[i], false));
            assert_eq!(p.get(ids[i]), format!("s{i}").as_bytes());
        }
        assert_eq!(p.find(b"nope"), None);
        let (e, _) = p.intern(b"");
        assert_eq!(p.get(e), b"");
        let (big, _) = p.intern(b"hello world");
        let (w, added) = p.intern_sub(big, 6, 11);
        assert!(added);
        assert_eq!(p.get(w), b"world");
        assert_eq!(p.intern_sub(big, 6, 11), (w, false));
        assert_eq!(p.intern(b"world"), (w, false));
    }
}
