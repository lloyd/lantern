use std::rc::Rc;

/// A constant pool entry. Integers are stored at full width here; the VM
/// narrows them to 48 bits when it loads the chunk.
#[derive(Clone, Debug)]
pub enum Const {
    Int(i64),
    Float(f64),
    Str(Rc<[u8]>),
}

#[derive(Clone, Debug)]
pub struct UpvalDesc {
    /// True: a register of the enclosing function. False: one of its upvalues.
    pub in_stack: bool,
    pub index: u8,
    pub name: Vec<u8>,
}

/// A local variable's register and the instructions `start..end` where it is live.
#[derive(Clone, Debug)]
pub struct LocalInfo {
    pub name: Vec<u8>,
    pub reg: u8,
    pub start: u32,
    pub end: u32,
}

/// One compiled function. The VM's input format; nothing in it refers to a VM.
#[derive(Debug)]
pub struct Proto {
    pub code: Vec<u32>,
    /// Source line of each instruction.
    pub lines: Vec<u32>,
    pub consts: Vec<Const>,
    pub protos: Vec<Rc<Proto>>,
    pub upvals: Vec<UpvalDesc>,
    /// Debug info: names for registers in error messages.
    pub locals: Vec<LocalInfo>,
    pub nparams: u8,
    /// Whether `...` holds the arguments beyond `nparams`.
    pub is_vararg: bool,
    /// Registers the function needs.
    pub max_stack: u8,
    /// The chunk name used in error positions.
    pub chunk: Rc<str>,
    /// The name the function was declared with, if any.
    pub name: Option<String>,
    pub line_defined: u32,
}
