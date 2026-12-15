// SPDX-License-Identifier: Apache-2.0
//! Pont de connexion `/sso/bridge/<slug>?t=<jeton>` pour les satellites
//! fournisseurs d'identité (SAML…).
//!
//! Le satellite vérifie l'identité auprès du fournisseur, puis renvoie le
//! navigateur vers ce pont avec un jeton `<charge utile base64url>.<HMAC>`
//! signé de son secret :
//! `{"ext", "tenant", "sub", "email", "name", "create", "domains", "iat", "exp", "jti"}`.
//! Le jeton vaut 2 minutes au plus et ne sert qu'une fois. Les comptes sont
//! retrouvés, rattachés ou créés comme pour l'OIDC ; la double
//! authentification est déléguée au fournisseur.

use axum::{
    extract::{Path, Query, State},
    response::{IntoResponse, Redirect, Response},
    routing::get,
    Extension as Ext, Router,
};
use axum_extra::extract::{cookie::Cookie, CookieJar};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::Deserialize;

use crate::{
    auth::{
        session,
        sso::{self, Account, Claims, SsoConfig},
    },
    db,
    error::AppResult,
    state::AppState,
    tenant::Tenant,
};

pub fn routes() -> Router<AppState> {
    Router::new().route("/sso/bridge/:slug", get(bridge))
}

#[derive(Deserialize)]
struct BridgeQuery {
    t: String,
}

#[derive(Deserialize)]
struct Payload {
    ext: String,
    tenant: String,
    sub: String,
    email: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    create: bool,
    #[serde(default)]
    domains: String,
    iat: u64,
    exp: u64,
    jti: String,
    /// Connexion lancée depuis Vigie : nonce du cookie `vigie_login_nonce`,
    /// posé par la passerelle sur `/m/<slug>/public/login`. Absent pour une
    /// connexion lancée depuis le portail du fournisseur.
    #[serde(default)]
    nonce: Option<String>,
}

/// Cookie qui lie la connexion au navigateur qui l'a lancée (contre la
/// « connexion forcée » : une réponse SAML d'un autre compte rejouée dans le
/// navigateur de la victime).
pub const NONCE_COOKIE: &str = "vigie_login_nonce";

/// Retour à la page de connexion avec un code d'erreur fixe.
fn refused(reason: &str) -> Response {
    sso::login_error(reason)
}

/// Charge utile vérifiée (signature, satellite, espace, durée de validité).
fn verify(token: &str, ext: &super::Extension, tenant: &str, now: u64) -> Option<Payload> {
    let (body, mac) = token.rsplit_once('.')?;
    let expected = crate::integrations::webhooks::hmac_hex(&ext.secret, body);
    if !crate::security::constant_time_eq(&expected, mac) {
        return None;
    }
    let p: Payload = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(body).ok()?).ok()?;
    let fresh = p.iat <= now + 30 && now <= p.exp && p.exp.saturating_sub(p.iat) <= 120;
    (p.ext == ext.slug && p.tenant == tenant && fresh && !p.jti.is_empty() && p.jti.len() <= 100)
        .then_some(p)
}

async fn bridge(
    State(state): State<AppState>,
    Ext(tenant): Ext<Tenant>,
    jar: CookieJar,
    Path(slug): Path<String>,
    Query(q): Query<BridgeQuery>,
) -> AppResult<Response> {
    let Some(ext) =
        super::find(&slug).filter(|e| e.login_label.is_some() && tenant.has_module(&e.module))
    else {
        return Ok(refused("echec"));
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let Some(p) = verify(&q.t, ext, &tenant.slug, now) else {
        db::audit(
            &state.pool,
            tenant.id,
            None,
            "auth.sso_rejected",
            serde_json::json!({ "via": slug, "reason": "jeton" }),
        )
        .await;
        return Ok(refused("echec"));
    };
    if let Some(nonce) = &p.nonce {
        let bound = jar
            .get(NONCE_COOKIE)
            .is_some_and(|c| crate::security::constant_time_eq(c.value(), nonce));
        if !bound {
            db::audit(
                &state.pool,
                tenant.id,
                None,
                "auth.sso_rejected",
                serde_json::json!({ "via": slug, "reason": "navigateur" }),
            )
            .await;
            return Ok(refused("echec"));
        }
    }
    let jar = jar.remove(Cookie::build(NONCE_COOKIE).path("/sso/bridge"));
    let client = state.pool.get().await?;
    client
        .execute("DELETE FROM sso_bridge_jti WHERE expires_at < now()", &[])
        .await?;
    let fresh = client
        .execute(
            "INSERT INTO sso_bridge_jti (jti, expires_at) VALUES ($1, now() + interval '5 minutes') ON CONFLICT DO NOTHING",
            &[&format!("{slug}:{}", p.jti)],
        )
        .await?
        == 1;
    if !fresh {
        db::audit(
            &state.pool,
            tenant.id,
            None,
            "auth.sso_rejected",
            serde_json::json!({ "via": slug, "reason": "rejeu" }),
        )
        .await;
        return Ok(refused("echec"));
    }
    let cfg = SsoConfig {
        enabled: true,
        issuer: slug.clone(),
        client_id: String::new(),
        client_secret: String::new(),
        allowed_domains: p.domains.clone(),
        auto_create: p.create,
        button_label: String::new(),
    };
    let claims = Claims {
        subject: p.sub.chars().take(255).collect(),
        email: Some(p.email.trim().to_lowercase()),
        email_verified: Some(true),
        name: p.name.clone(),
    };
    let user_id = match sso::find_or_create(&state, &tenant, &cfg, &claims, &slug).await? {
        Account::Found(id) => id,
        Account::Refused(reason) => {
            db::audit(
                &state.pool,
                tenant.id,
                None,
                "auth.sso_refused",
                serde_json::json!({ "via": slug, "reason": reason, "email": p.email }),
            )
            .await;
            return Ok(refused(reason));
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
        serde_json::json!({ "issuer": slug }),
    )
    .await;
    let jar = jar.add(session::cookie(token, state.config.secure_cookies));
    Ok((jar, Redirect::to("/")).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ext() -> super::super::Extension {
        super::super::parse(
            r#"[{"slug":"saml","name":"SAML","url":"http://saml:8000","login_label":"Se connecter avec SAML"}]"#,
            |_| Some("0123456789abcdef0123456789abcdef".into()),
        )
        .unwrap()
        .remove(0)
    }

    fn token(e: &super::super::Extension, json: serde_json::Value) -> String {
        let body = URL_SAFE_NO_PAD.encode(json.to_string());
        let mac = crate::integrations::webhooks::hmac_hex(&e.secret, &body);
        format!("{body}.{mac}")
    }

    #[test]
    fn verification() {
        let e = ext();
        let ok = serde_json::json!({"ext":"saml","tenant":"acme","sub":"x","email":"a@b.fr","iat":1000,"exp":1060,"jti":"j1"});
        let t = token(&e, ok.clone());
        assert!(verify(&t, &e, "acme", 1010).is_some());
        // Autre espace, expiré, signature altérée, durée trop longue.
        assert!(verify(&t, &e, "autre", 1010).is_none());
        assert!(verify(&t, &e, "acme", 1061).is_none());
        assert!(verify(&format!("{t}0"), &e, "acme", 1010).is_none());
        let mut long = ok.clone();
        long["exp"] = 2000.into();
        assert!(verify(&token(&e, long), &e, "acme", 1010).is_none());
        let mut other = ok;
        other["ext"] = "sms".into();
        assert!(verify(&token(&e, other), &e, "acme", 1010).is_none());
        assert_eq!(e.login_label.as_deref(), Some("Se connecter avec SAML"));
    }
}
