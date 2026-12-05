//! Single-pass compiler from Lantern's syntax tree to register bytecode.
//! Depends on the parser's tree only; never on the VM.

pub mod compiler;
pub mod disasm;
pub mod opcode;
pub mod proto;

pub use compiler::{compile, default_chunk_name, CompileError};
pub use proto::{Const, LocalInfo, Proto, UpvalDesc};
