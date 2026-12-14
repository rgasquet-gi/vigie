// SPDX-License-Identifier: Apache-2.0
//! Données personnelles (RGPD) : rétention réglée par espace, effacement
//! définitif d'un compte (droit à l'effacement) et export de ses données
//! (droit d'accès).
//!
//! L'effacement supprime le compte et, par cascade, sa progression, ses
//! points, ses résultats de simulation et ses certificats ; il retire son
//! adresse des journaux et des événements, et publie `user.erased` pour que
//! les satellites et webhooks effacent leurs propres copies.

use std::sync::atomic::{AtomicU64, Ordering};

use askama::Template;
use axum::{
    extract::{Path, State},
    http::header,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
    Extension, Form, Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{
    auth::{require_admin, CurrentUser},
    db,
    error::AppResult,
    state::AppState,
    tenant::Tenant,
    views::{Brand, UserView},
    AppError,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/admin/privacy", get(page).post(save))
        .route("/admin/users/:id/erase", post(erase))
        .route("/admin/users/:id/export.json", get(export))
}

/// Durées proposées, en mois (`None` : sans limite).
pub const ERASE_CHOICES: [(Option<i32>, &str); 5] = [
    (None, "privacy.erase_never"),
    (Some(3), "privacy.erase_3"),
    (Some(6), "privacy.erase_6"),
    (Some(12), "privacy.erase_12"),
    (Some(24), "privacy.erase_24"),
];
pub const LOG_CHOICES: [(Option<i32>, &str); 5] = [
    (Some(6), "privacy.logs_6"),
    (Some(12), "privacy.logs_12"),
    (Some(24), "privacy.logs_24"),
    (Some(36), "privacy.logs_36"),
    (None, "privacy.logs_none"),
];

#[derive(Template)]
#[template(path = "admin/privacy.html")]
struct PrivacyTpl {
    brand: Brand,
    user: Option<UserView>,
    erase_choices: Vec<(String, &'static str, bool)>,
    log_choices: Vec<(String, &'static str, bool)>,
    pending: i64,
    message: Option<String>,
}

fn choices(
    list: &[(Option<i32>, &'static str)],
    current: Option<i32>,
) -> Vec<(String, &'static str, bool)> {
    list.iter()
        .map(|(v, label)| {
            (
                v.map(|m| m.to_string()).unwrap_or_default(),
                crate::i18n::t_static(label),
                *v == current,
            )
        })
        .collect()
}

async fn privacy_tpl(
    state: &AppState,
    tenant: &Tenant,
    user: &CurrentUser,
    message: Option<String>,
) -> AppResult<PrivacyTpl> {
    let client = state.pool.get().await?;
    let r = client
        .query_one(
            "SELECT erase_inactive_months, log_retention_months, \
                    (SELECT count(*) FROM users WHERE tenant_id = $1 AND NOT is_active) \
             FROM tenants WHERE id = $1",
            &[&tenant.id],
        )
        .await?;
    let (erase, logs): (Option<i32>, Option<i32>) = (r.get(0), r.get(1));
    Ok(PrivacyTpl {
        brand: tenant.brand(),
        user: Some(user.view(tenant)),
        erase_choices: choices(&ERASE_CHOICES, erase),
        log_choices: choices(&LOG_CHOICES, logs),
        pending: r.get(2),
        message,
    })
}

async fn page(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<PrivacyTpl> {
    require_admin(&user, &state)?;
    privacy_tpl(&state, &tenant, &user, None).await
}

#[derive(Deserialize)]
struct SettingsForm {
    #[serde(default)]
    erase: String,
    #[serde(default)]
    logs: String,
}

fn parse_choice(v: &str, list: &[(Option<i32>, &str)]) -> AppResult<Option<i32>> {
    let v = v.trim();
    let parsed = if v.is_empty() {
        None
    } else {
        Some(
            v.parse::<i32>()
                .map_err(|_| AppError::BadRequest(crate::i18n::t("privacy.err_duration").into()))?,
        )
    };
    if list.iter().any(|(c, _)| *c == parsed) {
        Ok(parsed)
    } else {
        Err(AppError::BadRequest(
            crate::i18n::t("privacy.err_duration").into(),
        ))
    }
}

async fn save(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Form(form): Form<SettingsForm>,
) -> AppResult<PrivacyTpl> {
    require_admin(&user, &state)?;
    let erase = parse_choice(&form.erase, &ERASE_CHOICES)?;
    let logs = parse_choice(&form.logs, &LOG_CHOICES)?;
    state
        .pool
        .get()
        .await?
        .execute(
            "UPDATE tenants SET erase_inactive_months = $2, log_retention_months = $3 WHERE id = $1",
            &[&tenant.id, &erase, &logs],
        )
        .await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "privacy.settings_updated",
        json!({ "erase_inactive_months": erase, "log_retention_months": logs }),
    )
    .await;
    privacy_tpl(
        &state,
        &tenant,
        &user,
        Some("Règles de conservation enregistrées.".into()),
    )
    .await
}

/// Efface définitivement un compte ; renvoie faux s'il n'existe pas dans l'espace.
pub async fn erase_user(state: &AppState, tenant_id: Uuid, user_id: Uuid) -> AppResult<bool> {
    let mut client = state.pool.get().await?;
    let tx = client.transaction().await?;
    let Some(row) = tx
        .query_opt(
            "SELECT email FROM users WHERE id = $1 AND tenant_id = $2 FOR UPDATE",
            &[&user_id, &tenant_id],
        )
        .await?
    else {
        return Ok(false);
    };
    let email: String = row.get(0);
    let uid = user_id.to_string();
    tx.execute(
        "UPDATE audit_log SET detail = detail - 'email' - 'name' - 'reporter' \
         WHERE tenant_id = $1 AND (user_id = $2 OR detail->>'email' = $3 OR detail->>'user_id' = $4 \
                                   OR detail->>'reporter' = $3)",
        &[&tenant_id, &user_id, &email, &uid],
    )
    .await?;
    tx.execute(
        "UPDATE events SET payload = payload - 'email' - 'name' - 'reporter' \
         WHERE tenant_id = $1 AND (payload->>'user_id' = $2 OR payload->>'email' = $3 \
                                   OR payload->>'reporter' = $3)",
        &[&tenant_id, &uid, &email],
    )
    .await?;
    tx.execute(
        "UPDATE suspicious_reports SET reporter = '' WHERE tenant_id = $1 AND lower(reporter) = lower($2)",
        &[&tenant_id, &email],
    )
    .await?;
    tx.execute(
        "DELETE FROM mail_outbox WHERE tenant_id = $1 AND lower(to_address) = lower($2)",
        &[&tenant_id, &email],
    )
    .await?;
    tx.execute("DELETE FROM users WHERE id = $1", &[&user_id])
        .await?;
    tx.commit().await?;
    crate::integrations::emit(
        &state.pool,
        tenant_id,
        "user.erased",
        json!({ "user_id": user_id }),
    )
    .await;
    db::audit(
        &state.pool,
        tenant_id,
        None,
        "privacy.user_erased",
        json!({ "user_id": user_id }),
    )
    .await;
    Ok(true)
}

#[derive(Deserialize)]
struct EraseForm {
    #[serde(default)]
    confirm: String,
}

async fn erase(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
    Form(form): Form<EraseForm>,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    if id == user.id {
        return Err(AppError::BadRequest(
            crate::i18n::t("privacy.err_self").into(),
        ));
    }
    if form.confirm != "on" {
        return Err(AppError::BadRequest(
            crate::i18n::t("privacy.err_confirm").into(),
        ));
    }
    let active: Option<bool> = state
        .pool
        .get()
        .await?
        .query_opt(
            "SELECT is_active FROM users WHERE id = $1 AND tenant_id = $2",
            &[&id, &tenant.id],
        )
        .await?
        .map(|r| r.get(0));
    match active {
        None => return Err(AppError::NotFound),
        Some(true) => {
            return Err(AppError::BadRequest(
                crate::i18n::t("privacy.err_active").into(),
            ))
        }
        Some(false) => {}
    }
    erase_user(&state, tenant.id, id).await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "admin.user_erased",
        json!({ "user_id": id }),
    )
    .await;
    Ok(Redirect::to("/admin/users").into_response())
}

/// Export des données d'un compte (droit d'accès), en JSON.
async fn export(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    let client = state.pool.get().await?;
    let profile = client
        .query_opt(
            "SELECT json_build_object('id', id, 'email', email, 'name', name, 'department', department, \
                    'role', role, 'phone', phone, 'active', is_active, 'mfa', totp_enabled, \
                    'created_at', created_at, 'deactivated_at', deactivated_at) \
             FROM users WHERE id = $1 AND tenant_id = $2",
            &[&id, &tenant.id],
        )
        .await?
        .ok_or(AppError::NotFound)?;
    let list = |sql: &'static str| {
        let client = &client;
        async move {
            let rows = client.query(sql, &[&id]).await?;
            AppResult::Ok(
                rows.iter()
                    .map(|r| r.get::<_, Value>(0))
                    .collect::<Vec<_>>(),
            )
        }
    };
    let body = json!({
        "generated_at": chrono_now(),
        "tenant": tenant.name,
        "profile": profile.get::<_, Value>(0),
        "training": list("SELECT json_build_object('course', c.title, 'completed_at', p.completed_at, 'best_score', p.best_score) \
                          FROM course_progress p JOIN courses c ON c.id = p.course_id WHERE p.user_id = $1").await?,
        "assignments": list("SELECT json_build_object('course', c.title, 'reason', a.reason, 'due_at', a.due_at, 'completed_at', a.completed_at) \
                             FROM course_assignments a JOIN courses c ON c.id = a.course_id WHERE a.user_id = $1").await?,
        "external_training": list("SELECT json_build_object('title', title, 'source', source, 'score', score, 'completed_at', completed_at) \
                                   FROM external_completions WHERE user_id = $1").await?,
        "simulations": list("SELECT json_build_object('campaign', c.name, 'sent_at', t.sent_at, 'opened_at', t.opened_at, \
                                    'clicked_at', t.clicked_at, 'reported_at', t.reported_at) \
                             FROM phishing_targets t JOIN phishing_campaigns c ON c.id = t.campaign_id WHERE t.user_id = $1").await?,
        "points": list("SELECT json_build_object('reason', reason, 'points', points, 'created_at', created_at) \
                        FROM user_points WHERE user_id = $1 ORDER BY created_at").await?,
        "badges": list("SELECT json_build_object('badge', badge, 'earned_at', earned_at) FROM user_badges WHERE user_id = $1").await?,
        "certificates": list("SELECT json_build_object('code', code, 'issued_at', issued_at) FROM certificates WHERE user_id = $1").await?,
        "audit_log": list("SELECT json_build_object('action', action, 'at', created_at, 'details', detail) \
                           FROM audit_log WHERE user_id = $1 ORDER BY created_at DESC LIMIT 1000").await?,
    });
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "admin.user_exported",
        json!({ "user_id": id }),
    )
    .await;
    let mut res = Json(body).into_response();
    if let Ok(v) = format!("attachment; filename=\"donnees-{id}.json\"").parse() {
        res.headers_mut().insert(header::CONTENT_DISPOSITION, v);
    }
    Ok(res)
}

fn chrono_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

static LAST_PURGE: AtomicU64 = AtomicU64::new(0);

/// Purge selon les règles de chaque espace ; au plus une fois par heure
/// (`PURGE_INTERVAL_SECONDS`).
pub async fn purge(state: &AppState, force: bool) -> anyhow::Result<()> {
    let now = chrono_now();
    let every: u64 = std::env::var("PURGE_INTERVAL_SECONDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3600);
    if !force && now.saturating_sub(LAST_PURGE.load(Ordering::Relaxed)) < every {
        return Ok(());
    }
    LAST_PURGE.store(now, Ordering::Relaxed);
    let client = state.pool.get().await?;
    let due = client
        .query(
            "SELECT u.tenant_id, u.id FROM users u JOIN tenants t ON t.id = u.tenant_id \
             WHERE t.erase_inactive_months IS NOT NULL AND NOT u.is_active \
               AND u.deactivated_at < now() - make_interval(months => t.erase_inactive_months) \
             LIMIT 500",
            &[],
        )
        .await?;
    for r in &due {
        erase_user(state, r.get(0), r.get(1))
            .await
            .map_err(|e| anyhow::anyhow!("effacement : {e:?}"))?;
    }
    let logs = client
        .execute(
            "DELETE FROM audit_log a USING tenants t WHERE t.id = a.tenant_id \
             AND t.log_retention_months IS NOT NULL \
             AND a.created_at < now() - make_interval(months => t.log_retention_months)",
            &[],
        )
        .await?;
    let events = client
        .execute(
            "DELETE FROM events e USING tenants t WHERE t.id = e.tenant_id \
             AND t.log_retention_months IS NOT NULL \
             AND e.created_at < now() - make_interval(months => t.log_retention_months)",
            &[],
        )
        .await?;
    let reports = client
        .execute(
            "DELETE FROM suspicious_reports r USING tenants t WHERE t.id = r.tenant_id \
             AND t.log_retention_months IS NOT NULL \
             AND r.created_at < now() - make_interval(months => t.log_retention_months)",
            &[],
        )
        .await?;
    client
        .execute("DELETE FROM sessions WHERE expires_at < now()", &[])
        .await?;
    if !due.is_empty() || logs + events + reports > 0 {
        tracing::info!(erased = due.len(), logs, events, reports, "purge RGPD");
    }
    Ok(())
}
