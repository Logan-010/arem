use ::aead::{Aead, KeyInit, Nonce, Payload};
use std::io;
use zeroize::Zeroizing;

pub(super) fn key_from_bytes<C: KeyInit>(raw: Vec<u8>) -> io::Result<C> {
    let raw = Zeroizing::new(raw);
    C::new_from_slice(&raw)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid AEAD key length"))
}

pub(super) fn generate_key<C: KeyInit>() -> io::Result<C> {
    let mut raw = Zeroizing::new(vec![0; C::key_size()]);
    ::getrandom::fill(raw.as_mut_slice()).map_err(io::Error::other)?;
    key_from_bytes(std::mem::take(&mut *raw))
}

pub(super) fn encrypt<C: Aead>(key: &C, plaintext: Vec<u8>, aad: Vec<u8>) -> io::Result<Vec<u8>> {
    let plaintext = Zeroizing::new(plaintext);
    let mut nonce = Nonce::<C>::default();
    ::getrandom::fill(nonce.as_mut_slice()).map_err(io::Error::other)?;
    let payload = Payload {
        msg: &plaintext,
        aad: &aad,
    };
    let ciphertext = key.encrypt(&nonce, payload).map_err(cipher_error)?;
    let mut packet = Vec::with_capacity(nonce.len() + ciphertext.len());
    packet.extend_from_slice(&nonce);
    packet.extend_from_slice(&ciphertext);
    Ok(packet)
}

pub(super) fn decrypt<C: Aead>(key: &C, packet: Vec<u8>, aad: Vec<u8>) -> io::Result<Vec<u8>> {
    let (nonce, ciphertext) = packet
        .split_at_checked(Nonce::<C>::default().len())
        .ok_or_else(|| cipher_error(::aead::Error))?;
    let nonce = Nonce::<C>::try_from(nonce).map_err(|_| cipher_error(::aead::Error))?;
    key.decrypt(
        &nonce,
        Payload {
            msg: ciphertext,
            aad: &aad,
        },
    )
    .map_err(cipher_error)
}

fn cipher_error(_: ::aead::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "AEAD operation failed")
}
