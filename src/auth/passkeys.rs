// SPDX-License-Identifier: Apache-2.0
//! Passkeys : enregistrement depuis la page de double authentification, et
//! connexion par passkey à la place du code TOTP. Les passkeys complètent le
//! TOTP (exigé pour en ajouter une), qui reste le socle avec les codes de
//! secours.

use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Redirect, Response},
    routing::post,
    Extension, Json, Router,
};
use axum_extra::extract::CookieJar;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::{session, webauthn, CurrentUser, PendingMfa};
use crate::security::throttle;
use crate::{db, error::AppResult, state::AppState, tenant::Tenant, AppError};

/// Passkeys par compte, au plus.
const MAX_PASSKEYS: i64 = 10;
const MAX_FAILURES: i64 = 5;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/account/passkeys/options", post(register_options))
        .route("/account/passkeys", post(register))
        .route("/account/passkeys/:id/delete", post(delete))
        .route("/login/mfa/passkey/options", post(login_options))
        .route("/login/mfa/passkey", post(login))
}

/// Domaine (rpId) et origine attendus, d'après l'hôte de la requête.
fn relying_party(state: &AppState, headers: &HeaderMap) -> AppResult<(String, String)> {
    let host = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .filter(|h| {
            !h.is_empty()
                && h.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-.:[]".contains(&b))
        })
        .ok_or_else(|| AppError::BadRequest("Hôte invalide.".into()))?;
    let rp_id = if host.starts_with('[') {
        host.split(']')
            .next()
            .unwrap_or(host)
            .trim_start_matches('[')
            .to_string()
    } else {
        host.split(':').next().unwrap_or(host).to_string()
    };
    let scheme = if state.config.secure_cookies {
        "https"
    } else {
        "http"
    };
    Ok((rp_id, format!("{scheme}://{host}")))
}

async fn new_challenge(state: &AppState, user_id: Uuid, purpose: &str) -> AppResult<Vec<u8>> {
    use rand::RngCore;
    let mut c = vec![0u8; 32];
    rand::thread_rng().fill_bytes(&mut c);
    let client = state.pool.get().await?;
    client
        .execute(
            "DELETE FROM webauthn_challenges WHERE expires_at < now()",
            &[],
        )
        .await?;
    client
        .execute(
            "INSERT INTO webauthn_challenges (challenge, user_id, purpose, expires_at) \
             VALUES ($1, $2, $3, now() + interval '5 minutes')",
            &[&c, &user_id, &purpose],
        )
        .await?;
    Ok(c)
}

/// Consomme le défi renvoyé par le navigateur (usage unique).
async fn take_challenge(
    state: &AppState,
    client_data: &[u8],
    user_id: Uuid,
    purpose: &str,
) -> AppResult<Option<Vec<u8>>> {
    let Some(c) = serde_json::from_slice::<serde_json::Value>(client_data)
        .ok()
        .and_then(|v| v["challenge"].as_str().map(str::to_string))
        .and_then(|s| webauthn::unb64(&s).ok())
    else {
        return Ok(None);
    };
    let n = state
        .pool
        .get()
        .await?
        .execute(
            "DELETE FROM webauthn_challenges WHERE challenge = $1 AND user_id = $2 AND purpose = $3 \
             AND expires_at > now()",
            &[&c, &user_id, &purpose],
        )
        .await?;
    Ok((n == 1).then_some(c))
}

fn json_error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

// --- Enregistrement ---------------------------------------------------------------

async fn register_options(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    user: CurrentUser,
) -> AppResult<Response> {
    if !user.totp_enabled {
        return Ok(json_error(
            StatusCode::BAD_REQUEST,
            crate::i18n::t("passkey.mfa_first"),
        ));
    }
    let (rp_id, _) = relying_party(&state, &headers)?;
    let client = state.pool.get().await?;
    let existing: Vec<String> = client
        .query(
            "SELECT credential_id FROM passkeys WHERE user_id = $1",
            &[&user.id],
        )
        .await?
        .iter()
        .map(|r| webauthn::b64(&r.get::<_, Vec<u8>>(0)))
        .collect();
    if existing.len() as i64 >= MAX_PASSKEYS {
        return Ok(json_error(
            StatusCode::BAD_REQUEST,
            crate::i18n::t("passkey.max"),
        ));
    }
    let challenge = new_challenge(&state, user.id, "register").await?;
    Ok(Json(json!({
        "challenge": webauthn::b64(&challenge),
        "rp": { "id": rp_id, "name": tenant.name },
        "user": { "id": webauthn::b64(user.id.as_bytes()), "name": user.email, "displayName": user.name },
        "pubKeyCredParams": [
            { "type": "public-key", "alg": webauthn::ALG_ES256 },
            { "type": "public-key", "alg": webauthn::ALG_RS256 }
        ],
        "authenticatorSelection": { "userVerification": "required", "residentKey": "preferred" },
        "attestation": "none",
        "timeout": 120000,
        "excludeCredentials": existing.iter().map(|id| json!({ "type": "public-key", "id": id })).collect::<Vec<_>>(),
    }))
    .into_response())
}

#[derive(Deserialize)]
struct RegisterBody {
    name: String,
    #[serde(rename = "clientDataJSON")]
    client_data: String,
    #[serde(rename = "attestationObject")]
    attestation: String,
}

async fn register(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    user: CurrentUser,
    Json(body): Json<RegisterBody>,
) -> AppResult<Response> {
    if !user.totp_enabled {
        return Ok(json_error(
            StatusCode::BAD_REQUEST,
            crate::i18n::t("passkey.mfa_first"),
        ));
    }
    let (rp_id, origin) = relying_party(&state, &headers)?;
    let (Ok(client_data), Ok(attestation)) = (
        webauthn::unb64(&body.client_data),
        webauthn::unb64(&body.attestation),
    ) else {
        return Ok(json_error(
            StatusCode::BAD_REQUEST,
            crate::i18n::t("passkey.unreadable"),
        ));
    };
    let Some(challenge) = take_challenge(&state, &client_data, user.id, "register").await? else {
        return Ok(json_error(
            StatusCode::BAD_REQUEST,
            crate::i18n::t("passkey.expired"),
        ));
    };
    let reg = match webauthn::verify_registration(
        &client_data,
        &attestation,
        &challenge,
        &origin,
        &rp_id,
    ) {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(error = %e, "passkey refusée");
            return Ok(json_error(
                StatusCode::BAD_REQUEST,
                &crate::i18n::t1("passkey.refused_detail", "detail", &e),
            ));
        }
    };
    let name: String = body
        .name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(60)
        .collect();
    let name = if name.is_empty() {
        "Passkey".to_string()
    } else {
        name
    };
    let inserted = state
        .pool
        .get()
        .await?
        .execute(
            "INSERT INTO passkeys (user_id, credential_id, cose_key, sign_count, rp_id, name) \
             VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (credential_id) DO NOTHING",
            &[
                &user.id,
                &reg.credential_id,
                &reg.cose_key,
                &(reg.sign_count as i64),
                &rp_id,
                &name,
            ],
        )
        .await?;
    if inserted == 0 {
        return Ok(json_error(
            StatusCode::CONFLICT,
            crate::i18n::t("passkey.exists"),
        ));
    }
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "auth.passkey_added",
        json!({ "name": name }),
    )
    .await;
    Ok(Json(json!({ "ok": true })).into_response())
}

async fn delete(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> AppResult<Response> {
    let n = state
        .pool
        .get()
        .await?
        .execute(
            "DELETE FROM passkeys WHERE id = $1 AND user_id = $2",
            &[&id, &user.id],
        )
        .await?;
    if n == 0 {
        return Err(AppError::NotFound);
    }
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "auth.passkey_removed",
        json!({}),
    )
    .await;
    Ok(Redirect::to("/account/mfa").into_response())
}

/// Passkeys d'un compte, pour la page de double authentification.
pub struct PasskeyRow {
    pub id: String,
    pub name: String,
    pub created: String,
    pub last_used: String,
}

pub async fn list(state: &AppState, user_id: Uuid) -> AppResult<Vec<PasskeyRow>> {
    Ok(state
        .pool
        .get()
        .await?
        .query(
            "SELECT id, name, to_char(created_at, 'DD/MM/YYYY'), COALESCE(to_char(last_used_at, 'DD/MM/YYYY'), 'jamais') \
             FROM passkeys WHERE user_id = $1 ORDER BY created_at",
            &[&user_id],
        )
        .await?
        .iter()
        .map(|r| PasskeyRow {
            id: r.get::<_, Uuid>(0).to_string(),
            name: r.get(1),
            created: r.get(2),
            last_used: r.get(3),
        })
        .collect())
}

pub async fn count(state: &AppState, user_id: Uuid) -> AppResult<i64> {
    Ok(state
        .pool
        .get()
        .await?
        .query_one(
            "SELECT count(*) FROM passkeys WHERE user_id = $1",
            &[&user_id],
        )
        .await?
        .get(0))
}

// --- Connexion --------------------------------------------------------------------

async fn login_options(
    State(state): State<AppState>,
    headers: HeaderMap,
    pending: PendingMfa,
) -> AppResult<Response> {
    let (rp_id, _) = relying_party(&state, &headers)?;
    let ids: Vec<String> = state
        .pool
        .get()
        .await?
        .query(
            "SELECT credential_id FROM passkeys WHERE user_id = $1 AND rp_id = $2",
            &[&pending.user.id, &rp_id],
        )
        .await?
        .iter()
        .map(|r| webauthn::b64(&r.get::<_, Vec<u8>>(0)))
        .collect();
    if ids.is_empty() {
        return Ok(json_error(
            StatusCode::NOT_FOUND,
            crate::i18n::t("passkey.none"),
        ));
    }
    let challenge = new_challenge(&state, pending.user.id, "login").await?;
    Ok(Json(json!({
        "challenge": webauthn::b64(&challenge),
        "rpId": rp_id,
        "userVerification": "required",
        "timeout": 120000,
        "allowCredentials": ids.iter().map(|id| json!({ "type": "public-key", "id": id })).collect::<Vec<_>>(),
    }))
    .into_response())
}

#[derive(Deserialize)]
struct LoginBody {
    id: String,
    #[serde(rename = "clientDataJSON")]
    client_data: String,
    #[serde(rename = "authenticatorData")]
    authenticator_data: String,
    signature: String,
}

async fn login(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    jar: CookieJar,
    pending: PendingMfa,
    Json(body): Json<LoginBody>,
) -> AppResult<Response> {
    let key = format!("mfa:{}", pending.user.id);
    if throttle::exceeded(&state.pool, &key, MAX_FAILURES).await? {
        session::destroy_by_hash(&state.pool, &pending.token_hash).await?;
        let jar = jar.remove(session::removal_cookie(state.config.secure_cookies));
        return Ok((
            jar,
            json_error(
                StatusCode::TOO_MANY_REQUESTS,
                crate::i18n::t("passkey.throttled"),
            ),
        )
            .into_response());
    }
    let (rp_id, origin) = relying_party(&state, &headers)?;
    let decoded = (
        webauthn::unb64(&body.id),
        webauthn::unb64(&body.client_data),
        webauthn::unb64(&body.authenticator_data),
        webauthn::unb64(&body.signature),
    );
    let (Ok(cred_id), Ok(client_data), Ok(auth_data), Ok(signature)) = decoded else {
        return Ok(json_error(
            StatusCode::BAD_REQUEST,
            crate::i18n::t("passkey.unreadable"),
        ));
    };
    let fail = |msg: &str| json_error(StatusCode::UNAUTHORIZED, msg);
    let Some(challenge) = take_challenge(&state, &client_data, pending.user.id, "login").await?
    else {
        throttle::record(&state.pool, &key).await?;
        return Ok(fail(crate::i18n::t("passkey.expired")));
    };
    let client = state.pool.get().await?;
    let Some(row) = client
        .query_opt(
            "SELECT id, cose_key, sign_count FROM passkeys WHERE credential_id = $1 AND user_id = $2 AND rp_id = $3",
            &[&cred_id, &pending.user.id, &rp_id],
        )
        .await?
    else {
        throttle::record(&state.pool, &key).await?;
        return Ok(fail(crate::i18n::t("passkey.unknown")));
    };
    let stored = row.get::<_, i64>("sign_count").clamp(0, u32::MAX as i64) as u32;
    let count = match webauthn::verify_assertion(
        &row.get::<_, Vec<u8>>("cose_key"),
        stored,
        &client_data,
        &auth_data,
        &signature,
        &challenge,
        &origin,
        &rp_id,
    ) {
        Ok(c) => c,
        Err(e) => {
            throttle::record(&state.pool, &key).await?;
            db::audit(
                &state.pool,
                tenant.id,
                Some(pending.user.id),
                "auth.mfa_failed",
                json!({ "via": "passkey", "reason": e.to_string() }),
            )
            .await;
            return Ok(fail(crate::i18n::t("passkey.refused")));
        }
    };
    client
        .execute(
            "UPDATE passkeys SET sign_count = $2, last_used_at = now() WHERE id = $1",
            &[&row.get::<_, Uuid>("id"), &(count as i64)],
        )
        .await?;
    throttle::clear(&state.pool, &key).await?;
    session::destroy_by_hash(&state.pool, &pending.token_hash).await?;
    let token = session::create(
        &state.pool,
        pending.user.id,
        tenant.id,
        true,
        state.config.session_ttl_hours,
    )
    .await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(pending.user.id),
        "auth.mfa_verified",
        json!({ "via": "passkey" }),
    )
    .await;
    let jar = jar.add(session::cookie(token, state.config.secure_cookies));
    Ok((jar, Json(json!({ "redirect": "/" }))).into_response())
}
