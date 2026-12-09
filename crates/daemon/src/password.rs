//! Password hashing for the board users (multi-user sign-in, design 12): Argon2id with a random 16-byte salt,
//! stored in the PHC string format, so the algorithm and its parameters travel with the hash. Verification parses
//! the stored hash, so a parameter change later still verifies old hashes.

use argon2::password_hash::phc::PasswordHash;
use argon2::{Argon2, PasswordHasher, PasswordVerifier};

/// Why a password could not be hashed.
#[derive(Debug, thiserror::Error)]
#[error("cannot hash the password: {0}")]
pub struct HashError(#[from] argon2::password_hash::Error);

/// Hashes `password` into a PHC string (Argon2id, default parameters, a random salt generated per hash).
pub fn hash(password: &str) -> Result<String, HashError> {
    Ok(Argon2::default().hash_password(password.as_bytes())?.to_string())
}

/// True when `password` matches the stored PHC `hash`. A malformed stored hash is no match, never an error.
pub fn verify(hash: &str, password: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };

    Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok()
}

#[cfg(test)]
mod tests {
    use super::{hash, verify};

    #[test]
    fn a_hash_verifies_its_password_and_no_other() {
        let stored = hash("correct horse battery staple").unwrap();

        assert!(stored.starts_with("$argon2id$"));
        assert!(verify(&stored, "correct horse battery staple"));
        assert!(!verify(&stored, "correct horse battery staple!"));
        assert!(!verify("not a phc string", "correct horse battery staple"));
    }

    #[test]
    fn two_hashes_of_one_password_differ_by_the_salt() {
        assert_ne!(hash("same").unwrap(), hash("same").unwrap());
    }
}
