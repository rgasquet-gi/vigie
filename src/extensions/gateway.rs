// SPDX-License-Identifier: Apache-2.0
//! Passerelle `/m/<slug>/…` vers les modules satellites.
//!
//! Vigie authentifie la personne, vérifie que le satellite est actif pour
//! l'espace et que son rôle y donne accès, puis relaie la requête en ajoutant
//! un jeton d'identité signé. Les cookies et l'en-tête `Authorization` ne sont
//! jamais transmis ; la réponse ne peut ni poser de cookie ni rediriger hors
//! de `/m/<slug>/`.

use std::sync::OnceLock;

use askama::Template;
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri},
    response::{IntoResponse, Redirect, Response},
    routing::any,
    Extension as Ext, Router,
};
use openidconnect::reqwest;

use super::{find, identity_token, Extension};
use crate::{
    auth::CurrentUser,
    error::AppResult,
    state::AppState,
    tenant::Tenant,
    views::{Brand, UserView},
    AppError,
};

/// Taille maximale d'une réponse de satellite.
const MAX_RESPONSE: usize = 20 * 1024 * 1024;

/// En-têtes de requête transmis au satellite.
const REQUEST_HEADERS: [HeaderName; 7] = [
    header::ACCEPT,
    header::ACCEPT_LANGUAGE,
    header::CONTENT_TYPE,
    header::IF_NONE_MATCH,
    header::IF_MODIFIED_SINCE,
    header::RANGE,
    header::USER_AGENT,
];

/// En-têtes de réponse renvoyés au navigateur.
const RESPONSE_HEADERS: [HeaderName; 8] = [
    header::CONTENT_TYPE,
    header::CACHE_CONTROL,
    header::ETAG,
    header::LAST_MODIFIED,
    header::CONTENT_DISPOSITION,
    header::CONTENT_RANGE,
    header::ACCEPT_RANGES,
    header::CONTENT_LANGUAGE,
];

pub fn routes() -> Router<AppState> {
    // Limite de corps : la plus grande des limites déclarées (contrôlée
    // ensuite satellite par satellite).
    let limit = super::registry()
        .iter()
        .map(|e| e.max_body)
        .max()
        .unwrap_or(0)
        .max(2 * 1024 * 1024);
    Router::new()
        .route("/m/:slug", any(relay_root))
        .route("/m/:slug/", any(relay_root))
        .route("/m/:slug/*rest", any(relay_path))
        .layer(axum::extract::DefaultBodyLimit::max(limit))
}

fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::ClientBuilder::new()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(20))
            // Les satellites sont des services internes : pas de mandataire.
            .no_proxy()
            .build()
            .expect("client HTTP des satellites")
    })
}

/// Client partagé avec la livraison des événements.
pub fn http() -> &'static reqwest::Client {
    client()
}

#[derive(Template)]
#[template(path = "extension_page.html")]
struct PageTpl {
    brand: Brand,
    user: Option<UserView>,
    title: String,
    body: String,
}

#[allow(clippy::too_many_arguments)]
async fn relay_root(
    state: State<AppState>,
    tenant: Ext<Tenant>,
    user: Option<CurrentUser>,
    Path(slug): Path<String>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<Response> {
    relay(state, tenant, user, slug, method, uri, headers, body).await
}

#[allow(clippy::too_many_arguments)]
async fn relay_path(
    state: State<AppState>,
    tenant: Ext<Tenant>,
    user: Option<CurrentUser>,
    Path((slug, _)): Path<(String, String)>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<Response> {
    relay(state, tenant, user, slug, method, uri, headers, body).await
}

/// Chemin relayé (sans le préfixe `/m/<slug>`), tel que reçu : `/`, `/campagnes?x=1`…
/// Refuse les segments `.` et `..`, même encodés.
pub fn upstream_path(uri: &Uri, slug: &str) -> Option<String> {
    let path = uri.path().strip_prefix(&format!("/m/{slug}"))?;
    let path = if path.is_empty() { "/" } else { path };
    if !path.starts_with('/') {
        return None;
    }
    let bad = path.split('/').any(|seg| {
        let s = seg.to_ascii_lowercase().replace("%2e", ".");
        s == "." || s == ".." || s.contains("%2f") || s.contains("%5c") || s.contains('\\')
    });
    if bad {
        return None;
    }
    Some(match uri.query() {
        Some(q) => format!("{path}?{q}"),
        None => path.to_string(),
    })
}

/// Une redirection du satellite reste sous `/m/<slug>/` ; sinon elle est ramenée à sa racine.
pub fn safe_location(location: &str, ext: &Extension) -> String {
    let prefix = format!("/m/{}", ext.slug);
    // Un fournisseur de connexion rend la main au pont de connexion de Vigie.
    let bridge = format!("/sso/bridge/{}?", ext.slug);
    // Il renvoie aussi le navigateur vers le fournisseur d'identité (https).
    if ext.login_label.is_some()
        && (location.starts_with(&bridge) || location.starts_with("https://"))
        && !location.contains(['\\', '#', ' '])
        && !location.starts_with(&ext.url)
    {
        return location.to_string();
    }
    let local = if let Some(rest) = location.strip_prefix(&ext.url) {
        format!("{prefix}{rest}")
    } else {
        location.to_string()
    };
    let ok = (local == prefix
        || local.starts_with(&format!("{prefix}/"))
        || local.starts_with(&format!("{prefix}?")))
        && !local.contains("//")
        && !local.contains('\\');
    if ok {
        local
    } else {
        format!("{prefix}/")
    }
}

fn identity(tenant: &Tenant, user: &CurrentUser, ext: &Extension) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    identity_token(
        ext,
        &serde_json::json!({
            "ext": ext.slug,
            "iat": now,
            "exp": now + 60,
            "tenant": { "id": tenant.id, "slug": tenant.slug, "name": tenant.name },
            "user": {
                "id": user.id,
                "email": user.email,
                "name": user.name,
                "role": user.role,
                "department": user.department,
            },
        }),
    )
}

#[allow(clippy::too_many_arguments)]
async fn relay(
    State(state): State<AppState>,
    Ext(tenant): Ext<Tenant>,
    user: Option<CurrentUser>,
    slug: String,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<Response> {
    let ext = find(&slug).ok_or(AppError::NotFound)?;
    if !tenant.has_module(&ext.module) {
        return Err(AppError::NotFound);
    }
    let path = upstream_path(&uri, &slug).ok_or(AppError::NotFound)?;
    if body.len() > ext.max_body {
        return Ok((
            StatusCode::PAYLOAD_TOO_LARGE,
            "Envoi trop volumineux pour ce module.",
        )
            .into_response());
    }
    let public = path == "/public" || path.starts_with("/public/") || path.starts_with("/public?");
    let user = if public {
        None
    } else {
        match user {
            None => return Ok(Redirect::to("/login").into_response()),
            Some(u) if !ext.allows(&u.role) => return Err(AppError::Forbidden),
            Some(u) => {
                // Comme dans le cœur : la double authentification est exigée
                // des responsables et des administrateurs.
                if u.is_manager_or_admin() {
                    crate::auth::require_mfa_if_privileged(&u, &state)?;
                }
                Some(u)
            }
        }
    };

    let mut request = client().request(method, format!("{}{path}", ext.url));
    for name in REQUEST_HEADERS.iter() {
        if let Some(v) = headers.get(name) {
            request = request.header(name, v);
        }
    }
    request = request
        .header("X-Vigie-Tenant", &tenant.slug)
        .header("X-Vigie-Extension", &ext.slug)
        .header("X-Forwarded-Prefix", format!("/m/{}", ext.slug))
        // Adresse publique de l'espace, pour les liens envoyés (e-mail, SMS).
        .header(
            "X-Vigie-Base-Url",
            crate::tenant::public_base_url(&state.pool, &state.config, tenant.id).await?,
        );
    if let Some(u) = &user {
        request = request.header("X-Vigie-Identity", identity(&tenant, u, ext));
    }
    // Fournisseur de connexion : nonce lié au navigateur, vérifié par le pont.
    let login_nonce = (public
        && ext.login_label.is_some()
        && (path == "/public/login" || path.starts_with("/public/login?")))
    .then(crate::auth::session::new_token);
    if let Some(n) = &login_nonce {
        request = request.header("X-Vigie-Login-Nonce", n);
    }
    let mut resp = match request.body(body).send().await {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(slug = %ext.slug, error = %e.without_url(), "satellite injoignable");
            return Ok((
                StatusCode::BAD_GATEWAY,
                format!("Le module « {} » ne répond pas pour le moment.", ext.name),
            )
                .into_response());
        }
    };

    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let upstream = resp.headers().clone();
    let mut data = Vec::new();
    loop {
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                if data.len() + chunk.len() > MAX_RESPONSE {
                    return Ok((
                        StatusCode::BAD_GATEWAY,
                        "Réponse du module trop volumineuse.",
                    )
                        .into_response());
                }
                data.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(_) => {
                return Ok(
                    (StatusCode::BAD_GATEWAY, "Réponse du module interrompue.").into_response()
                )
            }
        }
    }

    let is_html = upstream
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("text/html"));
    let fragment = upstream
        .get("x-vigie-layout")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("fragment"));
    if fragment && is_html && status.is_success() {
        let title = upstream
            .get("x-vigie-title")
            .and_then(|v| v.to_str().ok())
            .map(|t| t.chars().take(80).collect())
            .unwrap_or_else(|| ext.name.clone());
        let page = PageTpl {
            brand: tenant.brand(),
            user: user.as_ref().map(|u| u.view(&tenant)),
            title,
            body: String::from_utf8_lossy(&data).into_owned(),
        };
        let mut res = (status, page).into_response();
        if !ext.frame_origins.is_empty() {
            let csp = format!(
                "{}; frame-src {}",
                crate::security::base_csp(&state.config),
                ext.frame_origins.join(" ")
            );
            if let Ok(v) = HeaderValue::from_str(&csp) {
                res.headers_mut().insert(header::CONTENT_SECURITY_POLICY, v);
            }
        }
        return Ok(res);
    }

    let mut out = Response::builder().status(status);
    for name in RESPONSE_HEADERS.iter() {
        if let Some(v) = upstream.get(name) {
            out = out.header(name, v);
        }
    }
    if let Some(loc) = upstream.get(header::LOCATION).and_then(|v| v.to_str().ok()) {
        if let Ok(v) = HeaderValue::from_str(&safe_location(loc, ext)) {
            out = out.header(header::LOCATION, v);
        }
    }
    if let Some(n) = login_nonce {
        let cookie = format!(
            "{}={n}; Path=/sso/bridge; Max-Age=600; HttpOnly; SameSite=Lax{}",
            super::bridge::NONCE_COOKIE,
            if state.config.secure_cookies {
                "; Secure"
            } else {
                ""
            }
        );
        if let Ok(v) = HeaderValue::from_str(&cookie) {
            out = out.header(header::SET_COOKIE, v);
        }
    }
    out.body(axum::body::Body::from(data))
        .map_err(|e| AppError::Internal(e.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ext() -> Extension {
        super::super::parse(
            r#"[{"slug":"sms","name":"SMS","url":"http://sms:8000"}]"#,
            |_| Some("0123456789abcdef0123456789abcdef".into()),
        )
        .unwrap()
        .remove(0)
    }

    #[test]
    fn paths() {
        let p = |s: &str| upstream_path(&s.parse::<Uri>().unwrap(), "sms");
        assert_eq!(p("/m/sms").as_deref(), Some("/"));
        assert_eq!(p("/m/sms/campagnes?x=1").as_deref(), Some("/campagnes?x=1"));
        assert_eq!(p("/m/sms/a/../b"), None);
        assert_eq!(p("/m/sms/a/%2E%2e/b"), None);
        assert_eq!(p("/m/sms/a%2Fb"), None);
        assert_eq!(p("/m/smsx/a"), None);
    }

    #[test]
    fn locations() {
        let e = ext();
        assert_eq!(safe_location("/m/sms/ok", &e), "/m/sms/ok");
        assert_eq!(safe_location("http://sms:8000/liste", &e), "/m/sms/liste");
        assert_eq!(safe_location("https://ailleurs.example/", &e), "/m/sms/");
        assert_eq!(safe_location("/admin/users", &e), "/m/sms/");
        assert_eq!(safe_location("/m/sms//ailleurs.example", &e), "/m/sms/");
        assert_eq!(safe_location("/m/smsx", &e), "/m/sms/");
        // Fournisseur de connexion : pont et fournisseur d'identité seulement.
        let mut l = e.clone();
        l.login_label = Some("SAML".into());
        assert_eq!(
            safe_location("https://idp.example/sso?x=1", &l),
            "https://idp.example/sso?x=1"
        );
        assert_eq!(
            safe_location("/sso/bridge/sms?t=a.b", &l),
            "/sso/bridge/sms?t=a.b"
        );
        assert_eq!(safe_location("/sso/bridge/autre?t=a.b", &l), "/m/sms/");
        assert_eq!(safe_location("http://idp.example/", &l), "/m/sms/");
        assert_eq!(safe_location("/sso/bridge/sms?t=a.b", &e), "/m/sms/");
    }
}
