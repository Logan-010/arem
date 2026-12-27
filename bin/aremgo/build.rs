use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;

use flate2::{Compression, write::GzEncoder};

fn main() -> std::io::Result<()> {
    let package =
        PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../Arem/Std");
    let vendor = package.join("vendor");
    let config = package.join(".cargo/config.toml");
    println!("cargo:rerun-if-changed={}", vendor.display());
    println!("cargo:rerun-if-changed={}", config.display());

    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let archive_path = out.join("std-vendor.tar.gz");
    let archive_file = fs::File::create(&archive_path)?;
    let mut archive = tar::Builder::new(GzEncoder::new(archive_file, Compression::fast()));
    archive.mode(tar::HeaderMode::Deterministic);
    archive.follow_symlinks(false);
    archive.append_dir_all("vendor", &vendor)?;
    archive.into_inner()?.finish()?;

    let config = fs::read(&config)?;
    fs::write(out.join("std-sources.toml"), &config)?;
    let mut hash = DefaultHasher::new();
    fs::read(&archive_path)?.hash(&mut hash);
    config.hash(&mut hash);
    println!("cargo:rustc-env=AREM_STD_VENDOR_ID={:016x}", hash.finish());
    Ok(())
}
