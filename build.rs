use flate2::read::GzDecoder;
use std::{env, fs::File, io, path::PathBuf};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    println!("cargo:rerun-if-changed=grammars");
    for lang in ["go", "go-gaijin", "typescript", "tsx"] {
        let dir = PathBuf::from("grammars").join(lang).join("src");
        let archive = dir.join("parser.c.gz");
        let dst = out.join(format!("{lang}-parser.c"));
        let mut src = GzDecoder::new(File::open(&archive).expect("open vendored grammar"));
        io::copy(
            &mut src,
            &mut File::create(&dst).expect("create parser C file"),
        )
        .expect("expand vendored grammar");
        let mut build = cc::Build::new();
        build.include(&dir).file(dst).warnings(false);
        if lang != "go" {
            build.file(dir.join("scanner.c"));
        }
        build.compile(&format!("rulecheck_{lang}_grammar"));
    }
}
