use std::io;
use std::pin::Pin;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub type Reader = Pin<Box<dyn AsyncRead + Send>>;
pub type Writer = Pin<Box<dyn AsyncWrite + Send>>;

pub(super) fn reader<R: AsyncRead + Send + 'static>(source: R) -> Reader {
    Box::pin(source)
}

pub(super) fn writer<W: AsyncWrite + Send + 'static>(destination: W) -> Writer {
    Box::pin(destination)
}

pub(super) async fn read<R: AsyncRead + Unpin>(
    mut reader: R,
    limit: u32,
) -> (io::Result<Vec<u8>>, R) {
    let result = if limit == 0 {
        Ok(Vec::new())
    } else {
        let mut bytes = vec![0; limit.min(8192) as usize];
        reader.read(&mut bytes).await.map(|count| {
            bytes.truncate(count);
            bytes
        })
    };
    (result, reader)
}

pub(super) async fn write<W: AsyncWrite + Unpin>(
    mut writer: W,
    bytes: Vec<u8>,
) -> (io::Result<()>, W) {
    let result = writer.write_all(&bytes).await;
    (result, writer)
}

pub(super) async fn flush<W: AsyncWrite + Unpin>(mut writer: W) -> (io::Result<()>, W) {
    let result = writer.flush().await;
    (result, writer)
}
