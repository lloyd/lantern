//! `math`. Random numbers are a deterministic xorshift stream owned by the VM.

use crate::error::Error;
use crate::ints::float_to_int;
use crate::value::Value;
use crate::vm::{Args, NativeFn, Vm};

pub(super) fn open<H>(vm: &mut Vm<H>) {
    let atan2: NativeFn<H> = atan;
    let funcs: &[(&str, NativeFn<H>)] = &[
        ("random", random),
        ("randomseed", randomseed),
        ("sin", sin),
        ("cos", cos),
        ("atan", atan),
        ("atan2", atan2),
        ("abs", abs),
        ("sqrt", sqrt),
        ("floor", floor),
        ("ceil", ceil),
        ("min", min),
        ("max", max),
        ("log", log),
        ("deg", deg),
        ("rad", rad),
    ];
    let t = vm.lib_table("math", funcs);
    let _ = vm.raw_set_str(t, "pi", Value::float(std::f64::consts::PI));
    let _ = vm.raw_set_str(t, "huge", Value::float(f64::INFINITY));
    let (lo, hi) = (vm.int(i64::MIN), vm.int(i64::MAX));
    let _ = vm.raw_set_str(t, "mininteger", lo);
    let _ = vm.raw_set_str(t, "maxinteger", hi);
}

fn float1<H>(vm: &mut Vm<H>, a: Args, f: fn(f64) -> f64) -> Result<(), Error> {
    let x = vm.check_num(&a, 0)?;
    vm.ret1(Value::float(f(x)))
}

fn sin<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    float1(vm, a, f64::sin)
}
fn cos<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    float1(vm, a, f64::cos)
}
fn sqrt<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    float1(vm, a, f64::sqrt)
}
fn deg<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    float1(vm, a, |x| x * (180.0 / std::f64::consts::PI))
}
fn rad<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    float1(vm, a, |x| x * (std::f64::consts::PI / 180.0))
}

fn atan<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let y = vm.check_num(&a, 0)?;
    let x = if vm.arg(&a, 1).is_nil() { 1.0 } else { vm.check_num(&a, 1)? };
    vm.ret1(Value::float(y.atan2(x)))
}

fn log<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let x = vm.check_num(&a, 0)?;
    let r = if vm.arg(&a, 1).is_nil() {
        x.ln()
    } else {
        match vm.check_num(&a, 1)? {
            2.0 => x.log2(),
            10.0 => x.log10(),
            b => x.ln() / b.ln(),
        }
    };
    vm.ret1(Value::float(r))
}

fn abs<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let v = vm.check_number(&a, 0)?;
    let r = match vm.ints.get(v) {
        Some(i) => vm.int(i.wrapping_abs()),
        None => Value::float(v.as_float().abs()),
    };
    vm.ret1(r)
}

/// An integer when the result fits, else the float itself.
fn int_or_float<H>(vm: &mut Vm<H>, f: f64) -> Value {
    match float_to_int(f) {
        Some(i) => vm.int(i),
        None => Value::float(f),
    }
}

fn floor<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let v = vm.check_number(&a, 0)?;
    let r = if v.is_integer() { v } else { int_or_float(vm, v.as_float().floor()) };
    vm.ret1(r)
}

fn ceil<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let v = vm.check_number(&a, 0)?;
    let r = if v.is_integer() { v } else { int_or_float(vm, v.as_float().ceil()) };
    vm.ret1(r)
}

fn min<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let mut best = vm.check_number(&a, 0)?;
    for i in 1..a.n {
        let v = vm.check_number(&a, i)?;
        if vm.ints.cmp(v, best) == Some(std::cmp::Ordering::Less) {
            best = v;
        }
    }
    vm.ret1(best)
}

fn max<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let mut best = vm.check_number(&a, 0)?;
    for i in 1..a.n {
        let v = vm.check_number(&a, i)?;
        if vm.ints.cmp(best, v) == Some(std::cmp::Ordering::Less) {
            best = v;
        }
    }
    vm.ret1(best)
}

fn randomseed<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let s = if vm.arg(&a, 0).is_nil() { 0 } else { vm.check_int(&a, 0)? };
    vm.rng_seed(s as u64);
    Ok(())
}

fn random<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let (lo, hi) = match a.n {
        0 => {
            let r = vm.rng_next();
            return vm.ret1(Value::float(r as f64 / u64::MAX as f64));
        }
        1 => (1, vm.check_int(&a, 0)?),
        2 => (vm.check_int(&a, 0)?, vm.check_int(&a, 1)?),
        _ => return Err(vm.error_msg("wrong number of arguments")),
    };
    if lo > hi {
        let i = if a.n == 1 { 1 } else { 2 };
        return Err(vm.arg_err(&a, i, "interval is empty"));
    }
    let r = vm.rng_next();
    // The span of the full i64 range wraps to 0: every r is in range then.
    let span = (hi as u64).wrapping_sub(lo as u64).wrapping_add(1);
    let off = if span == 0 { r } else { r % span };
    let v = vm.int(lo.wrapping_add(off as i64));
    vm.ret1(v)
}
