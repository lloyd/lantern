//! `coroutine`.

use crate::error::Error;
use crate::heap::CoStatus;
use crate::value::Value;
use crate::vm::{Args, NativeFn, Vm};

pub(super) fn open<H>(vm: &mut Vm<H>) {
    let funcs: &[(&str, NativeFn<H>)] = &[
        ("create", create),
        ("resume", resume),
        ("yield", yield_),
        ("status", status),
        ("wrap", wrap),
        ("isyieldable", isyieldable),
        ("running", running),
    ];
    vm.lib_table("coroutine", funcs);
    vm.wrap_call = vm.native("coroutine.wrap_call", wrap_call);
}

fn check_fn<H>(vm: &mut Vm<H>, a: &Args) -> Result<Value, Error> {
    let f = vm.arg(a, 0);
    if f.is_callable_fn() {
        Ok(f)
    } else {
        let name = vm.fname(a);
        Err(vm.arg_error(1, &name, "function expected"))
    }
}

fn check_co<H>(vm: &mut Vm<H>, a: &Args) -> Result<Value, Error> {
    let c = vm.arg(a, 0);
    if c.is_thread() {
        Ok(c)
    } else {
        let name = vm.fname(a);
        Err(vm.arg_error(1, &name, "coroutine expected"))
    }
}

fn create<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let f = check_fn(vm, &a)?;
    let co = vm.new_coroutine(f);
    vm.ret1(co)
}

fn resume<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let co = check_co(vm, &a)?;
    let args: Vec<Value> = (1..a.n).map(|i| vm.arg(&a, i)).collect();
    match vm.resume(co, &args)? {
        Ok(vals) => {
            vm.ret(Value::TRUE);
            for v in vals {
                vm.ret(v);
            }
        }
        Err(e) => {
            vm.ret(Value::FALSE);
            vm.ret(e);
        }
    }
    Ok(())
}

fn yield_<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let vals: Vec<Value> = (0..a.n).map(|i| vm.arg(&a, i)).collect();
    vm.request_yield(&vals)
}

fn status<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let co = check_co(vm, &a)?;
    let s = match vm.coroutine_status(co) {
        CoStatus::Suspended => "suspended",
        CoStatus::Running => "running",
        CoStatus::Normal => "normal",
        CoStatus::Dead => "dead",
    };
    let v = vm.intern(s.as_bytes());
    vm.ret1(v)
}

fn wrap<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let f = check_fn(vm, &a)?;
    let co = vm.new_coroutine(f);
    let call = vm.wrap_call;
    let c = vm.native_closure(call, vec![co]);
    vm.ret1(c)
}

fn wrap_call<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let co = vm.upvalue(&a, 0);
    let args: Vec<Value> = (0..a.n).map(|i| vm.arg(&a, i)).collect();
    match vm.resume(co, &args)? {
        Ok(vals) => {
            for v in vals {
                vm.ret(v);
            }
            Ok(())
        }
        Err(e) => {
            if let (Some(msg), Some(w)) = (vm.str_bytes(e), vm.where_(1)) {
                let mut text = w.into_bytes();
                text.push(b' ');
                text.extend_from_slice(msg);
                let s = vm.new_str(&text)?;
                return Err(vm.error_value(s));
            }
            Err(vm.error_value(e))
        }
    }
}

fn isyieldable<H>(vm: &mut Vm<H>, _a: Args) -> Result<(), Error> {
    let y = vm.is_yieldable();
    vm.ret1(Value::bool(y))
}

fn running<H>(vm: &mut Vm<H>, _a: Args) -> Result<(), Error> {
    match vm.running() {
        Some(co) => {
            vm.ret(co);
            vm.ret(Value::FALSE);
        }
        None => {
            vm.ret(Value::NIL);
            vm.ret(Value::TRUE);
        }
    }
    Ok(())
}
