//! `table`. Tables without a metatable take direct array-part paths; others go
//! through `__index`, `__newindex` and `__len` like the reference.

use crate::error::Error;
use crate::fmt::fmt_number;
use crate::value::Value;
use crate::vm::{Args, NativeFn, Vm, MAX_STR_LEN};

/// Most values `table.unpack` returns: each lands on the value stack.
const MAX_UNPACK: u64 = 1_000_000;

pub(super) fn open<H>(vm: &mut Vm<H>) {
    let funcs: &[(&str, NativeFn<H>)] =
        &[("insert", insert), ("remove", remove), ("sort", sort), ("concat", concat), ("pack", pack), ("unpack", unpack)];
    vm.lib_table("table", funcs);
}

fn plain<H>(vm: &Vm<H>, t: Value) -> bool {
    vm.table(t).meta.is_nil()
}

fn length<H>(vm: &mut Vm<H>, t: Value) -> Result<i64, Error> {
    if plain(vm, t) {
        return Ok(vm.table(t).len() as i64);
    }
    let n = vm.len(t)?;
    match vm.to_int(n) {
        Some(i) => Ok(i),
        None => Err(vm.rt_error("object length is not an integer")),
    }
}

fn geti<H>(vm: &mut Vm<H>, t: Value, i: i64) -> Result<Value, Error> {
    let k = vm.int(i);
    vm.index(t, k)
}

fn seti<H>(vm: &mut Vm<H>, t: Value, i: i64, v: Value) -> Result<(), Error> {
    let k = vm.int(i);
    vm.set_index(t, k, v)
}

fn insert<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let t = vm.check_table(&a, 0)?;
    let e = length(vm, t)?.wrapping_add(1);
    let (pos, v) = match a.n {
        2 => (e, vm.arg(&a, 1)),
        3 => {
            let pos = vm.check_int(&a, 1)?;
            if (pos as u64).wrapping_sub(1) >= e as u64 {
                return Err(vm.arg_err(&a, 2, "position out of bounds"));
            }
            (pos, vm.arg(&a, 2))
        }
        _ => return Err(vm.rt_error("wrong number of arguments to 'insert'")),
    };
    if plain(vm, t) {
        vm.charge((e - pos) as u64 / 16)?;
        if vm.table_mut(t).insert_at(pos as usize, v) {
            vm.table_grew(t)?;
        }
        return Ok(());
    }
    let mut i = e;
    while i > pos {
        let x = geti(vm, t, i - 1)?;
        seti(vm, t, i, x)?;
        i -= 1;
    }
    seti(vm, t, pos, v)
}

fn remove<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let t = vm.check_table(&a, 0)?;
    let size = length(vm, t)?;
    let mut pos = vm.opt_int(&a, 1, size)?;
    if a.n >= 2 && pos != size && (pos as u64).wrapping_sub(1) > size as u64 {
        return Err(vm.arg_err(&a, 2, "position out of bounds"));
    }
    if plain(vm, t) && pos >= 1 && pos <= size {
        vm.charge((size - pos) as u64 / 16)?;
        let v = vm.table_mut(t).remove_at(pos as usize);
        return vm.ret1(v);
    }
    let v = geti(vm, t, pos)?;
    while pos < size {
        let x = geti(vm, t, pos + 1)?;
        seti(vm, t, pos, x)?;
        pos += 1;
    }
    seti(vm, t, pos, Value::NIL)?;
    vm.ret1(v)
}

/// Stable merge sort with a fallible comparison; an inconsistent comparator
/// gives some permutation, never a panic.
fn merge_sort<E>(v: &mut Vec<Value>, mut less: impl FnMut(Value, Value) -> Result<bool, E>) -> Result<(), E> {
    let n = v.len();
    if n < 2 {
        return Ok(());
    }
    // Short runs by insertion sort first: fewer comparisons than merging singletons.
    const RUN: usize = 12;
    for start in (0..n).step_by(RUN) {
        let end = (start + RUN).min(n);
        for i in start + 1..end {
            let x = v[i];
            let mut j = i;
            while j > start && less(x, v[j - 1])? {
                v[j] = v[j - 1];
                j -= 1;
            }
            v[j] = x;
        }
    }
    let mut buf = v.clone();
    let mut width = RUN;
    let (mut src, mut dst) = (v, &mut buf);
    let mut swapped = false;
    while width < n {
        let mut lo = 0;
        while lo < n {
            let mid = (lo + width).min(n);
            let hi = (lo + 2 * width).min(n);
            let (mut i, mut j, mut k) = (lo, mid, lo);
            if mid < hi && mid > lo && !less(src[mid], src[mid - 1])? {
                dst[lo..hi].copy_from_slice(&src[lo..hi]);
                lo = hi;
                continue;
            }
            while i < mid && j < hi {
                if less(src[j], src[i])? {
                    dst[k] = src[j];
                    j += 1;
                } else {
                    dst[k] = src[i];
                    i += 1;
                }
                k += 1;
            }
            dst[k..k + mid - i].copy_from_slice(&src[i..mid]);
            k += mid - i;
            dst[k..k + hi - j].copy_from_slice(&src[j..hi]);
            lo = hi;
        }
        std::mem::swap(&mut src, &mut dst);
        swapped = !swapped;
        width *= 2;
    }
    if swapped {
        dst.copy_from_slice(src);
    }
    Ok(())
}

fn sort<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let t = vm.check_table(&a, 0)?;
    let comp = vm.arg(&a, 1);
    if !comp.is_nil() && !comp.is_callable_fn() && !comp.is_table() {
        return Err(vm.arg_err(&a, 2, &format!("function expected, got {}", comp.type_name())));
    }
    let n = length(vm, t)?;
    if n < 2 {
        return Ok(());
    }
    let mut items = Vec::with_capacity(n as usize);
    if plain(vm, t) {
        items.extend_from_slice(&vm.table(t).arr[..n as usize]);
    } else {
        for i in 1..=n {
            items.push(geti(vm, t, i)?);
        }
    }
    let log = 64 - (n as u64).leading_zeros() as u64;
    if comp.is_nil() && items.iter().all(|v| v.is_number()) {
        vm.charge(n as u64 * log / 4)?;
        let ints = &vm.ints;
        merge_sort(&mut items, |x, y| {
            Ok::<_, ()>(if x.is_int() && y.is_int() {
                x.as_int() < y.as_int()
            } else {
                ints.cmp(x, y) == Some(std::cmp::Ordering::Less)
            })
        })
        .ok();
    } else if comp.is_nil() && items.iter().all(|v| v.is_str()) {
        vm.charge(n as u64 * log / 4)?;
        let strings = &vm.strings;
        merge_sort(&mut items, |x, y| Ok::<_, ()>(strings.get(x.as_index()) < strings.get(y.as_index()))).ok();
    } else if comp.is_nil() {
        merge_sort(&mut items, |x, y| {
            vm.charge(1)?;
            vm.less_than(x, y)
        })?;
    } else {
        merge_sort(&mut items, |x, y| {
            vm.charge(1)?;
            Ok(vm.call1(comp, &[x, y])?.truthy())
        })?;
    }
    if plain(vm, t) && vm.table(t).len() == n as usize {
        vm.table_mut(t).arr[..n as usize].copy_from_slice(&items);
        return Ok(());
    }
    for (i, v) in items.into_iter().enumerate() {
        seti(vm, t, i as i64 + 1, v)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::merge_sort;
    use crate::value::Value;

    #[test]
    fn merge_sort_is_stable_and_total() {
        let mut seed = 7u64;
        for n in [0usize, 1, 2, 11, 12, 13, 100, 1000] {
            let mut v: Vec<Value> = (0..n)
                .map(|i| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    Value::int(((seed % 10) as i64) * 10_000 + i as i64)
                })
                .collect();
            merge_sort(&mut v, |a, b| Ok::<_, ()>(a.as_int() / 10_000 < b.as_int() / 10_000)).unwrap();
            for w in v.windows(2) {
                assert!(w[0].as_int() <= w[1].as_int(), "unstable or unsorted at n={n}");
            }
        }
        let mut v: Vec<Value> = (0..200).map(Value::int).collect();
        let mut flip = false;
        merge_sort(&mut v, |_, _| {
            flip = !flip;
            Ok::<_, ()>(flip)
        })
        .unwrap();
        assert_eq!(v.len(), 200);
    }
}

fn concat<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let t = vm.check_table(&a, 0)?;
    let sep = if vm.arg(&a, 1).is_nil() { None } else { Some(vm.check_str(&a, 1)?) };
    let i = vm.opt_int(&a, 2, 1)?;
    let j = if vm.arg(&a, 3).is_nil() { length(vm, t)? } else { vm.check_int(&a, 3)? };
    let mut out = Vec::new();
    let mut k = i;
    while k <= j && i <= j {
        let v = geti(vm, t, k)?;
        if v.is_str() {
            out.extend_from_slice(vm.str_bytes(v).unwrap());
        } else if v.is_number() {
            fmt_number(v, &vm.ints, &mut out);
        } else {
            return Err(vm.error_msg(&format!("invalid value ({}) at index {k} in table for 'concat'", v.type_name())));
        }
        if k < j {
            if let Some(sv) = sep {
                out.extend_from_slice(vm.str_bytes(sv).unwrap());
            }
        }
        // One fuel per element plus one per 64 bytes, and the buffer may not
        // outgrow the string or memory limits while it is still private.
        vm.charge(1 + out.len() as u64 / 64)?;
        if out.len() > MAX_STR_LEN {
            return Err(vm.error_msg("resulting string too large"));
        }
        let max = vm.limits.max_memory;
        if max != 0 && vm.memory_used() + out.capacity() > max {
            return Err(vm.memory_error());
        }
        if k == j {
            break;
        }
        k += 1;
    }
    let r = vm.new_str(&out)?;
    vm.ret1(r)
}

fn pack<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    vm.charge(a.n as u64)?;
    let t = vm.new_table_with(a.n, 1);
    for i in 0..a.n {
        let v = vm.arg(&a, i);
        seti(vm, t, i as i64 + 1, v)?;
    }
    vm.raw_set_str(t, "n", Value::int(a.n as i64))?;
    vm.ret1(t)
}

fn unpack<H>(vm: &mut Vm<H>, a: Args) -> Result<(), Error> {
    let t = vm.check_table(&a, 0)?;
    let i = vm.opt_int(&a, 1, 1)?;
    let j = if vm.arg(&a, 2).is_nil() { length(vm, t)? } else { vm.check_int(&a, 2)? };
    if i > j {
        return Ok(());
    }
    let n = (j as i128 - i as i128 + 1) as u128;
    if n >= MAX_UNPACK as u128 {
        return Err(vm.error_msg("too many results to unpack"));
    }
    vm.charge(n as u64)?;
    for k in i..=j {
        let v = geti(vm, t, k)?;
        vm.ret(v);
    }
    Ok(())
}
