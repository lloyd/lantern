//! The Lantern virtual machine: values, tables, closures, coroutines, the
//! garbage collector, fuel and limits, the standard library, and the host API.

pub mod error;
mod exec;
pub mod fmt;
pub mod gc;
pub mod heap;
pub mod ints;
pub mod stdlib;
pub mod strings;
pub mod table;
pub mod value;
pub mod vm;

pub use error::{Error, ErrorKind};
pub use heap::CoStatus;
pub use ints::Num;
pub use value::{Kind, Value};
pub use vm::{Args, Arith, Limits, NativeFn, Vm};
