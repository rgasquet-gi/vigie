// SPDX-License-Identifier: Apache-2.0
//! Hachage des mots de passe (Argon2id, paramètres par défaut recommandés).

use std::sync::OnceLock;

use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use rand::Rng;

use crate::{error::AppResult, AppError};

pub const MIN_LENGTH: usize = 12;

pub fn hash(password: &str) -> AppResult<String> {
    let salt = SaltString::generate(&mut rand::rngs::OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| AppError::Internal(anyhow::anyhow!("argon2: {e}")))
}

/// Hachage hors du runtime async (Argon2 est volontairement coûteux).
pub async fn hash_async(password: String) -> AppResult<String> {
    tokio::task::spawn_blocking(move || hash(&password))
        .await
        .map_err(|e| AppError::Internal(e.into()))?
}

pub fn verify(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash)
        .map(|parsed| {
            Argon2::default()
                .verify_password(password.as_bytes(), &parsed)
                .is_ok()
        })
        .unwrap_or(false)
}

pub async fn verify_async(password: String, stored: Option<String>) -> bool {
    tokio::task::spawn_blocking(move || match stored {
        Some(h) => verify(&password, &h),
        None => {
            // Compte inexistant ou sans mot de passe : on effectue quand même une
            // vérification pour ne pas révéler l'existence du compte par le temps de réponse.
            static DUMMY: OnceLock<String> = OnceLock::new();
            let dummy = DUMMY.get_or_init(|| hash("vigie-dummy-password").unwrap_or_default());
            let _ = verify(&password, dummy);
            false
        }
    })
    .await
    .unwrap_or(false)
}

/// Mot de passe temporaire (affiché une seule fois à l'administrateur).
pub fn generate_temporary() -> String {
    rand::thread_rng()
        .sample_iter(&rand::distributions::Alphanumeric)
        .take(16)
        .map(char::from)
        .collect()
}

pub fn validate_strength(password: &str) -> Result<(), String> {
    if password.chars().count() < MIN_LENGTH {
        return Err(format!(
            "Le mot de passe doit contenir au moins {MIN_LENGTH} caractères."
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_and_verify_roundtrip() {
        let h = hash("une phrase de passe solide").unwrap();
        assert!(verify("une phrase de passe solide", &h));
        assert!(!verify("mauvais mot de passe", &h));
        assert!(!verify("x", "pas-un-hash"));
    }

    #[test]
    fn strength() {
        assert!(validate_strength("court").is_err());
        assert!(validate_strength("tulipe-cadran-orage").is_ok());
        assert_eq!(generate_temporary().len(), 16);
    }
}
