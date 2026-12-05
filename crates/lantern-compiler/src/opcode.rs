//! 32-bit instruction words. Layouts:
//! `ABC`: op(8) A(8) B(8) C(8); `ABx`: op(8) A(8) Bx(16); `sJ`: op(8) sJ(24).
//! Signed fields are stored with a bias so the encoding stays unsigned.

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    /// R[A] := R[B]
    Move,
    /// R[A] := K[Bx]
    LoadK,
    /// R[A] := sBx
    LoadI,
    /// R[A..=A+B] := nil
    LoadNil,
    LoadTrue,
    LoadFalse,
    /// R[A] := false; pc++
    LoadFalseSkip,
    /// R[A] := Up[B]
    GetUpval,
    /// Up[B] := R[A]
    SetUpval,
    /// R[A] := G[K[Bx]] (raw, inline-cached)
    GetGlobal,
    /// G[K[Bx]] := R[A] (raw, inline-cached)
    SetGlobal,
    /// R[A] := R[B][K[C]] (string constant, inline-cached)
    GetField,
    /// R[A] := R[B][R[C]]
    GetTable,
    /// R[A] := R[B][C] (integer key 0..=255)
    GetIndex,
    /// R[A][K[B]] := R[C]
    SetField,
    /// R[A][R[B]] := R[C]
    SetTable,
    /// R[A][B] := R[C]
    SetIndex,
    /// R[A+1] := R[B]; R[A] := R[B][K[C]]
    SelfOp,
    /// R[A] := {} with array hint B and hash hint C
    NewTable,
    /// R[A][n+i] := R[A+i] for 1 <= i <= B (B = 0: up to top); n is the next code word
    SetList,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    /// R[A] := R[B] op K[C] (numeric constant)
    AddK,
    SubK,
    MulK,
    DivK,
    ModK,
    PowK,
    /// R[A] := R[B] + sC
    AddI,
    Unm,
    Not,
    Len,
    /// R[A] := R[A] .. ... .. R[A+B-1]
    Concat,
    /// pc += sJ
    Jmp,
    /// if (R[A] == R[B]) ~= k then pc++ (k is C)
    Eq,
    Lt,
    Le,
    /// if (R[A] == K[B]) ~= k then pc++
    EqK,
    /// if (R[A] op sB) ~= k then pc++
    EqI,
    LtI,
    LeI,
    GtI,
    GeI,
    /// if truthy(R[A]) ~= k then pc++
    Test,
    /// if truthy(R[B]) ~= k then pc++ else R[A] := R[B]
    TestSet,
    /// R[A], ... := R[A](R[A+1], ...); B = args+1 (0: to top); C = results+1 (0: all)
    Call,
    /// return R[A..A+B-2] (B = 0: to top)
    Return,
    Return0,
    Return1,
    /// prepare numeric loop at R[A..A+3]; skip loop: pc += Bx + 1
    ForPrep,
    /// step numeric loop; continue: pc -= Bx
    ForLoop,
    /// R[A+3..A+2+C] := R[A](R[A+1], R[A+2])
    TForCall,
    /// if R[A+3] ~= nil then R[A+2] := R[A+3]; pc -= Bx
    TForLoop,
    /// R[A] := closure(Proto[Bx])
    Closure,
    /// R[A], ..., R[A+C-2] := ... (C = 0: all of them, to top)
    VarArg,
    /// close upvalues >= R[A]
    Close,
}

pub const NUM_OPS: u8 = Op::Close as u8 + 1;

impl Op {
    pub fn from_u8(b: u8) -> Option<Op> {
        if b < NUM_OPS {
            // SAFETY: Op is repr(u8) with dense discriminants 0..NUM_OPS, and b is in range.
            Some(unsafe { std::mem::transmute::<u8, Op>(b) })
        } else {
            None
        }
    }
}

pub const BX_BIAS: i32 = 32767;
pub const SJ_BIAS: i32 = (1 << 23) - 1;
pub const MAX_SJ: i32 = (1 << 23) - 1;

#[inline(always)]
pub fn op(i: u32) -> u8 {
    i as u8
}
#[inline(always)]
pub fn a(i: u32) -> usize {
    ((i >> 8) & 0xff) as usize
}
#[inline(always)]
pub fn b(i: u32) -> usize {
    ((i >> 16) & 0xff) as usize
}
#[inline(always)]
pub fn c(i: u32) -> usize {
    (i >> 24) as usize
}
#[inline(always)]
pub fn sb(i: u32) -> i64 {
    ((i >> 16) & 0xff) as u8 as i8 as i64
}
#[inline(always)]
pub fn sc(i: u32) -> i64 {
    (i >> 24) as u8 as i8 as i64
}
#[inline(always)]
pub fn bx(i: u32) -> usize {
    (i >> 16) as usize
}
#[inline(always)]
pub fn sbx(i: u32) -> i32 {
    (i >> 16) as i32 - BX_BIAS
}
#[inline(always)]
pub fn sj(i: u32) -> i32 {
    (i >> 8) as i32 - SJ_BIAS
}

pub fn abc(o: Op, a: usize, b: usize, c: usize) -> u32 {
    debug_assert!(a < 256 && b < 256 && c < 256);
    o as u32 | (a as u32) << 8 | (b as u32) << 16 | (c as u32) << 24
}
pub fn abx(o: Op, a: usize, bx: usize) -> u32 {
    debug_assert!(a < 256 && bx < 65536);
    o as u32 | (a as u32) << 8 | (bx as u32) << 16
}
pub fn asbx(o: Op, a: usize, sbx: i32) -> u32 {
    abx(o, a, (sbx + BX_BIAS) as usize)
}
pub fn sjump(o: Op, sj: i32) -> u32 {
    o as u32 | (((sj + SJ_BIAS) as u32) << 8)
}
pub fn set_a(i: u32, a: usize) -> u32 {
    (i & !0xff00) | (a as u32) << 8
}
pub fn set_c(i: u32, c: usize) -> u32 {
    (i & 0x00ff_ffff) | (c as u32) << 24
}
