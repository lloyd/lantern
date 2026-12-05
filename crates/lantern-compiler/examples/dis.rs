fn main() {
    let path = std::env::args().nth(1).expect("file");
    let src = std::fs::read(&path).unwrap();
    let tree = lantern_syntax::parse(&src).unwrap_or_else(|e| panic!("{e}"));
    let p = lantern_compiler::compile(&tree, &path).unwrap_or_else(|e| panic!("{e:?}"));
    print!("{}", lantern_compiler::disasm::disassemble(&p));
}
