use std::path::Path;

fn main() {
    let fsl_src = Path::new("src/grammars/fsl/src");
    let parser_path = fsl_src.join("parser.c");

    println!("cargo:rerun-if-changed={}", parser_path.display());

    cc::Build::new()
        .include(fsl_src)
        .file(&parser_path)
        .flag_if_supported("-Wno-unused-parameter")
        .flag_if_supported("-Wno-unused-but-set-variable")
        .flag_if_supported("-Wno-trigraphs")
        .compile("tree-sitter-fsl");
}
