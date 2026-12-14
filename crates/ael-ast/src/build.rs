use std::path::Path;

fn main() {
    let fsl_src = Path::new("vendor/tree-sitter-fsl/src");
    let parser_path = fsl_src.join("parser.c");
    let header_path = fsl_src.join("tree_sitter/parser.h");

    println!("cargo:rerun-if-changed=src/build.rs");
    println!("cargo:rerun-if-changed={}", parser_path.display());
    println!("cargo:rerun-if-changed={}", header_path.display());

    let mut c_config = cc::Build::new();
    c_config
        .std("c11")
        .include(fsl_src)
        .file(&parser_path)
        .flag_if_supported("-Wno-unused-parameter")
        .flag_if_supported("-Wno-unused-but-set-variable")
        .flag_if_supported("-Wno-trigraphs");

    #[cfg(target_env = "msvc")]
    c_config.flag("-utf-8");

    if std::env::var("TARGET").is_ok_and(|target| target.starts_with("wasm32-unknown"))
        && let Ok(wasm_headers) = std::env::var("DEP_TREE_SITTER_LANGUAGE_WASM_HEADERS")
    {
        c_config.include(wasm_headers);
    }

    c_config.compile("tree-sitter-fsl");
}
