// SPDX-License-Identifier: Apache-2.0
//! Chiffrement au repos des secrets (graines TOTP, secret client OIDC, clés
//! des webhooks), avec la clé `SECRETS_KEY` (32 octets en base64).
//!
//! Format stocké : `enc:v1:<base64(nonce de 24 octets ‖ texte chiffré)>`,
//! XChaCha20-Poly1305 avec pour données associées le nom de la colonne : une
//! valeur copiée dans une autre colonne ne se déchiffre pas.
//!
//! Rotation : démarrer avec la nouvelle clé dans `SECRETS_KEY` et l'ancienne
//! dans `SECRETS_KEY_PREVIOUS` ; les valeurs sont rechiffrées au démarrage.
//! Sans clé, les secrets restent en clair (avertissement au démarrage), et une
//! base contenant des valeurs chiffrées refuse de démarrer.

use std::sync::OnceLock;

use base64::{engine::general_purpose::STANDARD, Engine};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use deadpool_postgres::Pool;

const PREFIX: &str = "enc:v1:";

/// Colonnes chiffrées : (table, colonne, clé primaire).
pub const COLUMNS: [(&str, &str, &str); 5] = [
    ("users", "totp_secret", "id"),
    ("tenant_sso", "client_secret", "tenant_id"),
    ("webhooks", "secret", "id"),
    ("tenant_mail", "smtp_url", "tenant_id"),
    ("mail_outbox", "html", "id"),
];

struct Keys {
    current: Option<XChaCha20Poly1305>,
    previous: Option<XChaCha20Poly1305>,
}

static KEYS: OnceLock<Keys> = OnceLock::new();

fn parse_key(name: &str, value: &str) -> anyhow::Result<XChaCha20Poly1305> {
    let bytes = STANDARD
        .decode(value.trim())
        .map_err(|_| anyhow::anyhow!("{name} : base64 attendu (openssl rand -base64 32)"))?;
    if bytes.len() != 32 {
        anyhow::bail!("{name} : 32 octets attendus (openssl rand -base64 32)");
    }
    Ok(XChaCha20Poly1305::new(bytes.as_slice().into()))
}

/// Lit les clés ; à appeler une fois au démarrage.
pub fn init() -> anyhow::Result<()> {
    let read = |name: &str| -> anyhow::Result<Option<XChaCha20Poly1305>> {
        match std::env::var(name).ok().filter(|v| !v.trim().is_empty()) {
            Some(v) => parse_key(name, &v).map(Some),
            None => Ok(None),
        }
    };
    let keys = Keys {
        current: read("SECRETS_KEY")?,
        previous: read("SECRETS_KEY_PREVIOUS")?,
    };
    if keys.current.is_none() && keys.previous.is_some() {
        anyhow::bail!("SECRETS_KEY_PREVIOUS exige SECRETS_KEY");
    }
    let _ = KEYS.set(keys);
    Ok(())
}

fn keys() -> &'static Keys {
    KEYS.get_or_init(|| Keys {
        current: None,
        previous: None,
    })
}

pub fn enabled() -> bool {
    keys().current.is_some()
}

fn seal_with(cipher: &XChaCha20Poly1305, context: &str, plain: &str) -> String {
    use rand::RngCore;
    let mut nonce = [0u8; 24];
    rand::thread_rng().fill_bytes(&mut nonce);
    let sealed = cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: plain.as_bytes(),
                aad: context.as_bytes(),
            },
        )
        .expect("chiffrement XChaCha20-Poly1305");
    let mut out = nonce.to_vec();
    out.extend_from_slice(&sealed);
    format!("{PREFIX}{}", STANDARD.encode(out))
}

fn open_with(cipher: &XChaCha20Poly1305, context: &str, data: &[u8]) -> Option<String> {
    if data.len() < 24 {
        return None;
    }
    let plain = cipher
        .decrypt(
            XNonce::from_slice(&data[..24]),
            Payload {
                msg: &data[24..],
                aad: context.as_bytes(),
            },
        )
        .ok()?;
    String::from_utf8(plain).ok()
}

/// Valeur à stocker pour un secret (chiffrée si une clé est configurée).
/// `context` est la colonne : `"users.totp_secret"`.
pub fn seal(context: &str, plain: &str) -> String {
    match &keys().current {
        Some(cipher) => seal_with(cipher, context, plain),
        None => plain.to_string(),
    }
}

/// Résultat de la lecture d'une valeur stockée.
#[derive(Debug, PartialEq)]
pub enum Opened {
    /// Valeur claire, à jour (chiffrée avec la clé courante, ou pas de clé).
    Current(String),
    /// Valeur claire, à réécrire (stockée en clair, ou avec l'ancienne clé).
    Stale(String),
}

impl Opened {
    pub fn into_inner(self) -> String {
        match self {
            Opened::Current(s) | Opened::Stale(s) => s,
        }
    }
}

fn open_detailed(context: &str, stored: &str) -> anyhow::Result<Opened> {
    let Some(encoded) = stored.strip_prefix(PREFIX) else {
        return Ok(if enabled() {
            Opened::Stale(stored.to_string())
        } else {
            Opened::Current(stored.to_string())
        });
    };
    let data = STANDARD
        .decode(encoded)
        .map_err(|_| anyhow::anyhow!("{context} : valeur chiffrée illisible"))?;
    let k = keys();
    if let Some(plain) = k
        .current
        .as_ref()
        .and_then(|c| open_with(c, context, &data))
    {
        return Ok(Opened::Current(plain));
    }
    if let Some(plain) = k
        .previous
        .as_ref()
        .and_then(|c| open_with(c, context, &data))
    {
        return Ok(Opened::Stale(plain));
    }
    if k.current.is_none() {
        anyhow::bail!("{context} : secret chiffré mais SECRETS_KEY absente");
    }
    anyhow::bail!("{context} : déchiffrement impossible (mauvaise SECRETS_KEY ?)")
}

/// Secret en clair à partir de la valeur stockée.
pub fn open(context: &str, stored: &str) -> anyhow::Result<String> {
    open_detailed(context, stored).map(Opened::into_inner)
}

/// Au démarrage : chiffre les secrets encore en clair et rechiffre ceux de
/// l'ancienne clé. Échoue si une valeur ne se déchiffre pas.
pub async fn migrate(pool: &Pool) -> anyhow::Result<()> {
    let client = pool.get().await?;
    let mut rewritten = 0usize;
    let mut encrypted_found = false;
    for (table, column, key) in COLUMNS {
        let context = format!("{table}.{column}");
        let rows = client
            .query(
                &format!("SELECT {key}::text, {column} FROM {table} WHERE {column} IS NOT NULL AND {column} <> ''"),
                &[],
            )
            .await?;
        for row in rows {
            let id: String = row.get(0);
            let stored: String = row.get(1);
            encrypted_found |= stored.starts_with(PREFIX);
            if let Opened::Stale(plain) = open_detailed(&context, &stored)? {
                client
                    .execute(
                        &format!("UPDATE {table} SET {column} = $2 WHERE {key}::text = $1 AND {column} = $3"),
                        &[&id, &seal(&context, &plain), &stored],
                    )
                    .await?;
                rewritten += 1;
            }
        }
    }
    if enabled() {
        if rewritten > 0 {
            tracing::info!(rewritten, "secrets chiffrés avec la clé courante");
        }
    } else if !encrypted_found {
        tracing::warn!(
            "SECRETS_KEY absente : les secrets (TOTP, OIDC, webhooks) sont stockés en clair"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cipher(byte: u8) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new(&[byte; 32].into())
    }

    #[test]
    fn roundtrip_bound_to_column() {
        let c = cipher(7);
        let sealed = seal_with(&c, "users.totp_secret", "JBSWY3DPEHPK3PXP");
        assert!(sealed.starts_with(PREFIX));
        let data = STANDARD.decode(&sealed[PREFIX.len()..]).unwrap();
        assert_eq!(
            open_with(&c, "users.totp_secret", &data).as_deref(),
            Some("JBSWY3DPEHPK3PXP")
        );
        assert_eq!(open_with(&c, "webhooks.secret", &data), None);
        assert_eq!(open_with(&cipher(8), "users.totp_secret", &data), None);
        assert_ne!(
            sealed,
            seal_with(&c, "users.totp_secret", "JBSWY3DPEHPK3PXP")
        );
    }

    #[test]
    fn key_format() {
        assert!(parse_key("K", &STANDARD.encode([1u8; 32])).is_ok());
        assert!(parse_key("K", &STANDARD.encode([1u8; 16])).is_err());
        assert!(parse_key("K", "pas du base64 !").is_err());
    }
}
