use flate2::read::GzDecoder;
use std::{env, fs::File, io, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=grammars");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    let dir = PathBuf::from("grammars/go-gaijin/src");
    let dst = out.join("go-gaijin-parser.c");
    let mut src =
        GzDecoder::new(File::open(dir.join("parser.c.gz")).expect("open vendored grammar"));
    io::copy(
        &mut src,
        &mut File::create(&dst).expect("create parser C file"),
    )
    .expect("expand vendored grammar");
    cc::Build::new()
        .include(&dir)
        .file(dst)
        .file(dir.join("scanner.c"))
        .warnings(false)
        .compile("rulecheck_go-gaijin_grammar");
}
