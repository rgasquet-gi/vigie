// SPDX-License-Identifier: Apache-2.0
//! MFA par TOTP (RFC 6238), compatible avec toutes les applications d'authentification.

use totp_rs::{Algorithm, Secret, TOTP};

use crate::{error::AppResult, AppError};

pub fn generate_secret() -> String {
    match Secret::generate_secret().to_encoded() {
        Secret::Encoded(s) => s,
        Secret::Raw(_) => unreachable!("to_encoded renvoie toujours un secret encodé"),
    }
}

fn build(secret_b32: &str, issuer: &str, account: &str) -> AppResult<TOTP> {
    let bytes = Secret::Encoded(secret_b32.to_string())
        .to_bytes()
        .map_err(|e| AppError::Internal(anyhow::anyhow!("secret TOTP invalide : {e:?}")))?;
    // Le format otpauth interdit « : » dans l'émetteur et le nom de compte.
    TOTP::new(
        Algorithm::SHA1,
        6,
        1,
        30,
        bytes,
        Some(issuer.replace(':', " ")),
        account.replace(':', " "),
    )
    .map_err(|e| AppError::Internal(anyhow::anyhow!("TOTP : {e:?}")))
}

/// URL `otpauth://` à ouvrir dans une application d'authentification.
pub fn provisioning_url(secret_b32: &str, issuer: &str, account: &str) -> AppResult<String> {
    Ok(build(secret_b32, issuer, account)?.get_url())
}

/// Vérifie un code et renvoie le pas de temps (fenêtre de 30 s) auquel il
/// correspond, avec une tolérance d'un pas de part et d'autre. L'appelant
/// doit refuser un pas déjà consommé, pour empêcher le rejeu (V7).
pub fn verify_step(secret_b32: &str, code: &str) -> AppResult<Option<u64>> {
    let code: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
    if code.len() != 6 {
        return Ok(None);
    }
    let totp = build(secret_b32, "vigie", "user")?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| AppError::Internal(e.into()))?
        .as_secs();
    for offset in [0i64, -1, 1] {
        let at = (now as i64 + offset * 30).max(0) as u64;
        if crate::security::constant_time_eq(&totp.generate(at), &code) {
            return Ok(Some(at / 30));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_code_is_accepted() {
        let secret = generate_secret();
        let totp = build(&secret, "Acme", "alice@example.com").unwrap();
        let code = totp.generate_current().unwrap();
        let step = verify_step(&secret, &code).unwrap();
        assert!(step.is_some());
        assert_eq!(verify_step(&secret, "12345").unwrap(), None);
        assert!(provisioning_url(&secret, "Acme: SSI", "alice@example.com")
            .unwrap()
            .starts_with("otpauth://totp/"));
    }
}
