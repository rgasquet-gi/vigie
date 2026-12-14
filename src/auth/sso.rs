// SPDX-License-Identifier: Apache-2.0
//! Authentification unique OpenID Connect, configurée par espace.
//!
//! Flux « authorization code » avec PKCE (S256), `state` lié au navigateur par
//! un cookie et `nonce` vérifié dans le jeton d'identité. La signature, l'émetteur,
//! l'audience et l'expiration du jeton sont contrôlés par `openidconnect`.
//!
//! Le serveur contacte l'émetteur configuré par l'administrateur de l'espace :
//! pour éviter qu'il serve à sonder le réseau interne (SSRF), seuls les
//! émetteurs en HTTPS sur des adresses publiques sont acceptés par défaut, et
//! les redirections HTTP ne sont pas suivies.

use std::net::IpAddr;

use axum::{
    extract::{Query, State},
    http::{header, HeaderMap},
    response::{IntoResponse, Redirect, Response},
    routing::get,
    Extension, Router,
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use openidconnect::{
    core::{CoreAuthenticationFlow, CoreClient, CoreProviderMetadata},
    reqwest, AuthorizationCode, ClientId, ClientSecret, CsrfToken, IssuerUrl, Nonce,
    PkceCodeChallenge, PkceCodeVerifier, RedirectUrl, Scope, TokenResponse,
};
use serde::Deserialize;
use uuid::Uuid;

use super::session;
use crate::{config::Config, db, error::AppResult, state::AppState, tenant::Tenant, AppError};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/sso/login", get(start))
        .route("/sso/callback", get(callback))
}

const STATE_TTL_MINUTES: i32 = 10;

/// Configuration SSO d'un espace.
#[derive(Clone, Debug)]
pub struct SsoConfig {
    pub enabled: bool,
    pub issuer: String,
    pub client_id: String,
    pub client_secret: String,
    pub allowed_domains: String,
    pub auto_create: bool,
    pub button_label: String,
}

pub async fn load(state: &AppState, tenant_id: Uuid) -> AppResult<Option<SsoConfig>> {
    let client = state.pool.get().await?;
    let row = client
        .query_opt(
            "SELECT enabled, issuer, client_id, client_secret, allowed_domains, auto_create, button_label \
             FROM tenant_sso WHERE tenant_id = $1",
            &[&tenant_id],
        )
        .await?;
    let Some(r) = row else {
        return Ok(None);
    };
    let client_secret = crate::crypto::open("tenant_sso.client_secret", r.get("client_secret"))?;
    Ok(Some(SsoConfig {
        enabled: r.get("enabled"),
        issuer: r.get("issuer"),
        client_id: r.get("client_id"),
        client_secret,
        allowed_domains: r.get("allowed_domains"),
        auto_create: r.get("auto_create"),
        button_label: r.get("button_label"),
    }))
}

/// Libellé du bouton de connexion, si le SSO est actif pour l'espace.
pub async fn button_label(state: &AppState, tenant_id: Uuid) -> AppResult<Option<String>> {
    Ok(load(state, tenant_id)
        .await?
        .filter(|c| c.enabled)
        .map(|c| c.button_label))
}

// --- Garde-fous réseau ---------------------------------------------------------

/// Adresse interdite comme cible d'un appel sortant : boucle locale, réseaux
/// privés, lien local (dont 169.254.169.254, métadonnées des clouds), etc.
pub fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                // 100.64.0.0/10 (CGNAT) et 0.0.0.0/8
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0xC0) == 64)
                || v4.octets()[0] == 0
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_private(IpAddr::V4(v4));
            }
            let seg = v6.segments();
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (seg[0] & 0xfe00) == 0xfc00 // unique local
                || (seg[0] & 0xffc0) == 0xfe80 // lien local
        }
    }
}

/// Vérifie qu'une URL appelée par le serveur est acceptable (fournisseur OIDC).
pub async fn check_outbound_url(config: &Config, url: &str) -> Result<(), String> {
    check_url(
        url,
        config.oidc_allow_http,
        config.oidc_allow_private_networks,
        "OIDC_ALLOW_PRIVATE_NETWORKS",
    )
    .await
}

/// Contrôle commun des appels sortants (SSO, webhooks) : HTTPS, pas
/// d'identifiants dans l'URL, pas d'adresse privée sauf autorisation.
pub async fn check_url(
    url: &str,
    allow_http: bool,
    allow_private: bool,
    setting: &str,
) -> Result<(), String> {
    let parsed = reqwest::Url::parse(url).map_err(|_| format!("URL invalide : {url}"))?;
    match parsed.scheme() {
        "https" => {}
        "http" if allow_http => {}
        _ => return Err(format!("{url} : seul HTTPS est accepté.")),
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(format!("{url} : identifiants interdits dans l'URL."));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| format!("{url} : hôte manquant."))?;
    let port = parsed.port_or_known_default().unwrap_or(443);
    let addrs: Vec<IpAddr> = tokio::net::lookup_host((host.trim_matches(['[', ']']), port))
        .await
        .map_err(|_| format!("{host} : nom introuvable."))?
        .map(|a| a.ip())
        .collect();
    if addrs.is_empty() {
        return Err(format!("{host} : nom introuvable."));
    }
    if !allow_private && addrs.iter().any(|ip| is_private(*ip)) {
        return Err(format!(
            "{host} pointe vers une adresse privée : refusé ({setting}=true pour un service interne)."
        ));
    }
    Ok(())
}

pub fn http_client() -> Result<reqwest::Client, String> {
    reqwest::ClientBuilder::new()
        // Une redirection pourrait mener vers le réseau interne.
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| format!("client HTTP : {e}"))
}

/// Découvre le fournisseur et vérifie chacune de ses adresses.
pub async fn discover(config: &Config, issuer: &str) -> Result<CoreProviderMetadata, String> {
    check_outbound_url(config, issuer).await?;
    let issuer_url =
        IssuerUrl::new(issuer.to_string()).map_err(|_| "Émetteur invalide.".to_string())?;
    let metadata = CoreProviderMetadata::discover_async(issuer_url, &http_client()?)
        .await
        .map_err(|e| format!("Découverte OIDC impossible pour {issuer} : {e}"))?;
    let token_url = metadata
        .token_endpoint()
        .ok_or("Le fournisseur n'annonce pas de point d'échange de jeton.")?
        .url()
        .to_string();
    check_outbound_url(config, &token_url).await?;
    check_outbound_url(config, metadata.jwks_uri().url().as_str()).await?;
    Ok(metadata)
}

// --- Flux de connexion ---------------------------------------------------------

fn state_cookie_name(secure: bool) -> &'static str {
    if secure {
        "__Host-vigie_sso"
    } else {
        "vigie_sso"
    }
}

/// Adresse de retour, sur le domaine par lequel la personne est arrivée.
pub fn redirect_uri(config: &Config, headers: &HeaderMap) -> String {
    let host = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("localhost");
    let scheme = if config.secure_cookies {
        "https"
    } else {
        "http"
    };
    format!("{scheme}://{host}/sso/callback")
}

pub fn login_error(message: &str) -> Response {
    // Le message est repris sur la page de connexion (texte fixe, échappé).
    let code = match message {
        "domain" => "domaine",
        "unknown" => "inconnu",
        "unverified" => "non-verifie",
        "disabled" => "desactive",
        _ => "echec",
    };
    Redirect::to(&format!("/login?sso={code}")).into_response()
}

async fn start(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    jar: CookieJar,
) -> AppResult<Response> {
    let Some(cfg) = load(&state, tenant.id).await?.filter(|c| c.enabled) else {
        return Err(AppError::NotFound);
    };
    let metadata = match discover(&state.config, &cfg.issuer).await {
        Ok(m) => m,
        Err(e) => {
            tracing::warn!(tenant = %tenant.slug, error = %e, "SSO : découverte impossible");
            return Ok(login_error("echec"));
        }
    };
    let redirect = redirect_uri(&state.config, &headers);
    let client = CoreClient::from_provider_metadata(
        metadata,
        ClientId::new(cfg.client_id),
        Some(ClientSecret::new(cfg.client_secret)),
    )
    .set_redirect_uri(RedirectUrl::new(redirect.clone()).map_err(anyhow::Error::from)?);
    let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
    let (url, csrf, nonce) = client
        .authorize_url(
            CoreAuthenticationFlow::AuthorizationCode,
            CsrfToken::new_random,
            Nonce::new_random,
        )
        .add_scope(Scope::new("email".into()))
        .add_scope(Scope::new("profile".into()))
        .set_pkce_challenge(challenge)
        .url();

    let db = state.pool.get().await?;
    db.execute(
        "DELETE FROM sso_states WHERE created_at < now() - make_interval(mins => $1)",
        &[&STATE_TTL_MINUTES],
    )
    .await?;
    db.execute(
        "INSERT INTO sso_states (state_hash, tenant_id, nonce, pkce_verifier, redirect_uri) \
         VALUES ($1, $2, $3, $4, $5)",
        &[
            &session::hash_token(csrf.secret()),
            &tenant.id,
            nonce.secret(),
            verifier.secret(),
            &redirect,
        ],
    )
    .await?;
    let cookie = Cookie::build((
        state_cookie_name(state.config.secure_cookies),
        csrf.secret().clone(),
    ))
    .path("/")
    .http_only(true)
    // Lax : le cookie revient avec la redirection du fournisseur (navigation GET).
    .same_site(SameSite::Lax)
    .secure(state.config.secure_cookies)
    .build();
    Ok((jar.add(cookie), Redirect::to(url.as_str())).into_response())
}

#[derive(Deserialize)]
struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

/// Résultat de l'association d'une identité à un compte.
pub enum Account {
    Found(Uuid),
    Refused(&'static str),
}

async fn callback(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    jar: CookieJar,
    Query(q): Query<CallbackQuery>,
) -> AppResult<Response> {
    let cookie_name = state_cookie_name(state.config.secure_cookies);
    let expected = jar.get(cookie_name).map(|c| c.value().to_string());
    let jar = jar.remove(Cookie::build((cookie_name, "")).path("/").build());
    if let Some(err) = q.error {
        tracing::info!(tenant = %tenant.slug, error = %err, "SSO : refus du fournisseur");
        return Ok((jar, login_error("echec")).into_response());
    }
    let (Some(code), Some(returned_state), Some(expected)) = (q.code, q.state, expected) else {
        return Ok((jar, login_error("echec")).into_response());
    };
    // Le state renvoyé doit être celui que ce navigateur a reçu.
    if !crate::security::constant_time_eq(&returned_state, &expected) {
        return Ok((jar, login_error("echec")).into_response());
    }
    let db = state.pool.get().await?;
    let row = db
        .query_opt(
            "DELETE FROM sso_states WHERE state_hash = $1 AND tenant_id = $2 \
             AND created_at > now() - make_interval(mins => $3) \
             RETURNING nonce, pkce_verifier, redirect_uri",
            &[
                &session::hash_token(&returned_state),
                &tenant.id,
                &STATE_TTL_MINUTES,
            ],
        )
        .await?;
    drop(db);
    let Some(row) = row else {
        return Ok((jar, login_error("echec")).into_response());
    };
    let nonce: String = row.get("nonce");
    let verifier: String = row.get("pkce_verifier");
    let redirect: String = row.get("redirect_uri");

    let Some(cfg) = load(&state, tenant.id).await?.filter(|c| c.enabled) else {
        return Err(AppError::NotFound);
    };
    let claims = match exchange(&state, &cfg, &redirect, code, verifier, nonce).await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(tenant = %tenant.slug, error = %e, "SSO : jeton refusé");
            db::audit(
                &state.pool,
                tenant.id,
                None,
                "auth.sso_rejected",
                serde_json::json!({ "reason": e }),
            )
            .await;
            return Ok((jar, login_error("echec")).into_response());
        }
    };

    let user_id = match find_or_create(&state, &tenant, &cfg, &claims, "oidc").await? {
        Account::Found(id) => id,
        Account::Refused(reason) => {
            db::audit(
                &state.pool,
                tenant.id,
                None,
                "auth.sso_refused",
                serde_json::json!({ "reason": reason, "email": claims.email }),
            )
            .await;
            return Ok((jar, login_error(reason)).into_response());
        }
    };
    let token = session::create_with(
        &state.pool,
        user_id,
        tenant.id,
        true,
        true,
        state.config.session_ttl_hours,
    )
    .await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user_id),
        "auth.sso_login",
        serde_json::json!({ "issuer": cfg.issuer }),
    )
    .await;
    let jar = jar.add(session::cookie(token, state.config.secure_cookies));
    Ok((jar, Redirect::to("/")).into_response())
}

/// Identité vérifiée renvoyée par le fournisseur.
#[derive(Debug)]
pub struct Claims {
    pub subject: String,
    pub email: Option<String>,
    pub email_verified: Option<bool>,
    pub name: Option<String>,
}

async fn exchange(
    state: &AppState,
    cfg: &SsoConfig,
    redirect: &str,
    code: String,
    verifier: String,
    nonce: String,
) -> Result<Claims, String> {
    let metadata = discover(&state.config, &cfg.issuer).await?;
    let client = CoreClient::from_provider_metadata(
        metadata,
        ClientId::new(cfg.client_id.clone()),
        Some(ClientSecret::new(cfg.client_secret.clone())),
    )
    .set_redirect_uri(RedirectUrl::new(redirect.to_string()).map_err(|e| e.to_string())?);
    let response = client
        .exchange_code(AuthorizationCode::new(code))
        .map_err(|e| format!("configuration : {e}"))?
        .set_pkce_verifier(PkceCodeVerifier::new(verifier))
        .request_async(&http_client()?)
        .await
        .map_err(|e| format!("échange du code : {e}"))?;
    let id_token = response
        .id_token()
        .ok_or("aucun jeton d'identité dans la réponse")?;
    let claims = id_token
        .claims(&client.id_token_verifier(), &Nonce::new(nonce))
        .map_err(|e| format!("jeton d'identité invalide : {e}"))?;
    Ok(Claims {
        subject: claims.subject().as_str().to_string(),
        email: claims.email().map(|e| e.as_str().trim().to_lowercase()),
        email_verified: claims.email_verified(),
        name: claims
            .name()
            .and_then(|n| n.get(None))
            .map(|n| n.as_str().to_string()),
    })
}

/// Domaine e-mail accepté par la liste de l'espace (vide : tous).
pub fn domain_allowed(allowed: &str, email: &str) -> bool {
    let list: Vec<String> = allowed
        .split([',', ' ', ';'])
        .map(|d| d.trim().trim_start_matches('@').to_lowercase())
        .filter(|d| !d.is_empty())
        .collect();
    if list.is_empty() {
        return true;
    }
    let Some((_, domain)) = email.rsplit_once('@') else {
        return false;
    };
    list.iter().any(|d| d == domain)
}

pub async fn find_or_create(
    state: &AppState,
    tenant: &Tenant,
    cfg: &SsoConfig,
    claims: &Claims,
    provider: &str,
) -> AppResult<Account> {
    let external_id = format!("{provider}|{}", claims.subject);
    let client = state.pool.get().await?;
    // 1. Identité déjà associée.
    if let Some(r) = client
        .query_opt(
            "SELECT id, is_active FROM users WHERE tenant_id = $1 AND external_id = $2",
            &[&tenant.id, &external_id],
        )
        .await?
    {
        return Ok(if r.get("is_active") {
            Account::Found(r.get("id"))
        } else {
            Account::Refused("disabled")
        });
    }
    // Sans association, on se fie à l'adresse : elle doit être présente,
    // non déclarée « non vérifiée » et dans un domaine autorisé.
    let Some(email) = claims
        .email
        .clone()
        .filter(|e| e.contains('@') && e.len() <= 254)
    else {
        return Ok(Account::Refused("unverified"));
    };
    if claims.email_verified == Some(false) {
        return Ok(Account::Refused("unverified"));
    }
    if !domain_allowed(&cfg.allowed_domains, &email) {
        return Ok(Account::Refused("domain"));
    }
    // 2. Compte existant avec cette adresse : on l'associe.
    if let Some(r) = client
        .query_opt(
            "SELECT id, is_active, external_id FROM users WHERE tenant_id = $1 AND lower(email) = $2",
            &[&tenant.id, &email],
        )
        .await?
    {
        if !r.get::<_, bool>("is_active") {
            return Ok(Account::Refused("disabled"));
        }
        if r.get::<_, Option<String>>("external_id").is_some() {
            // Déjà associé à une autre identité du fournisseur.
            return Ok(Account::Refused("unknown"));
        }
        let id: Uuid = r.get("id");
        client
            .execute(
                "UPDATE users SET external_id = $2 WHERE id = $1",
                &[&id, &external_id],
            )
            .await?;
        db::audit(
            &state.pool,
            tenant.id,
            Some(id),
            "sso.account_linked",
            serde_json::json!({ "email": email }),
        )
        .await;
        return Ok(Account::Found(id));
    }
    // 3. Création à la première connexion.
    if !cfg.auto_create {
        return Ok(Account::Refused("unknown"));
    }
    let name = claims
        .name
        .clone()
        .map(|n| n.trim().chars().take(200).collect::<String>())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| email.clone());
    let row = client
        .query_one(
            "INSERT INTO users (tenant_id, email, name, role, external_id) \
             VALUES ($1, $2, $3, 'learner', $4) RETURNING id",
            &[&tenant.id, &email, &name, &external_id],
        )
        .await?;
    let id: Uuid = row.get(0);
    db::audit(
        &state.pool,
        tenant.id,
        Some(id),
        "sso.user_created",
        serde_json::json!({ "email": email }),
    )
    .await;
    Ok(Account::Found(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_addresses() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(is_private(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "20.190.128.1", "2001:4860:4860::8888"] {
            assert!(!is_private(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn allowed_domains() {
        assert!(domain_allowed("", "a@x.fr"));
        assert!(domain_allowed("acme.fr, @acme.com", "a@acme.com"));
        assert!(!domain_allowed("acme.fr", "a@evil-acme.fr"));
        assert!(!domain_allowed("acme.fr", "a@acme.fr.evil.com"));
        assert!(!domain_allowed("acme.fr", "pas-un-email"));
    }

    #[tokio::test]
    async fn outbound_urls() {
        let mut cfg = Config::from_env_for_tests();
        assert!(check_outbound_url(&cfg, "http://example.com")
            .await
            .is_err());
        assert!(check_outbound_url(&cfg, "https://127.0.0.1/")
            .await
            .is_err());
        assert!(check_outbound_url(&cfg, "https://169.254.169.254/latest")
            .await
            .is_err());
        assert!(check_outbound_url(&cfg, "https://u:p@127.0.0.1/")
            .await
            .is_err());
        assert!(check_outbound_url(&cfg, "ftp://example.com").await.is_err());
        cfg.oidc_allow_http = true;
        cfg.oidc_allow_private_networks = true;
        assert!(check_outbound_url(&cfg, "http://127.0.0.1:9000")
            .await
            .is_ok());
    }
}
