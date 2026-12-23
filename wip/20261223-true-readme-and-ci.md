# A README that matches the code, and checks that keep it so

## TL;DR

**Goal:** The README alone defines the dialect and the CLI, and formatting, tests and Sassy run on every commit.

**Context:** Lantern is a deterministic Lua interpreter for agent-written adapters. Its dialect rule cites a spec that isn't in the repo, the CLI's flags are undocumented, and no CI runs.

**In:**
- The dialect rule, the CLI and the allowed files in the README.
- One layout for all Rust and Lua, checked.
- CI, and git hooks through Sassy.

**Out:**
- Any change to the language or the VM.
- The performance baseline, and timing in CI.

## Decisions

- The dialect is Lua 5.4 plus the differences the README lists. The outside spec and its tags go, and the random-number formulas it held are written out.
- The CLI stays unlimited by default: the person running it can stop it. The README says so, because hosts get 10 million.
- `rustfmt.toml` uses the settings closest to the code as written, 130 columns with `Max` heuristics, to keep the reformat small.
- A test, not a script, checks the Lua layout, so `cargo test` covers it and no new language enters the tree.
- CI doesn't run the performance check: shared runners are too noisy for a 15% limit.
- CI installs `lua5.4`, so the comparison with real Lua can't be skipped there.

## Done when

- No [K], [D] or [C] tags are left, and every CLI flag is in the README.
- `cargo fmt --all --check`, `cargo clippy` and `cargo test` pass, and the Lua layout test fails on an unformatted file.
- CI passes on the pull request.

## Plan

1. README.
2. Formatting, its test and the lint error.
3. CI and hooks.
4. Close.
