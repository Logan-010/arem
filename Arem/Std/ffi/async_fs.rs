use ::tokio::{fs, runtime::Runtime, task::JoinHandle};
use std::io;

pub(super) fn read_bytes(runtime: &Runtime, path: String) -> JoinHandle<io::Result<Vec<u8>>> {
    runtime.spawn(async move { fs::read(path).await })
}

pub(super) fn write_bytes(
    runtime: &Runtime,
    path: String,
    bytes: Vec<u8>,
) -> JoinHandle<io::Result<()>> {
    runtime.spawn(async move { fs::write(path, bytes).await })
}
