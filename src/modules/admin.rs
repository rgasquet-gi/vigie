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
    auth::{password, require_admin, CurrentUser},
    db,
    error::AppResult,
    state::AppState,
    tenant::{contrast_with_white, is_hex_color, is_valid_slug, normalize_host, Tenant},
    views::{Brand, UserView},
    AppError,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/admin/users", get(users_page).post(user_create))
        .route("/admin/users/import", post(users_import))
        .route("/admin/users/:id/deactivate", post(user_deactivate))
        .route("/admin/branding", get(branding_page).post(branding_submit))
        .route("/admin/domains", post(domain_add))
        .route("/admin/tenants", get(tenants_page).post(tenant_create))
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
}

pub struct CreatedCredential {
    pub email: String,
    pub temporary_password: String,
}

#[derive(Template)]
#[template(path = "admin/users.html")]
struct UsersTpl {
    brand: Brand,
    user: Option<UserView>,
    users: Vec<UserRow>,
    created: Vec<CreatedCredential>,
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
            "SELECT id, name, email, department, role, is_active, totp_enabled FROM users \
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
        })
        .collect();
    Ok(UsersTpl {
        brand: tenant.brand(),
        user: Some(user.view(tenant)),
        users,
        created,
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
}

fn parse_user(email: &str, name: &str, department: &str, role: &str) -> Result<NewUser, String> {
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
    })
}

/// Crée ou met à jour un utilisateur. Renvoie le mot de passe temporaire s'il a été créé.
async fn upsert_user(state: &AppState, tenant_id: Uuid, u: &NewUser) -> AppResult<Option<String>> {
    let client = state.pool.get().await?;
    let updated = client
        .execute(
            "UPDATE users SET name = $3, department = $4, role = $5, is_active = TRUE \
             WHERE tenant_id = $1 AND lower(email) = $2",
            &[&tenant_id, &u.email, &u.name, &u.department, &u.role],
        )
        .await?;
    if updated > 0 {
        return Ok(None);
    }
    let temporary = password::generate_temporary();
    let hash = password::hash_async(temporary.clone()).await?;
    client
        .execute(
            "INSERT INTO users (tenant_id, email, name, department, role, password_hash) \
             VALUES ($1, $2, $3, $4, $5, $6)",
            &[&tenant_id, &u.email, &u.name, &u.department, &u.role, &hash],
        )
        .await?;
    Ok(Some(temporary))
}

#[derive(Deserialize)]
struct UserForm {
    email: String,
    name: String,
    #[serde(default)]
    department: String,
    #[serde(default)]
    role: String,
}

async fn user_create(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Form(form): Form<UserForm>,
) -> AppResult<UsersTpl> {
    require_admin(&user, &state)?;
    let new = match parse_user(&form.email, &form.name, &form.department, &form.role) {
        Ok(n) => n,
        Err(msg) => return users_tpl(&state, &tenant, &user, vec![], None, Some(msg)).await,
    };
    let created = match upsert_user(&state, tenant.id, &new).await? {
        Some(p) => vec![CreatedCredential {
            email: new.email.clone(),
            temporary_password: p,
        }],
        None => vec![],
    };
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "admin.user_upsert",
        serde_json::json!({ "email": new.email, "role": new.role }),
    )
    .await;
    let message = if created.is_empty() {
        Some(format!("{} mis à jour.", new.email))
    } else {
        None
    };
    users_tpl(&state, &tenant, &user, created, message, None).await
}

#[derive(Deserialize)]
struct ImportForm {
    csv: String,
}

/// Import CSV (synchronisation d'annuaire basique).
/// Format : `email;nom;service;rôle` (séparateur `;` ou `,`, en-tête facultatif).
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
        match parse_user(get(0), get(1), get(2), get(3)) {
            Ok(u) => match upsert_user(&state, tenant.id, &u).await? {
                Some(p) => created.push(CreatedCredential {
                    email: u.email,
                    temporary_password: p,
                }),
                None => updated += 1,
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

// ---------------------------------------------------------------------------
// Marque blanche et domaines
// ---------------------------------------------------------------------------

#[derive(Template)]
#[template(path = "admin/branding.html")]
struct BrandingTpl {
    brand: Brand,
    user: Option<UserView>,
    logo_url: String,
    support_email: String,
    domains: Vec<String>,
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
            "SELECT domain FROM tenant_domains WHERE tenant_id = $1 ORDER BY created_at",
            &[&tenant.id],
        )
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect();
    Ok(BrandingTpl {
        brand: tenant.brand(),
        user: Some(user.view(tenant)),
        logo_url: tenant.logo_url.clone().unwrap_or_default(),
        support_email: tenant.support_email.clone().unwrap_or_default(),
        domains,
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
    #[serde(default)]
    logo_url: String,
    primary_color: String,
    accent_color: String,
    #[serde(default)]
    support_email: String,
}

async fn branding_submit(
    State(state): State<AppState>,
    Extension(mut tenant): Extension<Tenant>,
    user: CurrentUser,
    Form(form): Form<BrandingForm>,
) -> AppResult<BrandingTpl> {
    require_admin(&user, &state)?;
    let name = form.name.trim();
    let logo = form.logo_url.trim();
    let support = form.support_email.trim();
    let error = if name.is_empty() {
        Some("Le nom est obligatoire.")
    } else if !is_hex_color(&form.primary_color) || !is_hex_color(&form.accent_color) {
        Some("Les couleurs doivent être au format #rrggbb.")
    } else if contrast_with_white(&form.primary_color) < 4.5 {
        Some("La couleur principale est trop claire : le texte blanc des boutons serait illisible. Choisissez une teinte plus foncée.")
    } else if !logo.is_empty() && !(logo.starts_with("https://") || logo.starts_with('/')) {
        Some("Le logo doit être une URL https:// ou un chemin commençant par /.")
    } else if !support.is_empty() && !support.contains('@') {
        Some("Adresse de support invalide.")
    } else {
        None
    };
    if let Some(e) = error {
        return branding_tpl(&state, &tenant, &user, None, Some(e.into())).await;
    }
    let logo = Some(logo.to_string()).filter(|s| !s.is_empty());
    let support = Some(support.to_string()).filter(|s| !s.is_empty());
    let client = state.pool.get().await?;
    client
        .execute(
            "UPDATE tenants SET name = $2, logo_url = $3, primary_color = $4, accent_color = $5, support_email = $6 \
             WHERE id = $1",
            &[&tenant.id, &name, &logo, &form.primary_color, &form.accent_color, &support],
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
    branding_tpl(
        &state,
        &tenant,
        &user,
        Some("Personnalisation enregistrée.".into()),
        None,
    )
    .await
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
    let client = state.pool.get().await?;
    let inserted = client
        .execute(
            "INSERT INTO tenant_domains (domain, tenant_id) VALUES ($1, $2) ON CONFLICT (domain) DO NOTHING",
            &[&domain, &tenant.id],
        )
        .await?;
    if inserted == 0 {
        return branding_tpl(
            &state,
            &tenant,
            &user,
            None,
            Some("Ce domaine est déjà utilisé.".into()),
        )
        .await;
    }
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
        Some(format!(
            "Domaine {domain} ajouté. Faites pointer son DNS (CNAME) vers cette instance."
        )),
        None,
    )
    .await
}

// ---------------------------------------------------------------------------
// Revendeurs : espaces clients
// ---------------------------------------------------------------------------

pub struct ChildTenant {
    pub name: String,
    pub slug: String,
    pub domain: String,
    pub users: i64,
}

#[derive(Template)]
#[template(path = "admin/tenants.html")]
struct TenantsTpl {
    brand: Brand,
    user: Option<UserView>,
    children: Vec<ChildTenant>,
    message: Option<String>,
    error: Option<String>,
}

async fn tenants_tpl(
    state: &AppState,
    tenant: &Tenant,
    user: &CurrentUser,
    message: Option<String>,
    error: Option<String>,
) -> AppResult<TenantsTpl> {
    let client = state.pool.get().await?;
    let children = client
        .query(
            "SELECT t.name, t.slug, \
                    COALESCE((SELECT domain FROM tenant_domains d WHERE d.tenant_id = t.id ORDER BY created_at LIMIT 1), '') AS domain, \
                    (SELECT count(*) FROM users u WHERE u.tenant_id = t.id) AS users \
             FROM tenants t WHERE t.parent_id = $1 ORDER BY t.name",
            &[&tenant.id],
        )
        .await?
        .iter()
        .map(|r| ChildTenant {
            name: r.get("name"),
            slug: r.get("slug"),
            domain: r.get("domain"),
            users: r.get("users"),
        })
        .collect();
    Ok(TenantsTpl {
        brand: tenant.brand(),
        user: Some(user.view(tenant)),
        children,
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
    tenants_tpl(&state, &tenant, &user, None, None).await
}

#[derive(Deserialize)]
struct TenantForm {
    name: String,
    slug: String,
    domain: String,
}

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
    if name.is_empty() || !is_valid_slug(&slug) || !is_valid_domain(&domain) {
        return tenants_tpl(
            &state,
            &tenant,
            &user,
            None,
            Some(
                "Nom, identifiant (minuscules, chiffres, tirets) et domaine valides requis.".into(),
            ),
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
        )
        .await;
    };
    let child_id: Uuid = child.get(0);
    let inserted = tx
        .execute(
            "INSERT INTO tenant_domains (domain, tenant_id) VALUES ($1, $2) ON CONFLICT (domain) DO NOTHING",
            &[&domain, &child_id],
        )
        .await?;
    if inserted == 0 {
        return tenants_tpl(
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
        "reseller.tenant_created",
        serde_json::json!({ "tenant_id": child_id, "slug": slug, "domain": domain }),
    )
    .await;
    tenants_tpl(
        &state,
        &tenant,
        &user,
        Some(format!(
            "Espace « {name} » créé. Son premier administrateur s'inscrit sur https://{domain}/register."
        )),
        None,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_parsing() {
        let u = parse_user(" Alice@Acme.fr ", "Alice", "", "").unwrap();
        assert_eq!(u.email, "alice@acme.fr");
        assert_eq!(u.department, "Général");
        assert_eq!(u.role, "learner");
        assert!(parse_user("pas-un-email", "", "", "").is_err());
        assert!(parse_user("a@b.fr", "", "", "superadmin").is_err());
    }

    #[test]
    fn domain_validation() {
        assert!(is_valid_domain("securite.client.fr"));
        assert!(!is_valid_domain("localhost"));
        assert!(!is_valid_domain("-bad.fr"));
        assert!(!is_valid_domain("a..fr"));
    }
}
