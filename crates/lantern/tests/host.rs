//! The host API: limits, fuel, errors, GC, determinism, natives, host yields.

use lantern::{Args, Error, ErrorKind, Limits, Value, Vm};

fn vm_with(limits: Limits) -> Vm {
    let mut vm = Vm::new(limits, ());
    vm.open_stdlib();
    vm
}

fn run(src: &str) -> Result<Vec<Value>, Error> {
    vm_with(Limits::default()).exec(src.as_bytes(), Some("t"))
}

fn err(src: &str) -> Error {
    run(src).expect_err("expected an error")
}

#[test]
fn returns_values() {
    let mut vm = vm_with(Limits::default());
    let r = vm.exec(b"return 1, 2.5, 'x', nil, true", None).unwrap();
    assert_eq!(r.len(), 5);
    assert_eq!(vm.to_int(r[0]), Some(1));
    assert_eq!(r[1].as_float(), 2.5);
    assert_eq!(vm.str_lossy(r[2]).unwrap(), "x");
    assert!(r[3].is_nil());
    assert_eq!(r[4], Value::TRUE);
}

#[test]
fn fuel_stops_infinite_loops() {
    let mut vm = vm_with(Limits { fuel: 10_000, ..Limits::default() });
    let e = vm.exec(b"while true do end", Some("t")).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Fuel);
    assert!(e.message().contains("fuel exhausted"), "{e}");
    // pcall can catch it, but the budget stays spent so the loop still dies.
    vm.refuel();
    let e = vm.exec(b"while true do pcall(function() while true do end end) end", Some("t")).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Fuel);
    // Refuel restores exactly the budget and the VM is usable afterwards.
    vm.refuel();
    assert_eq!(vm.fuel_left(), Some(10_000));
    let r = vm.exec(b"return 1 + 1", None).unwrap();
    assert_eq!(vm.to_int(r[0]), Some(2));
}

#[test]
fn byte_work_costs_fuel() {
    // Each loop touches a megabyte per iteration.  At 8 bytes per unit of
    // fuel, 2 million fuel covers at most 16 of them, whatever the operation.
    let loops = [
        "s = big .. (n % 2)",
        "s = string.rep('x', 1000000)",
        "s = string.rep('ab', 300000, ',')",
        "s = big:upper()",
        "s = big:lower()",
        "s = big:reverse()",
        "s = big:sub(1 + n % 2)",
        "s = big:gsub('x', 'y')",
        "s = string.format('%s%d', big, n % 2)",
        "s = big:find('y', 1, true)",
        "s = big:find('y')",
    ];
    for body in loops {
        let mut vm = vm_with(Limits { fuel: 2_000_000, ..Limits::default() });
        let src = format!("big = string.rep('x', 1000000) n = 0 while true do n = n + 1 local {body} end");
        let e = vm.exec(src.as_bytes(), Some("t")).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Fuel, "{body}: {e}");
        let n = vm.get_global("n");
        let n = vm.to_int(n).unwrap();
        assert!(n <= 16, "{body} ran {n} times on 2 million fuel");
    }
}

#[test]
fn fuel_is_deterministic() {
    let src = b"local s = 0 for i = 1, 1000 do s = s + i end return s";
    let mut a = vm_with(Limits::default());
    let mut b = vm_with(Limits::default());
    a.exec(src, None).unwrap();
    b.exec(src, None).unwrap();
    assert_eq!(a.fuel_left(), b.fuel_left());
    assert!(a.fuel_left().unwrap() < 10_000_000 - 1000);
}

#[test]
fn native_work_is_charged() {
    let mut vm = vm_with(Limits { fuel: 50_000, ..Limits::default() });
    let e = vm
        .exec(b"local s = string.rep('a', 40) return s:match(string.rep('a?', 40) .. string.rep('a', 40))", Some("t"))
        .unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Fuel, "{e}");
    let mut vm = vm_with(Limits { fuel: 100_000, ..Limits::default() });
    let e = vm.exec(b"local t = {} for i = 1, 5000 do t[i] = -i end table.sort(t, function(a, b) return a < b end)", None);
    assert_eq!(e.unwrap_err().kind(), ErrorKind::Fuel);
}

#[test]
fn pathological_patterns_are_bounded() {
    let e = err("return string.rep('(', 300):match(string.rep('(', 300))");
    assert!(e.message().contains("too many captures") || e.message().contains("too complex"), "{e}");
}

#[test]
fn call_depth_is_limited() {
    let e = err("local function f(n) return 1 + f(n + 1) end return f(1)");
    assert_eq!(e.kind(), ErrorKind::StackOverflow);
    assert!(e.message().contains("stack overflow"));
    let mut vm = vm_with(Limits::default());
    let r = vm.exec(b"local function f(n) if n == 0 then return 0 end return 1 + f(n - 1) end return f(200)", None).unwrap();
    assert_eq!(vm.to_int(r[0]), Some(200));
    // Metamethod recursion goes through native re-entry and is bounded too.
    let e = err("local t = setmetatable({}, {}) getmetatable(t).__index = function(s, k) return s[k] end return t.x");
    assert_eq!(e.kind(), ErrorKind::StackOverflow);
}

#[test]
fn memory_is_limited() {
    let mut vm = vm_with(Limits { max_memory: 4 << 20, ..Limits::default() });
    let e = vm.exec(b"local t = {} for i = 1, 10000000 do t[i] = {i} end", Some("t")).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Memory, "{e}");
    let mut vm = vm_with(Limits { max_memory: 4 << 20, ..Limits::default() });
    let e = vm.exec(b"local s = 'x' while true do s = s .. s end", Some("t")).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Memory, "{e}");
    // Garbage does not count against the limit once collected.
    let mut vm = vm_with(Limits { max_memory: 4 << 20, ..Limits::default() });
    vm.exec(b"for i = 1, 200000 do local t = {i, i, i} end", None).unwrap();
}

#[test]
fn huge_strings_raise() {
    let e = err("return string.rep('x', 1099511627776)");
    assert!(e.message().contains("resulting string too large"), "{e}");
}

#[test]
fn errors_render_with_position() {
    let e = err("local x = nil\nreturn x.y");
    assert_eq!(e.message(), "t:2: attempt to index a nil value (local 'x')");
    let e = err("error('boom')");
    assert_eq!(e.message(), "t:1: boom");
    let e = err("error({})");
    assert!(e.value().is_table());
    let e = err("return 1 +");
    assert_eq!(e.kind(), ErrorKind::Syntax);
    assert!(e.message().starts_with("t:1:"), "{e}");
}

#[test]
fn removed_syntax_is_rejected() {
    for src in ["return 7 // 2", "return 1 & 2", "goto x", "local x <const> = 1", "return 0x1p4"] {
        let e = err(src);
        assert_eq!(e.kind(), ErrorKind::Syntax, "{src}: {e}");
    }
    assert!(err("break").message().contains("break outside a loop"));
    assert!(err("local function f() return ... end").message().contains("cannot use '...' outside a vararg function"));
}

#[test]
fn vararg_work_is_bounded() {
    let mut vm = vm_with(Limits { fuel: 100_000, ..Limits::default() });
    let e = vm.exec(b"local t = {} for i = 1, 50000 do t[i] = i end local function f(...) return select('#', ...) end return f(table.unpack(t))", None).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Fuel, "{e}");
    let mut vm = vm_with(Limits { max_memory: 4 << 20, ..Limits::default() });
    let e = vm.exec(b"local t = {} for i = 1, 100 do t[i] = string.rep('x', 100000) end return table.concat(t)", None).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Memory, "{e}");
    let mut vm = vm_with(Limits::default());
    let e = vm.exec(b"return table.unpack({}, 1, 2000000)", None).unwrap_err();
    assert!(e.message().contains("too many results to unpack"), "{e}");
}

#[test]
fn failed_runs_unwind_fully() {
    let mut vm = vm_with(Limits { fuel: 5000, ..Limits::default() });
    assert!(vm.exec(b"local function f() while true do end end f()", None).is_err());
    vm.refuel();
    let r = vm.exec(b"return 'fresh'", None).unwrap();
    assert_eq!(vm.str_lossy(r[0]).unwrap(), "fresh");
}

#[test]
fn natives_and_host_state() {
    struct Host {
        calls: u32,
    }
    fn add(vm: &mut Vm<Host>, a: Args) -> Result<(), Error> {
        vm.host_mut().calls += 1;
        let x = vm.check_int(&a, 0)?;
        let y = vm.check_int(&a, 1)?;
        let r = vm.int(x.wrapping_add(y));
        vm.ret1(r)
    }
    let mut vm = Vm::new(Limits::default(), Host { calls: 0 });
    vm.open_stdlib();
    vm.register("add", add);
    let r = vm.exec(b"return add(2, 3) + add(1, 1)", None).unwrap();
    assert_eq!(vm.to_int(r[0]), Some(7));
    assert_eq!(vm.host().calls, 2);
    let e = vm.exec(b"return add('x', 1)", Some("t")).unwrap_err();
    assert_eq!(e.message(), "t:1: bad argument #1 to 'add' (number expected, got string)");
    let f = vm.get_global("add");
    let args = [vm.int(40), vm.int(2)];
    let r = vm.call(f, &args).unwrap();
    assert_eq!(vm.to_int(r[0]), Some(42));
    let args = [vm.int(i64::MAX), vm.int(1)];
    let r = vm.call(f, &args).unwrap();
    assert_eq!(vm.to_int(r[0]), Some(i64::MIN));
}

#[test]
fn host_requested_yield() {
    fn fetch(vm: &mut Vm, a: Args) -> Result<(), Error> {
        let key = vm.arg(&a, 0);
        vm.request_yield(&[key])
    }
    let mut vm = vm_with(Limits::default());
    vm.register("fetch", fetch);
    let f = vm.load(b"local a = fetch('x') local b = fetch('y') return a .. b", None).unwrap();
    let co = vm.new_coroutine(f);
    vm.pin(co);
    let r = vm.resume(co, &[]).unwrap().unwrap();
    assert_eq!(vm.str_lossy(r[0]).unwrap(), "x");
    let v1 = vm.intern(b"1");
    let r = vm.resume(co, &[v1]).unwrap().unwrap();
    assert_eq!(vm.str_lossy(r[0]).unwrap(), "y");
    let v2 = vm.intern(b"2");
    let r = vm.resume(co, &[v2]).unwrap().unwrap();
    assert_eq!(vm.str_lossy(r[0]).unwrap(), "12");
    // On the main thread the request is refused with an error, not a wedge.
    let e = vm.exec(b"return fetch('z')", Some("t")).unwrap_err();
    assert!(e.message().contains("outside a coroutine"), "{e}");
    let r = vm.exec(b"return 5", None).unwrap();
    assert_eq!(vm.to_int(r[0]), Some(5));
}

#[test]
fn yield_across_native_boundary_is_an_error() {
    let r = run(
        "local co = coroutine.create(function() table.sort({3, 2, 1}, function(a, b) coroutine.yield() return a < b end) end)
         local ok, e = coroutine.resume(co) return ok, e",
    )
    .unwrap();
    assert_eq!(r[0], Value::FALSE);
}

#[test]
fn gc_reclaims_and_keeps_live_objects() {
    let mut vm = vm_with(Limits::unlimited());
    vm.exec(b"keep = {} for i = 1, 100 do keep[i] = {i} end for i = 1, 100000 do local g = {i} end", None).unwrap();
    vm.collect();
    let c = vm.gc_counts();
    assert!(c.tables < 1000, "{c:?}");
    let r = vm.exec(b"local s = 0 for i = 1, 100 do s = s + keep[i][1] end return s", None).unwrap();
    assert_eq!(vm.to_int(r[0]), Some(5050));
    // Closures over dead coroutines keep their upvalues.
    let r = vm
        .exec(
            b"local get
              local co = coroutine.create(function() local x = 41 get = function() x = x + 1 return x end coroutine.yield() end)
              coroutine.resume(co) co = nil
              for i = 1, 50000 do local g = {} end
              return get()",
            None,
        )
        .unwrap();
    vm.collect();
    assert_eq!(vm.to_int(r[0]), Some(42));
    // Pinned values survive with no script reference.
    let t = vm.new_table();
    vm.pin(t);
    vm.collect();
    vm.raw_set_str(t, "ok", Value::TRUE).unwrap();
    assert_eq!(vm.raw_get_str(t, "ok"), Value::TRUE);
}

#[test]
fn runs_are_deterministic() {
    let src = br#"
        local t = {}
        for i = 1, 200 do t["k" .. (i * 37 % 101)] = math.random(1000) end
        local s = ""
        for k, v in pairs(t) do s = s .. k .. "=" .. v .. ";" end
        print(s, tostring({}), tostring(print))
    "#;
    let out = |_: ()| {
        let mut vm = vm_with(Limits::default());
        vm.exec(src, None).unwrap();
        vm.take_output()
    };
    assert_eq!(out(()), out(()));
}

#[test]
fn many_vms_coexist() {
    let mut a = vm_with(Limits::default());
    let mut b = vm_with(Limits::default());
    a.exec(b"x = 1", None).unwrap();
    b.exec(b"x = 2", None).unwrap();
    let (ra, rb) = (a.exec(b"return x", None).unwrap(), b.exec(b"return x", None).unwrap());
    assert_eq!((a.to_int(ra[0]), b.to_int(rb[0])), (Some(1), Some(2)));
}

#[test]
fn big_integers_cross_the_host_boundary() {
    let mut vm = vm_with(Limits::default());
    let id = vm.int(1_234_567_890_123_456_789);
    vm.set_global("id", id);
    let r = vm.exec(b"return id + 1, tostring(id), id == 1234567890123456789, math.maxinteger + 1 == math.mininteger", None).unwrap();
    assert_eq!(vm.to_int(r[0]), Some(1_234_567_890_123_456_790));
    assert_eq!(vm.str_lossy(r[1]).unwrap(), "1234567890123456789");
    assert_eq!((r[2], r[3]), (Value::TRUE, Value::TRUE));
    assert_eq!(vm.to_number(r[0]), Some(1_234_567_890_123_456_790i64 as f64));
}

#[test]
fn big_integer_table_counts_against_memory() {
    let mut vm = vm_with(Limits { max_memory: 1 << 20, ..Limits::default() });
    let e = vm.exec(b"local x = math.maxinteger for i = 1, 1000000 do x = x - 1 end", None).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Memory, "{e}");
    let mut vm = vm_with(Limits { max_memory: 1 << 20, ..Limits::default() });
    let e = vm.exec(b"local t = {} for i = 1, 1000000 do t[i] = tonumber('9' .. i .. '000000000000') end", None).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Memory, "{e}");
}

#[test]
fn fuel_counts_are_exact() {
    // Every control-flow shape the loop has: if either side, and/or, loops of
    // each kind, break, calls and tail returns, varargs, constructors,
    // generic for, pcall, errors, coroutines, metamethods and natives.
    let scripts: [(&str, u64); 12] = [
        ("local s = 0 for i = 1, 1000 do if i % 3 == 0 then s = s + i elseif i % 5 == 0 then s = s - 1 else s = s + 1 end end", 5807),
        ("local i, s = 0, 0 while i < 500 do i = i + 1 if i > 400 then break end s = s + (i > 7 and 1 or 2) end", 5609),
        ("local n = 0 repeat n = n + 1 local b = n < 50 until not b", 202),
        ("local function f(n) if n < 2 then return n end return f(n - 1) + f(n - 2) end local x = f(15)", 10854),
        ("local function g(...) local a, b = ... return select('#', ...) + (a or 0) end local t = {} for i = 1, 100 do t[i] = g(i, 2, 3) end", 1807),
        ("local t = {1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,33,34,35,36,37,38,39,40,41,42,43,44,45,46,47,48,49,50,51,52,53,54,55,56,57,58,59,60} local s = 0 for k, v in pairs(t) do s = s + v end for i, v in ipairs(t) do s = s - v end", 437),
        ("local ok, e = pcall(function() local x = nil return x.y end) for i = 1, 10 do pcall(error, i) end", 60),
        ("local co = coroutine.wrap(function(a) for i = 1, 20 do a = coroutine.yield(a + i) end end) local s = 0 for i = 1, 20 do s = s + co(i) end", 232),
        ("local mt = { __index = function(t, k) return k * 2 end, __add = function(a, b) return 1 end } local t = setmetatable({}, mt) local s = 0 for i = 1, 50 do s = s + t[i] + (t + t) end", 465),
        ("local s = string.rep('ab', 1000) local n = 0 for w in s:gmatch('ab') do n = n + 1 end local t = {} for i = 1, 200 do t[i] = (i * 37) % 101 end table.sort(t)", 7504),
        ("local function t(n) if n == 0 then return 0 end return t(n - 1) end t(100) local x = 2.5 for i = 1, 10, 0.5 do x = x + i end", 552),
        ("local x = math.maxinteger - 5 for i = 1, 10 do x = x + 1 end for i = math.maxinteger - 3, math.maxinteger do x = i end", 43),
    ];
    for (src, want) in scripts {
        let mut vm = vm_with(Limits { fuel: 10_000_000, ..Limits::default() });
        vm.exec(src.as_bytes(), None).unwrap();
        assert_eq!(10_000_000 - vm.fuel_left().unwrap(), want, "{src}");
    }
    // Running out stops at the same instruction.
    let mut vm = vm_with(Limits { fuel: 777, ..Limits::default() });
    let r = vm.exec(b"local n = 0 local ok = pcall(function() while true do n = n + 1 end end) return n, ok", None).unwrap();
    assert_eq!((vm.to_int(r[0]), r[1]), (Some(194), Value::FALSE));
    assert_eq!(vm.fuel_left(), Some(0));
    // An unlimited budget sits at the top of the i64 range.
    let mut vm = vm_with(Limits { fuel: 0, ..Limits::default() });
    let r = vm.exec(b"local s = 0 for i = 1, 100000 do if i % 2 == 0 then s = s + 1 end end return s", None).unwrap();
    assert_eq!((vm.to_int(r[0]), vm.fuel_left()), (Some(50000), None));
}

struct Watch {
    checks: u32,
    stop_after: u32,
}

fn watched(fuel: u64, stop_after: u32) -> Vm<Watch> {
    let mut vm = Vm::new(Limits { fuel, slice: 1000, ..Limits::default() }, Watch { checks: 0, stop_after });
    vm.open_stdlib();
    vm.set_check(|w| {
        w.checks += 1;
        w.checks < w.stop_after
    });
    vm
}

#[test]
fn slice_check_interrupts_and_pcall_cannot_escape() {
    let loops = [
        "while true do end",
        "local big = string.rep('x', 1000000) local n = 0 while true do n = n + 1 local s = big .. (n % 2) end",
        "while true do pcall(function() while true do end end) end",
        "local co = coroutine.wrap(function() while true do end end) co()",
    ];
    for src in loops {
        let mut vm = watched(0, 5);
        let e = vm.exec(src.as_bytes(), Some("t")).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Interrupted, "{src}: {e}");
        assert_eq!(vm.host().checks, 5, "{src}");
        // An interrupted VM stays interrupted until the host refuels it.
        assert_eq!(vm.exec(b"local x = 0 for i = 1, 10 do x = x + i end", None).unwrap_err().kind(), ErrorKind::Interrupted);
        vm.host_mut().stop_after = u32::MAX;
        vm.refuel();
        let r = vm.exec(b"return 6 * 7", None).unwrap();
        assert_eq!(vm.to_int(r[0]), Some(42));
    }
}

#[test]
fn slices_do_not_change_fuel() {
    let src = b"local t = {} for i = 1, 5000 do t[i] = tostring(i) .. 'x' end table.sort(t) local s = ('ab'):rep(3000) return #s:gsub('a', 'cc')";
    let mut plain = vm_with(Limits { fuel: 10_000_000, ..Limits::default() });
    let mut sliced = watched(10_000_000, u32::MAX);
    let (ra, rb) = (plain.exec(src, None).unwrap(), sliced.exec(src, None).unwrap());
    let (a, b) = (plain.to_int(ra[0]), sliced.to_int(rb[0]));
    assert_eq!(a, b);
    assert_eq!(plain.fuel_left(), sliced.fuel_left());
    assert!(sliced.host().checks > 10, "{}", sliced.host().checks);
    // The budget still ends the run, as fuel, when the check never objects.
    let mut vm = watched(50_000, u32::MAX);
    assert_eq!(vm.exec(b"while true do end", None).unwrap_err().kind(), ErrorKind::Fuel);
    assert_eq!(vm.fuel_left(), Some(0));
}

fn fetch(vm: &mut Vm, a: Args) -> Result<(), Error> {
    let key = vm.arg(&a, 0);
    vm.request_host_yield(&[key])
}

/// Runs `src` in a coroutine, answering each host yield of `key` with
/// `"<key>?"`; returns what it returned and the keys it asked for.
fn serve(src: &str) -> (Vec<String>, Vec<String>) {
    let mut vm = vm_with(Limits::default());
    vm.register("fetch", fetch);
    let f = vm.load(src.as_bytes(), Some("t")).unwrap();
    let co = vm.new_coroutine(f);
    vm.pin(co);
    let mut asked = Vec::new();
    let mut answer = Vec::new();
    loop {
        let r = vm.resume(co, &answer).unwrap().unwrap_or_else(|e| panic!("{}", vm.display_string(e)));
        if !vm.host_yield_pending() {
            return (r.iter().map(|v| vm.display_string(*v)).collect(), asked);
        }
        let key = vm.display_string(r[0]);
        // The coroutines waiting on this answer are reachable only from the
        // one the host holds.
        vm.collect();
        let reply = vm.new_str(format!("{key}?").as_bytes()).unwrap();
        asked.push(key);
        answer = vec![reply];
    }
}

#[test]
fn host_yields_pass_through_script_coroutines() {
    // A paginator inside a paginator: the requests reach the host, and the
    // scripts' own yields stay with the scripts.
    let (out, asked) = serve(
        "local function pages()
           return coroutine.wrap(function() for i = 1, 3 do coroutine.yield(fetch(i)) end end)
         end
         local function marked()
           return coroutine.wrap(function() for p in pages() do coroutine.yield(p .. '!') end end)
         end
         local s = ''
         for x in marked() do s = s .. x end
         return s",
    );
    assert_eq!(out, ["1?!2?!3?!"]);
    assert_eq!(asked, ["1", "2", "3"]);

    let (out, _) = serve("local co = coroutine.create(function(a) return a .. fetch('k') end) return coroutine.resume(co, 'x')");
    assert_eq!(out, ["true", "xk?"]);

    let (out, _) = serve("return coroutine.resume(coroutine.create(function() local t = {} return fetch('q') .. #t end))");
    assert_eq!(out, ["true", "q?0"]);

    let (out, _) = serve("local ok, v = pcall(function() return fetch('p') end) return ok, v");
    assert_eq!(out, ["true", "p?"]);
}

#[test]
fn a_wrap_that_fails_after_a_host_yield_raises_at_its_call() {
    let (out, _) = serve(
        "local w = coroutine.wrap(function() local v = fetch('x') error('bad ' .. v, 0) end)
         local ok, e = pcall(function() return w() end)
         return ok, e",
    );
    assert_eq!(out[0], "false");
    assert!(out[1].ends_with("bad x?"), "{out:?}");
    let (out, _) = serve(
        "local co = coroutine.create(function() local v = fetch('y') error('no ' .. v, 0) end)
         return coroutine.resume(co)",
    );
    assert_eq!(out, ["false", "no y?"]);
}

#[test]
fn only_the_host_resumes_a_coroutine_waiting_on_it() {
    let mut vm = vm_with(Limits::default());
    vm.register("fetch", fetch);
    let a = vm
        .load(b"inner = coroutine.create(function() return fetch('a') end) return coroutine.resume(inner)", None)
        .unwrap();
    let b = vm.load(b"return coroutine.resume(inner)", None).unwrap();
    let (a, b) = (vm.new_coroutine(a), vm.new_coroutine(b));
    vm.pin(a);
    vm.pin(b);
    let r = vm.resume(a, &[]).unwrap().unwrap();
    assert!(vm.host_yield_pending());
    assert_eq!(vm.display_string(r[0]), "a");
    let r = vm.resume(b, &[]).unwrap().unwrap();
    assert!(!vm.host_yield_pending());
    assert_eq!(vm.display_string(r[1]), "cannot resume a coroutine waiting on the host");
    let reply = vm.intern(b"done");
    let r = vm.resume(a, &[reply]).unwrap().unwrap();
    assert_eq!((vm.display_string(r[0]), vm.display_string(r[1])), ("true".into(), "done".into()));
    // A script's own yield is not a host yield.
    let c = vm.load(b"coroutine.yield(5)", None).unwrap();
    let c = vm.new_coroutine(c);
    vm.pin(c);
    vm.resume(c, &[]).unwrap().unwrap();
    assert!(!vm.host_yield_pending());
    // Where a host yield can't pass, the script gets an error, not a wedge.
    let (out, _) = serve("local co = coroutine.create(function() return fetch('z') end) return pcall(coroutine.resume, co)");
    assert_eq!(out[0], "false");
}
