//! Every value is one 64-bit word. A float is its own bit pattern; every other
//! kind is a quiet NaN whose top 16 bits are a tag above every NaN the FPU can
//! produce (0x7FF8.. and 0xFFF8..), leaving a 48-bit payload.

use std::fmt;

pub const TAG_SHIFT: u32 = 48;
pub const PAYLOAD: u64 = (1 << 48) - 1;
const TAG_MIN: u64 = 0xFFF9;
pub const TAG_PRIM: u64 = 0xFFF9;
pub const TAG_INT: u64 = 0xFFFA;
pub const TAG_STR: u64 = 0xFFFB;
pub const TAG_TABLE: u64 = 0xFFFC;
pub const TAG_FUNC: u64 = 0xFFFD;
pub const TAG_NATIVE: u64 = 0xFFFE;
pub const TAG_THREAD: u64 = 0xFFFF;

/// Native closures share the native tag; this payload bit tells them apart
/// from plain registry entries.
pub const NCLOSURE_BIT: u64 = 1 << 47;

pub const MAX_INT: i64 = (1 << 47) - 1;
pub const MIN_INT: i64 = -(1 << 47);
/// The one NaN bit pattern values hold.
pub const CANON_NAN: u64 = 0x7FF8_0000_0000_0000;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct Value(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Nil,
    Bool,
    Int,
    Float,
    Str,
    Table,
    Func,
    Native,
    Thread,
}

/// Wraps to 48 bits, sign-extended: all integer arithmetic is modulo 2^48.
#[inline(always)]
pub fn wrap48(i: i64) -> i64 {
    (i << 16) >> 16
}

impl Value {
    pub const NIL: Value = Value(TAG_PRIM << TAG_SHIFT);
    pub const FALSE: Value = Value((TAG_PRIM << TAG_SHIFT) | 1);
    pub const TRUE: Value = Value((TAG_PRIM << TAG_SHIFT) | 2);

    #[inline(always)]
    pub fn tag(self) -> u64 {
        self.0 >> TAG_SHIFT
    }
    #[inline(always)]
    pub fn payload(self) -> u64 {
        self.0 & PAYLOAD
    }
    #[inline(always)]
    fn tagged(tag: u64, payload: u64) -> Value {
        Value((tag << TAG_SHIFT) | (payload & PAYLOAD))
    }

    #[inline(always)]
    pub fn bool(b: bool) -> Value {
        if b {
            Value::TRUE
        } else {
            Value::FALSE
        }
    }
    #[inline(always)]
    pub fn int(i: i64) -> Value {
        Value::tagged(TAG_INT, i as u64)
    }
    /// A float. NaNs are canonicalised: a NaN's payload bits could otherwise
    /// spell a tag and be read as a reference.
    #[inline(always)]
    pub fn float(f: f64) -> Value {
        if f.is_nan() {
            Value(CANON_NAN)
        } else {
            Value(f.to_bits())
        }
    }

    /// A float produced by IEEE `+`, `-` or `*` from operands that are already
    /// values. Those operations return either an operand's NaN (canonical,
    /// since every value is) or the hardware default NaN (sign bit, exponent
    /// and quiet bit only), and both sort below every tag, so no check is needed.
    #[inline(always)]
    pub(crate) fn float_arith(f: f64) -> Value {
        Value(f.to_bits())
    }
    #[inline(always)]
    pub fn str(id: u32) -> Value {
        Value::tagged(TAG_STR, id as u64)
    }
    #[inline(always)]
    pub fn table(id: u32) -> Value {
        Value::tagged(TAG_TABLE, id as u64)
    }
    #[inline(always)]
    pub fn func(id: u32) -> Value {
        Value::tagged(TAG_FUNC, id as u64)
    }
    #[inline(always)]
    pub fn native(id: u32) -> Value {
        Value::tagged(TAG_NATIVE, id as u64)
    }
    #[inline(always)]
    pub fn nclosure(id: u32) -> Value {
        Value::tagged(TAG_NATIVE, id as u64 | NCLOSURE_BIT)
    }
    #[inline(always)]
    pub fn thread(id: u32) -> Value {
        Value::tagged(TAG_THREAD, id as u64)
    }

    #[inline(always)]
    pub fn is_nil(self) -> bool {
        self.0 == Value::NIL.0
    }
    #[inline(always)]
    pub fn is_falsy(self) -> bool {
        (self.0 | 1) == Value::FALSE.0 || self.0 == Value::NIL.0
    }
    #[inline(always)]
    pub fn truthy(self) -> bool {
        !self.is_falsy()
    }
    #[inline(always)]
    pub fn is_float(self) -> bool {
        self.0 < (TAG_MIN << TAG_SHIFT)
    }
    #[inline(always)]
    pub fn is_int(self) -> bool {
        self.tag() == TAG_INT
    }
    #[inline(always)]
    pub fn is_number(self) -> bool {
        self.is_float() || self.is_int()
    }
    #[inline(always)]
    pub fn is_str(self) -> bool {
        self.tag() == TAG_STR
    }
    #[inline(always)]
    pub fn is_table(self) -> bool {
        self.tag() == TAG_TABLE
    }
    #[inline(always)]
    pub fn is_func(self) -> bool {
        self.tag() == TAG_FUNC
    }
    #[inline(always)]
    pub fn is_native(self) -> bool {
        self.tag() == TAG_NATIVE
    }
    #[inline(always)]
    pub fn is_thread(self) -> bool {
        self.tag() == TAG_THREAD
    }
    #[inline(always)]
    pub fn is_callable_fn(self) -> bool {
        self.is_func() || self.is_native()
    }

    #[inline(always)]
    pub fn as_int(self) -> i64 {
        ((self.0 << 16) as i64) >> 16
    }
    #[inline(always)]
    pub fn as_float(self) -> f64 {
        f64::from_bits(self.0)
    }
    #[inline(always)]
    pub fn as_index(self) -> u32 {
        self.0 as u32
    }

    /// Integer or float as f64.
    #[inline(always)]
    pub fn to_f64(self) -> Option<f64> {
        if self.is_float() {
            Some(self.as_float())
        } else if self.is_int() {
            Some(self.as_int() as f64)
        } else {
            None
        }
    }

    /// An integer, or a float with an exact integer value inside the 48-bit range.
    pub fn to_int(self) -> Option<i64> {
        if self.is_int() {
            Some(self.as_int())
        } else if self.is_float() {
            float_to_int(self.as_float())
        } else {
            None
        }
    }

    pub fn as_bool(self) -> Option<bool> {
        if self.0 == Value::TRUE.0 {
            Some(true)
        } else if self.0 == Value::FALSE.0 {
            Some(false)
        } else {
            None
        }
    }

    pub fn kind(self) -> Kind {
        if self.is_float() {
            return Kind::Float;
        }
        match self.tag() {
            TAG_PRIM => {
                if self.is_nil() {
                    Kind::Nil
                } else {
                    Kind::Bool
                }
            }
            TAG_INT => Kind::Int,
            TAG_STR => Kind::Str,
            TAG_TABLE => Kind::Table,
            TAG_FUNC => Kind::Func,
            TAG_NATIVE => Kind::Native,
            _ => Kind::Thread,
        }
    }

    pub fn type_name(self) -> &'static str {
        match self.kind() {
            Kind::Nil => "nil",
            Kind::Bool => "boolean",
            Kind::Int | Kind::Float => "number",
            Kind::Str => "string",
            Kind::Table => "table",
            Kind::Func | Kind::Native => "function",
            Kind::Thread => "thread",
        }
    }

    /// Raw equality: numbers by value across subtypes, everything else by identity.
    #[inline(always)]
    pub fn raw_eq(self, o: Value) -> bool {
        if self.0 == o.0 {
            return !self.is_float() || !self.as_float().is_nan();
        }
        match (self.to_f64(), o.to_f64()) {
            (Some(a), Some(b)) if !(self.is_int() && o.is_int()) => a == b,
            _ => false,
        }
    }

    /// Normalises a value for use as a table key: integral floats become integers.
    #[inline(always)]
    pub fn key_norm(self) -> Value {
        if self.is_float() {
            if let Some(i) = float_to_int(self.as_float()) {
                return Value::int(i);
            }
        }
        self
    }
}

#[inline]
pub fn float_to_int(f: f64) -> Option<i64> {
    if f.fract() == 0.0 && f >= MIN_INT as f64 && f <= MAX_INT as f64 {
        Some(f as i64)
    } else {
        None
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind() {
            Kind::Nil => write!(f, "nil"),
            Kind::Bool => write!(f, "{}", self.0 == Value::TRUE.0),
            Kind::Int => write!(f, "{}", self.as_int()),
            Kind::Float => write!(f, "{:?}", self.as_float()),
            k => write!(f, "{k:?}#{}", self.payload() & !NCLOSURE_BIT),
        }
    }
}

impl Default for Value {
    fn default() -> Self {
        Value::NIL
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nans_never_alias_tags() {
        let forged = f64::from_bits(0xFFFC_0000_0000_0001);
        assert!(forged.is_nan());
        let v = Value::float(forged);
        assert!(v.is_float() && !v.is_table());
        assert_eq!(v.0, CANON_NAN);
        let hw = Value::float_arith(Value::float(0.0).as_float() / Value::float(0.0).as_float());
        assert!(hw.is_float());
        let inf = f64::INFINITY;
        assert!(Value::float_arith(inf - inf).is_float());
        assert!(Value::float_arith(inf * 0.0).is_float());
        assert!(Value::float_arith(v.as_float() + 1.0).is_float());
    }

    #[test]
    fn boxing_roundtrips() {
        for i in [0, 1, -1, MAX_INT, MIN_INT, 12345678901234] {
            assert_eq!(Value::int(i).as_int(), i);
            assert!(Value::int(i).is_int());
        }
        assert_eq!(Value::int(MAX_INT + 1).as_int(), MIN_INT);
        for f in [0.0, -0.0, 1.5, f64::INFINITY, f64::NEG_INFINITY, f64::NAN, -f64::NAN, f64::MIN_POSITIVE] {
            let v = Value::float(f);
            assert!(v.is_float());
            if f.is_nan() {
                assert!(v.as_float().is_nan());
            } else {
                assert_eq!(v.as_float().to_bits(), f.to_bits());
            }
        }
        assert!(Value::NIL.is_falsy() && Value::FALSE.is_falsy() && Value::TRUE.truthy());
        assert!(Value::int(0).truthy());
        assert!(Value::int(1).raw_eq(Value::float(1.0)));
        assert!(!Value::float(f64::NAN).raw_eq(Value::float(f64::NAN)));
        assert_eq!(Value::float(2.0).key_norm(), Value::int(2));
        assert_eq!(Value::float(-0.0).key_norm(), Value::int(0));
        assert_eq!(std::mem::size_of::<Value>(), 8);
    }
}
