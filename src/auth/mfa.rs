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

/// Alphabet des codes de secours : sans caractères ambigus (0/o, 1/l/i).
const RECOVERY_ALPHABET: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";

/// Nombre de codes de secours délivrés.
pub const RECOVERY_CODES: usize = 10;

/// Dix codes de secours `xxxx-xxxx-xxxx` (environ 59 bits d'entropie chacun).
pub fn generate_recovery_codes() -> Vec<String> {
    use rand::Rng;
    let mut rng = rand::thread_rng();
    (0..RECOVERY_CODES)
        .map(|_| {
            let raw: String = (0..12)
                .map(|_| RECOVERY_ALPHABET[rng.gen_range(0..RECOVERY_ALPHABET.len())] as char)
                .collect();
            format!("{}-{}-{}", &raw[..4], &raw[4..8], &raw[8..])
        })
        .collect()
}

/// Forme normalisée d'un code de secours saisi (minuscules, sans séparateurs),
/// ou `None` si ce n'en est pas un.
pub fn normalize_recovery(code: &str) -> Option<String> {
    let n: String = code
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    (n.len() == 12 && n.bytes().all(|b| RECOVERY_ALPHABET.contains(&b))).then_some(n)
}

/// Empreinte stockée d'un code de secours, liée au compte.
pub fn recovery_hash(user_id: uuid::Uuid, normalized: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(
        format!("vigie-recovery:{user_id}:{normalized}").as_bytes(),
    ))
}

/// QR code en SVG (modules noirs sur fond blanc, marge de 4 modules).
pub fn qr_svg(text: &str) -> AppResult<String> {
    let qr = qrcode::QrCode::with_error_correction_level(text.as_bytes(), qrcode::EcLevel::M)
        .map_err(|e| AppError::Internal(anyhow::anyhow!("QR : {e:?}")))?;
    let width = qr.width();
    let mut path = String::new();
    for (i, color) in qr.to_colors().into_iter().enumerate() {
        if color == qrcode::Color::Dark {
            let (x, y) = (i % width + 4, i / width + 4);
            path.push_str(&format!("M{x} {y}h1v1h-1z"));
        }
    }
    let size = width + 8;
    Ok(format!(
        "<svg class=\"qr\" xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {size} {size}\" \
         role=\"img\" aria-label=\"QR code d'enrôlement\" shape-rendering=\"crispEdges\">\
         <rect width=\"{size}\" height=\"{size}\" fill=\"#fff\"/><path fill=\"#000\" d=\"{path}\"/></svg>"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_codes() {
        let codes = generate_recovery_codes();
        assert_eq!(codes.len(), RECOVERY_CODES);
        let n = normalize_recovery(&codes[0].to_uppercase()).unwrap();
        assert_eq!(n.len(), 12);
        assert_eq!(normalize_recovery("123456"), None);
        assert_eq!(normalize_recovery("abcd-efgh-ijk0"), None);
        let u = uuid::Uuid::new_v4();
        assert_ne!(
            recovery_hash(u, &n),
            recovery_hash(uuid::Uuid::new_v4(), &n)
        );
        assert!(qr_svg("otpauth://totp/x").unwrap().starts_with("<svg"));
    }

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
