// SPDX-License-Identifier: Apache-2.0
//! Intégrations : événements, webhooks signés, API REST et export SIEM.
//!
//! Les événements métier (compte créé, module validé, clic ou signalement
//! d'une simulation…) sont écrits dans la table `events`. Ils servent :
//! - aux **webhooks** de l'espace, livrés par la tâche de fond avec signature
//!   HMAC et nouvelles tentatives (`webhooks`) ;
//! - à l'**API REST** (`/api/v1/events`), qu'un SIEM peut interroger ;
//! - à l'**export syslog** de l'instance (`syslog`).

pub mod admin;
pub mod api;
pub mod syslog;
pub mod webhooks;

use deadpool_postgres::Pool;
use uuid::Uuid;

/// Événements publiés : (type, description).
pub const EVENT_TYPES: [(&str, &str); 10] = [
    ("user.created", "Compte créé (ajout, import, SSO ou SCIM)"),
    ("user.deactivated", "Compte désactivé"),
    ("course.completed", "Module validé (quiz réussi)"),
    ("simulation.clicked", "Clic sur le lien d'une simulation"),
    ("simulation.reported", "Simulation signalée"),
    ("campaign.launched", "Campagne de simulation lancée"),
    ("assignment.created", "Module assigné"),
    ("certificate.issued", "Certificat délivré"),
    (
        "report.suspicious",
        "Message suspect signalé (bouton « Signaler »)",
    ),
    (
        "user.erased",
        "Compte effacé définitivement (RGPD) : effacez vos copies",
    ),
];

/// Écrit un événement et prépare sa livraison aux webhooks concernés.
/// Une erreur est journalisée sans interrompre l'action qui l'a provoquée.
pub async fn emit(pool: &Pool, tenant_id: Uuid, event_type: &str, payload: serde_json::Value) {
    if let Err(e) = try_emit(pool, tenant_id, event_type, payload).await {
        tracing::warn!(error = ?e, event_type, "événement non enregistré");
    }
}

async fn try_emit(
    pool: &Pool,
    tenant_id: Uuid,
    event_type: &str,
    payload: serde_json::Value,
) -> anyhow::Result<()> {
    let client = pool.get().await?;
    let id: i64 = client
        .query_one(
            "INSERT INTO events (tenant_id, type, payload) VALUES ($1, $2, $3) RETURNING id",
            &[&tenant_id, &event_type, &payload],
        )
        .await?
        .get(0);
    client
        .execute(
            "INSERT INTO webhook_deliveries (webhook_id, event_id) \
             SELECT w.id, $2 FROM webhooks w WHERE w.tenant_id = $1 AND w.active \
               AND (cardinality(w.event_types) = 0 OR $3 = ANY(w.event_types)) \
             ON CONFLICT DO NOTHING",
            &[&tenant_id, &id, &event_type],
        )
        .await?;
    // Satellites abonnés et actifs pour l'espace.
    for ext in crate::extensions::registry()
        .iter()
        .filter(|e| e.events.is_empty() || e.events.iter().any(|t| t == event_type))
    {
        client
            .execute(
                "INSERT INTO webhook_deliveries (extension, event_id) \
                 SELECT $2, $3 FROM tenants t WHERE t.id = $1 \
                   AND module_active(t.licensed_modules, t.disabled_modules, $4) \
                 ON CONFLICT DO NOTHING",
                &[&tenant_id, &ext.slug, &id, &ext.module],
            )
            .await?;
    }
    Ok(())
}
