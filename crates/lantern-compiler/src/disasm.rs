use crate::opcode::*;
use crate::proto::{Const, Proto};
use std::fmt::Write;

fn konst(p: &Proto, i: usize) -> String {
    match p.consts.get(i) {
        Some(Const::Int(n)) => n.to_string(),
        Some(Const::Float(f)) => format!("{f:?}"),
        Some(Const::Str(s)) => format!("{:?}", String::from_utf8_lossy(s)),
        None => format!("K{i}?"),
    }
}

/// Human-readable listing of a function and, after it, its children.
pub fn disassemble(p: &Proto) -> String {
    let mut out = String::new();
    write_proto(p, 0, &mut out);
    out
}

fn write_proto(p: &Proto, depth: usize, out: &mut String) {
    let pad = " ".repeat(depth * 2);
    let name = p.name.clone().unwrap_or_else(|| if depth == 0 { "main".into() } else { "(anonymous)".into() });
    let _ = writeln!(
        out,
        "{pad}; function {name} ({}:{}) — {}{} params, {} slots, {} upvalues, {} constants",
        p.chunk,
        p.line_defined,
        p.nparams,
        if p.is_vararg { "+..." } else { "" },
        p.max_stack,
        p.upvals.len(),
        p.consts.len()
    );
    let mut pc = 0;
    while pc < p.code.len() {
        let i = p.code[pc];
        let line = p.lines.get(pc).copied().unwrap_or(0);
        let line = if line == 0 { String::new() } else { line.to_string() };
        let Some(o) = Op::from_u8(op(i)) else {
            let _ = writeln!(out, "{pad}{pc:>4} {line:>3} ???({})", op(i));
            pc += 1;
            continue;
        };
        let (a, b, c) = (a(i), b(i), c(i));
        let ops = match o {
            Op::Move | Op::Unm | Op::Not | Op::Len => format!("R{a} R{b}"),
            Op::LoadK => format!("R{a} {}", konst(p, bx(i))),
            Op::LoadI => format!("R{a} {}", sbx(i)),
            Op::LoadNil => format!("R{a}..R{}", a + b),
            Op::LoadTrue | Op::LoadFalse | Op::LoadFalseSkip | Op::Close => format!("R{a}"),
            Op::GetUpval | Op::SetUpval => format!("R{a} Up[{b}]"),
            Op::GetGlobal | Op::SetGlobal => format!("R{a} {}", konst(p, bx(i))),
            Op::GetField => format!("R{a} R{b}.{}", konst(p, c)),
            Op::SelfOp => format!("R{a} R{b}:{}", konst(p, c)),
            Op::GetTable => format!("R{a} R{b}[R{c}]"),
            Op::GetIndex => format!("R{a} R{b}[{c}]"),
            Op::SetField => format!("R{a}.{} R{c}", konst(p, b)),
            Op::SetTable => format!("R{a}[R{b}] R{c}"),
            Op::SetIndex => format!("R{a}[{b}] R{c}"),
            Op::NewTable => format!("R{a} {b} {c}"),
            Op::SetList => {
                pc += 1;
                format!("R{a} {} from {}", if b == 0 { "top".to_string() } else { b.to_string() }, p.code[pc])
            }
            Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Mod | Op::Pow => format!("R{a} R{b} R{c}"),
            Op::AddK | Op::SubK | Op::MulK | Op::DivK | Op::ModK | Op::PowK => format!("R{a} R{b} {}", konst(p, c)),
            Op::AddI => format!("R{a} R{b} {}", sc(i)),
            Op::Concat => format!("R{a} {b} values"),
            Op::Jmp => format!("-> {}", pc as i64 + 1 + sj(i) as i64),
            Op::Eq | Op::Lt | Op::Le => format!("R{a} R{b} k={c}"),
            Op::EqK => format!("R{a} {} k={c}", konst(p, b)),
            Op::EqI | Op::LtI | Op::LeI | Op::GtI | Op::GeI => format!("R{a} {} k={c}", sb(i)),
            Op::Test => format!("R{a} k={c}"),
            Op::TestSet => format!("R{a} R{b} k={c}"),
            Op::Call => {
                let args = if b == 0 { "var".to_string() } else { (b - 1).to_string() };
                let rets = if c == 0 { "var".to_string() } else { (c - 1).to_string() };
                format!("R{a} [{args} args] [{rets} ret]")
            }
            Op::Return => format!("R{a} [{} ret]", if b == 0 { "var".to_string() } else { (b - 1).to_string() }),
            Op::Return0 => String::new(),
            Op::VarArg => format!("R{a} [{} values]", if c == 0 { "all".to_string() } else { (c - 1).to_string() }),
            Op::Return1 => format!("R{a}"),
            Op::ForPrep => format!("R{a} -> {}", pc + bx(i) + 2),
            Op::ForLoop | Op::TForLoop => format!("R{a} -> {}", pc + 1 - bx(i)),
            Op::TForCall => format!("R{a} [{c} vars]"),
            Op::Closure => {
                let child = p.protos.get(bx(i)).and_then(|c| c.name.clone()).unwrap_or_else(|| "(anonymous)".into());
                format!("R{a} Proto[{}] ; {child}", bx(i))
            }
        };
        let _ = writeln!(out, "{pad}{pc:>4} {line:>3} {:<12} {ops}", format!("{o:?}"));
        pc += 1;
    }
    for child in &p.protos {
        out.push('\n');
        write_proto(child, depth + 1, out);
    }
}
