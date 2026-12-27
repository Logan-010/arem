#[path = "src/stdlib/files.rs"]
mod files;

use std::fmt::Write;
use std::fs;
use std::path::PathBuf;

fn main() -> std::io::Result<()> {
    let libraries =
        PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../Arem");
    let mut output = String::new();
    for &tier in files::BUNDLED_TIERS {
        let package = libraries.join(tier);
        let src = package.join("src");
        println!("cargo:rerun-if-changed={}", src.display());
        writeln!(
            output,
            "pub static {}_MODULES: &[CoreModule] = &[",
            tier.to_uppercase()
        )
        .unwrap();
        for file in files::source_files(&src)? {
            let stem = file.with_extension("");
            let mut name = vec![tier];
            if stem.as_os_str() != tier {
                name.extend(stem.iter().map(|part| part.to_str().unwrap()));
            }
            let id = format!(
                "{tier}/{}",
                file.iter()
                    .map(|p| p.to_str().unwrap())
                    .collect::<Vec<_>>()
                    .join("/")
            );
            let source = src.join(file);
            writeln!(
                output,
                "CoreModule {{ name: &{name:?}, path: {id:?}, source: include_str!({source:?}) }},"
            )
            .unwrap();
        }
        writeln!(output, "];").unwrap();
    }
    let manifest = libraries.join("Std/Aremgo.toml");
    println!("cargo:rerun-if-changed={}", manifest.display());
    writeln!(
        output,
        "pub const STD_MANIFEST: &str = include_str!({manifest:?});"
    )
    .unwrap();
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    fs::write(out_dir.join("stdlib.rs"), output)
}
