use std::io::{Cursor, Write};

pub(super) fn create_entry(name: String, data: Vec<u8>) -> io::Result<Vec<u8>> {
    validate_name(&name)?;
    let mut archive = ::zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = ::zip::write::SimpleFileOptions::default()
        .last_modified_time(::zip::DateTime::default())
        .compression_method(::zip::CompressionMethod::Deflated);
    archive.start_file(name, options)?;
    archive.write_all(&data)?;
    Ok(archive.finish()?.into_inner())
}

pub(super) fn read_entry(archive: Vec<u8>, name: String, limit: u32) -> io::Result<Vec<u8>> {
    validate_name(&name)?;
    let mut archive = ::zip::ZipArchive::new(Cursor::new(archive))?;
    let entry = archive.by_name(&name)?;
    if !entry.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "archive entry is not a regular file",
        ));
    }
    let size = entry.size();
    read_limited(entry, size, limit)
}
