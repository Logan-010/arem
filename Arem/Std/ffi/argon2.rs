use ::argon2::{
    Argon2, Params,
    password_hash::{Error, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
};
use std::io;
use zeroize::Zeroizing;

pub(super) fn hash(password: Vec<u8>) -> io::Result<String> {
    let password = Zeroizing::new(password);
    let mut salt = [0; 16];
    ::getrandom::fill(&mut salt).map_err(io::Error::other)?;
    let salt = SaltString::encode_b64(&salt).map_err(invalid_hash)?;
    Argon2::default()
        .hash_password(&password, &salt)
        .map(|hash| hash.to_string())
        .map_err(io::Error::other)
}

pub(super) fn verify(password: Vec<u8>, encoded: String) -> io::Result<bool> {
    let password = Zeroizing::new(password);
    if encoded.len() > 512 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "PHC string is too long",
        ));
    }
    let hash = PasswordHash::new(&encoded).map_err(invalid_hash)?;
    let params = Params::try_from(&hash).map_err(invalid_hash)?;
    if hash.algorithm.as_str() != "argon2id"
        || hash.version != Some(19)
        || hash.salt.is_none()
        || hash.hash.is_none()
        || params.m_cost() > 65536
        || params.t_cost() > 6
        || params.p_cost() > 4
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported Argon2id version or costs",
        ));
    }
    match Argon2::default().verify_password(&password, &hash) {
        Ok(()) => Ok(true),
        Err(Error::Password) => Ok(false),
        Err(err) => Err(invalid_hash(err)),
    }
}

fn invalid_hash(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}
