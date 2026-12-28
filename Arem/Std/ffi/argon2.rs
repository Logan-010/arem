use ::argon2::{
    Algorithm, Argon2, Params, Version,
    password_hash::{Error, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
};
use std::io;
use zeroize::Zeroizing;

const HASH_LEN: usize = 32;
const HASH_PARAMS: Params = match Params::new(19 * 1024, 2, 1, Some(HASH_LEN)) {
    Ok(params) => params,
    Err(_) => panic!("invalid Argon2id parameters"),
};

pub(super) fn hash(password: Vec<u8>) -> io::Result<String> {
    let password = Zeroizing::new(password);
    let mut salt = [0; 16];
    ::getrandom::fill(&mut salt).map_err(io::Error::other)?;
    let salt = SaltString::encode_b64(&salt).map_err(invalid_hash)?;
    Argon2::new(Algorithm::Argon2id, Version::V0x13, HASH_PARAMS)
        .hash_password(&password, &salt)
        .map(|hash| hash.to_string())
        .map_err(io::Error::other)
}

pub(super) fn hash_raw(password: Vec<u8>, salt: Vec<u8>) -> io::Result<Vec<u8>> {
    let password = Zeroizing::new(password);
    let mut output = Zeroizing::new(vec![0; HASH_LEN]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, HASH_PARAMS)
        .hash_password_into(&password, &salt, &mut output)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    Ok(std::mem::take(&mut *output))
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
