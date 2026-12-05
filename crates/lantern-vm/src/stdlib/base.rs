//! Global functions.

use crate::error::Error;
use crate::value::Value;
use crate::vm::{Args, NativeFn, Vm};
use lantern_syntax::lexer::{parse_numeral, Tok};

pub(super) fn open<H>(vm: &mut Vm<H>) {
    let funcs: &[(&str, NativeFn<H>)] = &[
        ("print", print),
        ("type", type_),
        ("tostring", tostring),
        ("tonumber", tonumber),
        ("error", error),
        ("assert", assert),
        ("setmetatable", setmetatable),
        ("getmetatable", getmetatable),
        ("rawget", rawget),
        ("rawset", rawset),
        ("rawequal", rawequal),
        ("select", select),
    ];
    for (n, f) in funcs {
        vm.register(n, *f);
    }
    vm.pcall_fn = vm.register("pcall", pcall);
    vm.next_fn = vm.native("next", next);
    vm.ipairs_fn = vm.native("ipairs_iter", ipairs_iter);
    vm.register("ipairs", ipairs);
    vm.register("pairs", pairs);
}

fn print<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let mut line = Vec::new();
    for i in 0..a.n {
        if i > 0 {
            line.push(b'\t');
        }
        let v = vm.arg(&a, i);
        let s = vm.tostring(v)?;
        line.extend_from_slice(vm.str_bytes(s).unwrap_or(b""));
    }
    vm.push_output(line);
    Ok(())
}

fn type_<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let v = vm.check_any(&a, 0)?;
    let s = vm.intern(v.type_name().as_bytes());
    vm.ret1(s)
}

fn tostring<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let v = vm.check_any(&a, 0)?;
    let s = vm.tostring(v)?;
    vm.ret1(s)
}

fn tonumber<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let v = vm.check_any(&a, 0)?;
    let base = vm.arg(&a, 1);
    if base.is_nil() {
        let r = if v.is_number() {
            v
        } else if let Some(b) = vm.str_bytes(v) {
            match parse_numeral(b) {
                Some(Tok::Int(i)) => Value::int(i),
                Some(Tok::Float(f)) => Value::float(f),
                _ => Value::NIL,
            }
        } else {
            Value::NIL
        };
        return vm.ret1(r);
    }
    let b = vm.check_int(&a, 1)?;
    let s = vm.check_str(&a, 0)?;
    if !(2..=36).contains(&b) {
        return Err(vm.arg_err(&a, 2, "base out of range"));
    }
    let bytes = vm.str_bytes(s).unwrap();
    let t = bytes.trim_ascii();
    let (neg, digits) = match t.first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let mut n: i64 = 0;
    let mut ok = !digits.is_empty();
    for &c in digits {
        match (c as char).to_digit(36) {
            Some(d) if (d as i64) < b => n = n.wrapping_mul(b).wrapping_add(d as i64),
            _ => {
                ok = false;
                break;
            }
        }
    }
    let r = if ok { Value::int(if neg { n.wrapping_neg() } else { n }) } else { Value::NIL };
    vm.ret1(r)
}

fn error<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let v = vm.arg(&a, 0);
    let level = vm.opt_int(&a, 1, 1)?;
    if v.is_str() && level > 0 {
        if let Some(w) = vm.where_(level as usize) {
            let mut msg = w.into_bytes();
            msg.push(b' ');
            msg.extend_from_slice(vm.str_bytes(v).unwrap());
            let s = vm.new_str(&msg)?;
            return Err(vm.error_value(s));
        }
    }
    Err(vm.error_value(v))
}

fn assert<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let v = vm.check_any(&a, 0)?;
    if v.truthy() {
        for i in 0..a.n {
            let x = vm.arg(&a, i);
            vm.ret(x);
        }
        return Ok(());
    }
    if a.n >= 2 {
        let m = vm.arg(&a, 1);
        return Err(vm.error_value(m));
    }
    Err(vm.error_msg("assertion failed!"))
}

fn setmetatable<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let t = vm.check_table(&a, 0)?;
    let mt = vm.arg(&a, 1);
    if !mt.is_nil() && !mt.is_table() {
        return Err(vm.arg_err(&a, 2, "nil or table expected"));
    }
    vm.set_metatable(t, mt);
    vm.ret1(t)
}

fn getmetatable<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let v = vm.arg(&a, 0);
    let mt = if v.is_table() { vm.metatable(v) } else { Value::NIL };
    vm.ret1(mt)
}

fn rawget<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let t = vm.check_table(&a, 0)?;
    let k = vm.arg(&a, 1);
    let v = vm.raw_get(t, k);
    vm.ret1(v)
}

fn rawset<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let t = vm.check_table(&a, 0)?;
    let k = vm.check_any(&a, 1)?;
    let v = vm.check_any(&a, 2)?;
    vm.raw_set(t, k, v)?;
    vm.ret1(t)
}

fn rawequal<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let x = vm.check_any(&a, 0)?;
    let y = vm.check_any(&a, 1)?;
    vm.ret1(Value::bool(x.raw_eq(y)))
}

/// Only callable as a `pcall` value captured outside the dispatch loop (from a
/// native or the host); script calls take the protected-frame path in `exec`.
fn pcall<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let f = vm.check_any(&a, 0)?;
    let args: Vec<Value> = (1..a.n).map(|i| vm.arg(&a, i)).collect();
    match vm.call(f, &args) {
        Ok(rs) => {
            vm.ret(Value::TRUE);
            for v in rs {
                vm.ret(v);
            }
        }
        Err(e) => {
            vm.ret(Value::FALSE);
            vm.ret(e.value());
        }
    }
    Ok(())
}

fn next<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let t = vm.check_table(&a, 0)?;
    let k = vm.arg(&a, 1);
    match vm.next(t, k)? {
        Some((k, v)) => {
            vm.ret(k);
            vm.ret(v);
        }
        None => vm.ret(Value::NIL),
    }
    Ok(())
}

fn pairs<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let t = vm.check_table(&a, 0)?;
    let f = vm.next_fn;
    vm.ret(f);
    vm.ret(t);
    vm.ret(Value::NIL);
    Ok(())
}

fn ipairs<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let t = vm.check_any(&a, 0)?;
    let f = vm.ipairs_fn;
    vm.ret(f);
    vm.ret(t);
    vm.ret(Value::int(0));
    Ok(())
}

fn ipairs_iter<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let t = vm.arg(&a, 0);
    let i = vm.check_int(&a, 1)?.wrapping_add(1);
    let v = vm.index(t, Value::int(i))?;
    if v.is_nil() {
        vm.ret(Value::NIL);
    } else {
        vm.ret(Value::int(i));
        vm.ret(v);
    }
    Ok(())
}

fn select<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let n = vm.arg(&a, 0);
    if vm.str_bytes(n) == Some(b"#") {
        return vm.ret1(Value::int(a.n as i64 - 1));
    }
    let top = a.n as i64;
    let mut i = vm.check_int(&a, 0)?;
    if i < 0 {
        i += top;
    } else if i > top {
        i = top;
    }
    if i < 1 {
        return Err(vm.arg_err(&a, 1, "index out of range"));
    }
    vm.charge((top - i) as u64)?;
    for k in i as usize..a.n {
        let v = vm.arg(&a, k);
        vm.ret(v);
    }
    Ok(())
}
