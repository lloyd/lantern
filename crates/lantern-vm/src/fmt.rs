//! Number to text, per the dialect: integral floats print every digit plus
//! `.0`, other floats print the shortest round-trip decimal, never an exponent.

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

pub fn fmt_int(i: i64, out: &mut Vec<u8>) {
    use std::io::Write;
    let _ = write!(out, "{i}");
}

/// Appends the text of a number; false if `v` is not a number.
pub fn fmt_number(v: Value, out: &mut Vec<u8>) -> bool {
    if v.is_int() {
        fmt_int(v.as_int(), out);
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
