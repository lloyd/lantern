//! 64-bit integers. Values within ±2^47 live inline in the value word; the
//! rest are "big": an index into this per-VM table, which holds each distinct
//! value once so that equality and hashing stay bit compares. Every integer is
//! canonical: one that fits inline is never big.
//!
//! The table only grows. Its bytes count against the memory limit.

use crate::value::{fits_inline, Value};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// 2^63 as a float: the first float above every i64.
const TWO_63: f64 = 9_223_372_036_854_775_808.0;

#[derive(Default)]
struct IntHasher(u64);

impl Hasher for IntHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ b as u64).wrapping_mul(0x100_0000_01B3);
        }
    }
    fn write_i64(&mut self, i: i64) {
        let h = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 = h ^ (h >> 29);
    }
}

#[derive(Default)]
pub struct Ints {
    pub(crate) vals: Vec<i64>,
    map: HashMap<i64, u32, BuildHasherDefault<IntHasher>>,
}

impl Ints {
    /// The value for integer `i`, interning it if it is big.
    #[inline(always)]
    pub fn int(&mut self, i: i64) -> Value {
        if fits_inline(i) {
            Value::int(i)
        } else {
            self.big(i)
        }
    }

    #[cold]
    #[inline(never)]
    fn big(&mut self, i: i64) -> Value {
        let next = self.vals.len() as u32;
        let id = *self.map.entry(i).or_insert(next);
        if id == next {
            self.vals.push(i);
        }
        Value::big(id)
    }

    pub fn byte_size(&self) -> usize {
        self.vals.capacity() * 8 + self.map.capacity() * 16
    }

    /// The integer a value holds, if it is an integer.
    #[inline(always)]
    pub fn get(&self, v: Value) -> Option<i64> {
        if v.is_int() {
            Some(v.as_int())
        } else if v.is_big() {
            Some(self.vals[v.big_index()])
        } else {
            None
        }
    }

    /// Any number as a float.
    #[inline]
    pub fn to_f64(&self, v: Value) -> Option<f64> {
        if v.is_float() {
            Some(v.as_float())
        } else {
            self.get(v).map(|i| i as f64)
        }
    }

    /// An integer, or a float with an exact integer value in range.
    pub fn to_int(&self, v: Value) -> Option<i64> {
        if v.is_float() {
            float_to_int(v.as_float())
        } else {
            self.get(v)
        }
    }

    /// A number as Lua 5.4 sees it: integer or float.
    #[inline]
    pub fn num(&self, v: Value) -> Option<Num> {
        if v.is_float() {
            Some(Num::Float(v.as_float()))
        } else {
            self.get(v).map(Num::Int)
        }
    }

    /// Normalises a table key: integral floats become integers.
    #[inline]
    pub fn key_norm(&mut self, k: Value) -> Value {
        if k.is_float() {
            if let Some(i) = float_to_int(k.as_float()) {
                return self.int(i);
            }
        }
        k
    }

    /// The normalised form of a key for a lookup, without interning: None
    /// when it is a big integer no table can hold because it was never made.
    #[inline]
    pub fn lookup_norm(&self, k: Value) -> Option<Value> {
        if k.is_float() {
            if let Some(i) = float_to_int(k.as_float()) {
                if fits_inline(i) {
                    return Some(Value::int(i));
                }
                return self.map.get(&i).map(|&id| Value::big(id));
            }
        }
        Some(k)
    }

    /// Raw equality: numbers by value across subtypes, everything else by identity.
    #[inline(always)]
    pub fn raw_eq(&self, a: Value, b: Value) -> bool {
        if a.0 == b.0 {
            return !a.is_float() || !a.as_float().is_nan();
        }
        // Different bits can only be equal as an integer and a float.
        if !(a.is_float() || b.is_float()) {
            return false;
        }
        self.mixed_eq(a, b)
    }

    #[inline(never)]
    fn mixed_eq(&self, a: Value, b: Value) -> bool {
        match (a.is_float(), b.is_float()) {
            (true, false) => self
                .get(b)
                .is_some_and(|i| float_to_int(a.as_float()) == Some(i)),
            (false, true) => self
                .get(a)
                .is_some_and(|i| float_to_int(b.as_float()) == Some(i)),
            _ => false,
        }
    }

    /// Numeric ordering, exact across integers and floats; None if either is
    /// not a number or a NaN is involved.
    #[inline]
    pub fn cmp(&self, a: Value, b: Value) -> Option<Ordering> {
        if a.is_int() && b.is_int() {
            return Some(a.as_int().cmp(&b.as_int()));
        }
        if a.is_float() && b.is_float() {
            return a.as_float().partial_cmp(&b.as_float());
        }
        num_cmp(self.num(a)?, self.num(b)?)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Num {
    Int(i64),
    Float(f64),
}

impl Num {
    pub fn to_f64(self) -> f64 {
        match self {
            Num::Int(i) => i as f64,
            Num::Float(f) => f,
        }
    }
}

/// The integer a float holds exactly, if it is in the i64 range.
#[inline]
pub fn float_to_int(f: f64) -> Option<i64> {
    if f.fract() == 0.0 && (-TWO_63..TWO_63).contains(&f) {
        Some(f as i64)
    } else {
        None
    }
}

/// Exact comparison of an integer with a float, as Lua 5.4 does it, without
/// rounding the integer to a float.
pub fn int_float_cmp(i: i64, f: f64) -> Option<Ordering> {
    if f.is_nan() {
        return None;
    }
    if f >= TWO_63 {
        return Some(Ordering::Less);
    }
    if f < -TWO_63 {
        return Some(Ordering::Greater);
    }
    // In range, so floor and ceil are exact i64s.
    let (lo, hi) = (f.floor() as i64, f.ceil() as i64);
    Some(if i < lo {
        Ordering::Less
    } else if i > hi {
        Ordering::Greater
    } else if lo == hi {
        Ordering::Equal
    } else if i == lo {
        Ordering::Less
    } else {
        Ordering::Greater
    })
}

pub fn num_cmp(a: Num, b: Num) -> Option<Ordering> {
    match (a, b) {
        (Num::Int(x), Num::Int(y)) => Some(x.cmp(&y)),
        (Num::Float(x), Num::Float(y)) => x.partial_cmp(&y),
        (Num::Int(x), Num::Float(y)) => int_float_cmp(x, y),
        (Num::Float(x), Num::Int(y)) => int_float_cmp(y, x).map(Ordering::reverse),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_and_interned() {
        let mut t = Ints::default();
        assert!(t.int(5).is_int());
        assert!(t.int((1 << 47) - 1).is_int());
        assert!(t.int(-(1 << 47)).is_int());
        let a = t.int(1 << 47);
        assert!(a.is_big() && !a.is_int() && a.is_integer() && a.is_number());
        assert_eq!(t.int(1 << 47), a);
        assert_ne!(t.int(i64::MAX), a);
        let m = t.int(i64::MIN);
        assert_eq!(t.get(m), Some(i64::MIN));
        assert_eq!(a.type_name(), "number");
        assert!(!a.is_nil() && a.truthy());
    }

    #[test]
    fn exact_comparisons() {
        let mut t = Ints::default();
        let big = t.int(i64::MAX);
        let f = Value::float(TWO_63);
        assert_eq!(t.cmp(big, f), Some(Ordering::Less));
        assert!(!t.raw_eq(big, f));
        let p = t.int(1 << 53);
        assert!(t.raw_eq(p, Value::float((1u64 << 53) as f64)));
        let q = t.int((1 << 53) + 1);
        assert!(!t.raw_eq(q, Value::float((1u64 << 53) as f64)));
        assert_eq!(
            t.cmp(q, Value::float((1u64 << 53) as f64)),
            Some(Ordering::Greater)
        );
        assert_eq!(int_float_cmp(3, 3.5), Some(Ordering::Less));
        assert_eq!(int_float_cmp(4, 3.5), Some(Ordering::Greater));
        assert_eq!(int_float_cmp(-4, -3.5), Some(Ordering::Less));
        assert_eq!(int_float_cmp(i64::MIN, -TWO_63), Some(Ordering::Equal));
        assert_eq!(int_float_cmp(0, f64::NAN), None);
        assert_eq!(float_to_int(TWO_63), None);
        assert_eq!(float_to_int(-TWO_63), Some(i64::MIN));
    }
}
