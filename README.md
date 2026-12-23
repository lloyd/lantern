# Lantern

A small, fast, governable interpreter for a deterministic dialect of Lua, written in Rust.

## Purpose

Lantern is the scripting language AI agents use to write adapters: short programs that translate between systems and must behave the same way every time they run. It runs untrusted code inside hard limits on instructions, memory and stack, gives the same output for the same input on every machine, and is fast and small enough to embed anywhere.

## Sassy core 0.3: don't edit in place, override below

*[Sassy](https://github.com/lloyd/sassy) 0.3, by Lloyd Hilaiel: a minimal spec system of one README plus one statement of work (SOW) per change in flight. To override a rule, delete it here and write your own under Local rules.*

- **This README is the source of truth** for what this project is and why. *Why:* one source can't drift from itself.
- **One SOW per piece of work in `wip/`, opening with a TL;DR (Goal, Context, In, Out); when it's done or abandoned, fold what matters into this README and delete it.** *Why:* truth lives here, history in git.
- **A SOW's TL;DR runs 100 words at most, and the whole SOW 600 words at most.** *Why:* the approver can read what they approve.
- **If the code and this README disagree, that's a bug.** Fix one of them. *Why:* drift is what Sassy exists to stop.
- **The owner named under Local rules accepts every SOW, and every change to Purpose or the rules, before its work lands.** *Why:* humans decide, agents execute.
- **No documentation.** The only hand-maintained prose is this README and `wip/`; `CLAUDE.md` and `AGENTS.md` say only "read the README". Generated files are fine if one command rebuilds them. *Why:* every extra prose file is a place for drift to hide.
- **Comments say why, never what.** Required on every `unsafe` block and any non-obvious constant, workaround or math. Banned: commented-out code, TODOs, changelogs and SOW refs. *Why:* the code says what.
- **Commits for a SOW start their title with `[SOW <id>]`,** the id being the SOW's file name, `YYYYMMDD-slug`. *Why:* `git log --grep` is the archive.

## Local rules

1. **Only Lua and Rust in the tree,** plus Cargo manifests, `rustfmt.toml`, the CI workflow, `LICENSE`, `.gitignore` and these markdown files. Test expectations and the benchmark baseline are Lua. *Why:* one toolchain to trust, and the language checks its own data.
2. **Determinism is a contract.** Nothing a script can observe may depend on addresses, hashing, time, the OS or the environment. *Why:* adapters must replay exactly.
3. **No script can hurt the host.** Every loop, recursion, native helper and allocation a script can drive is bounded by fuel, depth, stack bytes or memory, and reports an error instead of aborting. *Why:* the code is written by machines and not reviewed line by line.
4. **The dialect is fixed by this README.** It is Lua 5.4 except where Dialect and Standard library below say otherwise, and a difference they don't list is a bug. *Why:* agents learn one language and it must not move under them.
5. **Performance is locked.** `cargo run --release -p lantern-bench -- --check` must pass before a change lands; the baseline moves only in a commit that says why. *Why:* speed lost silently is never found again.
6. **Owner:** Lloyd Hilaiel accepts SOWs and amendments to Purpose and the rules.
7. **Every change lands through a pull request, and the agent that opens it sees it through.** GitHub refuses direct pushes to `main`. The agent fixes failing checks, answers each review finding with a fix or a reason, then merges with a merge commit, never bypassing a check. It needs Lloyd's yes first for a new SOW or a change to Purpose or the rules, given in its session or by Lloyd on the pull request, and says there where it got it. Anything else merges once checks pass. *Why:* people decide what changes, and agents do the rest.

## How it works

```
crates/lantern-syntax     lexer, parser, syntax tree (src/lexer.rs, parser.rs, ast.rs)
crates/lantern-fmt        the canonical source layout (src/lib.rs)
crates/lantern-compiler   single-pass register bytecode compiler and disassembler
crates/lantern-vm         values, tables, strings, VM, GC, coroutines, limits, stdlib
crates/lantern            the public facade (src/lib.rs) and the `lantern` CLI (src/main.rs)
tests/lua                 self-checking Lua conformance scripts
bench                     benchmark harness (src/main.rs), workloads/, baseline.lua
wip/                      SOWs in flight (empty = nothing in flight)
```

**Pipeline.** Source is parsed into a tree (`parser.rs`, precedence climbing, nesting capped at 200), compiled in one pass to 32-bit register instructions (`compiler.rs`, `opcode.rs`), linked into a VM (constants resolved, every operand checked by `verify` in `vm.rs`), and run by one dispatch loop (`exec.rs`). `lantern --dis file.lua` prints the bytecode.

**Formatting.** `lantern::format(src, &Style::default())` returns source in the one canonical layout: 2-space indents, 120 columns, calls always parenthesised, semicolons dropped, at most one blank line between statements. A table or argument list stays on one line if it fits; otherwise one item per line, and a call's last table or function argument hugs the call. Literals keep their source text and every comment stays, before the statement or field it preceded or at the end of its line. The formatter parses its own output and errors rather than return text whose tree or comments differ, so a host can format anything it is given. `lantern --fmt file.lua` prints the result; `--fmt --check` fails if the file would change.

**Values** (`value.rs`) are NaN-boxed 8-byte words: floats are raw bits; nil, booleans, integers, strings, tables, closures, natives and coroutines are tagged. Integers are 64-bit and wrap as in Lua 5.4. Those within ±2^47 live in the word; larger ones are "big": an index into a per-VM table (`ints.rs`) that holds each distinct value once, so equality stays a bit compare. An integer that fits in the word is never big. Integer–float comparisons are exact, and an integral float in i64 range is the same table key as its integer. Strings are interned for the life of the VM (`strings.rs`), so equality is an integer compare. Tables (`table.rs`) have an array part for 1..n, whose last element is never nil so `#t` is always a border, and an insertion-ordered hash part. Iteration order is canonical: array part, string keys in insertion order, numbers and booleans sorted, then identity keys in insertion order. Field reads and writes with constant keys, and `pairs` steps, use a per-instruction cache.

**Execution.** Script calls push frames in the same loop; natives are Rust functions `fn(&mut Vm<H>, Args) -> Result<(), Error>`. `pcall` is a protected frame, not a nested loop. Metamethods, sort comparators and host calls re-enter the VM; re-entry is bounded by depth (200) and by 512 KiB of host stack. Coroutines (`vm.rs`) swap the live stack, frames and open upvalues; open upvalues belong to their thread and survive switches. Yielding across a native boundary raises `attempt to yield across a native-call boundary`. A native can suspend the running coroutine with `Vm::request_yield`, as `coroutine.yield` does. For async host calls it uses `Vm::request_host_yield` instead, which suspends every script coroutine out to the one the host resumed: a script's `coroutine.resume` or `wrap` call passes the request on rather than returning, so a paginator written with `coroutine.wrap` can make host calls. After `resume`, `Vm::host_yield_pending` tells a host request from a script's own yield. The host's next resume runs the innermost coroutine first and hands its outcome back out through each waiting call, a failed `wrap` raising at its call site. A coroutine waiting on the host can't be resumed by a script (`cannot resume a coroutine waiting on the host`), and where a request can't pass (a `pcall` of a native, or the main thread) the script gets an error.

**Limits** (`Limits` in `vm.rs`): `fuel` instructions (default 10 000 000, counted per instruction and checked at back-edges and calls; the dispatch loop derives the count from the instruction pointer, so counting costs nothing per instruction), `max_call_depth` frames per thread (default 256), `max_memory` bytes (default 0, unlimited), and `slice` (default 0, off). Natives charge fuel for their own work: pattern-matcher steps, sort comparisons, bytes scanned, values copied by varargs and `table.unpack`. Every string made or sliced, by `..` or any native, costs one fuel per 8 bytes (`BYTES_PER_FUEL`, measured so byte work runs near the instruction rate), so no string loop outlasts its fuel. Fuel exhaustion can be caught by `pcall` but the budget stays spent, so a script can never escape it; only `Vm::refuel` restores it. With `slice` set, the loop counts fuel down one slice at a time and, on the cold path where it would report exhaustion, calls the host's `Vm::set_check` before starting the next slice. The check sees only host state and can end the run with `Interrupted`, which, like fuel, `pcall` can't escape and only `refuel` clears. Slicing changes no fuel counts and nothing a script can observe; it lets a host enforce wall time or cancel a run every few thousand instructions. Every failed top-level run unwinds completely.

**Garbage collection** (`gc.rs`, `heap.rs`) is stop-the-world mark and sweep over per-kind arenas with alive and mark bitmaps and LIFO free lists, so slot reuse is deterministic. It runs only at safe points (table and closure creation, concatenation, after native calls) when live objects pass twice the count after the last collection. Natives may hold values in Rust locals until they return; hosts keep values across calls with `Vm::pin`. Strings and big integers are never collected; both count against `max_memory`.

**Standard library** (`stdlib/`), installed by `Vm::open_stdlib`:

| Namespace | Members |
|---|---|
| globals | `print ipairs pairs select type tostring tonumber pcall error assert setmetatable getmetatable rawget rawset rawequal` |
| `math` | `random randomseed sin cos atan atan2 abs sqrt floor ceil min max log deg rad pi huge maxinteger mininteger` |
| `string` | `format sub len rep byte char upper lower find match gsub gmatch reverse` |
| `table` | `insert remove sort concat pack unpack` |
| `coroutine` | `create resume yield status wrap isyieldable running` |

Everything else is absent on purpose: no `io`, `os`, `debug`, `load`, `require`, `next`, `xpcall`, `collectgarbage`. `print` appends lines to a buffer the host drains with `Vm::take_output`. Patterns are full Lua 5.4 patterns, including `%b`, `%f` and back-references, with a recursion limit and fuel charging. `string.format` is rendered in Rust, independent of libc. `table.sort` is a stable merge sort that never panics on an inconsistent comparator.

**Dialect.** Lua 5.4 syntax and semantics, except:
- Removed: `//`, bitwise operators, `goto`, local attributes, hex floats, `\u{}` escapes, string-number coercion.
- Floats print every digit and never an exponent: `1e20` prints `100000000000000000000.0`, `0/0` prints `NaN`.
- `math.random` is xorshift64 (13, 7, 17), seeded 12345, so streams reproduce. Each call takes the next state `r`: `random()` is `r / (2^64 - 1)`, and `random(m, n)` is `m + r % (n - m + 1)`. `randomseed(n)` sets the state to `n`, or to 1 for 0 or no argument.
- Tables, functions and threads print as `table: 0x<slot>`; natives as `function: native#<n>`.
- Any primary expression may take suffixes (`"x":upper()`), only LF counts as a line break, and `coroutine.running()` returns `nil, true` on the main thread.

**CLI.** `lantern script.lua a b` runs a script with the standard library and passes `a`, `b` as `...`; `-e CODE` runs `CODE` instead of a file. Unlike a host's `Limits::default()`, it sets no limits on fuel or memory: `--fuel N`, `--memory BYTES` and `--depth N` set them. `--dis` and `--fmt [--check]` print the bytecode or the canonical layout and run nothing. Errors go to stderr with exit status 1, or 2 for bad arguments.

**Host API** (`crates/lantern/src/lib.rs` re-exports `lantern-vm`): `Vm::new(limits, host_state)`, `open_stdlib`, `exec`, `load`, `call`, `resume`, `register` and `native_closure` for natives, `get_global`/`set_global`, table and string helpers, `int`, `to_int`, `to_number`, `number` and `raw_equal` for numbers (integers are made through the VM, which holds the big ones), `pin`, `collect`, `gc_counts`, `memory_used`, `memory_peak`, `refuel`, `fuel_left`, `set_check`, `request_host_yield`, `host_yield_pending`, `waiting_on_host`, RNG state get/set. Errors carry a kind (`Runtime`, `Syntax`, `Fuel`, `Interrupted`, `StackOverflow`, `Memory`), the script's error value and a rendered `chunk:line: message`.

**Tests.** `cargo test` runs unit tests in each crate, `crates/lantern/tests/host.rs` (limits, fuel, GC, determinism, natives, host yields) and `crates/lantern/tests/conformance.rs`, which runs every `tests/lua/*.lua` script. Scripts check themselves with `assert` and end by printing `<name> ok`. Scripts not starting with `-- lantern-only` must also pass under the reference `lua5.4` when it is installed.

**Checks.** CI (`.github/workflows/ci.yml`) runs `cargo fmt --all --check`, clippy, `cargo test` with `lua5.4` installed, and the Sassy check. The Sassy job calls [Sassy](https://github.com/lloyd/sassy)'s shared workflow at a pinned tag, which also has Gemini review each pull request and comment; the review blocks nothing. The Lua layout is a test in `crates/lantern-fmt/tests/fmt.rs`: every script in the tree must already be in the canonical layout. CI doesn't run the performance check, because shared runners are too noisy for it. To run the quick checks on every commit, install the hooks once per clone:

```
npx github:lloyd/sassy#v0.3.3 hook --run 'cargo fmt --all --check' --run 'cargo test -q -p lantern-fmt'
```

**Benchmarks.** `cargo run --release -p lantern-bench -- [--lua] [--check] [--save] [names]` runs the 15 workloads in `bench/workloads` in fresh VMs, 7 times each, and prints the fastest run time, compile time and peak VM memory; `--lua` adds `lua5.4` for comparison. `--check` fails if any workload's output changed, its time exceeds the baseline by 15% plus 0.5 ms, or its peak memory by 10%. `--save` rewrites `bench/baseline.lua`; with names, only those entries.
