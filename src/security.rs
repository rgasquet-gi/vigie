// SPDX-License-Identifier: Apache-2.0
//! Protections transverses : en-têtes de sécurité (V6, V8), refus des
//! requêtes d'écriture intersites (V5), limitation des tentatives (V2, V3)
//! et adresse du client.

use std::net::SocketAddr;

use axum::{
    async_trait,
    extract::{ConnectInfo, FromRequestParts, Request, State},
    http::{
        header::{self, HeaderName, HeaderValue},
        request::Parts,
        Method,
    },
    middleware::Next,
    response::Response,
};
use deadpool_postgres::Pool;

use crate::{error::AppResult, state::AppState, AppError};

/// Politique CSP : aucune ressource tierce, aucun script ni style en ligne.
/// Les logos sont hébergés par Vigie (`/brand/logo`).
const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; \
                   font-src 'self'; connect-src 'self'; form-action 'self'; frame-ancestors 'none'; \
                   base-uri 'none'; manifest-src 'self'; media-src 'self'";
/// Variante pour `ALLOW_EXTERNAL_LOGOS=true` : logos en HTTPS sur d'autres sites.
const CSP_EXTERNAL_LOGOS: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' https:; \
                   font-src 'self'; connect-src 'self'; form-action 'self'; frame-ancestors 'none'; \
                   base-uri 'none'; manifest-src 'self'; media-src 'self'";

/// Politique de sécurité du contenu par défaut de l'instance.
pub fn base_csp(config: &crate::config::Config) -> &'static str {
    if config.allow_external_logos {
        CSP_EXTERNAL_LOGOS
    } else {
        CSP
    }
}

pub async fn security_headers(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    // Une réponse qui fixe sa propre politique (logo SVG en « sandbox ») la garde.
    if !h.contains_key(header::CONTENT_SECURITY_POLICY) {
        let csp = base_csp(&state.config);
        h.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(csp),
        );
    }
    // Seule la page du complément Outlook se laisse afficher dans Outlook :
    // sa politique `frame-ancestors` remplace alors X-Frame-Options.
    let framable = h
        .get(header::CONTENT_SECURITY_POLICY)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("frame-ancestors https://"));
    if !framable {
        h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    }
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    // Pas de Referer vers d'autres sites : les liens de suivi des simulations
    // contiennent un jeton. « same-origin » et non « no-referrer » : avec ce
    // dernier, les navigateurs envoient « Origin: null » sur les formulaires,
    // que la protection intersite refuse.
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    h.insert(
        HeaderName::from_static("permissions-policy"),
        HeaderValue::from_static("camera=(), microphone=(), geolocation=(), payment=(), usb=()"),
    );
    h.insert(
        HeaderName::from_static("cross-origin-opener-policy"),
        HeaderValue::from_static("same-origin"),
    );
    // « credentialless » plutôt que « require-corp » : les logos des espaces
    // peuvent encore être hébergés ailleurs (ALLOW_EXTERNAL_LOGOS). Pas de CORP global : les webmails doivent
    // pouvoir charger le pixel de suivi des simulations.
    h.insert(
        HeaderName::from_static("cross-origin-embedder-policy"),
        HeaderValue::from_static("credentialless"),
    );
    if state.config.secure_cookies {
        h.insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000; includeSubDomains"),
        );
    }
    res
}

/// Refuse les requêtes d'écriture émises depuis un autre site, y compris un
/// sous-domaine voisin (que `SameSite=Lax` ne bloque pas).
pub async fn same_origin_writes(req: Request, next: Next) -> Result<Response, AppError> {
    if matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS) {
        return Ok(next.run(req).await);
    }
    // Chemins publics d'un satellite (retour d'un fournisseur SAML…) : la
    // passerelle n'y transmet ni identité ni cookie, l'origine importe peu.
    if is_public_satellite_path(req.uri().path()) {
        return Ok(next.run(req).await);
    }
    let headers = req.headers();
    if let Some(site) = headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()) {
        if site != "same-origin" && site != "none" {
            tracing::warn!(site, path = %req.uri().path(), "requête intersite refusée");
            return Err(AppError::Forbidden);
        }
    }
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        let host = headers
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        if !origin_matches_host(origin, host) {
            tracing::warn!(origin, host, path = %req.uri().path(), "origine étrangère refusée");
            return Err(AppError::Forbidden);
        }
    }
    Ok(next.run(req).await)
}

/// `/m/<slug>/public/…`
pub fn is_public_satellite_path(path: &str) -> bool {
    path.strip_prefix("/m/")
        .and_then(|r| r.split_once('/'))
        .is_some_and(|(slug, rest)| {
            !slug.is_empty() && (rest == "public" || rest.starts_with("public/"))
        })
}

/// `https://exemple.fr:8443` correspond-il à l'en-tête Host `exemple.fr:8443` ?
pub fn origin_matches_host(origin: &str, host: &str) -> bool {
    let authority = origin.split_once("://").map(|(_, rest)| rest).unwrap_or("");
    !authority.is_empty() && !host.is_empty() && authority.eq_ignore_ascii_case(host)
}

/// Adresse du client : X-Forwarded-For (premier saut) derrière un proxy de
/// confiance, sinon l'adresse de la connexion.
pub struct ClientIp(pub String);

#[async_trait]
impl FromRequestParts<AppState> for ClientIp {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        if state.config.trust_proxy_headers {
            if let Some(ip) = parts
                .headers
                .get("x-forwarded-for")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.split(',').next())
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
            {
                return Ok(ClientIp(ip));
            }
        }
        let ip = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|c| c.0.ip().to_string())
            .unwrap_or_else(|| "inconnue".into());
        Ok(ClientIp(ip))
    }
}

/// Limitation des tentatives, partagée entre réplicas (stockée en base).
pub mod throttle {
    use super::*;

    /// Fenêtre d'observation des échecs, en minutes.
    pub const WINDOW_MINUTES: i32 = 15;

    pub async fn exceeded(pool: &Pool, key: &str, max: i64) -> AppResult<bool> {
        let client = pool.get().await?;
        let row = client
            .query_one(
                "SELECT count(*) FROM auth_throttle \
                 WHERE key = $1 AND created_at > now() - make_interval(mins => $2)",
                &[&key, &WINDOW_MINUTES],
            )
            .await?;
        Ok(row.get::<_, i64>(0) >= max)
    }

    pub async fn record(pool: &Pool, key: &str) -> AppResult<()> {
        let client = pool.get().await?;
        client
            .execute("INSERT INTO auth_throttle (key) VALUES ($1)", &[&key])
            .await?;
        // Ménage opportuniste.
        client
            .execute(
                "DELETE FROM auth_throttle WHERE created_at < now() - interval '1 day'",
                &[],
            )
            .await?;
        Ok(())
    }

    pub async fn clear(pool: &Pool, key: &str) -> AppResult<()> {
        let client = pool.get().await?;
        client
            .execute("DELETE FROM auth_throttle WHERE key = $1", &[&key])
            .await?;
        Ok(())
    }
}

/// Comparaison en temps constant de deux chaînes.
pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_satellite_paths() {
        assert!(is_public_satellite_path("/m/saml/public/acs"));
        assert!(is_public_satellite_path("/m/saml/public"));
        assert!(!is_public_satellite_path("/m/saml/publicx"));
        assert!(!is_public_satellite_path("/m/saml/admin"));
        assert!(!is_public_satellite_path("/m//public/acs"));
        assert!(!is_public_satellite_path("/login"));
    }

    #[test]
    fn origin_checks() {
        assert!(origin_matches_host(
            "https://securite.acme.fr",
            "securite.acme.fr"
        ));
        assert!(origin_matches_host(
            "http://localhost:8080",
            "localhost:8080"
        ));
        assert!(!origin_matches_host(
            "https://autre.acme.fr",
            "securite.acme.fr"
        ));
        assert!(!origin_matches_host("null", "securite.acme.fr"));
        assert!(!origin_matches_host(
            "https://securite.acme.fr.attaquant.example",
            "securite.acme.fr"
        ));
    }

    #[test]
    fn constant_time_comparison() {
        assert!(constant_time_eq("abc", "abc"));
        assert!(!constant_time_eq("abc", "abd"));
        assert!(!constant_time_eq("abc", "abcd"));
    }
}
