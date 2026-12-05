//! The standard library. Not installed automatically: the host calls
//! `Vm::open_stdlib`. Nothing here reaches files, clocks, the OS or the
//! environment.

mod base;
mod coroutine;
mod math;
mod pattern;
mod string;
mod strformat;
mod table;

use crate::error::Error;
use crate::value::Value;
use crate::vm::{Args, NativeFn, Vm};

impl<H> Vm<H> {
    /// Installs the standard library and the string metatable.
    pub fn open_stdlib(&mut self) {
        base::open(self);
        math::open(self);
        string::open(self);
        table::open(self);
        coroutine::open(self);
    }

    pub(crate) fn lib_table(&mut self, name: &str, funcs: &[(&str, NativeFn<H>)]) -> Value {
        let t = self.new_table_with(0, funcs.len());
        for (n, f) in funcs {
            let qualified = format!("{name}.{n}");
            let v = self.native(&qualified, *f);
            let _ = self.raw_set_str(t, n, v);
        }
        self.set_global(name, t);
        t
    }

    // ---- argument checking ----

    pub(crate) fn fname(&self, a: &Args) -> String {
        let full = self.native_name(a.callee);
        // Like the reference: the short name when a script called it, the
        // qualified name when a native did (no call site to name it from).
        if self.by_native {
            full.to_string()
        } else {
            full.rsplit('.').next().unwrap_or(full).to_string()
        }
    }

    /// `bad argument #i to '<this function>' (msg)`; `i` is 1-based.
    pub fn arg_err(&mut self, a: &Args, i: usize, msg: &str) -> Error {
        let f = self.fname(a);
        self.arg_error(i, &f, msg)
    }

    fn type_error(&mut self, a: &Args, i: usize, expected: &str) -> Error {
        let got = if i < a.n { self.arg(a, i).type_name() } else { "no value" };
        let f = self.fname(a);
        self.arg_error(i + 1, &f, &format!("{expected} expected, got {got}"))
    }

    pub fn check_table(&mut self, a: &Args, i: usize) -> Result<Value, Error> {
        let v = self.arg(a, i);
        if v.is_table() {
            Ok(v)
        } else {
            Err(self.type_error(a, i, "table"))
        }
    }

    pub fn check_str(&mut self, a: &Args, i: usize) -> Result<Value, Error> {
        let v = self.arg(a, i);
        if v.is_str() {
            Ok(v)
        } else {
            Err(self.type_error(a, i, "string"))
        }
    }

    pub fn check_num(&mut self, a: &Args, i: usize) -> Result<f64, Error> {
        match self.ints.to_f64(self.arg(a, i)) {
            Some(f) => Ok(f),
            None => Err(self.type_error(a, i, "number")),
        }
    }

    pub fn check_number(&mut self, a: &Args, i: usize) -> Result<Value, Error> {
        let v = self.arg(a, i);
        if v.is_number() {
            Ok(v)
        } else {
            Err(self.type_error(a, i, "number"))
        }
    }

    pub fn check_int(&mut self, a: &Args, i: usize) -> Result<i64, Error> {
        let v = self.arg(a, i);
        match self.ints.to_int(v) {
            Some(n) => Ok(n),
            None if v.is_float() => {
                let f = self.fname(a);
                Err(self.arg_error(i + 1, &f, "number has no integer representation"))
            }
            None => Err(self.type_error(a, i, "number")),
        }
    }

    pub fn opt_int(&mut self, a: &Args, i: usize, default: i64) -> Result<i64, Error> {
        if self.arg(a, i).is_nil() {
            Ok(default)
        } else {
            self.check_int(a, i)
        }
    }

    pub fn check_any(&mut self, a: &Args, i: usize) -> Result<Value, Error> {
        if i < a.n {
            Ok(self.arg(a, i))
        } else {
            let f = self.fname(a);
            Err(self.arg_error(i + 1, &f, "value expected"))
        }
    }
}
