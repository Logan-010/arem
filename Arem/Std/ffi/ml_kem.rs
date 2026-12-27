use ::ml_kem::{
    B32, Decapsulate, Key, KeyExport, Seed, SharedKey,
    ml_kem_768::{Ciphertext, DecapsulationKey, EncapsulationKey},
};
use std::io;
use zeroize::Zeroizing;

pub(super) fn generate() -> io::Result<DecapsulationKey> {
    let mut seed = Zeroizing::new(Seed::default());
    ::getrandom::fill(seed.as_mut_slice()).map_err(io::Error::other)?;
    Ok(DecapsulationKey::from_seed(*seed))
}

pub(super) fn public_key(secret: &DecapsulationKey) -> EncapsulationKey {
    secret.encapsulation_key().clone()
}

pub(super) fn public_key_from_bytes(bytes: Vec<u8>) -> io::Result<EncapsulationKey> {
    let bytes = Key::<EncapsulationKey>::try_from(bytes.as_slice()).map_err(invalid_encoding)?;
    EncapsulationKey::new(&bytes).map_err(|_| invalid_encoding("invalid ML-KEM public key"))
}

pub(super) fn public_key_bytes(public: &EncapsulationKey) -> Vec<u8> {
    public.to_bytes().as_slice().to_vec()
}

pub(super) fn encapsulate(public: &EncapsulationKey) -> io::Result<(Vec<u8>, SharedKey)> {
    // Only call the explicit-randomness API with a fresh, fully filled OS sample.
    let mut randomness = Zeroizing::new(B32::default());
    ::getrandom::fill(randomness.as_mut_slice()).map_err(io::Error::other)?;
    let (ciphertext, secret) = public.encapsulate_deterministic(&randomness);
    Ok((ciphertext.as_slice().to_vec(), secret))
}

pub(super) fn decapsulate(secret: &DecapsulationKey, bytes: Vec<u8>) -> io::Result<SharedKey> {
    let ciphertext = Ciphertext::try_from(bytes.as_slice()).map_err(invalid_encoding)?;
    Ok(secret.decapsulate(&ciphertext))
}

pub(super) fn shared_secret_bytes(secret: SharedKey) -> Vec<u8> {
    let secret = Zeroizing::new(secret);
    secret.as_slice().to_vec()
}

fn invalid_encoding(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}
