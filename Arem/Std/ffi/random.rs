pub fn buffer(length: u32) -> Vec<u8> {
    let mut bytes = vec![0; length as usize];
    ::rand::fill(&mut bytes);
    bytes
}
