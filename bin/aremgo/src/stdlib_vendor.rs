use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use flate2::read::GzDecoder;

use crate::{Result, atomic_write, canonical, dependencies::Lockfile};

const ARCHIVE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/std-vendor.tar.gz"));
const CONFIG: &str = include_str!(concat!(env!("OUT_DIR"), "/std-sources.toml"));
const LOCK: &str = include_str!("../../../Arem/Std/Aremgo.lock");

/// Use the release's locked Cargo graph and directory source, rather than
/// resolving Std against the caller's Cargo cache or network.
pub fn configure(command: &mut Command, cache: &Path) -> Result<String> {
    let config = materialize(cache)?;
    command.arg("--config").arg(config).arg("--offline");
    let lock: Lockfile = toml::from_str(LOCK)?;
    Ok(lock.cargo_lock)
}

fn materialize(cache: &Path) -> Result<PathBuf> {
    let dir = canonical(cache)?.join(concat!("std-vendor-", env!("AREM_STD_VENDOR_ID")));
    let config_path = dir.join("config.toml");
    if config_path.is_file() {
        return Ok(config_path);
    }

    let mut config: toml::Table = toml::from_str(CONFIG)?;
    let mut sources = config
        .remove("source")
        .and_then(|sources| sources.as_table().cloned())
        .ok_or("bundled Std requires a vendor snapshot; run `aremgo vendor` in Arem/Std and rebuild the tools")?;
    let directory = sources
        .get_mut("vendored-sources")
        .and_then(toml::Value::as_table_mut)
        .and_then(|source| source.get_mut("directory"))
        .ok_or("bundled Std source configuration is missing its vendor directory")?;
    *directory = dir
        .join("vendor")
        .to_str()
        .ok_or("vendor path must be UTF-8")?
        .into();

    // Publish the configuration and its directory source together.
    let staging = tempfile::tempdir_in(cache)?;
    tar::Archive::new(GzDecoder::new(ARCHIVE)).unpack(staging.path())?;
    let config = toml::Table::from_iter([("source".into(), toml::Value::Table(sources))]);
    atomic_write(
        &staging.path().join("config.toml"),
        &toml::to_string(&config)?,
    )?;
    fs::rename(staging.path(), &dir)?;
    Ok(config_path)
}
