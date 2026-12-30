use std::io::{self, Read, Write};

pub type Reader = Box<dyn Read>;
pub type Writer = Box<dyn Write>;

pub(super) fn reader<R: Read + 'static>(source: R) -> Reader {
    Box::new(source)
}

pub(super) fn writer<W: Write + 'static>(destination: W) -> Writer {
    Box::new(destination)
}

pub(super) fn read<R: Read>(mut reader: R, limit: u32) -> (io::Result<Vec<u8>>, R) {
    let result = if limit == 0 {
        Ok(Vec::new())
    } else {
        let mut bytes = vec![0; limit.min(8192) as usize];
        reader.read(&mut bytes).map(|count| {
            bytes.truncate(count);
            bytes
        })
    };
    (result, reader)
}

pub(super) fn read_exact<R: Read>(mut reader: R, count: u32) -> (io::Result<Vec<u8>>, R) {
    let mut bytes = Vec::new();
    let mut source = reader.by_ref().take(count.into());
    let result = source.read_to_end(&mut bytes).and_then(|_| {
        if source.limit() == 0 {
            Ok(bytes)
        } else {
            Err(io::ErrorKind::UnexpectedEof.into())
        }
    });
    (result, reader)
}

pub(super) fn write<W: Write>(mut writer: W, bytes: Vec<u8>) -> (io::Result<()>, W) {
    let result = writer.write_all(&bytes);
    (result, writer)
}

pub(super) fn flush<W: Write>(mut writer: W) -> (io::Result<()>, W) {
    let result = writer.flush();
    (result, writer)
}
