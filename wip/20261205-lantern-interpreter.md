# Lantern: a complete, governable Lua interpreter

## TL;DR

**Goal:** A small, fast Rust interpreter for a deterministic Lua 5.4 dialect, with fuel and memory limits, tests and a locked benchmark baseline.

**Context:** Lantern is the scripting language AI agents write reliable, deterministic adapters in. Nothing exists yet; every later change builds on this core and its baseline.

**In:**
- Lexer, parser, register bytecode compiler, VM, GC, coroutines, standard library, CLI.
- Fuel, call depth, native stack and memory limits; deterministic output.
- Lua conformance tests, host API tests, benchmark harness with a baseline.

**Out:**
- Modules, `require`, snapshots and the frame-driven host profile.
- JIT, incremental GC, string-to-number coercion.
- Publishing crates.

## Decisions

- Follow the scripting-runtime spec: keep its [K] dialect, fix every [D] defect, take Lua 5.4 behaviour for [C] quirks.
- Kept exceptions: any primary takes suffixes, LF-only line counting, `coroutine.running()` returns `nil, true` on the main thread.
- Values are NaN-boxed 8-byte words; integers are 48-bit and wrap.
- Strings are interned for the VM's lifetime; tables iterate in a canonical order independent of hashing.
- `pcall` runs in a protected frame of the same dispatch loop; yielding across natives raises an error.
- Natives charge fuel for their work: pattern steps, sort comparisons, bytes built.
- Re-entry is bounded by depth (200) and by bytes of host stack, so no script can crash the host.
- Only Lua and Rust in the tree; the benchmark baseline is a Lua table.

## Done when

- `cargo test` passes, including every `tests/lua` script, and the shared ones also pass under `lua5.4`.
- All 14 workloads print the same output as `lua5.4`.
- `cargo run --release -p lantern-bench -- --check` passes against `bench/baseline.lua`.
- The geometric mean run time across workloads is no worse than `lua5.4` on the same machine.

## Plan

1. Open: README, rules, workspace, this SOW.
2. Lexer, parser and syntax tree.
3. Bytecode compiler and disassembler.
4. VM, GC, coroutines, limits, standard library, CLI.
5. Conformance and host API tests.
6. Benchmark harness, performance work, locked baseline.
7. Close: criteria met, SOW deleted.
