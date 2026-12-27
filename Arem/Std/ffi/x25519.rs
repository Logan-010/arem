use ::x25519_dalek::{PublicKey, SharedSecret, StaticSecret};
use std::io;
use zeroize::Zeroizing;

pub(super) fn generate() -> io::Result<StaticSecret> {
    let mut bytes = Zeroizing::new([0; 32]);
    ::getrandom::fill(&mut *bytes).map_err(io::Error::other)?;
    Ok(StaticSecret::from(*bytes))
}

pub(super) fn public_key(secret: &StaticSecret) -> PublicKey {
    PublicKey::from(secret)
}

pub(super) fn public_key_from_bytes(bytes: Vec<u8>) -> io::Result<PublicKey> {
    let bytes: [u8; 32] = bytes
        .as_slice()
        .try_into()
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidInput, err))?;
    Ok(PublicKey::from(bytes))
}

pub(super) fn public_key_bytes(public: &PublicKey) -> Vec<u8> {
    public.as_bytes().to_vec()
}

pub(super) fn agree(secret: &StaticSecret, peer: &PublicKey) -> io::Result<SharedSecret> {
    let result = secret.diffie_hellman(peer);
    if result.was_contributory() {
        Ok(result)
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "noncontributory X25519 public key",
        ))
    }
}

pub(super) fn shared_secret_bytes(secret: SharedSecret) -> Vec<u8> {
    secret.as_bytes().to_vec()
}
