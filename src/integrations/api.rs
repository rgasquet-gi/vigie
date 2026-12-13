// SPDX-License-Identifier: Apache-2.0
//! API REST v1, authentifiée par jeton porteur propre à l'espace.
//!
//! Lecture : utilisateurs, modules, progression, campagnes, indicateurs,
//! événements (curseur `after`, pour un SIEM). Écriture (jeton « écriture ») :
//! affectation de modules. Réponses JSON ; erreurs `{"error": "…"}`.

use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{
    auth::session::hash_token,
    error::AppResult,
    modules::dashboard,
    security::{throttle, ClientIp},
    state::AppState,
    tenant::Tenant,
};

const MAX_AUTH_FAILURES_PER_IP: i64 = 30;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/me", get(me))
        .route("/api/v1/users", get(users))
        .route("/api/v1/courses", get(courses))
        .route("/api/v1/progress", get(progress))
        .route("/api/v1/campaigns", get(campaigns))
        .route("/api/v1/campaigns/:id", get(campaign))
        .route("/api/v1/stats", get(stats))
        .route("/api/v1/events", get(events))
        .route("/api/v1/assignments", post(assign))
        .route("/api/v1/external-completions", post(external_completion))
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

struct Token {
    label: String,
    can_write: bool,
}

async fn authorize(
    state: &AppState,
    tenant: &Tenant,
    headers: &HeaderMap,
    ip: &str,
) -> AppResult<Result<Token, Response>> {
    let ip_key = format!("api-ip:{ip}");
    if throttle::exceeded(&state.pool, &ip_key, MAX_AUTH_FAILURES_PER_IP).await? {
        return Ok(Err(error(
            StatusCode::TOO_MANY_REQUESTS,
            "Trop d'échecs d'authentification.",
        )));
    }
    let authorization = headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok());
    // Satellite : signature HMAC de son secret, s'il est actif pour l'espace.
    if let Some(h) = authorization.filter(|h| h.starts_with("Extension ")) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if let Some(ext) = crate::extensions::verify_api_auth(h, &tenant.slug, now)
            .filter(|e| tenant.has_module(&e.module))
        {
            return Ok(Ok(Token {
                label: format!("satellite {}", ext.slug),
                can_write: true,
            }));
        }
    }
    let token = authorization
        .and_then(|h| h.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|t| t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit()));
    if let Some(t) = token {
        let client = state.pool.get().await?;
        if let Some(r) = client
            .query_opt(
                "UPDATE api_tokens SET last_used_at = now() WHERE token_hash = $1 AND tenant_id = $2 \
                 RETURNING label, can_write",
                &[&hash_token(t), &tenant.id],
            )
            .await?
        {
            return Ok(Ok(Token {
                label: r.get(0),
                can_write: r.get(1),
            }));
        }
    }
    throttle::record(&state.pool, &ip_key).await?;
    Ok(Err(error(
        StatusCode::UNAUTHORIZED,
        "Jeton d'API absent ou invalide.",
    )))
}

macro_rules! guard {
    ($state:expr, $tenant:expr, $headers:expr, $ip:expr) => {
        match authorize(&$state, &$tenant, &$headers, &$ip).await? {
            Ok(t) => t,
            Err(resp) => return Ok(resp),
        }
    };
}

#[derive(Deserialize)]
struct Page {
    #[serde(default, deserialize_with = "number")]
    limit: Option<i64>,
    #[serde(default, deserialize_with = "number")]
    offset: Option<i64>,
}

/// Entier d'une requête : avec `#[serde(flatten)]`, serde_urlencoded transmet
/// les valeurs sous forme de texte.
fn number<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Raw {
        Int(i64),
        Text(String),
    }
    match Option::<Raw>::deserialize(d)? {
        None => Ok(None),
        Some(Raw::Int(n)) => Ok(Some(n)),
        Some(Raw::Text(t)) if t.trim().is_empty() => Ok(None),
        Some(Raw::Text(t)) => t
            .trim()
            .parse()
            .map(Some)
            .map_err(|_| serde::de::Error::custom("entier attendu")),
    }
}

impl Page {
    fn bounds(&self) -> (i64, i64) {
        (
            self.limit.unwrap_or(100).clamp(1, 500),
            self.offset.unwrap_or(0).max(0),
        )
    }
}

async fn me(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
) -> AppResult<Response> {
    let token = guard!(state, tenant, headers, ip);
    Ok(Json(json!({
        "tenant": { "slug": tenant.slug, "name": tenant.name },
        "token": { "label": token.label, "write": token.can_write },
    }))
    .into_response())
}

#[derive(Deserialize)]
struct UsersQuery {
    department: Option<String>,
    #[serde(flatten)]
    page: Page,
}

async fn users(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Query(q): Query<UsersQuery>,
) -> AppResult<Response> {
    guard!(state, tenant, headers, ip);
    let (limit, offset) = q.page.bounds();
    let client = state.pool.get().await?;
    let rows = client
        .query(
            "SELECT id, email, name, department, role, is_active, totp_enabled, phone, \
                    (password_hash IS NULL AND external_id IS NULL) AS pending, \
                    to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS created_at \
             FROM users WHERE tenant_id = $1 AND ($2::text IS NULL OR department = $2) \
             ORDER BY created_at, id LIMIT $3 OFFSET $4",
            &[&tenant.id, &q.department, &limit, &offset],
        )
        .await?;
    let data: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<_, Uuid>("id"),
                "email": r.get::<_, String>("email"),
                "name": r.get::<_, String>("name"),
                "department": r.get::<_, String>("department"),
                "role": r.get::<_, String>("role"),
                "phone": r.get::<_, Option<String>>("phone"),
                "active": r.get::<_, bool>("is_active"),
                "mfa": r.get::<_, bool>("totp_enabled"),
                "invited": r.get::<_, bool>("pending"),
                "created_at": r.get::<_, String>("created_at"),
            })
        })
        .collect();
    Ok(Json(json!({ "data": data, "limit": limit, "offset": offset })).into_response())
}

async fn courses(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
) -> AppResult<Response> {
    guard!(state, tenant, headers, ip);
    if !tenant.has_module("formation") {
        return Ok(error(
            StatusCode::NOT_FOUND,
            "Module « formation » inactif.",
        ));
    }
    let client = state.pool.get().await?;
    let data: Vec<Value> = client
        .query(
            "SELECT c.id, c.title, c.summary, c.duration_minutes, (c.tenant_id IS NULL) AS catalog, \
                    (SELECT count(*) FROM quiz_questions q WHERE q.course_id = c.id) AS questions \
             FROM courses c WHERE c.published AND course_visible(c.tenant_id, c.id, $1) \
             ORDER BY c.position, c.title",
            &[&tenant.id],
        )
        .await?
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<_, Uuid>("id"),
                "title": r.get::<_, String>("title"),
                "summary": r.get::<_, String>("summary"),
                "duration_minutes": r.get::<_, i32>("duration_minutes"),
                "catalog": r.get::<_, bool>("catalog"),
                "questions": r.get::<_, i64>("questions"),
            })
        })
        .collect();
    Ok(Json(json!({ "data": data })).into_response())
}

#[derive(Deserialize)]
struct ProgressQuery {
    user_id: Option<Uuid>,
    #[serde(flatten)]
    page: Page,
}

async fn progress(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Query(q): Query<ProgressQuery>,
) -> AppResult<Response> {
    guard!(state, tenant, headers, ip);
    if !tenant.has_module("formation") {
        return Ok(error(
            StatusCode::NOT_FOUND,
            "Module « formation » inactif.",
        ));
    }
    let (limit, offset) = q.page.bounds();
    let client = state.pool.get().await?;
    let data: Vec<Value> = client
        .query(
            "SELECT p.user_id, p.course_id, p.best_score, p.attempts, \
                    to_char(p.completed_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS completed_at \
             FROM course_progress p JOIN users u ON u.id = p.user_id \
             WHERE u.tenant_id = $1 AND ($2::uuid IS NULL OR p.user_id = $2) \
             ORDER BY p.updated_at, p.user_id, p.course_id LIMIT $3 OFFSET $4",
            &[&tenant.id, &q.user_id, &limit, &offset],
        )
        .await?
        .iter()
        .map(|r| {
            json!({
                "user_id": r.get::<_, Uuid>("user_id"),
                "course_id": r.get::<_, Uuid>("course_id"),
                "best_score": r.get::<_, i32>("best_score"),
                "attempts": r.get::<_, i32>("attempts"),
                "completed_at": r.get::<_, Option<String>>("completed_at"),
            })
        })
        .collect();
    Ok(Json(json!({ "data": data, "limit": limit, "offset": offset })).into_response())
}

fn campaign_json(r: &tokio_postgres::Row) -> Value {
    json!({
        "id": r.get::<_, Uuid>("id"),
        "name": r.get::<_, String>("name"),
        "status": r.get::<_, String>("status"),
        "template": r.get::<_, String>("template"),
        "launched_at": r.get::<_, Option<String>>("launched_at"),
        "targets": r.get::<_, i64>("targets"),
        "sent": r.get::<_, i64>("sent"),
        "opened": r.get::<_, i64>("opened"),
        "clicked": r.get::<_, i64>("clicked"),
        "reported": r.get::<_, i64>("reported"),
    })
}

const CAMPAIGN_SQL: &str = "SELECT c.id, c.name, c.status, tpl.name AS template, \
        to_char(c.launched_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') AS launched_at, \
        count(t.id) AS targets, count(t.sent_at) AS sent, count(t.opened_at) AS opened, \
        count(t.clicked_at) AS clicked, count(t.reported_at) AS reported \
     FROM phishing_campaigns c JOIN phishing_templates tpl ON tpl.id = c.template_id \
     LEFT JOIN phishing_targets t ON t.campaign_id = c.id WHERE c.tenant_id = $1";

async fn campaigns(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
) -> AppResult<Response> {
    guard!(state, tenant, headers, ip);
    if !tenant.has_module("simulations") {
        return Ok(error(
            StatusCode::NOT_FOUND,
            "Module « simulations » inactif.",
        ));
    }
    let client = state.pool.get().await?;
    let data: Vec<Value> = client
        .query(
            &format!("{CAMPAIGN_SQL} GROUP BY c.id, tpl.name ORDER BY c.created_at DESC"),
            &[&tenant.id],
        )
        .await?
        .iter()
        .map(campaign_json)
        .collect();
    Ok(Json(json!({ "data": data })).into_response())
}

async fn campaign(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path(id): Path<String>,
) -> AppResult<Response> {
    guard!(state, tenant, headers, ip);
    let Ok(id) = Uuid::parse_str(&id) else {
        return Ok(error(StatusCode::NOT_FOUND, "Campagne introuvable."));
    };
    if !tenant.has_module("simulations") {
        return Ok(error(
            StatusCode::NOT_FOUND,
            "Module « simulations » inactif.",
        ));
    }
    let client = state.pool.get().await?;
    Ok(
        match client
            .query_opt(
                &format!("{CAMPAIGN_SQL} AND c.id = $2 GROUP BY c.id, tpl.name"),
                &[&tenant.id, &id],
            )
            .await?
        {
            Some(r) => Json(json!({ "data": campaign_json(&r) })).into_response(),
            None => error(StatusCode::NOT_FOUND, "Campagne introuvable."),
        },
    )
}

async fn stats(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
) -> AppResult<Response> {
    guard!(state, tenant, headers, ip);
    let data: Vec<Value> = dashboard::compute(&state, tenant.id)
        .await?
        .iter()
        .map(|s| {
            json!({
                "department": s.department,
                "users": s.users,
                "completion": s.completion,
                "average_score": s.avg_score,
                "simulations_sent": s.phishing_sent,
                "click_rate": s.click_rate,
                "report_rate": s.report_rate,
                "risk": s.risk(),
            })
        })
        .collect();
    Ok(Json(json!({ "data": data })).into_response())
}

#[derive(Deserialize)]
struct EventsQuery {
    after: Option<i64>,
    limit: Option<i64>,
    #[serde(rename = "type")]
    event_type: Option<String>,
}

/// Événements par ordre croissant ; repartir de `next_after` pour la suite.
async fn events(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Query(q): Query<EventsQuery>,
) -> AppResult<Response> {
    guard!(state, tenant, headers, ip);
    let after = q.after.unwrap_or(0);
    let limit = q.limit.unwrap_or(100).clamp(1, 1000);
    let client = state.pool.get().await?;
    let data: Vec<Value> = client
        .query(
            "SELECT id, type, payload, \
                    to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at \
             FROM events WHERE tenant_id = $1 AND id > $2 AND ($3::text IS NULL OR type = $3) \
             ORDER BY id LIMIT $4",
            &[&tenant.id, &after, &q.event_type, &limit],
        )
        .await?
        .iter()
        .map(|r| {
            json!({
                "id": r.get::<_, i64>("id"),
                "type": r.get::<_, String>("type"),
                "created_at": r.get::<_, String>("created_at"),
                "data": r.get::<_, Value>("payload"),
            })
        })
        .collect();
    let next = data.last().and_then(|e| e["id"].as_i64()).unwrap_or(after);
    Ok(Json(json!({ "data": data, "next_after": next })).into_response())
}

#[derive(Deserialize)]
struct AssignBody {
    course_id: Uuid,
    #[serde(default)]
    department: Option<String>,
    #[serde(default)]
    user_ids: Option<Vec<Uuid>>,
    #[serde(default)]
    days: Option<i32>,
}

#[derive(Deserialize)]
struct ExternalBody {
    user_id: Uuid,
    source: String,
    reference: String,
    title: String,
    score: Option<f32>,
}

/// Formation suivie hors de Vigie (paquet SCORM, plateforme tierce).
async fn external_completion(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    body: Option<Json<ExternalBody>>,
) -> AppResult<Response> {
    let token = guard!(state, tenant, headers, ip);
    if !token.can_write {
        return Ok(error(
            StatusCode::FORBIDDEN,
            "Ce jeton est en lecture seule.",
        ));
    }
    let Some(Json(b)) = body else {
        return Ok(error(
            StatusCode::BAD_REQUEST,
            "Corps JSON attendu : {\"user_id\", \"source\", \"reference\", \"title\", \"score\"}.",
        ));
    };
    let clean = |s: &str, max: usize| -> String {
        s.trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(max)
            .collect()
    };
    let (source, reference, title) = (
        clean(&b.source, 40),
        clean(&b.reference, 200),
        clean(&b.title, 200),
    );
    if source.is_empty() || reference.is_empty() || title.is_empty() {
        return Ok(error(
            StatusCode::BAD_REQUEST,
            "source, reference et title sont requis.",
        ));
    }
    if b.score.is_some_and(|s| !(0.0..=100.0).contains(&s)) {
        return Ok(error(StatusCode::BAD_REQUEST, "score : entre 0 et 100."));
    }
    let client = state.pool.get().await?;
    let n = client
        .execute(
            "INSERT INTO external_completions (tenant_id, user_id, source, reference, title, score) \
             SELECT $1, u.id, $3, $4, $5, $6 FROM users u WHERE u.id = $2 AND u.tenant_id = $1 \
             ON CONFLICT (tenant_id, user_id, source, reference) \
             DO UPDATE SET title = $5, score = GREATEST(external_completions.score, $6)",
            &[&tenant.id, &b.user_id, &source, &reference, &title, &b.score],
        )
        .await?;
    if n == 0 {
        return Ok(error(StatusCode::NOT_FOUND, "Utilisateur introuvable."));
    }
    crate::db::audit(
        &state.pool,
        tenant.id,
        Some(b.user_id),
        "api.external_completion",
        serde_json::json!({ "source": source, "reference": reference, "via": token.label }),
    )
    .await;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({ "recorded": true })),
    )
        .into_response())
}

async fn assign(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    body: Option<Json<AssignBody>>,
) -> AppResult<Response> {
    let token = guard!(state, tenant, headers, ip);
    if !token.can_write {
        return Ok(error(
            StatusCode::FORBIDDEN,
            "Ce jeton est en lecture seule.",
        ));
    }
    if !tenant.has_module("formation") {
        return Ok(error(
            StatusCode::NOT_FOUND,
            "Module « formation » inactif.",
        ));
    }
    let Some(Json(b)) = body else {
        return Ok(error(
            StatusCode::BAD_REQUEST,
            "Corps JSON attendu : {\"course_id\", \"department\" ou \"user_ids\", \"days\"}.",
        ));
    };
    let days = b.days.unwrap_or(14);
    if !(1..=180).contains(&days) {
        return Ok(error(StatusCode::BAD_REQUEST, "days : entre 1 et 180."));
    }
    let client = state.pool.get().await?;
    let visible = client
        .query_opt(
            "SELECT 1 FROM courses WHERE id = $1 AND published AND course_visible(tenant_id, id, $2)",
            &[&b.course_id, &tenant.id],
        )
        .await?
        .is_some();
    if !visible {
        return Ok(error(StatusCode::NOT_FOUND, "Module introuvable."));
    }
    let department = b.department.filter(|d| !d.trim().is_empty());
    let rows = client
        .query(
            "INSERT INTO course_assignments (tenant_id, user_id, course_id, reason, due_at) \
             SELECT $1, u.id, $2, 'manual', now() + make_interval(days => $3) FROM users u \
             WHERE u.tenant_id = $1 AND u.is_active \
               AND ($4::text IS NULL OR u.department = $4) \
               AND ($5::uuid[] IS NULL OR u.id = ANY($5)) \
               AND NOT EXISTS (SELECT 1 FROM course_progress p WHERE p.user_id = u.id \
                               AND p.course_id = $2 AND p.completed_at IS NOT NULL) \
             ON CONFLICT DO NOTHING RETURNING user_id",
            &[&tenant.id, &b.course_id, &days, &department, &b.user_ids],
        )
        .await?;
    let assigned: Vec<Uuid> = rows.iter().map(|r| r.get(0)).collect();
    for uid in &assigned {
        super::emit(
            &state.pool,
            tenant.id,
            "assignment.created",
            json!({ "user_id": uid, "course_id": b.course_id, "via": "api" }),
        )
        .await;
    }
    crate::db::audit(
        &state.pool,
        tenant.id,
        None,
        "api.assignments_created",
        json!({ "token": token.label, "course_id": b.course_id, "count": assigned.len() }),
    )
    .await;
    Ok((StatusCode::CREATED, Json(json!({ "assigned": assigned }))).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(q: &str) -> Option<UsersQuery> {
        let uri: axum::http::Uri = format!("/api/v1/users?{q}").parse().unwrap();
        Query::<UsersQuery>::try_from_uri(&uri)
            .ok()
            .map(|Query(q)| q)
    }

    #[test]
    fn pagination_with_filters() {
        let q = parse("department=Finance&limit=500&offset=20").unwrap();
        assert_eq!(q.page.bounds(), (500, 20));
        assert_eq!(parse("limit=").unwrap().page.bounds(), (100, 0));
        assert!(parse("limit=beaucoup").is_none());
    }
}
