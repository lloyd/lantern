//! `string.format`: C printf conversions, rendered in Rust so output never
//! depends on the platform's libc.

use crate::error::Error;
use crate::fmt::fmt_number;
use crate::value::Value;
use crate::vm::{Args, Vm, MAX_STR_LEN};

#[derive(Default, Clone, Copy, PartialEq)]
struct Spec {
    left: bool,
    plus: bool,
    space: bool,
    alt: bool,
    zero: bool,
    width: usize,
    prec: Option<usize>,
}

impl Spec {
    fn is_plain(&self) -> bool {
        *self == Spec::default()
    }
}

pub(super) fn format<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let fs = vm.check_str(&a, 0)?;
    // Reused buffers: a copy of the format (a `%s` may run `__tostring`, which
    // can move the string pool) and the output.
    let mut f = std::mem::take(&mut vm.fmt_buf);
    f.clear();
    f.extend_from_slice(vm.str_bytes(fs).unwrap());
    let mut out = std::mem::take(&mut vm.fmt_out);
    out.clear();
    let r = format_into(vm, &a, &f, &mut out);
    let r = r.and_then(|()| vm.new_str(&out));
    vm.fmt_buf = f;
    vm.fmt_out = out;
    vm.ret1(r?)
}

fn format_into<H>(vm: &mut Vm<H>, a: &Args, f: &[u8], out: &mut Vec<u8>) -> Result<(), Error> {
    let a = *a;
    let mut argi = 1;
    let mut i = 0;
    while i < f.len() {
        let c = f[i];
        i += 1;
        if c != b'%' {
            out.push(c);
            continue;
        }
        if f.get(i) == Some(&b'%') {
            out.push(b'%');
            i += 1;
            continue;
        }
        let start = i;
        let mut sp = Spec::default();
        while let Some(&fl) = f.get(i) {
            match fl {
                b'-' => sp.left = true,
                b'+' => sp.plus = true,
                b' ' => sp.space = true,
                b'#' => sp.alt = true,
                b'0' => sp.zero = true,
                _ => break,
            }
            i += 1;
        }
        let digits = |i: &mut usize| {
            let s = *i;
            while f.get(*i).is_some_and(u8::is_ascii_digit) {
                *i += 1;
            }
            (*i - s, std::str::from_utf8(&f[s..*i]).unwrap().parse::<usize>().unwrap_or(0))
        };
        let (wn, w) = digits(&mut i);
        sp.width = w;
        let mut pn = 0;
        if f.get(i) == Some(&b'.') {
            i += 1;
            let (n, p) = digits(&mut i);
            pn = n;
            sp.prec = Some(p);
        }
        let conv = f.get(i).copied();
        let spec_end = (i + 1).min(f.len());
        let spec_text = || String::from_utf8_lossy(&f[start - 1..spec_end]).into_owned();
        if i - start > 5 + 2 + 1 + 2 || wn > 2 || pn > 2 || conv.is_none() {
            return Err(vm.rt_error(&format!("invalid conversion '{}' to 'format'", spec_text())));
        }
        let conv = conv.unwrap();
        i += 1;
        let n = argi;
        argi += 1;
        if n >= a.n && conv != b'%' {
            return Err(vm.arg_err(&a, n + 1, "no value"));
        }
        match conv {
            b'd' | b'i' => {
                let v = vm.check_int(&a, n)?;
                if sp.is_plain() {
                    crate::fmt::fmt_int(v, out);
                } else {
                    fmt_int(out, v, 10, false, sp);
                }
            }
            b'x' => {
                let v = vm.check_int(&a, n)?;
                fmt_int(out, v, 16, false, sp);
            }
            b'X' => {
                let v = vm.check_int(&a, n)?;
                fmt_int(out, v, 16, true, sp);
            }
            b'o' => {
                let v = vm.check_int(&a, n)?;
                fmt_int(out, v, 8, false, sp);
            }
            b'c' => {
                let v = vm.check_int(&a, n)?;
                pad(out, &[v as u8], sp.width, sp.left);
            }
            b'f' | b'F' | b'e' | b'E' | b'g' | b'G' => {
                let v = vm.check_num(&a, n)?;
                fmt_float(out, v, conv, sp);
            }
            b's' if sp.is_plain() && (vm.arg(&a, n).is_str() || vm.arg(&a, n).is_number()) => {
                let v = vm.arg(&a, n);
                match vm.str_bytes(v) {
                    Some(b) => out.extend_from_slice(b),
                    None => {
                        fmt_number(v, &vm.ints, out);
                    }
                }
            }
            b's' => {
                let v = vm.arg(&a, n);
                let s = vm.tostring(v)?;
                let b = vm.str_bytes(s).unwrap();
                let b = match sp.prec {
                    Some(p) if p < b.len() => &b[..p],
                    _ => b,
                };
                pad(out, b, sp.width, sp.left);
            }
            b'q' => {
                let v = vm.arg(&a, n);
                quote(vm, out, v)?;
            }
            _ => return Err(vm.rt_error(&format!("invalid conversion '{}' to 'format'", spec_text()))),
        }
        if out.len() > MAX_STR_LEN {
            return Err(vm.error_msg("resulting string too large"));
        }
    }
    Ok(())
}

fn pad(out: &mut Vec<u8>, body: &[u8], width: usize, left: bool) {
    let fill = width.saturating_sub(body.len());
    if !left {
        out.resize(out.len() + fill, b' ');
    }
    out.extend_from_slice(body);
    if left {
        out.resize(out.len() + fill, b' ');
    }
}

/// Pads `prefix` + `digits` to the width: with zeros between them when asked.
fn pad_num(out: &mut Vec<u8>, prefix: &[u8], digits: &[u8], sp: Spec, zero_ok: bool) {
    let len = prefix.len() + digits.len();
    let fill = sp.width.saturating_sub(len);
    if sp.left {
        out.extend_from_slice(prefix);
        out.extend_from_slice(digits);
        out.resize(out.len() + fill, b' ');
    } else if sp.zero && zero_ok {
        out.extend_from_slice(prefix);
        out.resize(out.len() + fill, b'0');
        out.extend_from_slice(digits);
    } else {
        out.resize(out.len() + fill, b' ');
        out.extend_from_slice(prefix);
        out.extend_from_slice(digits);
    }
}

fn fmt_int(out: &mut Vec<u8>, v: i64, radix: u32, upper: bool, sp: Spec) {
    let mut prefix: Vec<u8> = Vec::new();
    let mut digits = match radix {
        10 => {
            if v < 0 {
                prefix.push(b'-');
            } else if sp.plus {
                prefix.push(b'+');
            } else if sp.space {
                prefix.push(b' ');
            }
            v.unsigned_abs().to_string()
        }
        16 if upper => format!("{:X}", v as u64),
        16 => format!("{:x}", v as u64),
        _ => format!("{:o}", v as u64),
    }
    .into_bytes();
    if let Some(p) = sp.prec {
        if p == 0 && v == 0 {
            digits.clear();
        } else if digits.len() < p {
            let mut z = vec![b'0'; p - digits.len()];
            z.extend_from_slice(&digits);
            digits = z;
        }
    }
    if sp.alt {
        match radix {
            16 if v != 0 => prefix.extend_from_slice(if upper { b"0X" } else { b"0x" }),
            8 if digits.first() != Some(&b'0') => digits.insert(0, b'0'),
            _ => {}
        }
    }
    pad_num(out, &prefix, &digits, sp, sp.prec.is_none());
}

/// Rust's `{:e}` gives `1.5e2`; C wants `1.5e+02`.
fn c_exponent(s: &str, upper: bool) -> String {
    let (m, e) = s.split_once('e').unwrap();
    let (sign, digits) = match e.strip_prefix('-') {
        Some(d) => ('-', d),
        None => ('+', e),
    };
    let ec = if upper { 'E' } else { 'e' };
    if digits.len() < 2 {
        format!("{m}{ec}{sign}0{digits}")
    } else {
        format!("{m}{ec}{sign}{digits}")
    }
}

fn strip_zeros(s: &mut String) {
    let (mant, exp) = match s.find(['e', 'E']) {
        Some(i) => (s[..i].to_string(), s[i..].to_string()),
        None => (s.clone(), String::new()),
    };
    if mant.contains('.') {
        let t = mant.trim_end_matches('0').trim_end_matches('.');
        *s = format!("{t}{exp}");
    }
}

fn fmt_float(out: &mut Vec<u8>, v: f64, conv: u8, sp: Spec) {
    let upper = conv.is_ascii_uppercase();
    let mut prefix = String::new();
    if v.is_sign_negative() && !v.is_nan() {
        prefix.push('-');
    } else if sp.plus {
        prefix.push('+');
    } else if sp.space {
        prefix.push(' ');
    }
    if !v.is_finite() {
        let body = if v.is_nan() { "nan" } else { "inf" };
        let body = if upper { body.to_uppercase() } else { body.to_string() };
        let prefix = if v.is_nan() { String::new() } else { prefix };
        pad(out, format!("{prefix}{body}").as_bytes(), sp.width, sp.left);
        return;
    }
    let x = v.abs();
    let p = sp.prec.unwrap_or(6);
    let mut body = match conv {
        b'f' | b'F' => {
            let mut s = format!("{x:.p$}");
            if sp.alt && p == 0 {
                s.push('.');
            }
            s
        }
        b'e' | b'E' => {
            let mut s = c_exponent(&format!("{x:.p$e}"), upper);
            if sp.alt && p == 0 {
                let i = s.find(['e', 'E']).unwrap();
                s.insert(i, '.');
            }
            s
        }
        _ => {
            let p = if p == 0 { 1 } else { p };
            let e_form = format!("{:.*e}", p - 1, x);
            let exp: i32 = e_form.split_once('e').unwrap().1.parse().unwrap();
            let mut s = if exp >= -4 && exp < p as i32 {
                let decimals = (p as i32 - 1 - exp) as usize;
                format!("{x:.decimals$}")
            } else {
                c_exponent(&e_form, upper)
            };
            if !sp.alt {
                strip_zeros(&mut s);
            } else if !s.contains('.') {
                match s.find(['e', 'E']) {
                    Some(i) => s.insert(i, '.'),
                    None => s.push('.'),
                }
            }
            s
        }
    };
    if upper {
        body = body.to_uppercase();
    }
    pad_num(out, prefix.as_bytes(), body.as_bytes(), sp, true);
}

fn quote<H>(vm: &mut Vm<H>, out: &mut Vec<u8>, v: Value) -> Result<(), Error> {
    if let Some(b) = vm.str_bytes(v) {
        out.push(b'"');
        for (k, &c) in b.iter().enumerate() {
            match c {
                b'"' | b'\\' => {
                    out.push(b'\\');
                    out.push(c);
                }
                b'\n' => out.extend_from_slice(b"\\\n"),
                b'\r' => out.extend_from_slice(b"\\r"),
                0 if !b.get(k + 1).is_some_and(u8::is_ascii_digit) => out.extend_from_slice(b"\\0"),
                c if c < 32 || c == 127 => out.extend_from_slice(format!("\\{c:03}").as_bytes()),
                _ => out.push(c),
            }
        }
        out.push(b'"');
        return Ok(());
    }
    if v.is_float() {
        let f = v.as_float();
        if f.is_nan() {
            out.extend_from_slice(b"(0/0)");
        } else if f.is_infinite() {
            out.extend_from_slice(if f > 0.0 { b"1e9999" } else { b"-1e9999" });
        } else {
            fmt_number(v, &vm.ints, out);
        }
        return Ok(());
    }
    if vm.ints.get(v) == Some(i64::MIN) {
        // `-9223372036854775808` would read back as a float; Lua writes hex.
        out.extend_from_slice(b"0x8000000000000000");
        return Ok(());
    }
    if v.is_integer() || v.is_nil() || v.as_bool().is_some() {
        vm.display(v, out);
        return Ok(());
    }
    Err(vm.rt_error("bad argument to 'format' (value has no literal form)"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(v: f64, conv: u8, prec: Option<usize>) -> String {
        let mut o = Vec::new();
        fmt_float(&mut o, v, conv, Spec { prec, ..Default::default() });
        String::from_utf8(o).unwrap()
    }

    #[test]
    fn floats_match_c() {
        assert_eq!(f(3.14159, b'f', Some(2)), "3.14");
        assert_eq!(f(2.5, b'f', Some(0)), "2");
        assert_eq!(f(1234.5, b'e', None), "1.234500e+03");
        assert_eq!(f(0.0001, b'g', None), "0.0001");
        assert_eq!(f(0.00001, b'g', None), "1e-05");
        assert_eq!(f(100000.0, b'g', None), "100000");
        assert_eq!(f(1000000.0, b'g', None), "1e+06");
        assert_eq!(f(1.5, b'G', None), "1.5");
        assert_eq!(f(f64::NAN, b'f', None), "nan");
        assert_eq!(f(-f64::INFINITY, b'E', None), "-INF");
        assert_eq!(f(9.9999999, b'g', Some(3)), "10");
    }

    #[test]
    fn ints_match_c() {
        let i = |v: i64, r: u32, sp: Spec| {
            let mut o = Vec::new();
            fmt_int(&mut o, v, r, false, sp);
            String::from_utf8(o).unwrap()
        };
        assert_eq!(i(42, 10, Spec { width: 5, zero: true, ..Default::default() }), "00042");
        assert_eq!(i(-42, 10, Spec { width: 5, zero: true, ..Default::default() }), "-0042");
        assert_eq!(i(-1, 16, Spec::default()), "ffffffffffffffff");
        assert_eq!(i(255, 16, Spec { alt: true, ..Default::default() }), "0xff");
        assert_eq!(i(0, 10, Spec { prec: Some(0), ..Default::default() }), "");
        assert_eq!(i(7, 10, Spec { width: 4, left: true, ..Default::default() }), "7   ");
    }
}
