// SPDX-License-Identifier: Apache-2.0
//! Administration → Intégrations : jetons d'API et webhooks.

use askama::Template;
use axum::{
    extract::{Path, State},
    routing::{get, post},
    Extension, Form, Router,
};
use serde::Deserialize;
use uuid::Uuid;

use super::{webhooks, EVENT_TYPES};
use crate::{
    auth::{require_admin, session, CurrentUser},
    db,
    error::AppResult,
    state::AppState,
    tenant::Tenant,
    views::{Brand, UserView},
    AppError,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/admin/integrations", get(page))
        .route("/admin/integrations/tokens", post(token_create))
        .route("/admin/integrations/tokens/revoke", post(token_revoke))
        .route("/admin/integrations/webhooks", post(webhook_create))
        .route(
            "/admin/integrations/webhooks/:id/delete",
            post(webhook_delete),
        )
        .route("/admin/integrations/webhooks/:id/test", post(webhook_test))
        .route(
            "/admin/integrations/webhooks/:id/retry",
            post(webhook_retry),
        )
}

pub struct TokenRow {
    pub prefix: String,
    pub label: String,
    pub write: bool,
    pub last_used: String,
}

pub struct WebhookRow {
    pub id: String,
    pub url: String,
    pub format: String,
    pub events: String,
    pub delivered: i64,
    pub pending: i64,
    pub failed: i64,
    pub last_error: Option<String>,
}

pub struct EventOption {
    pub code: &'static str,
    pub label: &'static str,
}

#[derive(Template)]
#[template(path = "admin/integrations.html")]
struct PageTpl {
    brand: Brand,
    user: Option<UserView>,
    api_base: String,
    tokens: Vec<TokenRow>,
    webhooks: Vec<WebhookRow>,
    events: Vec<EventOption>,
    secret_once: Option<(String, String)>,
    message: Option<String>,
    error: Option<String>,
}

async fn page_tpl(
    state: &AppState,
    tenant: &Tenant,
    user: &CurrentUser,
    headers: &axum::http::HeaderMap,
    secret_once: Option<(String, String)>,
    message: Option<String>,
    error: Option<String>,
) -> AppResult<PageTpl> {
    let client = state.pool.get().await?;
    let tokens = client
        .query(
            "SELECT token_hash, label, can_write, \
                    COALESCE(to_char(last_used_at AT TIME ZONE $2, 'DD/MM/YYYY HH24:MI'), 'jamais') AS last_used \
             FROM api_tokens WHERE tenant_id = $1 ORDER BY created_at",
            &[&tenant.id, &state.config.default_timezone],
        )
        .await?
        .iter()
        .map(|r| TokenRow {
            prefix: r.get::<_, String>("token_hash")[..12].to_string(),
            label: r.get("label"),
            write: r.get("can_write"),
            last_used: r.get("last_used"),
        })
        .collect();
    let webhooks = client
        .query(
            "SELECT w.id, w.url, w.format, w.event_types, \
                    count(d.id) FILTER (WHERE d.delivered_at IS NOT NULL) AS delivered, \
                    count(d.id) FILTER (WHERE d.delivered_at IS NULL AND d.attempts < 6) AS pending, \
                    count(d.id) FILTER (WHERE d.delivered_at IS NULL AND d.attempts >= 6) AS failed, \
                    (SELECT d2.last_error FROM webhook_deliveries d2 WHERE d2.webhook_id = w.id \
                       AND d2.delivered_at IS NULL AND d2.last_error IS NOT NULL ORDER BY d2.id DESC LIMIT 1) AS last_error \
             FROM webhooks w LEFT JOIN webhook_deliveries d ON d.webhook_id = w.id \
             WHERE w.tenant_id = $1 GROUP BY w.id ORDER BY w.created_at",
            &[&tenant.id],
        )
        .await?
        .iter()
        .map(|r| {
            let types: Vec<String> = r.get("event_types");
            WebhookRow {
                id: r.get::<_, Uuid>("id").to_string(),
                url: r.get("url"),
                format: if r.get::<_, String>("format") == "splunk_hec" {
                    "Splunk HEC".into()
                } else {
                    crate::i18n::t("integ.signed").into()
                },
                events: if types.is_empty() {
                    crate::i18n::t("integ.all").into()
                } else {
                    types.join(", ")
                },
                delivered: r.get("delivered"),
                pending: r.get("pending"),
                failed: r.get("failed"),
                last_error: r.get("last_error"),
            }
        })
        .collect();
    Ok(PageTpl {
        brand: tenant.brand(),
        user: Some(user.view(tenant)),
        api_base: crate::auth::sso::redirect_uri(&state.config, headers)
            .replace("/sso/callback", "/api/v1"),
        tokens,
        webhooks,
        events: EVENT_TYPES
            .iter()
            .map(|(code, _)| EventOption {
                code,
                label: crate::i18n::t_static(&format!("event.{code}")),
            })
            .collect(),
        secret_once,
        message,
        error,
    })
}

async fn page(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    headers: axum::http::HeaderMap,
) -> AppResult<PageTpl> {
    require_admin(&user, &state)?;
    page_tpl(&state, &tenant, &user, &headers, None, None, None).await
}

#[derive(Deserialize)]
struct TokenForm {
    #[serde(default)]
    label: String,
    #[serde(default)]
    write: Option<String>,
}

async fn token_create(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    headers: axum::http::HeaderMap,
    Form(form): Form<TokenForm>,
) -> AppResult<PageTpl> {
    require_admin(&user, &state)?;
    let label: String = form.label.trim().chars().take(80).collect();
    let label = if label.is_empty() {
        "API".to_string()
    } else {
        label
    };
    let write = form.write.as_deref() == Some("on");
    let token = session::new_token();
    let client = state.pool.get().await?;
    client
        .execute(
            "INSERT INTO api_tokens (token_hash, tenant_id, label, can_write) VALUES ($1, $2, $3, $4)",
            &[&session::hash_token(&token), &tenant.id, &label, &write],
        )
        .await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "admin.api_token_created",
        serde_json::json!({ "label": label, "write": write }),
    )
    .await;
    page_tpl(
        &state,
        &tenant,
        &user,
        &headers,
        Some((crate::i18n::t("integ.api_token").into(), token)),
        None,
        None,
    )
    .await
}

#[derive(Deserialize)]
struct RevokeForm {
    prefix: String,
}

async fn token_revoke(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    headers: axum::http::HeaderMap,
    Form(form): Form<RevokeForm>,
) -> AppResult<PageTpl> {
    require_admin(&user, &state)?;
    if form.prefix.len() != 12 || !form.prefix.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::NotFound);
    }
    let client = state.pool.get().await?;
    let n = client
        .execute(
            "DELETE FROM api_tokens WHERE tenant_id = $1 AND left(token_hash, 12) = $2",
            &[&tenant.id, &form.prefix],
        )
        .await?;
    if n == 0 {
        return Err(AppError::NotFound);
    }
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "admin.api_token_revoked",
        serde_json::json!({ "prefix": form.prefix }),
    )
    .await;
    page_tpl(
        &state,
        &tenant,
        &user,
        &headers,
        None,
        Some(crate::i18n::t("sso.revoked").into()),
        None,
    )
    .await
}

async fn webhook_create(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    headers: axum::http::HeaderMap,
    body: String,
) -> AppResult<PageTpl> {
    require_admin(&user, &state)?;
    // Formulaire à valeurs multiples (cases « event »).
    let pairs: Vec<(String, String)> = form_urlencoded(&body);
    let get = |k: &str| {
        pairs
            .iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.trim().to_string())
            .unwrap_or_default()
    };
    let url = get("url");
    let format = if get("format") == "splunk_hec" {
        "splunk_hec"
    } else {
        "vigie"
    };
    let types: Vec<String> = pairs
        .iter()
        .filter(|(k, _)| k == "event")
        .map(|(_, v)| v.clone())
        .filter(|v| EVENT_TYPES.iter().any(|(c, _)| c == v))
        .collect();
    let fail = |e: String| page_tpl(&state, &tenant, &user, &headers, None, None, Some(e));
    if url.len() > 500 {
        return fail(crate::i18n::t("integ.err_long").into()).await;
    }
    if let Err(e) = webhooks::check_url(&state, &url).await {
        return fail(e).await;
    }
    let (secret, shown) = if format == "splunk_hec" {
        let hec = get("hec_token");
        if hec.is_empty() || hec.len() > 200 || hec.contains(char::is_whitespace) {
            return fail(crate::i18n::t("integ.err_hec").into()).await;
        }
        (hec, None)
    } else {
        let s = session::new_token();
        (
            s.clone(),
            Some((crate::i18n::t("integ.secret").to_string(), s)),
        )
    };
    let client = state.pool.get().await?;
    client
        .execute(
            "INSERT INTO webhooks (tenant_id, url, format, secret, event_types) VALUES ($1, $2, $3, $4, $5)",
            &[
                &tenant.id,
                &url,
                &format,
                &crate::crypto::seal("webhooks.secret", &secret),
                &types,
            ],
        )
        .await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "admin.webhook_created",
        serde_json::json!({ "url": url, "format": format, "events": types }),
    )
    .await;
    page_tpl(
        &state,
        &tenant,
        &user,
        &headers,
        shown,
        Some(crate::i18n::t("integ.saved").into()),
        None,
    )
    .await
}

fn form_urlencoded(body: &str) -> Vec<(String, String)> {
    body.split('&')
        .filter_map(|pair| {
            let (k, v) = pair.split_once('=')?;
            let decode = |s: &str| -> String {
                let s = s.replace('+', " ");
                let mut out = Vec::with_capacity(s.len());
                let b = s.as_bytes();
                let mut i = 0;
                while i < b.len() {
                    if b[i] == b'%' && i + 2 < b.len() {
                        if let Ok(x) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                            out.push(x);
                            i += 3;
                            continue;
                        }
                    }
                    out.push(b[i]);
                    i += 1;
                }
                String::from_utf8_lossy(&out).into_owned()
            };
            Some((decode(k), decode(v)))
        })
        .collect()
}

async fn owned(state: &AppState, tenant: &Tenant, id: Uuid) -> AppResult<()> {
    let client = state.pool.get().await?;
    client
        .query_opt(
            "SELECT 1 FROM webhooks WHERE id = $1 AND tenant_id = $2",
            &[&id, &tenant.id],
        )
        .await?
        .ok_or(AppError::NotFound)?;
    Ok(())
}

async fn webhook_delete(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    headers: axum::http::HeaderMap,
    Path(id): Path<Uuid>,
) -> AppResult<PageTpl> {
    require_admin(&user, &state)?;
    owned(&state, &tenant, id).await?;
    let client = state.pool.get().await?;
    client
        .execute("DELETE FROM webhooks WHERE id = $1", &[&id])
        .await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "admin.webhook_deleted",
        serde_json::json!({ "webhook_id": id }),
    )
    .await;
    page_tpl(
        &state,
        &tenant,
        &user,
        &headers,
        None,
        Some(crate::i18n::t("integ.deleted").into()),
        None,
    )
    .await
}

/// Envoie un événement « webhook.test » à ce seul webhook.
async fn webhook_test(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    headers: axum::http::HeaderMap,
    Path(id): Path<Uuid>,
) -> AppResult<PageTpl> {
    require_admin(&user, &state)?;
    owned(&state, &tenant, id).await?;
    let client = state.pool.get().await?;
    let event: i64 = client
        .query_one(
            "INSERT INTO events (tenant_id, type, payload) VALUES ($1, 'webhook.test', $2) RETURNING id",
            &[&tenant.id, &serde_json::json!({ "message": "Test de livraison depuis Vigie" })],
        )
        .await?
        .get(0);
    client
        .execute(
            "INSERT INTO webhook_deliveries (webhook_id, event_id) VALUES ($1, $2)",
            &[&id, &event],
        )
        .await?;
    drop(client);
    webhooks::deliver_due(&state).await?;
    page_tpl(
        &state,
        &tenant,
        &user,
        &headers,
        None,
        Some(crate::i18n::t("integ.test_sent").into()),
        None,
    )
    .await
}

async fn webhook_retry(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    headers: axum::http::HeaderMap,
    Path(id): Path<Uuid>,
) -> AppResult<PageTpl> {
    require_admin(&user, &state)?;
    let n = webhooks::retry_now(&state, tenant.id, id).await?;
    page_tpl(
        &state,
        &tenant,
        &user,
        &headers,
        None,
        Some(crate::i18n::t1("integ.retried", "n", n)),
        None,
    )
    .await
}
