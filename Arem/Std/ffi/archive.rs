use std::io::{self, Read};

fn validate_name(name: &str) -> io::Result<()> {
    if name.contains(['\\', ':', '\0'])
        || name.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a relative archive entry name",
        ));
    }
    Ok(())
}

fn read_limited(entry: impl Read, expected: u64, limit: u32) -> io::Result<Vec<u8>> {
    if expected > u64::from(limit) {
        return Err(io::Error::other("archive entry exceeds the byte limit"));
    }
    let mut data = Vec::new();
    entry.take(u64::from(limit) + 1).read_to_end(&mut data)?;
    if data.len() as u64 != expected {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "archive entry length does not match its header",
        ));
    }
    Ok(data)
}
