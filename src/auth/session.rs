// SPDX-License-Identifier: Apache-2.0
//! Sessions stockées en base. Le cookie contient un jeton aléatoire de 256 bits ;
//! seule son empreinte SHA-256 est conservée côté serveur.

use axum::{async_trait, extract::FromRequestParts, http::request::Parts};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use deadpool_postgres::Pool;
use rand::RngCore;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{error::AppResult, state::AppState, tenant::Tenant, views::UserView, AppError};

/// Nom du cookie de session. En HTTPS, le préfixe `__Host-` impose au
/// navigateur `Secure`, `Path=/` et l'absence de `Domain` : un sous-domaine
/// voisin ne peut ni le lire ni l'écraser.
pub fn cookie_name(secure: bool) -> &'static str {
    if secure {
        "__Host-vigie_session"
    } else {
        "vigie_session"
    }
}

pub fn new_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

pub fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

pub async fn create(
    pool: &Pool,
    user_id: Uuid,
    tenant_id: Uuid,
    mfa_verified: bool,
    ttl_hours: i64,
) -> AppResult<String> {
    create_with(pool, user_id, tenant_id, mfa_verified, false, ttl_hours).await
}

/// Ouvre une session ; `via_sso` : le fournisseur d'identité a authentifié la
/// personne, y compris son second facteur.
pub async fn create_with(
    pool: &Pool,
    user_id: Uuid,
    tenant_id: Uuid,
    mfa_verified: bool,
    via_sso: bool,
    ttl_hours: i64,
) -> AppResult<String> {
    let token = new_token();
    let client = pool.get().await?;
    // Ménage opportuniste des sessions expirées.
    client
        .execute("DELETE FROM sessions WHERE expires_at < now()", &[])
        .await?;
    client
        .execute(
            "INSERT INTO sessions (token_hash, user_id, tenant_id, mfa_verified, via_sso, expires_at) \
             VALUES ($1, $2, $3, $4, $5, now() + make_interval(hours => $6::int))",
            &[
                &hash_token(&token),
                &user_id,
                &tenant_id,
                &mfa_verified,
                &via_sso,
                &(ttl_hours as i32),
            ],
        )
        .await?;
    Ok(token)
}

pub async fn destroy_by_hash(pool: &Pool, token_hash: &str) -> AppResult<()> {
    let client = pool.get().await?;
    client
        .execute("DELETE FROM sessions WHERE token_hash = $1", &[&token_hash])
        .await?;
    Ok(())
}

pub async fn destroy(pool: &Pool, token: &str) -> AppResult<()> {
    let client = pool.get().await?;
    client
        .execute(
            "DELETE FROM sessions WHERE token_hash = $1",
            &[&hash_token(token)],
        )
        .await?;
    Ok(())
}

pub fn cookie(token: String, secure: bool) -> Cookie<'static> {
    Cookie::build((cookie_name(secure), token))
        .path("/")
        .http_only(true)
        .same_site(SameSite::Lax)
        .secure(secure)
        .build()
}

pub fn removal_cookie(secure: bool) -> Cookie<'static> {
    Cookie::build((cookie_name(secure), ""))
        .path("/")
        .secure(secure)
        .build()
}

/// Utilisateur authentifié (session valide ET second facteur vérifié le cas échéant).
#[derive(Clone, Debug)]
#[allow(dead_code)] // champs exposés pour les modules à venir
pub struct CurrentUser {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub email: String,
    pub name: String,
    pub department: String,
    pub role: String,
    pub totp_enabled: bool,
    /// Session ouverte par le SSO.
    pub via_sso: bool,
}

impl CurrentUser {
    pub fn is_admin(&self) -> bool {
        self.role == "admin"
    }

    pub fn is_manager_or_admin(&self) -> bool {
        self.role == "admin" || self.role == "manager"
    }

    pub fn view(&self, tenant: &Tenant) -> UserView {
        UserView {
            name: self.name.clone(),
            email: self.email.clone(),
            role_label: match self.role.as_str() {
                "admin" => crate::i18n::t("role.admin"),
                "manager" => crate::i18n::t("role.manager"),
                _ => crate::i18n::t("role.learner"),
            }
            .to_string(),
            is_admin: self.is_admin(),
            is_manager: self.is_manager_or_admin(),
            is_reseller_admin: self.is_admin() && tenant.is_reseller,
            formation: tenant.has_module("formation"),
            simulations: tenant.has_module("simulations"),
            toolkit: tenant.has_module("boite_a_outils"),
            dashboard: tenant.has_module("tableau_de_bord"),
            extensions: crate::extensions::registry()
                .iter()
                .filter(|e| tenant.has_module(&e.module) && e.shows_menu(&self.role))
                .filter_map(|e| {
                    e.menu.as_ref().map(|label| crate::views::NavLink {
                        href: format!("/m/{}/", e.slug),
                        label: label.clone(),
                    })
                })
                .collect(),
        }
    }
}

/// Session existante dont le second facteur reste à vérifier.
pub struct PendingMfa {
    pub user: CurrentUser,
    pub token_hash: String,
}

struct Loaded {
    user: CurrentUser,
    mfa_verified: bool,
    token_hash: String,
}

async fn load(parts: &Parts, state: &AppState) -> AppResult<Option<Loaded>> {
    let tenant = parts
        .extensions
        .get::<Tenant>()
        .ok_or(AppError::TenantNotFound)?;
    let jar = CookieJar::from_headers(&parts.headers);
    let Some(token) = jar
        .get(cookie_name(state.config.secure_cookies))
        .map(|c| c.value().to_string())
    else {
        return Ok(None);
    };
    if token.is_empty() {
        return Ok(None);
    }
    let token_hash = hash_token(&token);
    let client = state.pool.get().await?;
    let row = client
        .query_opt(
            "SELECT u.id, u.tenant_id, u.email, u.name, u.department, u.role, u.totp_enabled, \
                    s.mfa_verified, s.via_sso \
             FROM sessions s JOIN users u ON u.id = s.user_id \
             WHERE s.token_hash = $1 AND s.tenant_id = $2 AND s.expires_at > now() AND u.is_active",
            &[&token_hash, &tenant.id],
        )
        .await?;
    Ok(row.map(|r| Loaded {
        user: CurrentUser {
            id: r.get("id"),
            tenant_id: r.get("tenant_id"),
            email: r.get("email"),
            name: r.get("name"),
            department: r.get("department"),
            role: r.get("role"),
            totp_enabled: r.get("totp_enabled"),
            via_sso: r.get("via_sso"),
        },
        mfa_verified: r.get("mfa_verified"),
        token_hash,
    }))
}

#[async_trait]
impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        match load(parts, state).await? {
            Some(l) if l.mfa_verified => Ok(l.user),
            Some(_) => Err(AppError::MfaChallenge),
            None => Err(AppError::Unauthorized),
        }
    }
}

#[async_trait]
impl FromRequestParts<AppState> for PendingMfa {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        match load(parts, state).await? {
            Some(l) if !l.mfa_verified => Ok(PendingMfa {
                user: l.user,
                token_hash: l.token_hash,
            }),
            Some(_) => Err(AppError::Forbidden),
            None => Err(AppError::Unauthorized),
        }
    }
}

/// Contrôle d'accès : administrateur (MFA exigée si configuré).
pub fn require_admin(user: &CurrentUser, state: &AppState) -> AppResult<()> {
    if !user.is_admin() {
        return Err(AppError::Forbidden);
    }
    require_mfa_if_privileged(user, state)
}

/// Contrôle d'accès : responsable ou administrateur (MFA exigée si configuré).
pub fn require_manager(user: &CurrentUser, state: &AppState) -> AppResult<()> {
    if !user.is_manager_or_admin() {
        return Err(AppError::Forbidden);
    }
    require_mfa_if_privileged(user, state)
}

pub fn require_mfa_if_privileged(user: &CurrentUser, state: &AppState) -> AppResult<()> {
    // Avec le SSO, le second facteur relève du fournisseur d'identité.
    if state.config.require_mfa_for_privileged && !user.totp_enabled && !user.via_sso {
        return Err(AppError::MfaRequired);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_random_and_hashed() {
        let a = new_token();
        let b = new_token();
        assert_ne!(a, b);
        assert_eq!(a.len(), 64);
        assert_eq!(hash_token(&a).len(), 64);
        assert_ne!(hash_token(&a), a);
    }
}
