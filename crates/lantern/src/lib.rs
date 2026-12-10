//! Lantern: an embeddable interpreter for a deterministic, sandboxed dialect of
//! Lua 5.4, with fuel and memory limits. This crate is the facade hosts use.
//!
//! ```
//! let mut vm = lantern::Vm::new_default();
//! vm.open_stdlib();
//! let r = vm.exec(b"return 6 * 7", None).unwrap();
//! assert_eq!(vm.to_int(r[0]), Some(42));
//! ```

pub use lantern_compiler::{compile, disasm::disassemble, CompileError, Proto};
pub use lantern_fmt::{format, Style};
pub use lantern_syntax::{parse, SyntaxError};
pub use lantern_vm::*;

/// Parses and compiles `src` to a prototype, for inspection or reuse across VMs.
pub fn compile_source(src: &[u8], chunk: &str) -> Result<std::rc::Rc<Proto>, String> {
    let tree = parse(src).map_err(|e| format!("{chunk}:{}: {}", e.span.line, e.message))?;
    compile(&tree, chunk).map_err(|e| format!("{chunk}:{}: {}", e.line, e.message))
}
