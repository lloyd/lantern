# Lantern

A small, fast, governable interpreter for a deterministic dialect of Lua, written in Rust.

## Purpose

Lantern is the scripting language AI agents use to write adapters: short programs that translate between systems and must behave the same way every time they run. It runs untrusted code inside hard limits on instructions, memory and stack, gives the same output for the same input on every machine, and is fast and small enough to embed anywhere.

## Rules

1. **No documentation.** The only hand-maintained prose in the tree is this README and `wip/`. No design docs, notes, decision records or per-folder READMEs. `CLAUDE.md` and `AGENTS.md` say one thing: read the README. Generated artifacts are allowed if one command regenerates them and nobody edits them by hand. *Why:* every extra prose file is a place for drift to hide.
2. **Comments say why, never what.** Required for the safety argument on every `unsafe` block and the reason behind a non-obvious constant, workaround or piece of math. Banned: commented-out code, TODOs (do it or write a SOW), changelogs, and references to SOWs. *Why:* the code says what.
3. **SOW refs live in commit titles only,** never in code or comments. *Why:* `git log --grep` is the archive.
4. **Every non-trivial change has a SOW** in `wip/`, shaped and sized per Sassy v0.2: a 20-second TL;DR, 600 words at most. *Why:* the approver must be able to read what they approve.
5. **Only Lua and Rust in the tree,** plus Cargo manifests and these markdown files. Test expectations and the benchmark baseline are Lua. *Why:* one toolchain to trust, and the language checks its own data.
6. **Determinism is a contract.** Nothing a script can observe may depend on addresses, hashing, time, the OS or the environment. *Why:* adapters must replay exactly.
7. **No script can hurt the host.** Every loop, recursion, native helper and allocation a script can drive is bounded by fuel, depth, stack bytes or memory, and reports an error instead of aborting. *Why:* the code is written by machines and not reviewed line by line.
8. **The dialect is fixed by the scripting-runtime spec.** Keep its [K] behaviour, never reproduce a [D] defect, and take Lua 5.4 behaviour for [C] quirks, except the three exceptions listed under Dialect. *Why:* agents learn one language and it must not move under them.
9. **Who rules:** Lloyd Hilaiel accepts SOWs and amendments to Purpose and Rules.

## How it works

```
crates/lantern-syntax     lexer, parser, syntax tree (src/lexer.rs, parser.rs, ast.rs)
crates/lantern-compiler   single-pass register bytecode compiler and disassembler
wip/                      SOWs in flight (empty = nothing in flight)
```

**Syntax.** `lantern_syntax::parse` turns source bytes into a tree (`ast.rs`): precedence climbing with Lua 5.4 priorities, nesting capped at 200. The dialect removes varargs, `//`, bitwise operators, `goto`, local attributes, hex floats and `\u{}` escapes. Any primary expression may take suffixes (`"x":upper()`), and only LF counts as a line break.

**Compiler.** `lantern_compiler::compile` walks the tree once and emits 32-bit register instructions (`opcode.rs`: 8-bit opcode, A, B, C, or 16-bit Bx, or a 24-bit jump) into a `Proto` (`proto.rs`) with constants, line numbers, upvalue descriptors and local-variable ranges for error messages. It folds comparisons into conditional jumps, uses constant and small-immediate operand forms, closes captured locals per loop iteration, and enforces 200 locals, 255 upvalues and 250 registers per function. `examples/dis.rs` prints the bytecode. The VM and library are in flight under `wip/`.
