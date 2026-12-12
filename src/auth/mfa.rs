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

/// Vérifie un code (tolérance d'une période de 30 s de part et d'autre).
pub fn verify(secret_b32: &str, code: &str) -> AppResult<bool> {
    let code: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
    if code.len() != 6 {
        return Ok(false);
    }
    Ok(build(secret_b32, "vigie", "user")?
        .check_current(&code)
        .unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_code_is_accepted() {
        let secret = generate_secret();
        let totp = build(&secret, "Acme", "alice@example.com").unwrap();
        let code = totp.generate_current().unwrap();
        assert!(verify(&secret, &code).unwrap());
        assert!(!verify(&secret, "000000").unwrap() || code == "000000");
        assert!(provisioning_url(&secret, "Acme: SSI", "alice@example.com")
            .unwrap()
            .starts_with("otpauth://totp/"));
    }
}
