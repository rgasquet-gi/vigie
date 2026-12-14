// SPDX-License-Identifier: Apache-2.0
//! Administration d'un espace : utilisateurs (dont import CSV), marque blanche,
//! domaines et, pour les revendeurs, gestion des espaces clients.

use askama::Template;
use axum::{
    extract::{Path, State},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
    Extension, Form, Router,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    auth::{account, require_admin, sso, CurrentUser},
    db,
    error::AppResult,
    state::AppState,
    tenant::{
        contrast_with_white, is_hex_color, is_valid_slug, normalize_host, Tenant, MODULES,
        TENANT_COLS,
    },
    views::{Brand, UserView},
    AppError,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/admin/users", get(users_page).post(user_create))
        .route("/admin/users/import", post(users_import))
        .route("/admin/users/:id/deactivate", post(user_deactivate))
        .route("/admin/users/:id/invite", post(user_reinvite))
        .route("/admin/users/:id/mfa-reset", post(user_mfa_reset))
        .route("/admin/branding", get(branding_page).post(branding_submit))
        .route("/admin/branding/logo", post(logo_upload))
        .route("/admin/branding/logo/delete", post(logo_delete))
        .route("/admin/sso", get(sso_page).post(sso_submit))
        .route("/admin/scim/tokens", post(scim_token_create))
        .route("/admin/scim/tokens/revoke", post(scim_token_revoke))
        .route("/admin/domains", post(domain_add))
        .route("/admin/domains/verify", post(domain_verify))
        .route("/admin/tenants", get(tenants_page).post(tenant_create))
        .route("/admin/modules", post(modules_submit))
        .route("/admin/tenants/:slug/modules", post(child_modules_submit))
}

const ROLES: [&str; 3] = ["admin", "manager", "learner"];

// ---------------------------------------------------------------------------
// Utilisateurs
// ---------------------------------------------------------------------------

pub struct UserRow {
    pub id: String,
    pub name: String,
    pub email: String,
    pub department: String,
    pub role: String,
    pub active: bool,
    pub mfa: bool,
    /// Invitation envoyée mais compte pas encore activé.
    pub pending: bool,
}

/// Invitation émise. Le lien n'est conservé que si les e-mails ne partent pas
/// (`MAIL_MODE=log`) : l'administrateur doit alors le transmettre lui-même.
pub struct CreatedCredential {
    pub email: String,
    pub link: Option<String>,
}

#[derive(Template)]
#[template(path = "admin/users.html")]
struct UsersTpl {
    brand: Brand,
    user: Option<UserView>,
    users: Vec<UserRow>,
    /// Compte connecté (pas d'action sur soi-même).
    current_id: String,
    created: Vec<CreatedCredential>,
    delivers: bool,
    message: Option<String>,
    error: Option<String>,
}

async fn users_tpl(
    state: &AppState,
    tenant: &Tenant,
    user: &CurrentUser,
    created: Vec<CreatedCredential>,
    message: Option<String>,
    error: Option<String>,
) -> AppResult<UsersTpl> {
    let client = state.pool.get().await?;
    let users = client
        .query(
            "SELECT id, name, email, department, role, is_active, totp_enabled, \
                    (password_hash IS NULL AND external_id IS NULL) AS pending FROM users \
             WHERE tenant_id = $1 ORDER BY is_active DESC, department, name",
            &[&tenant.id],
        )
        .await?
        .iter()
        .map(|r| UserRow {
            id: r.get::<_, Uuid>("id").to_string(),
            name: r.get("name"),
            email: r.get("email"),
            department: r.get("department"),
            role: r.get("role"),
            active: r.get("is_active"),
            mfa: r.get("totp_enabled"),
            pending: r.get("pending"),
        })
        .collect();
    Ok(UsersTpl {
        brand: tenant.brand(),
        current_id: user.id.to_string(),
        user: Some(user.view(tenant)),
        users,
        created,
        delivers: state.mailer.delivers(),
        message,
        error,
    })
}

async fn users_page(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<UsersTpl> {
    require_admin(&user, &state)?;
    users_tpl(&state, &tenant, &user, vec![], None, None).await
}

struct NewUser {
    email: String,
    name: String,
    department: String,
    role: String,
    phone: Option<String>,
}

/// Numéro de téléphone au format international E.164 (`+33612345678`).
/// Espaces, points, tirets et parenthèses sont ignorés ; `0…` est refusé
/// faute d'indicatif.
pub fn normalize_phone(raw: &str) -> Result<Option<String>, String> {
    let compact: String = raw
        .chars()
        .filter(|c| !matches!(c, ' ' | '.' | '-' | '(' | ')' | '\u{a0}'))
        .collect();
    if compact.is_empty() {
        return Ok(None);
    }
    let digits = compact.strip_prefix('+').unwrap_or("");
    let ok = (7..=15).contains(&digits.len())
        && digits.bytes().all(|b| b.is_ascii_digit())
        && !digits.starts_with('0');
    if ok {
        Ok(Some(compact))
    } else {
        Err(format!(
            "Numéro de téléphone invalide « {raw} » (format international attendu : +33612345678)"
        ))
    }
}

fn parse_user(
    email: &str,
    name: &str,
    department: &str,
    role: &str,
    phone: &str,
) -> Result<NewUser, String> {
    let phone = normalize_phone(phone)?;
    let email = email.trim().to_lowercase();
    if !email.contains('@') || email.len() > 254 {
        return Err(format!("Adresse e-mail invalide : « {email} »"));
    }
    let name = name.trim();
    let department = department.trim();
    let role = role.trim().to_lowercase();
    let role = if role.is_empty() {
        "learner".to_string()
    } else {
        role
    };
    if !ROLES.contains(&role.as_str()) {
        return Err(format!(
            "Rôle inconnu « {role} » (admin, manager ou learner)"
        ));
    }
    Ok(NewUser {
        name: if name.is_empty() {
            email.clone()
        } else {
            name.to_string()
        },
        department: if department.is_empty() {
            "Général".into()
        } else {
            department.to_string()
        },
        email,
        role,
        phone,
    })
}

/// Crée ou met à jour un utilisateur. Renvoie son identifiant s'il vient d'être
/// créé : le compte n'a pas encore de mot de passe et attend son invitation.
async fn upsert_user(state: &AppState, tenant_id: Uuid, u: &NewUser) -> AppResult<Option<Uuid>> {
    let client = state.pool.get().await?;
    let updated = client
        .execute(
            "UPDATE users SET name = $3, department = $4, role = $5, is_active = TRUE, \
             phone = COALESCE($6, phone) WHERE tenant_id = $1 AND lower(email) = $2",
            &[
                &tenant_id,
                &u.email,
                &u.name,
                &u.department,
                &u.role,
                &u.phone,
            ],
        )
        .await?;
    if updated > 0 {
        return Ok(None);
    }
    let row = client
        .query_one(
            "INSERT INTO users (tenant_id, email, name, department, role, phone) \
             VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
            &[
                &tenant_id,
                &u.email,
                &u.name,
                &u.department,
                &u.role,
                &u.phone,
            ],
        )
        .await?;
    Ok(Some(row.get(0)))
}

/// Envoie l'invitation ; un échec d'envoi n'annule pas la création du compte.
async fn invite_new(
    state: &AppState,
    tenant: &Tenant,
    id: Uuid,
    u: &NewUser,
    created: &mut Vec<CreatedCredential>,
    errors: &mut Vec<String>,
) -> AppResult<()> {
    db::audit(
        &state.pool,
        tenant.id,
        Some(id),
        "admin.user_invited",
        serde_json::json!({ "email": u.email, "role": u.role }),
    )
    .await;
    match account::invite(state, tenant, id, &u.email, &u.name).await {
        Ok(link) => created.push(CreatedCredential {
            email: u.email.clone(),
            link,
        }),
        Err(AppError::Internal(e)) => {
            tracing::warn!(error = ?e, email = %u.email, "invitation non envoyée");
            errors.push(format!(
                "Invitation non envoyée à {} : vérifiez la configuration SMTP, puis utilisez « Renvoyer l'invitation ».",
                u.email
            ));
        }
        Err(e) => return Err(e),
    }
    Ok(())
}

#[derive(Deserialize)]
struct UserForm {
    email: String,
    name: String,
    #[serde(default)]
    department: String,
    #[serde(default)]
    role: String,
    #[serde(default)]
    phone: String,
}

async fn user_create(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Form(form): Form<UserForm>,
) -> AppResult<UsersTpl> {
    require_admin(&user, &state)?;
    let new = match parse_user(
        &form.email,
        &form.name,
        &form.department,
        &form.role,
        &form.phone,
    ) {
        Ok(n) => n,
        Err(msg) => return users_tpl(&state, &tenant, &user, vec![], None, Some(msg)).await,
    };
    let mut created = Vec::new();
    let mut errors = Vec::new();
    let is_new = match upsert_user(&state, tenant.id, &new).await {
        Ok(v) => v,
        Err(e) if e.seat_limit().is_some() => {
            let msg = format!(
                "Nombre maximal de comptes actifs atteint pour votre offre ({}).",
                e.seat_limit().unwrap_or_default()
            );
            return users_tpl(&state, &tenant, &user, vec![], None, Some(msg)).await;
        }
        Err(e) => return Err(e),
    };
    if let Some(id) = is_new {
        invite_new(&state, &tenant, id, &new, &mut created, &mut errors).await?;
    }
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "admin.user_upsert",
        serde_json::json!({ "email": new.email, "role": new.role }),
    )
    .await;
    let message = match (is_new, state.mailer.delivers() && !created.is_empty()) {
        (None, _) => Some(format!("{} mis à jour.", new.email)),
        (Some(_), true) => Some(format!("Invitation envoyée à {}.", new.email)),
        (Some(_), false) => None,
    };
    let error = (!errors.is_empty()).then(|| errors.join(" "));
    users_tpl(&state, &tenant, &user, created, message, error).await
}

#[derive(Deserialize)]
struct ImportForm {
    csv: String,
}

/// Import CSV (synchronisation d'annuaire basique).
/// Format : `email;nom;service;rôle;téléphone` (séparateur `;` ou `,`, en-tête facultatif).
async fn users_import(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Form(form): Form<ImportForm>,
) -> AppResult<UsersTpl> {
    require_admin(&user, &state)?;
    let mut created = Vec::new();
    let mut updated = 0usize;
    let mut errors = Vec::new();

    for (n, line) in form.csv.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let sep = if line.contains(';') { ';' } else { ',' };
        let cols: Vec<&str> = line
            .split(sep)
            .map(|c| c.trim().trim_matches('"'))
            .collect();
        if n == 0
            && cols
                .first()
                .is_some_and(|c| c.eq_ignore_ascii_case("email"))
        {
            continue;
        }
        let get = |i: usize| cols.get(i).copied().unwrap_or("");
        match parse_user(get(0), get(1), get(2), get(3), get(4)) {
            Ok(u) => match upsert_user(&state, tenant.id, &u).await {
                Ok(Some(id)) => {
                    invite_new(&state, &tenant, id, &u, &mut created, &mut errors).await?
                }
                Ok(None) => updated += 1,
                Err(e) if e.seat_limit().is_some() => {
                    errors.push(format!(
                        "Ligne {} : nombre maximal de comptes actifs atteint ({}) ; import arrêté.",
                        n + 1,
                        e.seat_limit().unwrap_or_default()
                    ));
                    break;
                }
                Err(e) => return Err(e),
            },
            Err(msg) => errors.push(format!("Ligne {} : {msg}", n + 1)),
        }
        if created.len() + updated > 5000 {
            errors.push("Import limité à 5 000 lignes par envoi.".into());
            break;
        }
    }
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "admin.users_import",
        serde_json::json!({ "created": created.len(), "updated": updated, "errors": errors.len() }),
    )
    .await;
    let message = Some(format!(
        "Import terminé : {} créé(s), {updated} mis à jour.",
        created.len()
    ));
    let error = if errors.is_empty() {
        None
    } else {
        Some(errors.join(" · "))
    };
    users_tpl(&state, &tenant, &user, created, message, error).await
}

/// Renvoie l'invitation d'un compte pas encore activé (le lien précédent est révoqué).
async fn user_reinvite(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> AppResult<UsersTpl> {
    require_admin(&user, &state)?;
    let client = state.pool.get().await?;
    let row = client
        .query_opt(
            "SELECT email, name FROM users WHERE id = $1 AND tenant_id = $2 AND is_active \
             AND password_hash IS NULL AND external_id IS NULL",
            &[&id, &tenant.id],
        )
        .await?
        .ok_or(AppError::NotFound)?;
    drop(client);
    let u = NewUser {
        email: row.get("email"),
        name: row.get("name"),
        department: String::new(),
        role: String::new(),
        phone: None,
    };
    let mut created = Vec::new();
    let mut errors = Vec::new();
    invite_new(&state, &tenant, id, &u, &mut created, &mut errors).await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "admin.user_reinvited",
        serde_json::json!({ "user_id": id }),
    )
    .await;
    let message = (state.mailer.delivers() && !created.is_empty())
        .then(|| format!("Invitation renvoyée à {}.", u.email));
    let error = (!errors.is_empty()).then(|| errors.join(" "));
    users_tpl(&state, &tenant, &user, created, message, error).await
}

async fn user_deactivate(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    if id == user.id {
        return Err(AppError::BadRequest(
            "Vous ne pouvez pas désactiver votre propre compte.".into(),
        ));
    }
    let client = state.pool.get().await?;
    client
        .execute(
            "UPDATE users SET is_active = FALSE WHERE id = $1 AND tenant_id = $2",
            &[&id, &tenant.id],
        )
        .await?;
    client
        .execute("DELETE FROM sessions WHERE user_id = $1", &[&id])
        .await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "admin.user_deactivated",
        serde_json::json!({ "user_id": id }),
    )
    .await;
    Ok(Redirect::to("/admin/users").into_response())
}

/// Réinitialise la double authentification d'un compte (téléphone perdu, sans
/// code de secours) : la personne la reconfigure à sa prochaine connexion.
async fn user_mfa_reset(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    if id == user.id {
        return Err(AppError::BadRequest(
            "Utilisez vos codes de secours, ou demandez à un autre administrateur.".into(),
        ));
    }
    let client = state.pool.get().await?;
    let n = client
        .execute(
            "UPDATE users SET totp_enabled = FALSE, totp_secret = NULL, totp_last_step = NULL \
             WHERE id = $1 AND tenant_id = $2",
            &[&id, &tenant.id],
        )
        .await?;
    if n == 0 {
        return Err(AppError::NotFound);
    }
    client
        .execute("DELETE FROM mfa_recovery_codes WHERE user_id = $1", &[&id])
        .await?;
    client
        .execute("DELETE FROM passkeys WHERE user_id = $1", &[&id])
        .await?;
    client
        .execute("DELETE FROM sessions WHERE user_id = $1", &[&id])
        .await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "admin.user_mfa_reset",
        serde_json::json!({ "user_id": id }),
    )
    .await;
    Ok(Redirect::to("/admin/users").into_response())
}

// ---------------------------------------------------------------------------
// Authentification unique (OIDC)
// ---------------------------------------------------------------------------

#[derive(Template)]
#[template(path = "admin/sso.html")]
struct SsoTpl {
    brand: Brand,
    user: Option<UserView>,
    enabled: bool,
    issuer: String,
    client_id: String,
    has_secret: bool,
    allowed_domains: String,
    auto_create: bool,
    button_label: String,
    redirect_uri: String,
    scim_url: String,
    scim_tokens: Vec<super::scim::TokenRow>,
    scim_groups: Vec<super::scim_groups::GroupRow>,
    new_scim_token: Option<String>,
    message: Option<String>,
    error: Option<String>,
}

const DEFAULT_SSO_LABEL: &str = "Se connecter avec le compte de l'entreprise";

async fn sso_tpl(
    state: &AppState,
    tenant: &Tenant,
    user: &CurrentUser,
    headers: &axum::http::HeaderMap,
    message: Option<String>,
    error: Option<String>,
) -> AppResult<SsoTpl> {
    let cfg = sso::load(state, tenant.id).await?;
    Ok(SsoTpl {
        brand: tenant.brand(),
        user: Some(user.view(tenant)),
        enabled: cfg.as_ref().is_some_and(|c| c.enabled),
        issuer: cfg.as_ref().map(|c| c.issuer.clone()).unwrap_or_default(),
        client_id: cfg
            .as_ref()
            .map(|c| c.client_id.clone())
            .unwrap_or_default(),
        has_secret: cfg.as_ref().is_some_and(|c| !c.client_secret.is_empty()),
        allowed_domains: cfg
            .as_ref()
            .map(|c| c.allowed_domains.clone())
            .unwrap_or_default(),
        auto_create: cfg.as_ref().map_or(true, |c| c.auto_create),
        button_label: cfg
            .map(|c| c.button_label)
            .unwrap_or_else(|| DEFAULT_SSO_LABEL.into()),
        scim_url: sso::redirect_uri(&state.config, headers).replace("/sso/callback", "/scim/v2"),
        redirect_uri: sso::redirect_uri(&state.config, headers),
        scim_tokens: super::scim::list_tokens(state, tenant.id).await?,
        scim_groups: super::scim_groups::list_for_admin(state, tenant.id).await?,
        new_scim_token: None,
        message,
        error,
    })
}

#[derive(Deserialize)]
struct ScimTokenForm {
    #[serde(default)]
    label: String,
}

async fn scim_token_create(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    headers: axum::http::HeaderMap,
    Form(form): Form<ScimTokenForm>,
) -> AppResult<SsoTpl> {
    require_admin(&user, &state)?;
    let label: String = form.label.trim().chars().take(80).collect();
    let label = if label.is_empty() {
        "Annuaire".to_string()
    } else {
        label
    };
    let token = super::scim::create_token(&state, tenant.id, &label).await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "admin.scim_token_created",
        serde_json::json!({ "label": label }),
    )
    .await;
    let mut tpl = sso_tpl(&state, &tenant, &user, &headers, None, None).await?;
    tpl.new_scim_token = Some(token);
    Ok(tpl)
}

#[derive(Deserialize)]
struct ScimRevokeForm {
    prefix: String,
}

async fn scim_token_revoke(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    headers: axum::http::HeaderMap,
    Form(form): Form<ScimRevokeForm>,
) -> AppResult<SsoTpl> {
    require_admin(&user, &state)?;
    let revoked = super::scim::revoke_token(&state, tenant.id, &form.prefix).await?;
    if revoked {
        db::audit(
            &state.pool,
            tenant.id,
            Some(user.id),
            "admin.scim_token_revoked",
            serde_json::json!({ "prefix": form.prefix }),
        )
        .await;
    }
    let message = revoked.then(|| "Jeton révoqué.".to_string());
    sso_tpl(&state, &tenant, &user, &headers, message, None).await
}

async fn sso_page(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    headers: axum::http::HeaderMap,
) -> AppResult<SsoTpl> {
    require_admin(&user, &state)?;
    sso_tpl(&state, &tenant, &user, &headers, None, None).await
}

#[derive(Deserialize)]
struct SsoForm {
    #[serde(default)]
    enabled: Option<String>,
    issuer: String,
    client_id: String,
    #[serde(default)]
    client_secret: String,
    #[serde(default)]
    allowed_domains: String,
    #[serde(default)]
    auto_create: Option<String>,
    #[serde(default)]
    button_label: String,
}

async fn sso_submit(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    headers: axum::http::HeaderMap,
    Form(form): Form<SsoForm>,
) -> AppResult<SsoTpl> {
    require_admin(&user, &state)?;
    let enabled = form.enabled.as_deref() == Some("on");
    let issuer = form.issuer.trim().to_string();
    let client_id = form.client_id.trim().to_string();
    let label = form.button_label.trim();
    let label = if label.is_empty() {
        DEFAULT_SSO_LABEL
    } else {
        label
    };
    let fail =
        |msg: String| async { sso_tpl(&state, &tenant, &user, &headers, None, Some(msg)).await };
    if issuer.len() > 500
        || client_id.is_empty()
        || client_id.len() > 500
        || label.chars().count() > 80
    {
        return fail(
            "Émetteur, identifiant client et texte du bouton requis (longueurs raisonnables)."
                .into(),
        )
        .await;
    }
    let existing = sso::load(&state, tenant.id).await?;
    let secret = if form.client_secret.is_empty() {
        existing.map(|c| c.client_secret).unwrap_or_default()
    } else {
        form.client_secret.clone()
    };
    if secret.is_empty() || secret.len() > 1000 {
        return fail("Secret client requis.".into()).await;
    }
    // La découverte valide l'émetteur avant toute activation.
    if enabled {
        if let Err(e) = sso::discover(&state.config, &issuer).await {
            return fail(e).await;
        }
    } else if let Err(e) = sso::check_outbound_url(&state.config, &issuer).await {
        return fail(e).await;
    }
    let auto_create = form.auto_create.as_deref() == Some("on");
    let secret = crate::crypto::seal("tenant_sso.client_secret", &secret);
    let client = state.pool.get().await?;
    client
        .execute(
            "INSERT INTO tenant_sso (tenant_id, enabled, issuer, client_id, client_secret, allowed_domains, auto_create, button_label) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8) \
             ON CONFLICT (tenant_id) DO UPDATE SET enabled = $2, issuer = $3, client_id = $4, client_secret = $5, \
               allowed_domains = $6, auto_create = $7, button_label = $8, updated_at = now()",
            &[
                &tenant.id,
                &enabled,
                &issuer,
                &client_id,
                &secret,
                &form.allowed_domains.trim(),
                &auto_create,
                &label,
            ],
        )
        .await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "admin.sso_updated",
        serde_json::json!({ "enabled": enabled, "issuer": issuer, "auto_create": auto_create }),
    )
    .await;
    let message = Some(if enabled {
        "Authentification unique activée : le bouton apparaît sur la page de connexion.".to_string()
    } else {
        "Configuration enregistrée (authentification unique désactivée).".to_string()
    });
    sso_tpl(&state, &tenant, &user, &headers, message, None).await
}

// ---------------------------------------------------------------------------
// Marque blanche et domaines
// ---------------------------------------------------------------------------

/// Un domaine et l'état de sa vérification.
pub struct DomainRow {
    pub domain: String,
    pub verified: bool,
    pub challenge: String,
    pub token: String,
}

impl DomainRow {
    fn from_row(r: &tokio_postgres::Row) -> Self {
        let domain: String = r.get("domain");
        DomainRow {
            challenge: crate::dns::challenge_name(&domain),
            domain,
            verified: r.get("verified"),
            token: r
                .get::<_, Option<String>>("verification_token")
                .unwrap_or_default(),
        }
    }
}

#[derive(Template)]
#[template(path = "admin/branding.html")]
struct BrandingTpl {
    brand: Brand,
    user: Option<UserView>,
    logo_url: String,
    hosted_logo: bool,
    allow_external_logos: bool,
    support_email: String,
    locale: String,
    domains: Vec<DomainRow>,
    modules: Vec<ModuleToggle>,
    message: Option<String>,
    error: Option<String>,
}

async fn branding_tpl(
    state: &AppState,
    tenant: &Tenant,
    user: &CurrentUser,
    message: Option<String>,
    error: Option<String>,
) -> AppResult<BrandingTpl> {
    let client = state.pool.get().await?;
    let domains = client
        .query(
            "SELECT domain, verified, verification_token FROM tenant_domains \
             WHERE tenant_id = $1 ORDER BY created_at",
            &[&tenant.id],
        )
        .await?
        .iter()
        .map(DomainRow::from_row)
        .collect();
    Ok(BrandingTpl {
        brand: tenant.brand(),
        user: Some(user.view(tenant)),
        logo_url: tenant.logo_url.clone().unwrap_or_default(),
        hosted_logo: tenant
            .logo_url
            .as_deref()
            .is_some_and(|u| u.starts_with("/brand/logo")),
        allow_external_logos: state.config.allow_external_logos,
        support_email: tenant.support_email.clone().unwrap_or_default(),
        locale: tenant.locale.clone(),
        domains,
        modules: module_toggles(tenant),
        message,
        error,
    })
}

async fn branding_page(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<BrandingTpl> {
    require_admin(&user, &state)?;
    branding_tpl(&state, &tenant, &user, None, None).await
}

#[derive(Deserialize)]
struct BrandingForm {
    name: String,
    /// Absent du formulaire quand les logos externes sont interdits.
    logo_url: Option<String>,
    primary_color: String,
    accent_color: String,
    #[serde(default)]
    support_email: String,
    /// Langue de l'interface (absent : inchangée).
    locale: Option<String>,
}

async fn branding_submit(
    State(state): State<AppState>,
    Extension(mut tenant): Extension<Tenant>,
    user: CurrentUser,
    Form(form): Form<BrandingForm>,
) -> AppResult<BrandingTpl> {
    require_admin(&user, &state)?;
    let name = form.name.trim();
    let logo = form.logo_url.as_deref().map(str::trim);
    let support = form.support_email.trim();
    let error = if name.is_empty() {
        Some("Le nom est obligatoire.")
    } else if !is_hex_color(&form.primary_color) || !is_hex_color(&form.accent_color) {
        Some("Les couleurs doivent être au format #rrggbb.")
    } else if contrast_with_white(&form.primary_color) < 4.5 {
        Some("La couleur principale est trop claire : le texte blanc des boutons serait illisible. Choisissez une teinte plus foncée.")
    } else if logo
        .is_some_and(|l| !l.is_empty() && !(l.starts_with("https://") || l.starts_with('/')))
    {
        Some("Le logo doit être une URL https:// ou un chemin commençant par /.")
    } else if logo.is_some_and(|l| l.starts_with("https://")) && !state.config.allow_external_logos
    {
        Some("Les logos hébergés ailleurs sont désactivés : envoyez le fichier du logo.")
    } else if !support.is_empty() && !support.contains('@') {
        Some("Adresse de support invalide.")
    } else if form
        .locale
        .as_deref()
        .is_some_and(|l| l != "auto" && crate::i18n::supported(l) != Some(l))
    {
        Some("Langue inconnue.")
    } else {
        None
    };
    if let Some(e) = error {
        return branding_tpl(&state, &tenant, &user, None, Some(e.into())).await;
    }
    // Sans champ d'adresse, le logo actuel (hébergé) est conservé.
    let logo = match logo {
        Some(l) => Some(l.to_string()).filter(|s| !s.is_empty()),
        None => tenant.logo_url.clone(),
    };
    let support = Some(support.to_string()).filter(|s| !s.is_empty());
    let locale = form.locale.clone().unwrap_or_else(|| tenant.locale.clone());
    let client = state.pool.get().await?;
    client
        .execute(
            "UPDATE tenants SET name = $2, logo_url = $3, primary_color = $4, accent_color = $5, support_email = $6, \
             locale = $7 WHERE id = $1",
            &[&tenant.id, &name, &logo, &form.primary_color, &form.accent_color, &support, &locale],
        )
        .await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "admin.branding_updated",
        serde_json::json!({}),
    )
    .await;
    tenant.name = name.to_string();
    tenant.logo_url = logo;
    tenant.primary_color = form.primary_color;
    tenant.accent_color = form.accent_color;
    tenant.support_email = support;
    tenant.locale = locale;
    branding_tpl(
        &state,
        &tenant,
        &user,
        Some("Personnalisation enregistrée.".into()),
        None,
    )
    .await
}

async fn logo_upload(
    State(state): State<AppState>,
    Extension(mut tenant): Extension<Tenant>,
    user: CurrentUser,
    form: axum::extract::Multipart,
) -> AppResult<BrandingTpl> {
    require_admin(&user, &state)?;
    match super::logos::store(&state, tenant.id, form).await? {
        Ok(url) => {
            db::audit(
                &state.pool,
                tenant.id,
                Some(user.id),
                "admin.logo_uploaded",
                serde_json::json!({}),
            )
            .await;
            tenant.logo_url = Some(url);
            branding_tpl(
                &state,
                &tenant,
                &user,
                Some("Logo enregistré.".into()),
                None,
            )
            .await
        }
        Err(e) => branding_tpl(&state, &tenant, &user, None, Some(e)).await,
    }
}

async fn logo_delete(
    State(state): State<AppState>,
    Extension(mut tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<BrandingTpl> {
    require_admin(&user, &state)?;
    super::logos::remove(&state, tenant.id).await?;
    if tenant
        .logo_url
        .as_deref()
        .is_some_and(|u| u.starts_with("/brand/logo"))
    {
        tenant.logo_url = None;
    }
    branding_tpl(&state, &tenant, &user, Some("Logo retiré.".into()), None).await
}

#[derive(Deserialize)]
struct DomainForm {
    domain: String,
}

fn is_valid_domain(d: &str) -> bool {
    d.len() <= 253
        && d.contains('.')
        && d.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

/// Enregistre un domaine pour un espace. Sauf en mode `trust`, il n'est routé
/// qu'après vérification DNS (V4) : sinon un administrateur pourrait capter un
/// domaine qui ne lui appartient pas.
async fn insert_domain(
    tx: &deadpool_postgres::Transaction<'_>,
    state: &AppState,
    domain: &str,
    tenant_id: Uuid,
) -> AppResult<bool> {
    let verified = state.config.domain_verification == "trust";
    let token = crate::auth::session::new_token()[..32].to_string();
    let inserted = tx
        .execute(
            "INSERT INTO tenant_domains (domain, tenant_id, verified, verification_token) \
             VALUES ($1, $2, $3, $4) ON CONFLICT (domain) DO NOTHING",
            &[&domain, &tenant_id, &verified, &token],
        )
        .await?;
    Ok(inserted == 1)
}

async fn domain_add(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Form(form): Form<DomainForm>,
) -> AppResult<BrandingTpl> {
    require_admin(&user, &state)?;
    let domain = normalize_host(&form.domain);
    if !is_valid_domain(&domain) {
        return branding_tpl(
            &state,
            &tenant,
            &user,
            None,
            Some("Nom de domaine invalide.".into()),
        )
        .await;
    }
    let mut client = state.pool.get().await?;
    let tx = client.transaction().await?;
    if !insert_domain(&tx, &state, &domain, tenant.id).await? {
        return branding_tpl(
            &state,
            &tenant,
            &user,
            None,
            Some("Ce domaine est déjà utilisé.".into()),
        )
        .await;
    }
    tx.commit().await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "admin.domain_added",
        serde_json::json!({ "domain": domain }),
    )
    .await;
    branding_tpl(
        &state,
        &tenant,
        &user,
        Some(format!("Domaine {domain} ajouté. Publiez l'enregistrement TXT indiqué, puis lancez la vérification.")),
        None,
    )
    .await
}

#[derive(Deserialize)]
struct VerifyForm {
    domain: String,
    #[serde(default)]
    back: String,
}

/// Vérifie un domaine de l'espace, ou d'un espace client pour un revendeur.
async fn domain_verify(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Form(form): Form<VerifyForm>,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    let domain = normalize_host(&form.domain);
    let client = state.pool.get().await?;
    let row = client
        .query_opt(
            "SELECT d.verification_token, d.verified FROM tenant_domains d JOIN tenants t ON t.id = d.tenant_id \
             WHERE d.domain = $1 AND (t.id = $2 OR ($3 AND t.parent_id = $2))",
            &[&domain, &tenant.id, &tenant.is_reseller],
        )
        .await?
        .ok_or(AppError::NotFound)?;
    let token: Option<String> = row.get(0);
    let already: bool = row.get(1);
    let ok = already
        || match token {
            Some(t) => crate::dns::txt_contains(&domain, &t).await,
            None => false,
        };
    if ok && !already {
        client
            .execute(
                "UPDATE tenant_domains SET verified = TRUE WHERE domain = $1",
                &[&domain],
            )
            .await?;
        db::audit(
            &state.pool,
            tenant.id,
            Some(user.id),
            "admin.domain_verified",
            serde_json::json!({ "domain": domain }),
        )
        .await;
    }
    let (message, error) = if ok {
        (
            Some(format!(
                "Le domaine {domain} est vérifié et désormais actif."
            )),
            None,
        )
    } else {
        (
            None,
            Some(format!(
                "Enregistrement TXT introuvable pour {}. La propagation DNS peut prendre quelques minutes.",
                crate::dns::challenge_name(&domain)
            )),
        )
    };
    if form.back == "tenants" && tenant.is_reseller {
        Ok(tenants_tpl(&state, &tenant, &user, message, error, None)
            .await?
            .into_response())
    } else {
        Ok(branding_tpl(&state, &tenant, &user, message, error)
            .await?
            .into_response())
    }
}

// ---------------------------------------------------------------------------
// Revendeurs : espaces clients
// ---------------------------------------------------------------------------

pub struct ChildTenant {
    pub name: String,
    pub slug: String,
    pub users: i64,
    pub seats: Option<i32>,
    pub domain: Option<DomainRow>,
    pub modules: Vec<ModuleToggle>,
}

/// Un module et son état pour un espace.
pub struct ModuleToggle {
    pub code: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub licensed: bool,
    pub enabled: bool,
}

/// Modules du cœur et satellites déclarés : (code, libellé, description).
pub fn all_modules() -> Vec<(&'static str, &'static str, &'static str)> {
    MODULES
        .iter()
        .map(|(code, label, description, _)| (*code, *label, *description))
        .chain(crate::extensions::registry().iter().map(|e| {
            (
                e.module.as_str(),
                e.name.as_str(),
                "Module satellite déclaré par l'opérateur de l'instance.",
            )
        }))
        .collect()
}

pub fn module_toggles(tenant: &Tenant) -> Vec<ModuleToggle> {
    all_modules()
        .into_iter()
        .map(|(code, label, description)| ModuleToggle {
            code,
            label,
            description,
            licensed: tenant.licensed(code),
            enabled: tenant.has_module(code),
        })
        .collect()
}

/// Codes de modules cochés dans un formulaire (champs `module=<code>`).
fn checked_modules(body: &str) -> Vec<String> {
    url_pairs(body)
        .filter(|(k, _)| k == "module")
        .map(|(_, v)| v)
        .filter(|v| all_modules().iter().any(|(c, ..)| c == v))
        .collect()
}

fn url_pairs(body: &str) -> impl Iterator<Item = (String, String)> + '_ {
    body.split('&').filter_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        let decode = |s: &str| {
            let s = s.replace('+', " ");
            let bytes = s.as_bytes();
            let mut out = Vec::with_capacity(bytes.len());
            let mut i = 0;
            while i < bytes.len() {
                if bytes[i] == b'%' && i + 2 < bytes.len() {
                    if let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                        out.push(b);
                        i += 3;
                        continue;
                    }
                }
                out.push(bytes[i]);
                i += 1;
            }
            String::from_utf8_lossy(&out).into_owned()
        };
        Some((decode(k), decode(v)))
    })
}

/// L'espace active ou désactive les modules ouverts par son offre.
async fn modules_submit(
    State(state): State<AppState>,
    Extension(mut tenant): Extension<Tenant>,
    user: CurrentUser,
    body: String,
) -> AppResult<BrandingTpl> {
    require_admin(&user, &state)?;
    let checked = checked_modules(&body);
    let disabled: Vec<String> = all_modules()
        .iter()
        .map(|(c, ..)| c.to_string())
        .filter(|c| tenant.licensed(c) && !checked.contains(c))
        .collect();
    let client = state.pool.get().await?;
    client
        .execute(
            "UPDATE tenants SET disabled_modules = $2 WHERE id = $1",
            &[&tenant.id, &disabled],
        )
        .await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "admin.modules_updated",
        serde_json::json!({ "disabled": disabled }),
    )
    .await;
    tenant.disabled_modules = disabled;
    branding_tpl(
        &state,
        &tenant,
        &user,
        Some("Modules mis à jour.".into()),
        None,
    )
    .await
}

/// Le revendeur fixe les modules ouverts à un espace client (son offre).
async fn child_modules_submit(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(slug): Path<String>,
    body: String,
) -> AppResult<TenantsTpl> {
    require_admin(&user, &state)?;
    require_reseller(&tenant)?;
    let checked = checked_modules(&body);
    let licensed: Option<Vec<String>> = (checked.len() < all_modules().len()).then_some(checked);
    let client = state.pool.get().await?;
    let n = client
        .execute(
            "UPDATE tenants SET licensed_modules = $3 WHERE slug = $1 AND parent_id = $2",
            &[&slug, &tenant.id, &licensed],
        )
        .await?;
    if n == 0 {
        return Err(AppError::NotFound);
    }
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "reseller.modules_licensed",
        serde_json::json!({ "slug": slug, "modules": licensed }),
    )
    .await;
    tenants_tpl(
        &state,
        &tenant,
        &user,
        Some(format!("Offre de « {slug} » mise à jour.")),
        None,
        None,
    )
    .await
}

#[derive(Template)]
#[template(path = "admin/tenants.html")]
struct TenantsTpl {
    brand: Brand,
    user: Option<UserView>,
    children: Vec<ChildTenant>,
    created: Option<CreatedCredential>,
    message: Option<String>,
    error: Option<String>,
}

async fn tenants_tpl(
    state: &AppState,
    tenant: &Tenant,
    user: &CurrentUser,
    message: Option<String>,
    error: Option<String>,
    created: Option<CreatedCredential>,
) -> AppResult<TenantsTpl> {
    let client = state.pool.get().await?;
    let children = client
        .query(
            "SELECT t.name, t.slug, t.licensed_modules, t.seat_limit, d.domain, COALESCE(d.verified, FALSE) AS verified, d.verification_token, \
                    (SELECT count(*) FROM users u WHERE u.tenant_id = t.id AND u.is_active) AS users \
             FROM tenants t \
             LEFT JOIN LATERAL (SELECT domain, verified, verification_token FROM tenant_domains \
                                WHERE tenant_id = t.id ORDER BY created_at LIMIT 1) d ON TRUE \
             WHERE t.parent_id = $1 ORDER BY t.name",
            &[&tenant.id],
        )
        .await?
        .iter()
        .map(|r| ChildTenant {
            name: r.get("name"),
            slug: r.get("slug"),
            users: r.get("users"),
            seats: r.get("seat_limit"),
            domain: r.get::<_, Option<String>>("domain").map(|_| DomainRow::from_row(r)),
            modules: {
                let licensed: Option<Vec<String>> = r.get("licensed_modules");
                all_modules()
                    .into_iter()
                    .map(|(code, label, description)| ModuleToggle {
                        code,
                        label,
                        description,
                        licensed: licensed.as_ref().map_or(true, |l| l.iter().any(|m| m == code)),
                        enabled: true,
                    })
                    .collect()
            },
        })
        .collect();
    Ok(TenantsTpl {
        brand: tenant.brand(),
        user: Some(user.view(tenant)),
        children,
        created,
        message,
        error,
    })
}

fn require_reseller(tenant: &Tenant) -> AppResult<()> {
    if tenant.is_reseller {
        Ok(())
    } else {
        Err(AppError::Forbidden)
    }
}

async fn tenants_page(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<TenantsTpl> {
    require_admin(&user, &state)?;
    require_reseller(&tenant)?;
    tenants_tpl(&state, &tenant, &user, None, None, None).await
}

#[derive(Deserialize)]
struct TenantForm {
    name: String,
    slug: String,
    domain: String,
    admin_name: String,
    admin_email: String,
}

/// Crée un espace client et son premier administrateur. L'espace n'accepte
/// pas d'inscription libre (V1) : le mot de passe temporaire est affiché une
/// seule fois au revendeur, qui le transmet au client.
async fn tenant_create(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Form(form): Form<TenantForm>,
) -> AppResult<TenantsTpl> {
    require_admin(&user, &state)?;
    require_reseller(&tenant)?;
    let name = form.name.trim();
    let slug = form.slug.trim().to_lowercase();
    let domain = normalize_host(&form.domain);
    let admin = match parse_user(&form.admin_email, &form.admin_name, "", "admin", "") {
        Ok(a) => a,
        Err(msg) => return tenants_tpl(&state, &tenant, &user, None, Some(msg), None).await,
    };
    if name.is_empty() || !is_valid_slug(&slug) || !is_valid_domain(&domain) {
        return tenants_tpl(
            &state,
            &tenant,
            &user,
            None,
            Some(
                "Nom, identifiant (minuscules, chiffres, tirets) et domaine valides requis.".into(),
            ),
            None,
        )
        .await;
    }
    let mut client = state.pool.get().await?;
    let tx = client.transaction().await?;
    let child = tx
        .query_opt(
            "INSERT INTO tenants (parent_id, slug, name, primary_color, accent_color, logo_url) \
             VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT (slug) DO NOTHING RETURNING id",
            &[
                &tenant.id,
                &slug,
                &name,
                &tenant.primary_color,
                &tenant.accent_color,
                &tenant.logo_url,
            ],
        )
        .await?;
    let Some(child) = child else {
        return tenants_tpl(
            &state,
            &tenant,
            &user,
            None,
            Some("Cet identifiant est déjà pris.".into()),
            None,
        )
        .await;
    };
    let child_id: Uuid = child.get(0);
    if !insert_domain(&tx, &state, &domain, child_id).await? {
        return tenants_tpl(
            &state,
            &tenant,
            &user,
            None,
            Some("Ce domaine est déjà utilisé.".into()),
            None,
        )
        .await;
    }
    let admin_id: Uuid = tx
        .query_one(
            "INSERT INTO users (tenant_id, email, name, department, role) \
             VALUES ($1, $2, $3, $4, 'admin') RETURNING id",
            &[&child_id, &admin.email, &admin.name, &admin.department],
        )
        .await?
        .get(0);
    let child_tenant = Tenant::from_row(
        &tx.query_one(
            &format!("SELECT {TENANT_COLS} FROM tenants t WHERE t.id = $1"),
            &[&child_id],
        )
        .await?,
    );
    tx.commit().await?;
    drop(client);
    let mut created = Vec::new();
    let mut errors = Vec::new();
    invite_new(
        &state,
        &child_tenant,
        admin_id,
        &admin,
        &mut created,
        &mut errors,
    )
    .await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "reseller.tenant_created",
        serde_json::json!({ "tenant_id": child_id, "slug": slug, "domain": domain, "admin": admin.email }),
    )
    .await;
    tenants_tpl(
        &state,
        &tenant,
        &user,
        Some(format!(
            "Espace « {name} » créé. Vérifiez son domaine ; son administrateur ({}) a reçu une invitation.",
            admin.email
        )),
        (!errors.is_empty()).then(|| errors.join(" ")),
        created.into_iter().next(),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_parsing() {
        let u = parse_user(" Alice@Acme.fr ", "Alice", "", "", "").unwrap();
        assert_eq!(u.email, "alice@acme.fr");
        assert_eq!(u.department, "Général");
        assert_eq!(u.role, "learner");
        assert!(parse_user("pas-un-email", "", "", "", "").is_err());
        assert!(parse_user("a@b.fr", "", "", "superadmin", "").is_err());
        assert!(parse_user("a@b.fr", "", "", "", "06 12 34 56 78").is_err());
        let u = parse_user("a@b.fr", "", "", "", "+33 6 12.34-56-78").unwrap();
        assert_eq!(u.phone.as_deref(), Some("+33612345678"));
        assert_eq!(normalize_phone("").unwrap(), None);
        assert!(normalize_phone("+0612").is_err());
    }

    #[test]
    fn domain_validation() {
        assert!(is_valid_domain("securite.client.fr"));
        assert!(!is_valid_domain("localhost"));
        assert!(!is_valid_domain("-bad.fr"));
        assert!(!is_valid_domain("a..fr"));
    }
}
