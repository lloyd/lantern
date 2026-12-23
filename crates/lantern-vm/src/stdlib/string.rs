//! `string`, and the string metatable that makes `s:method()` work.

use super::pattern::{find_plain, Cap, Matcher, PatErr, SPECIALS};
use crate::error::Error;
use crate::fmt::fmt_number;
use crate::value::Value;
use crate::vm::{Args, NativeFn, Vm, BYTES_PER_FUEL, MAX_STR_LEN};

pub(super) fn open<H>(vm: &mut Vm<H>) {
    let funcs: &[(&str, NativeFn<H>)] = &[
        ("format", super::strformat::format),
        ("sub", sub),
        ("len", len),
        ("rep", rep),
        ("byte", byte),
        ("char", char),
        ("upper", upper),
        ("lower", lower),
        ("find", find),
        ("match", match_),
        ("gsub", gsub),
        ("gmatch", gmatch),
        ("reverse", reverse),
    ];
    let t = vm.lib_table("string", funcs);
    let iter = vm.native("string.gmatch_iter", gmatch_iter);
    vm.gmatch_iter = iter;
    let mt = vm.new_table_with(0, 1);
    let _ = vm.raw_set_str(mt, "__index", t);
    vm.set_string_metatable(mt);
}

fn str_len<H>(vm: &Vm<H>, s: Value) -> usize {
    vm.strings.len_of(s.as_index())
}

/// Start position: negatives count from the end, clamped to 1.
fn posrelat_start(pos: i64, len: usize) -> usize {
    if pos > 0 {
        pos as usize
    } else if pos == 0 || pos < -(len as i64) {
        1
    } else {
        (len as i64 + pos + 1) as usize
    }
}

/// End position: negatives count from the end, clamped to 0..=len.
fn posrelat_end(pos: i64, len: usize) -> usize {
    if pos > len as i64 {
        len
    } else if pos >= 0 {
        pos as usize
    } else if pos < -(len as i64) {
        0
    } else {
        (len as i64 + pos + 1) as usize
    }
}

fn len<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let s = vm.check_str(&a, 0)?;
    let n = str_len(vm, s);
    vm.ret1(Value::int(n as i64))
}

fn sub<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let s = vm.check_str(&a, 0)?;
    let l = str_len(vm, s);
    let i = posrelat_start(vm.opt_int(&a, 1, 1)?, l);
    let j = posrelat_end(vm.opt_int(&a, 2, -1)?, l);
    let r = if i > j { vm.intern(b"") } else { vm.sub_str(s, i - 1, j)? };
    vm.ret1(r)
}

fn rep<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let s = vm.check_str(&a, 0)?;
    let n = vm.check_int(&a, 1)?;
    let sep = if vm.arg(&a, 2).is_nil() { None } else { Some(vm.check_str(&a, 2)?) };
    if n <= 0 {
        let e = vm.intern(b"");
        return vm.ret1(e);
    }
    let l = str_len(vm, s);
    let ls = sep.map_or(0, |x| str_len(vm, x));
    let total = (l as u128 + ls as u128) * n as u128 - ls as u128;
    if total > MAX_STR_LEN as u128 {
        return Err(vm.error_msg("resulting string too large"));
    }
    vm.charge(total as u64 / 64)?;
    let mut out = Vec::with_capacity(total as usize);
    {
        let sb = vm.str_bytes(s).unwrap();
        let sepb = sep.and_then(|x| vm.str_bytes(x)).unwrap_or(b"");
        out.extend_from_slice(sb);
        if n > 1 {
            out.extend_from_slice(sepb);
            out.extend_from_slice(sb);
            // Everything after the first copy is whole separator-and-copy units,
            // so doubling that region keeps it whole; it beats n small copies.
            while out.len() < total as usize {
                let take = (out.len() - sb.len()).min(total as usize - out.len());
                out.extend_from_within(sb.len()..sb.len() + take);
            }
        }
    }
    let r = vm.new_str(&out)?;
    vm.ret1(r)
}

fn byte<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let s = vm.check_str(&a, 0)?;
    let l = str_len(vm, s);
    let pi = vm.opt_int(&a, 1, 1)?;
    let i = posrelat_start(pi, l);
    let j = posrelat_end(vm.opt_int(&a, 2, pi)?, l);
    if i > j {
        return Ok(());
    }
    for k in i..=j {
        let b = vm.strings.get(s.as_index())[k - 1];
        vm.ret(Value::int(b as i64));
    }
    Ok(())
}

fn char<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let mut out = Vec::with_capacity(a.n);
    for i in 0..a.n {
        let c = vm.check_int(&a, i)?;
        if !(0..=255).contains(&c) {
            return Err(vm.arg_err(&a, i + 1, "value out of range"));
        }
        out.push(c as u8);
    }
    let r = vm.new_str(&out)?;
    vm.ret1(r)
}

fn map_bytes<H>(vm: &mut Vm<H>, a: Args, f: impl Fn(&[u8]) -> Vec<u8>) -> Result<(), Error> {
    let s = vm.check_str(&a, 0)?;
    let out = f(vm.str_bytes(s).unwrap());
    let r = vm.new_str(&out)?;
    vm.ret1(r)
}

fn upper<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    map_bytes(vm, a, |b| b.to_ascii_uppercase())
}

fn lower<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    map_bytes(vm, a, |b| b.to_ascii_lowercase())
}

fn reverse<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    map_bytes(vm, a, |b| b.iter().rev().copied().collect())
}

// ---- pattern functions ----

fn pat_error<H>(vm: &mut Vm<H>, e: PatErr) -> Error {
    match e {
        PatErr::Msg(m) => vm.rt_error(&m),
        PatErr::Fuel => vm.fuel_error(),
    }
}

fn budget<H>(vm: &Vm<H>) -> u64 {
    vm.fuel_left().unwrap_or(u64::MAX)
}

/// A match found by a scan: start, end, and its captures (the whole match if none).
struct Found {
    start: usize,
    end: usize,
    caps: Vec<Cap>,
    level: usize,
}

/// Scans `s` for `p` from byte `init`, as find and match do.
fn scan<H>(vm: &mut Vm<H>, s: Value, p: Value, init: usize) -> Result<Option<Found>, Error> {
    let b = budget(vm);
    let (r, steps) = {
        let sb = vm.strings.get(s.as_index());
        let pb = vm.strings.get(p.as_index());
        let anchor = pb.first() == Some(&b'^');
        let mut m = Matcher::new(sb, pb, b);
        let mut s1 = init;
        let r = loop {
            match m.try_at(s1, anchor as usize) {
                Err(e) => break Err(e),
                Ok(Some(e)) => {
                    break m.captures(s1, e, true).map(|caps| Some(Found { start: s1, end: e, caps, level: m.level() }))
                }
                Ok(None) => {}
            }
            s1 += 1;
            if anchor || s1 > sb.len() {
                break Ok(None);
            }
        };
        (r, m.steps)
    };
    vm.charge(steps)?;
    r.map_err(|e| pat_error(vm, e))
}

fn push_cap<H>(vm: &mut Vm<H>, s: Value, c: Cap) -> Result<Value, Error> {
    match c {
        Cap::Str(a, b) => vm.sub_str(s, a, b),
        Cap::Pos(i) => Ok(Value::int(i as i64)),
    }
}

fn find_aux<H>(vm: &mut Vm<H>, a: Args, find: bool) -> Result<(), Error> {
    let s = vm.check_str(&a, 0)?;
    let p = vm.check_str(&a, 1)?;
    let ls = str_len(vm, s);
    let init = posrelat_start(vm.opt_int(&a, 2, 1)?, ls);
    if init > ls + 1 {
        return vm.ret1(Value::NIL);
    }
    let plain = find && vm.arg(&a, 3).truthy();
    let pb = vm.strings.get(p.as_index());
    if find && (plain || !pb.iter().any(|c| SPECIALS.contains(c))) {
        let plen = pb.len();
        vm.charge((ls + 1 - init) as u64 / BYTES_PER_FUEL)?;
        let r = find_plain(vm.strings.get(s.as_index()), vm.strings.get(p.as_index()), init - 1);
        return match r {
            Some(i) => {
                vm.ret(Value::int(i as i64 + 1));
                vm.ret(Value::int((i + plen) as i64));
                Ok(())
            }
            None => vm.ret1(Value::NIL),
        };
    }
    match scan(vm, s, p, init - 1)? {
        None => vm.ret1(Value::NIL),
        Some(f) => {
            if find {
                vm.ret(Value::int(f.start as i64 + 1));
                vm.ret(Value::int(f.end as i64));
                if f.level == 0 {
                    return Ok(());
                }
            }
            for c in f.caps {
                let v = push_cap(vm, s, c)?;
                vm.ret(v);
            }
            Ok(())
        }
    }
}

fn find<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    find_aux(vm, a, true)
}

fn match_<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    find_aux(vm, a, false)
}

/// Iterator state lives in native-closure upvalues: subject, pattern, next
/// start, end of the last match (-1 before the first).
fn gmatch<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let s = vm.check_str(&a, 0)?;
    let p = vm.check_str(&a, 1)?;
    let ls = str_len(vm, s);
    let init = posrelat_start(vm.opt_int(&a, 2, 1)?, ls);
    let start = if init > ls + 1 { ls + 1 } else { init - 1 };
    let f = vm.gmatch_iter;
    let c = vm.native_closure(f, vec![s, p, Value::int(start as i64), Value::int(-1)]);
    vm.ret1(c)
}

fn gmatch_iter<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let s = vm.upvalue(&a, 0);
    let p = vm.upvalue(&a, 1);
    let mut src = vm.upvalue(&a, 2).as_int() as usize;
    let last = vm.upvalue(&a, 3).as_int();
    let b = budget(vm);
    let (r, steps) = {
        let sb = vm.strings.get(s.as_index());
        let pb = vm.strings.get(p.as_index());
        let mut m = Matcher::new(sb, pb, b);
        let r = loop {
            if src > sb.len() {
                break Ok(None);
            }
            match m.try_at(src, 0) {
                Err(e) => break Err(e),
                Ok(Some(e)) if e as i64 != last => break m.captures(src, e, true).map(|c| Some((e, c))),
                Ok(_) => src += 1,
            }
        };
        (r, m.steps)
    };
    vm.charge(steps)?;
    match r.map_err(|e| pat_error(vm, e))? {
        None => {
            vm.set_upvalue(&a, 2, Value::int(src as i64));
            Ok(())
        }
        Some((e, caps)) => {
            vm.set_upvalue(&a, 2, Value::int(e as i64));
            vm.set_upvalue(&a, 3, Value::int(e as i64));
            for c in caps {
                let v = push_cap(vm, s, c)?;
                vm.ret(v);
            }
            Ok(())
        }
    }
}

fn gsub<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let s = vm.check_str(&a, 0)?;
    let p = vm.check_str(&a, 1)?;
    let repl = vm.arg(&a, 2);
    if !(repl.is_str() || repl.is_number() || repl.is_table() || repl.is_callable_fn()) {
        let got = if a.n > 2 { repl.type_name() } else { "no value" };
        return Err(vm.arg_err(&a, 3, &format!("string/function/table expected, got {got}")));
    }
    let ls = str_len(vm, s);
    let max_n = if vm.arg(&a, 3).is_nil() { i64::MAX } else { vm.check_int(&a, 3)? };
    // Owned copies: replacement functions may intern strings, which can move the pool.
    let src = vm.str_bytes(s).unwrap().to_vec();
    let pat = vm.str_bytes(p).unwrap().to_vec();
    let rtext: Option<Vec<u8>> = if repl.is_str() {
        Some(vm.str_bytes(repl).unwrap().to_vec())
    } else if repl.is_number() {
        let mut t = Vec::new();
        fmt_number(repl, &vm.ints, &mut t);
        Some(t)
    } else {
        None
    };
    let anchor = pat.first() == Some(&b'^');
    let p0 = anchor as usize;
    let mut m = Matcher::new(&src, &pat, budget(vm));
    let mut out = Vec::with_capacity(ls);
    let mut pos = 0usize;
    let mut last: Option<usize> = None;
    let mut n = 0i64;
    while n < max_n {
        let e = m.try_at(pos, p0).map_err(|e| pat_error(vm, e))?;
        match e {
            Some(e) if Some(e) != last => {
                n += 1;
                match &rtext {
                    Some(t) => add_s(vm, &m, &src, t, pos, e, &mut out)?,
                    None => add_value(vm, &m, s, repl, &src, pos, e, &mut out)?,
                }
                pos = e;
                last = Some(e);
            }
            _ if pos < ls => {
                out.push(src[pos]);
                pos += 1;
            }
            _ => break,
        }
        if anchor {
            break;
        }
        if out.len() > MAX_STR_LEN {
            return Err(vm.error_msg("resulting string too large"));
        }
    }
    if pos < ls {
        out.extend_from_slice(&src[pos..]);
    }
    vm.charge(m.steps + out.len() as u64 / 64)?;
    let r = vm.new_str(&out)?;
    vm.ret(r);
    vm.ret(Value::int(n));
    Ok(())
}

fn add_s<H>(vm: &mut Vm<H>, m: &Matcher, src: &[u8], repl: &[u8], s: usize, e: usize, out: &mut Vec<u8>) -> Result<(), Error> {
    let mut i = 0;
    while i < repl.len() {
        let c = repl[i];
        i += 1;
        if c != b'%' {
            out.push(c);
            continue;
        }
        match repl.get(i) {
            Some(b'%') => out.push(b'%'),
            Some(b'0') => out.extend_from_slice(&src[s..e]),
            Some(d) if d.is_ascii_digit() => match m.capture((d - b'1') as usize, s, e).map_err(|x| pat_error(vm, x))? {
                Cap::Str(x, y) => out.extend_from_slice(&src[x..y]),
                Cap::Pos(p) => out.extend_from_slice(p.to_string().as_bytes()),
            },
            _ => return Err(vm.rt_error("invalid use of '%' in replacement string")),
        }
        i += 1;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn add_value<H>(
    vm: &mut Vm<H>,
    m: &Matcher,
    s: Value,
    repl: Value,
    src: &[u8],
    ms: usize,
    me: usize,
    out: &mut Vec<u8>,
) -> Result<(), Error> {
    let caps = m.captures(ms, me, true).map_err(|x| pat_error(vm, x))?;
    let v = if repl.is_table() {
        let k = push_cap(vm, s, caps[0])?;
        vm.index(repl, k)?
    } else {
        let mut args = Vec::with_capacity(caps.len());
        for c in caps {
            args.push(push_cap(vm, s, c)?);
        }
        vm.call1(repl, &args)?
    };
    if v.is_falsy() {
        out.extend_from_slice(&src[ms..me]);
    } else if let Some(b) = vm.str_bytes(v) {
        out.extend_from_slice(b);
    } else if !fmt_number(v, &vm.ints, out) {
        return Err(vm.rt_error(&format!("invalid replacement value (a {})", v.type_name())));
    }
    Ok(())
}
