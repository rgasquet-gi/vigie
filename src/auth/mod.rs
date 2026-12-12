// SPDX-License-Identifier: Apache-2.0
//! Authentification : mot de passe (Argon2id), MFA TOTP, sessions, rôles.
//!
//! SSO OIDC / SAML et provisionnement SCIM : voir ROADMAP.md. Le schéma
//! (`users.external_id`, `password_hash` facultatif) est déjà prêt.

pub mod mfa;
pub mod password;
pub mod session;

use askama::Template;
use axum::{
    extract::State,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
    Extension, Form, Router,
};
use axum_extra::extract::cookie::CookieJar;
use serde::Deserialize;

pub use session::{require_admin, require_manager, CurrentUser, PendingMfa};

use crate::{
    db,
    error::AppResult,
    state::AppState,
    tenant::Tenant,
    views::{Brand, UserView},
    AppError,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/login", get(login_page).post(login_submit))
        .route(
            "/login/mfa",
            get(mfa_challenge_page).post(mfa_challenge_submit),
        )
        .route("/register", get(register_page).post(register_submit))
        .route("/logout", post(logout))
        .route("/account/mfa", get(mfa_setup_page).post(mfa_setup_submit))
}

// ---------------------------------------------------------------------------
// Gabarits
// ---------------------------------------------------------------------------

#[derive(Template)]
#[template(path = "auth/login.html")]
struct LoginTpl {
    brand: Brand,
    user: Option<UserView>,
    error: Option<String>,
    can_register: bool,
    tip: &'static str,
}

/// « Réflexe du jour » affiché sur la page de connexion.
const TIPS: [&str; 6] = [
    "Une demande de validation de connexion que vous n'avez pas lancée ? Refusez-la : quelqu'un connaît votre mot de passe.",
    "Avant de cliquer, survolez le lien : l'adresse qui s'affiche doit être celle du site attendu.",
    "Personne, pas même le support informatique, n'a besoin de votre mot de passe.",
    "Un changement de coordonnées bancaires se vérifie toujours par téléphone, au numéro déjà connu.",
    "Vous avez cliqué sur un lien douteux ? Prévenez tout de suite l'équipe sécurité : c'est le bon réflexe, pas une faute.",
    "Une clé USB trouvée ne se branche pas : remettez-la au service informatique.",
];

fn tip_of_the_day() -> &'static str {
    let day = chrono::Utc::now().timestamp() / 86_400;
    TIPS[(day as usize) % TIPS.len()]
}

#[derive(Template)]
#[template(path = "auth/mfa_challenge.html")]
struct MfaChallengeTpl {
    brand: Brand,
    user: Option<UserView>,
    error: Option<String>,
}

#[derive(Template)]
#[template(path = "auth/register.html")]
struct RegisterTpl {
    brand: Brand,
    user: Option<UserView>,
    error: Option<String>,
}

#[derive(Template)]
#[template(path = "auth/mfa_setup.html")]
struct MfaSetupTpl {
    brand: Brand,
    user: Option<UserView>,
    enabled: bool,
    secret: String,
    otpauth_url: String,
    error: Option<String>,
    message: Option<String>,
}

// ---------------------------------------------------------------------------
// Connexion
// ---------------------------------------------------------------------------

async fn tenant_has_users(state: &AppState, tenant: &Tenant) -> AppResult<bool> {
    let client = state.pool.get().await?;
    let row = client
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM users WHERE tenant_id = $1)",
            &[&tenant.id],
        )
        .await?;
    Ok(row.get(0))
}

async fn login_page(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
) -> AppResult<Response> {
    let can_register = !tenant_has_users(&state, &tenant).await?;
    Ok(LoginTpl {
        brand: tenant.brand(),
        user: None,
        error: None,
        can_register,
        tip: tip_of_the_day(),
    }
    .into_response())
}

#[derive(Deserialize)]
struct LoginForm {
    email: String,
    password: String,
}

async fn login_submit(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    jar: CookieJar,
    Form(form): Form<LoginForm>,
) -> AppResult<Response> {
    let client = state.pool.get().await?;
    let row = client
        .query_opt(
            "SELECT id, password_hash, totp_enabled FROM users \
             WHERE tenant_id = $1 AND lower(email) = lower($2) AND is_active",
            &[&tenant.id, &form.email.trim()],
        )
        .await?;
    drop(client);

    let stored_hash: Option<String> = row.as_ref().and_then(|r| r.get("password_hash"));
    let ok = password::verify_async(form.password, stored_hash).await;

    let Some(row) = row.filter(|_| ok) else {
        return Ok(LoginTpl {
            brand: tenant.brand(),
            user: None,
            error: Some("Identifiants incorrects.".into()),
            can_register: false,
            tip: tip_of_the_day(),
        }
        .into_response());
    };

    let user_id: uuid::Uuid = row.get("id");
    let totp_enabled: bool = row.get("totp_enabled");
    let token = session::create(
        &state.pool,
        user_id,
        tenant.id,
        !totp_enabled,
        state.config.session_ttl_hours,
    )
    .await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user_id),
        "auth.login",
        serde_json::json!({}),
    )
    .await;

    let jar = jar.add(session::cookie(token, state.config.secure_cookies));
    let target = if totp_enabled { "/login/mfa" } else { "/" };
    Ok((jar, Redirect::to(target)).into_response())
}

async fn mfa_challenge_page(
    Extension(tenant): Extension<Tenant>,
    _pending: PendingMfa,
) -> MfaChallengeTpl {
    MfaChallengeTpl {
        brand: tenant.brand(),
        user: None,
        error: None,
    }
}

#[derive(Deserialize)]
struct CodeForm {
    code: String,
}

async fn mfa_challenge_submit(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    pending: PendingMfa,
    Form(form): Form<CodeForm>,
) -> AppResult<Response> {
    let client = state.pool.get().await?;
    let row = client
        .query_one(
            "SELECT totp_secret FROM users WHERE id = $1",
            &[&pending.user.id],
        )
        .await?;
    let secret: Option<String> = row.get(0);
    let valid = match secret {
        Some(s) => mfa::verify(&s, &form.code)?,
        None => false,
    };
    if !valid {
        db::audit(
            &state.pool,
            tenant.id,
            Some(pending.user.id),
            "auth.mfa_failed",
            serde_json::json!({}),
        )
        .await;
        return Ok(MfaChallengeTpl {
            brand: tenant.brand(),
            user: None,
            error: Some(
                "Code invalide. Réessayez avec le code affiché dans votre application.".into(),
            ),
        }
        .into_response());
    }
    session::mark_mfa_verified(&state.pool, &pending.token_hash).await?;
    Ok(Redirect::to("/").into_response())
}

async fn logout(State(state): State<AppState>, jar: CookieJar) -> AppResult<Response> {
    if let Some(c) = jar.get(session::COOKIE_NAME) {
        session::destroy(&state.pool, c.value()).await?;
    }
    let jar = jar.remove(session::removal_cookie());
    Ok((jar, Redirect::to("/login")).into_response())
}

// ---------------------------------------------------------------------------
// Création du premier administrateur d'un espace (bootstrap)
// ---------------------------------------------------------------------------

async fn register_page(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
) -> AppResult<Response> {
    if tenant_has_users(&state, &tenant).await? {
        return Ok(Redirect::to("/login").into_response());
    }
    Ok(RegisterTpl {
        brand: tenant.brand(),
        user: None,
        error: None,
    }
    .into_response())
}

#[derive(Deserialize)]
struct RegisterForm {
    name: String,
    email: String,
    password: String,
}

async fn register_submit(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    jar: CookieJar,
    Form(form): Form<RegisterForm>,
) -> AppResult<Response> {
    let render_error = |msg: String| {
        RegisterTpl {
            brand: tenant.brand(),
            user: None,
            error: Some(msg),
        }
        .into_response()
    };
    let name = form.name.trim().to_string();
    let email = form.email.trim().to_lowercase();
    if name.is_empty() || !email.contains('@') {
        return Ok(render_error("Nom et adresse e-mail valides requis.".into()));
    }
    if let Err(msg) = password::validate_strength(&form.password) {
        return Ok(render_error(msg));
    }
    let hash = password::hash_async(form.password).await?;

    let client = state.pool.get().await?;
    // Insertion conditionnelle : uniquement si l'espace n'a encore aucun utilisateur.
    let row = client
        .query_opt(
            "INSERT INTO users (tenant_id, email, name, role, password_hash) \
             SELECT $1, $2, $3, 'admin', $4 \
             WHERE NOT EXISTS (SELECT 1 FROM users WHERE tenant_id = $1) \
             RETURNING id",
            &[&tenant.id, &email, &name, &hash],
        )
        .await?;
    let Some(row) = row else {
        return Err(AppError::Forbidden);
    };
    let user_id: uuid::Uuid = row.get(0);
    db::audit(
        &state.pool,
        tenant.id,
        Some(user_id),
        "auth.bootstrap_admin",
        serde_json::json!({ "email": email }),
    )
    .await;

    let token = session::create(
        &state.pool,
        user_id,
        tenant.id,
        true,
        state.config.session_ttl_hours,
    )
    .await?;
    let jar = jar.add(session::cookie(token, state.config.secure_cookies));
    Ok((jar, Redirect::to("/account/mfa")).into_response())
}

// ---------------------------------------------------------------------------
// Enrôlement MFA
// ---------------------------------------------------------------------------

async fn load_or_create_secret(state: &AppState, user: &CurrentUser) -> AppResult<String> {
    let client = state.pool.get().await?;
    let row = client
        .query_one("SELECT totp_secret FROM users WHERE id = $1", &[&user.id])
        .await?;
    if let Some(secret) = row.get::<_, Option<String>>(0) {
        return Ok(secret);
    }
    let secret = mfa::generate_secret();
    client
        .execute(
            "UPDATE users SET totp_secret = $2 WHERE id = $1 AND totp_enabled = FALSE",
            &[&user.id, &secret],
        )
        .await?;
    Ok(secret)
}

async fn mfa_setup_tpl(
    state: &AppState,
    tenant: &Tenant,
    user: &CurrentUser,
    error: Option<String>,
    message: Option<String>,
) -> AppResult<MfaSetupTpl> {
    let enabled = user.totp_enabled;
    let (secret, otpauth_url) = if enabled {
        (String::new(), String::new())
    } else {
        let secret = load_or_create_secret(state, user).await?;
        let url = mfa::provisioning_url(&secret, &tenant.name, &user.email)?;
        (secret, url)
    };
    Ok(MfaSetupTpl {
        brand: tenant.brand(),
        user: Some(user.view(tenant)),
        enabled,
        secret,
        otpauth_url,
        error,
        message,
    })
}

async fn mfa_setup_page(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<MfaSetupTpl> {
    mfa_setup_tpl(&state, &tenant, &user, None, None).await
}

async fn mfa_setup_submit(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    mut user: CurrentUser,
    Form(form): Form<CodeForm>,
) -> AppResult<MfaSetupTpl> {
    if user.totp_enabled {
        return mfa_setup_tpl(&state, &tenant, &user, None, None).await;
    }
    let secret = load_or_create_secret(&state, &user).await?;
    if !mfa::verify(&secret, &form.code)? {
        return mfa_setup_tpl(
            &state,
            &tenant,
            &user,
            Some("Code invalide, réessayez.".into()),
            None,
        )
        .await;
    }
    let client = state.pool.get().await?;
    client
        .execute(
            "UPDATE users SET totp_enabled = TRUE WHERE id = $1",
            &[&user.id],
        )
        .await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "auth.mfa_enabled",
        serde_json::json!({}),
    )
    .await;
    user.totp_enabled = true;
    mfa_setup_tpl(
        &state,
        &tenant,
        &user,
        None,
        Some("La double authentification est activée sur votre compte.".into()),
    )
    .await
}
