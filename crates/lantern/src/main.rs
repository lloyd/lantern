//! `lantern [options] script.lua [args...]`: runs a script with the standard
//! library; the arguments reach the script as `...`. `--fmt` prints the script
//! in the canonical layout instead, and with `--check` only says whether it is.
//! Printed lines go to stdout; errors to stderr with exit status 1.

use lantern::{Limits, Vm};
use std::io::Write;
use std::process::ExitCode;

const USAGE: &str =
    "usage: lantern [--fuel N] [--memory BYTES] [--depth N] [--dis] [--fmt [--check]] [-e CODE | script.lua [args...]]";

fn main() -> ExitCode {
    let mut limits = Limits::unlimited();
    let mut dis = false;
    let mut fmt = false;
    let mut check = false;
    let mut src: Option<(Vec<u8>, String)> = None;
    let mut script_args: Vec<String> = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if src.is_some() {
            script_args.push(a);
            continue;
        }
        let mut num = |name: &str| -> Result<u64, String> {
            args.next().and_then(|v| v.parse().ok()).ok_or(format!("{name} needs a number"))
        };
        let r = match a.as_str() {
            "--fuel" => num("--fuel").map(|n| limits.fuel = n),
            "--memory" => num("--memory").map(|n| limits.max_memory = n as usize),
            "--depth" => num("--depth").map(|n| limits.max_call_depth = n as u32),
            "--dis" => {
                dis = true;
                Ok(())
            }
            "--fmt" => {
                fmt = true;
                Ok(())
            }
            "--check" => {
                check = true;
                Ok(())
            }
            "-e" => match args.next() {
                Some(code) => {
                    src = Some((code.into_bytes(), "=(command line)".into()));
                    Ok(())
                }
                None => Err("-e needs code".into()),
            },
            "-h" | "--help" => Err(USAGE.into()),
            path => match std::fs::read(path) {
                Ok(b) => {
                    src = Some((b, path.to_string()));
                    Ok(())
                }
                Err(e) => Err(format!("cannot read {path}: {e}")),
            },
        };
        if let Err(m) = r {
            eprintln!("{m}");
            return ExitCode::from(2);
        }
    }
    let Some((code, name)) = src else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let chunk = name.strip_prefix('=').unwrap_or(&name).to_string();
    if fmt {
        return match lantern::format(&code, &lantern::Style::default()) {
            Ok(out) if check && out.as_bytes() != code => {
                eprintln!("{chunk}: not in the canonical layout");
                ExitCode::FAILURE
            }
            Ok(_) if check => ExitCode::SUCCESS,
            Ok(out) => {
                print!("{out}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{chunk}:{}: {}", e.span.line, e.message);
                ExitCode::FAILURE
            }
        };
    }
    if dis {
        return match lantern::compile_source(&code, &chunk) {
            Ok(p) => {
                print!("{}", lantern::disassemble(&p));
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        };
    }
    let mut vm = Vm::new(limits, ());
    vm.open_stdlib();
    let r = vm.load(&code, Some(&chunk)).and_then(|f| {
        let argv: Vec<_> = script_args.iter().map(|a| vm.intern(a.as_bytes())).collect();
        vm.call(f, &argv)
    });
    let out = std::io::stdout();
    let mut out = out.lock();
    for line in vm.take_output() {
        let _ = out.write_all(&line);
        let _ = out.write_all(b"\n");
    }
    match r {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("lantern: {e}");
            ExitCode::FAILURE
        }
    }
}
