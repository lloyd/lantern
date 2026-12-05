# Make Lantern bounded and preemptible for async hosts

## TL;DR

**Goal:** A host can stop any script within a bounded time, and a script can wait on host I/O from inside its own coroutines.

**Context:** Embedding Lantern in Opposable Thumbs, an async harness, found three gaps: `..` copies any number of bytes for one fuel, a host can't stop a script between yields, and host yields stop at the nearest script coroutine.

**In:**
- Fuel for byte work.
- Fuel slices with a host check.
- Host yields that pass through script coroutines.

**Out:**
- A `Send` VM, new stdlib, JSON.

## Decisions

- **Byte work costs fuel in proportion to its time.**  `..` charges nothing for its bytes today: `lantern --fuel 200000 -e 'local big = string.rep("x", 1000000) local n = 0 while true do n = n + 1 local s = big .. (n % 2) end'` runs 8.5 s, where 200,000 instructions of arithmetic take under a millisecond.  The byte rate is measured against the instruction loop, and every native that copies, hashes or scans bytes charges at it.  This keeps rule 7 true.
- **Preemption is a cold-path check.**  `Limits::slice` sets how many instructions run between calls to a host check, made only where fuel is already checked.  The check can end the run with `ErrorKind::Interrupted`, which `pcall` can't catch, like fuel.  The hot loop doesn't change, and nothing a script can observe depends on the check (rule 6).
- **A host yield reaches the host.**  `Vm::request_host_yield` suspends every script coroutine between the native and the coroutine the host resumed.  The host's next resume continues the native that asked, with its results.  `coroutine.yield` is unchanged, so a paginator written with `coroutine.wrap` can make a request.
- **`Vm` stays single-threaded.**  Hosts run each VM on one thread.

## Done when

- The concat loop above ends with fuel exhausted, at default limits, within 4 times the wall time of a plain loop that exhausts the same fuel.  `string.rep`, `gsub`, `format`, `upper`, `lower`, `reverse` and `sub` meet the same bound.
- A host test stops `while true do end` and the concat loop through the slice check, and `pcall` doesn't catch it.
- A host test serves a request made inside a `coroutine.wrap` iterator, nested two coroutines deep, and the iterator carries on with the result.
- `cargo run --release -p lantern-bench -- --check` passes, and the README's How it works describes all three.

## Plan

1. Measure the byte rate, charge it in `..` and the string natives, with tests.
2. `Limits::slice` and the host check, with tests.
3. `request_host_yield` through script coroutines, with tests.
