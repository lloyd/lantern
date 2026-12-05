//! Runs every script in `tests/lua`. Each script checks itself with `assert`
//! and prints "<name> ok". Scripts not marked `-- lantern-only` must also pass
//! under the reference `lua5.4`, when it is installed, so the expectations
//! themselves are checked against the reference.

use lantern::{Limits, Vm};
use std::path::PathBuf;
use std::process::Command;

fn scripts() -> Vec<PathBuf> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/lua");
    let mut v: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "lua"))
        .collect();
    v.sort();
    assert!(!v.is_empty());
    v
}

#[test]
fn lua_scripts_pass() {
    for path in scripts() {
        let src = std::fs::read(&path).unwrap();
        let name = path.file_stem().unwrap().to_str().unwrap().to_string();
        let mut vm = Vm::new(Limits { fuel: 200_000_000, ..Limits::default() }, ());
        vm.open_stdlib();
        if let Err(e) = vm.exec(&src, Some(&format!("{name}.lua"))) {
            panic!("{name}: {e}");
        }
        let out = vm.take_output();
        let last = out.last().map(|l| String::from_utf8_lossy(l).into_owned());
        assert_eq!(last.as_deref(), Some(format!("{name} ok").as_str()), "{name}");
    }
}

#[test]
fn shared_scripts_agree_with_reference() {
    if Command::new("lua5.4").arg("-v").output().is_err() {
        eprintln!("lua5.4 not installed; skipping");
        return;
    }
    for path in scripts() {
        let src = std::fs::read_to_string(&path).unwrap();
        if src.starts_with("-- lantern-only") {
            continue;
        }
        let out = Command::new("lua5.4").arg(&path).output().unwrap();
        assert!(out.status.success(), "{}: {}", path.display(), String::from_utf8_lossy(&out.stderr));
    }
}
