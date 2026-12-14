// SPDX-License-Identifier: Apache-2.0
//! Pool PostgreSQL et migrations embarquées (appliquées au démarrage).

use deadpool_postgres::{Config as PgConfig, Pool, Runtime};
use tokio_postgres::NoTls;

/// Migrations dans l'ordre d'application. Ne jamais modifier une migration
/// déjà publiée : en ajouter une nouvelle.
const MIGRATIONS: &[(&str, &str)] = &[
    ("0001_init", include_str!("../migrations/0001_init.sql")),
    (
        "0002_catalog",
        include_str!("../migrations/0002_catalog.sql"),
    ),
    (
        "0003_securite",
        include_str!("../migrations/0003_securite.sql"),
    ),
    (
        "0004_gamification",
        include_str!("../migrations/0004_gamification.sql"),
    ),
    (
        "0005_identite",
        include_str!("../migrations/0005_identite.sql"),
    ),
    (
        "0006_comptes",
        include_str!("../migrations/0006_comptes.sql"),
    ),
    ("0007_sso", include_str!("../migrations/0007_sso.sql")),
    ("0008_scim", include_str!("../migrations/0008_scim.sql")),
    ("0009_logos", include_str!("../migrations/0009_logos.sql")),
    (
        "0010_contenus",
        include_str!("../migrations/0010_contenus.sql"),
    ),
    (
        "0011_parcours",
        include_str!("../migrations/0011_parcours.sql"),
    ),
    (
        "0012_planification",
        include_str!("../migrations/0012_planification.sql"),
    ),
    ("0013_qr", include_str!("../migrations/0013_qr.sql")),
    (
        "0014_certificats",
        include_str!("../migrations/0014_certificats.sql"),
    ),
    ("0015_medias", include_str!("../migrations/0015_medias.sql")),
    (
        "0016_modules",
        include_str!("../migrations/0016_modules.sql"),
    ),
    (
        "0017_integrations",
        include_str!("../migrations/0017_integrations.sql"),
    ),
    (
        "0018_satellites",
        include_str!("../migrations/0018_satellites.sql"),
    ),
    (
        "0019_mfa_secours",
        include_str!("../migrations/0019_mfa_secours.sql"),
    ),
    (
        "0020_signalements",
        include_str!("../migrations/0020_signalements.sql"),
    ),
    (
        "0021_formations_externes",
        include_str!("../migrations/0021_formations_externes.sql"),
    ),
    ("0022_rgpd", include_str!("../migrations/0022_rgpd.sql")),
    ("0023_sieges", include_str!("../migrations/0023_sieges.sql")),
    (
        "0024_bibliotheque",
        include_str!("../migrations/0024_bibliotheque.sql"),
    ),
    (
        "0025_messagerie",
        include_str!("../migrations/0025_messagerie.sql"),
    ),
    (
        "0026_groupes_scim",
        include_str!("../migrations/0026_groupes_scim.sql"),
    ),
    (
        "0027_passkeys",
        include_str!("../migrations/0027_passkeys.sql"),
    ),
    (
        "0028_pont_sso",
        include_str!("../migrations/0028_pont_sso.sql"),
    ),
    (
        "0029_langues",
        include_str!("../migrations/0029_langues.sql"),
    ),
    (
        "0030_nonces_satellites",
        include_str!("../migrations/0030_nonces_satellites.sql"),
    ),
    (
        "0031_file_envoi",
        include_str!("../migrations/0031_file_envoi.sql"),
    ),
];

pub fn connect(database_url: &str) -> anyhow::Result<Pool> {
    let mut cfg = PgConfig::new();
    cfg.url = Some(database_url.to_string());
    Ok(cfg.create_pool(Some(Runtime::Tokio1), NoTls)?)
}

/// Clé du verrou consultatif qui sérialise les migrations entre réplicas.
const MIGRATION_LOCK_KEY: i64 = 0x5649_4749_4500; // « VIGIE »

pub async fn migrate(pool: &Pool) -> anyhow::Result<()> {
    let mut client = pool.get().await?;
    // Plusieurs réplicas peuvent démarrer en même temps (Kubernetes) :
    // un seul applique les migrations, les autres attendent le verrou.
    client
        .execute("SELECT pg_advisory_lock($1)", &[&MIGRATION_LOCK_KEY])
        .await?;
    let result = apply_migrations(&mut client).await;
    client
        .execute("SELECT pg_advisory_unlock($1)", &[&MIGRATION_LOCK_KEY])
        .await?;
    result
}

async fn apply_migrations(client: &mut deadpool_postgres::Object) -> anyhow::Result<()> {
    client
        .batch_execute(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version TEXT PRIMARY KEY,
                applied_at TIMESTAMPTZ NOT NULL DEFAULT now()
            )",
        )
        .await?;

    for &(version, sql) in MIGRATIONS {
        let applied = client
            .query_opt(
                "SELECT 1 FROM schema_migrations WHERE version = $1",
                &[&version],
            )
            .await?
            .is_some();
        if applied {
            continue;
        }
        let tx = client.transaction().await?;
        tx.batch_execute(sql).await?;
        tx.execute(
            "INSERT INTO schema_migrations (version) VALUES ($1)",
            &[&version],
        )
        .await?;
        tx.commit().await?;
        tracing::info!(version, "migration appliquée");
    }
    Ok(())
}

/// Trace une action sensible dans le journal d'audit (sans faire échouer la requête).
pub async fn audit(
    pool: &Pool,
    tenant_id: uuid::Uuid,
    user_id: Option<uuid::Uuid>,
    action: &str,
    detail: serde_json::Value,
) {
    let result = async {
        let client = pool.get().await?;
        client
            .execute(
                "INSERT INTO audit_log (tenant_id, user_id, action, detail) VALUES ($1, $2, $3, $4)",
                &[&tenant_id, &user_id, &action, &detail],
            )
            .await?;
        anyhow::Ok(())
    }
    .await;
    if let Err(err) = result {
        tracing::warn!(error = ?err, action, "échec d'écriture du journal d'audit");
    }
    // Certaines actions sont aussi des événements publiés aux intégrations.
    let event = match action {
        "sso.user_created" | "scim.user_created" | "admin.user_invited" => Some("user.created"),
        "admin.user_deactivated" => Some("user.deactivated"),
        "certificate.issued" => Some("certificate.issued"),
        "phishing.campaign_launched" => Some("campaign.launched"),
        "report.suspicious" => Some("report.suspicious"),
        _ => None,
    };
    if let Some(event) = event {
        let mut data = detail;
        if let (Some(obj), Some(uid)) = (data.as_object_mut(), user_id) {
            obj.entry("user_id").or_insert(serde_json::json!(uid));
        }
        crate::integrations::emit(pool, tenant_id, event, data).await;
    }
}
