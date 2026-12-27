pub(super) fn create_entry(name: String, data: Vec<u8>) -> io::Result<Vec<u8>> {
    validate_name(&name)?;
    let mut archive = ::tar::Builder::new(Vec::new());
    let mut header = ::tar::Header::new_ustar();
    header.set_mode(0o644);
    header.set_size(data.len() as u64);
    archive.append_data(&mut header, name, data.as_slice())?;
    archive.into_inner()
}

pub(super) fn read_entry(archive: Vec<u8>, name: String, limit: u32) -> io::Result<Vec<u8>> {
    validate_name(&name)?;
    let mut archive = ::tar::Archive::new(archive.as_slice());
    for entry in archive.entries()? {
        let entry = entry?;
        if entry.path_bytes().as_ref() == name.as_bytes() {
            if !entry.header().entry_type().is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "archive entry is not a regular file",
                ));
            }
            let size = entry.size();
            return read_limited(entry, size, limit);
        }
    }
    Err(io::Error::new(io::ErrorKind::NotFound, "archive entry"))
}
