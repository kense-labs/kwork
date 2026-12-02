fn main() {
    println!("cargo:rerun-if-changed=src");
    let mut compiler = cc::Build::new();
    compiler.std("c11").include("src");
    if compiler.get_compiler().is_like_msvc() {
        compiler.flag("/utf-8");
    }
    compiler
        .files(["src/parser.c", "src/scanner.c"])
        .warnings(false)
        .compile("tree-sitter-klang");
}
