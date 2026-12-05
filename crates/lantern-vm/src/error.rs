use crate::value::Value;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// `error()`, type errors, failed calls: anything a script can raise.
    Runtime,
    /// Source failed to parse or compile.
    Syntax,
    /// The instruction budget ran out.
    Fuel,
    /// The host's check (`Vm::set_check`) asked the run to stop.
    Interrupted,
    /// Call depth exceeded `Limits::max_call_depth`, or native re-entrancy too deep.
    StackOverflow,
    /// Memory use exceeded `Limits::max_memory`.
    Memory,
    /// Internal signal: a native asked the running coroutine to yield.
    Yield,
}

impl ErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorKind::Runtime => "runtime error",
            ErrorKind::Syntax => "syntax error",
            ErrorKind::Fuel => "fuel exhausted",
            ErrorKind::Interrupted => "interrupted",
            ErrorKind::StackOverflow => "stack overflow",
            ErrorKind::Memory => "memory limit exceeded",
            ErrorKind::Yield => "yield",
        }
    }
}

pub struct ErrorData {
    pub kind: ErrorKind,
    /// The script-visible error value: usually a message string, but `error()`
    /// accepts any value.
    pub value: Value,
    /// Rendered text, filled in when the error leaves the VM.
    pub message: String,
    /// Innermost-first (chunk, line) of the script frames active when raised.
    pub traceback: Vec<(String, u32)>,
}

/// An error raised in or returned by the VM. Boxed so `Result`s stay small.
pub struct Error(pub Box<ErrorData>);

impl Error {
    pub fn new(kind: ErrorKind, value: Value) -> Error {
        Error(Box::new(ErrorData { kind, value, message: String::new(), traceback: Vec::new() }))
    }
    pub fn kind(&self) -> ErrorKind {
        self.0.kind
    }
    pub fn value(&self) -> Value {
        self.0.value
    }
    /// The rendered message, e.g. `main.lua:3: attempt to call a nil value (global 'f')`.
    pub fn message(&self) -> &str {
        &self.0.message
    }
    pub fn traceback(&self) -> &[(String, u32)] {
        &self.0.traceback
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Error({:?}: {})", self.0.kind, self.0.message)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.message)
    }
}

impl std::error::Error for Error {}
