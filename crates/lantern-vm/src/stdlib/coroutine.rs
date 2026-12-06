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

const HOST_WAIT: &[u8] = b"cannot resume a coroutine waiting on the host";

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
    if vm.waiting_on_host(co) {
        vm.ret(Value::FALSE);
        let e = vm.intern(HOST_WAIT);
        vm.ret(e);
        return Ok(());
    }
    let args: Vec<Value> = (1..a.n).map(|i| vm.arg(&a, i)).collect();
    let r = vm.resume(co, &args)?;
    if vm.host_yield_pending() {
        return vm.pass_host_yield(co, false, r.unwrap_or_default());
    }
    match r {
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
    if vm.waiting_on_host(co) {
        return Err(vm.error_msg(std::str::from_utf8(HOST_WAIT).unwrap()));
    }
    let args: Vec<Value> = (0..a.n).map(|i| vm.arg(&a, i)).collect();
    let r = vm.resume(co, &args)?;
    if vm.host_yield_pending() {
        return vm.pass_host_yield(co, true, r.unwrap_or_default());
    }
    match r {
        Ok(vals) => {
            for v in vals {
                vm.ret(v);
            }
            Ok(())
        }
        Err(e) => Err(vm.wrap_error(e)?),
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
