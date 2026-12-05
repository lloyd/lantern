# Varargs and table.concat

## TL;DR

**Goal:** Add Lua 5.4 varargs (`...`, `select`, `table.pack`, `table.unpack`) and `table.concat` to the dialect.

**Context:** Adapters forward arguments and build strings from parts. Without varargs every wrapper hard-codes arity; without `table.concat` string building is quadratic `..` chains. The spec marked both [K] absent; this amends that.

**In:**
- `...` in parameter lists, expressions and the main chunk, with Lua 5.4 semantics.
- `select`, `table.pack`, `table.unpack`, `table.concat`.
- Rule 8 and Dialect updated; tests and one benchmark workload.

**Out:**
- `next` as a global, `xpcall`, `load`.
- Other removed syntax.

## Decisions

- Amend Rule 8: the Dialect section lists the spec's [K] items Lantern deliberately reverses. Varargs and `table.concat` are the first two.
- Layout follows Lua 5.4: a vararg call moves its fixed parameters above the arguments, so the extra arguments sit just below the frame base and `VarArg` copies them without allocating.
- The main chunk is a vararg function; `lantern file.lua a b` passes `a b` as `...`.
- Error messages match lua5.4: `cannot use '...' outside a vararg function`, `bad argument #1 to 'select' (index out of range)`, `invalid value (at index 1) in table for 'concat'`, `too many results to unpack`.
- Bounded work: copying varargs and unpacking charge one fuel per value; `table.unpack` refuses more than 1 000 000 results; `table.concat` charges per byte built and respects the string size limit.

## Done when

- `cargo test` passes; a new shared script `tests/lua/varargs.lua` passes under Lantern and `lua5.4`.
- Calls to non-vararg functions run no slower: `bench --check` passes against the current baseline before the new workload is added.
- The new `concat` workload prints the same as `lua5.4` and is added to the baseline in the same commit.

## Plan

1. Open: this SOW.
2. Syntax and compiler: `...`, `VarArg` opcode, verifier rule.
3. VM frames and the library functions, with tests.
4. Workload, README, baseline.
5. Close.
