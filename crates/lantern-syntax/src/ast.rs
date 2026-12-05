use crate::Span;
use std::rc::Rc;

pub type Name = Vec<u8>;

#[derive(Debug, Clone)]
pub struct Block {
    pub stats: Vec<Stat>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Stat {
    pub kind: StatKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum StatKind {
    Local { names: Vec<Name>, values: Vec<Expr> },
    LocalFunction { name: Name, func: Rc<FuncBody> },
    Assign { targets: Vec<Expr>, values: Vec<Expr> },
    Function { path: Vec<Name>, method: Option<Name>, func: Rc<FuncBody> },
    Call(Expr),
    Do(Block),
    While { cond: Expr, body: Block },
    Repeat { body: Block, cond: Expr },
    If { arms: Vec<(Expr, Block)>, orelse: Option<Block> },
    NumFor { var: Name, start: Expr, limit: Expr, step: Option<Expr>, body: Block },
    GenFor { names: Vec<Name>, exprs: Vec<Expr>, body: Block },
    Return(Vec<Expr>),
    Break,
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Concat,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
    Len,
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    Nil,
    True,
    False,
    Int(i64),
    Float(f64),
    Str(Vec<u8>),
    Name(Name),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Unary(UnOp, Box<Expr>),
    Field(Box<Expr>, Name),
    Index(Box<Expr>, Box<Expr>),
    Call(Box<Expr>, Vec<Expr>),
    Method(Box<Expr>, Name, Vec<Expr>),
    Table(Vec<TableField>),
    Function(Rc<FuncBody>),
    /// A parenthesised expression: truncates multiple results to one.
    Paren(Box<Expr>),
    /// `...`: the extra arguments of the enclosing vararg function.
    VarArg,
}

#[derive(Debug, Clone)]
pub enum TableField {
    Keyed(Expr, Expr),
    Named(Name, Expr),
    Positional(Expr),
}

#[derive(Debug)]
pub struct FuncBody {
    pub params: Vec<Name>,
    /// Whether the parameter list ends in `...`.
    pub vararg: bool,
    pub body: Block,
    pub span: Span,
    /// The name the function was declared with, for diagnostics.
    pub name: Option<Name>,
}

impl Expr {
    pub fn is_multi(&self) -> bool {
        matches!(self.kind, ExprKind::Call(..) | ExprKind::Method(..) | ExprKind::VarArg)
    }
}
