use ::aead::AeadInOut;
use ::chacha20poly1305::{Tag, XChaCha20Poly1305, XNonce};

pub(super) fn generate_nonce() -> io::Result<Vec<u8>> {
    let mut nonce = XNonce::default();
    ::getrandom::fill(nonce.as_mut_slice()).map_err(io::Error::other)?;
    Ok(nonce.as_slice().to_vec())
}

pub(super) fn encrypt_detached(
    key: &XChaCha20Poly1305,
    nonce: Vec<u8>,
    plaintext: Vec<u8>,
    aad: Vec<u8>,
) -> io::Result<(Vec<u8>, Vec<u8>)> {
    let mut buffer = Zeroizing::new(plaintext);
    let nonce = parse_nonce(&nonce)?;
    let tag = key
        .encrypt_inout_detached(&nonce, &aad, buffer.as_mut_slice().into())
        .map_err(cipher_error)?;
    Ok((std::mem::take(&mut *buffer), tag.as_slice().to_vec()))
}

pub(super) fn decrypt_detached(
    key: &XChaCha20Poly1305,
    nonce: Vec<u8>,
    ciphertext: Vec<u8>,
    tag: Vec<u8>,
    aad: Vec<u8>,
) -> io::Result<Vec<u8>> {
    let nonce = parse_nonce(&nonce)?;
    let tag = Tag::try_from(tag.as_slice()).map_err(|_| cipher_error(::aead::Error))?;
    let mut buffer = Zeroizing::new(ciphertext);
    key.decrypt_inout_detached(&nonce, &aad, buffer.as_mut_slice().into(), &tag)
        .map_err(cipher_error)?;
    Ok(std::mem::take(&mut *buffer))
}

fn parse_nonce(nonce: &[u8]) -> io::Result<XNonce> {
    XNonce::try_from(nonce)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "expected a 24-byte nonce"))
}
