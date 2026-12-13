// SPDX-License-Identifier: Apache-2.0
//! Livraison des webhooks.
//!
//! Format `vigie` : corps JSON `{id, type, tenant, created_at, data}` et
//! en-tête `X-Vigie-Signature: t=<horodatage>,v1=<HMAC-SHA256(secret, "<t>.<corps>")>`,
//! à vérifier côté récepteur (et à refuser si l'horodatage a plus de 5 minutes).
//! Format `splunk_hec` : événement HEC, jeton dans `Authorization: Splunk <jeton>`.
//!
//! Une livraison échouée est retentée avec un délai croissant (1 min, 5 min,
//! 30 min, 2 h, 12 h), six tentatives au plus. Les appels ne suivent pas les
//! redirections et visent des adresses publiques en HTTPS (sauf réglage).

use hmac_sha256::hmac;
use uuid::Uuid;

use crate::{auth::sso, state::AppState};

const MAX_ATTEMPTS: i32 = 6;
const BACKOFF_MINUTES: [i32; 6] = [1, 5, 30, 120, 720, 720];

mod hmac_sha256 {
    //! HMAC-SHA256 (RFC 2104) sur `sha2`, sans dépendance supplémentaire.
    use sha2::{Digest, Sha256};

    pub fn hmac(key: &[u8], message: &[u8]) -> [u8; 32] {
        let mut k = [0u8; 64];
        if key.len() > 64 {
            k[..32].copy_from_slice(&Sha256::digest(key));
        } else {
            k[..key.len()].copy_from_slice(key);
        }
        let mut inner = Sha256::new();
        inner.update(k.map(|b| b ^ 0x36));
        inner.update(message);
        let mut outer = Sha256::new();
        outer.update(k.map(|b| b ^ 0x5c));
        outer.update(inner.finalize());
        outer.finalize().into()
    }
}

/// HMAC-SHA256 en hexadécimal (signatures des satellites).
pub fn hmac_hex(secret: &str, message: &str) -> String {
    hex::encode(hmac(secret.as_bytes(), message.as_bytes()))
}

/// Signature d'un corps de webhook au format `vigie`.
pub fn signature(secret: &str, timestamp: u64, body: &str) -> String {
    let mac = hmac(secret.as_bytes(), format!("{timestamp}.{body}").as_bytes());
    format!("t={timestamp},v1={}", hex::encode(mac))
}

/// Vérifie une URL de webhook avec les réglages de l'instance.
pub async fn check_url(state: &AppState, url: &str) -> Result<(), String> {
    sso::check_url(
        url,
        state.config.webhook_allow_http,
        state.config.webhook_allow_private_networks,
        "WEBHOOK_ALLOW_PRIVATE_NETWORKS",
    )
    .await
}

/// Envoie les livraisons dues. Appelée par la tâche de fond.
pub async fn deliver_due(state: &AppState) -> anyhow::Result<()> {
    let client = state.pool.get().await?;
    let rows = client
        .query(
            "SELECT d.id, d.attempts, d.extension, w.url, w.format, w.secret, e.id AS event_id, e.type, e.payload, \
                    to_char(e.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS created, \
                    extract(epoch FROM e.created_at)::float8 AS epoch, t.slug \
             FROM webhook_deliveries d \
             LEFT JOIN webhooks w ON w.id = d.webhook_id \
             JOIN events e ON e.id = d.event_id \
             JOIN tenants t ON t.id = e.tenant_id \
             WHERE d.delivered_at IS NULL AND d.attempts < $1 AND d.next_attempt_at <= now() \
               AND (d.extension IS NOT NULL OR w.active) \
             ORDER BY d.next_attempt_at LIMIT 200",
            &[&MAX_ATTEMPTS],
        )
        .await?;
    if rows.is_empty() {
        return Ok(());
    }
    let http = sso::http_client().map_err(|e| anyhow::anyhow!(e))?;
    for r in &rows {
        let id: i64 = r.get("id");
        let attempts: i32 = r.get("attempts");
        let extension: Option<String> = r.get("extension");
        // Un satellite reçoit le format `vigie` sur `<url>/vigie/events`,
        // signé avec son propre secret ; son adresse interne est de confiance.
        let satellite = extension.as_deref().map(crate::extensions::find);
        let (url, format, secret) = match satellite {
            Some(Some(ext)) => (
                format!("{}/vigie/events", ext.url),
                "vigie".to_string(),
                ext.secret.clone(),
            ),
            Some(None) => (String::new(), String::new(), String::new()),
            None => (
                r.get("url"),
                r.get("format"),
                crate::crypto::open("webhooks.secret", r.get("secret"))?,
            ),
        };
        let event_id: i64 = r.get("event_id");
        let event_type: String = r.get("type");
        let payload: serde_json::Value = r.get("payload");
        let created: String = r.get("created");
        let epoch: f64 = r.get("epoch");
        let slug: String = r.get("slug");
        let checked = match satellite {
            Some(Some(_)) => Ok(()),
            Some(None) => Err("satellite non déclaré".to_string()),
            None => check_url(state, &url).await,
        };
        let http = if satellite.is_some() {
            crate::extensions::gateway::http()
        } else {
            &http
        };
        let result = match checked {
            Err(e) => Err(e),
            Ok(()) => {
                let request = if format == "splunk_hec" {
                    let body = serde_json::json!({
                        "time": epoch,
                        "source": "vigie",
                        "sourcetype": "vigie:event",
                        "event": { "id": event_id, "type": event_type, "tenant": slug, "data": payload },
                    });
                    http.post(&url)
                        .header("Authorization", format!("Splunk {secret}"))
                        .header("Content-Type", "application/json")
                        .body(body.to_string())
                } else {
                    let body = serde_json::json!({
                        "id": event_id,
                        "type": event_type,
                        "tenant": slug,
                        "created_at": created,
                        "data": payload,
                    })
                    .to_string();
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                    http.post(&url)
                        .header("Content-Type", "application/json")
                        .header("User-Agent", "Vigie-Webhook/1")
                        .header("X-Vigie-Event", &event_type)
                        .header("X-Vigie-Delivery", id.to_string())
                        .header("X-Vigie-Signature", signature(&secret, now, &body))
                        .body(body)
                };
                match request.send().await {
                    Ok(resp) if resp.status().is_success() => Ok(resp.status().as_u16()),
                    Ok(resp) => Err(format!("réponse HTTP {}", resp.status().as_u16())),
                    Err(e) => Err(format!("connexion : {}", e.without_url())),
                }
            }
        };
        match result {
            Ok(status) => {
                client
                    .execute(
                        "UPDATE webhook_deliveries SET attempts = attempts + 1, delivered_at = now(), \
                         last_status = $2, last_error = NULL WHERE id = $1",
                        &[&id, &(status as i32)],
                    )
                    .await?;
            }
            Err(error) => {
                let wait = BACKOFF_MINUTES[(attempts as usize).min(BACKOFF_MINUTES.len() - 1)];
                let error: String = error.chars().take(300).collect();
                client
                    .execute(
                        "UPDATE webhook_deliveries SET attempts = attempts + 1, last_error = $2, \
                         next_attempt_at = now() + make_interval(mins => $3) WHERE id = $1",
                        &[&id, &error, &wait],
                    )
                    .await?;
            }
        }
    }
    Ok(())
}

/// Réessaie tout de suite les livraisons en attente d'un webhook (bouton « Relancer »).
pub async fn retry_now(state: &AppState, tenant_id: Uuid, webhook_id: Uuid) -> anyhow::Result<u64> {
    let client = state.pool.get().await?;
    Ok(client
        .execute(
            "UPDATE webhook_deliveries d SET next_attempt_at = now(), attempts = LEAST(d.attempts, $3 - 1) \
             FROM webhooks w WHERE w.id = d.webhook_id AND w.id = $1 AND w.tenant_id = $2 \
               AND d.delivered_at IS NULL",
            &[&webhook_id, &tenant_id, &MAX_ATTEMPTS],
        )
        .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_rfc4231() {
        // RFC 4231, cas de test 2.
        let mac = hmac(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex::encode(mac),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn signature_format() {
        let s = signature("secret", 1_700_000_000, "{}");
        assert!(s.starts_with("t=1700000000,v1="));
        assert_eq!(s.len(), "t=1700000000,v1=".len() + 64);
    }
}
