//! Number to text, per the dialect: integral floats print every digit plus
//! `.0`, other floats print the shortest round-trip decimal, never an exponent.

use crate::ints::Ints;
use crate::value::Value;

pub fn fmt_float(f: f64, out: &mut Vec<u8>) {
    use std::io::Write;
    if f.is_nan() {
        out.extend_from_slice(b"NaN");
    } else if f.is_infinite() {
        out.extend_from_slice(if f > 0.0 { b"inf" } else { b"-inf" });
    } else if f.fract() == 0.0 {
        // `{:.0}` is the exact expansion; `{}` would pad shortest digits with zeros.
        let _ = write!(out, "{f:.0}.0");
    } else {
        let _ = write!(out, "{f}");
    }
}

/// Decimal digits without going through `core::fmt`, which is slow for hot paths.
pub fn fmt_int(i: i64, out: &mut Vec<u8>) {
    let mut buf = [0u8; 20];
    let mut n = i.unsigned_abs();
    let mut p = buf.len();
    loop {
        p -= 1;
        buf[p] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    if i < 0 {
        out.push(b'-');
    }
    out.extend_from_slice(&buf[p..]);
}

/// Appends the text of a number; false if `v` is not a number. `ints`
/// resolves big integers.
pub fn fmt_number(v: Value, ints: &Ints, out: &mut Vec<u8>) -> bool {
    if let Some(i) = ints.get(v) {
        fmt_int(i, out);
        true
    } else if v.is_float() {
        fmt_float(v.as_float(), out);
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn int_rendering() {
        for i in [0i64, 7, -7, 10, 99, 100, -140737488355328, i64::MIN, i64::MAX] {
            let mut v = Vec::new();
            fmt_int(i, &mut v);
            assert_eq!(String::from_utf8(v).unwrap(), i.to_string());
        }
    }

    fn s(f: f64) -> String {
        let mut v = Vec::new();
        fmt_float(f, &mut v);
        String::from_utf8(v).unwrap()
    }

    #[test]
    fn float_rendering() {
        assert_eq!(s(1.0), "1.0");
        assert_eq!(s(1e20), "100000000000000000000.0");
        assert_eq!(s(0.1 + 0.2), "0.30000000000000004");
        assert_eq!(s(1e-5), "0.00001");
        assert_eq!(s(-0.0), "-0.0");
        assert_eq!(s(f64::INFINITY), "inf");
        assert_eq!(s(f64::NEG_INFINITY), "-inf");
        assert_eq!(s(f64::NAN), "NaN");
        assert_eq!(s(1e30), "1000000000000000019884624838656.0");
        assert!(s(1e100).starts_with("1000000000000000015902891109759918") && s(1e100).len() == 103);
        assert_eq!(s(1e-300).len(), 302);
    }
}
