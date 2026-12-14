// SPDX-License-Identifier: Apache-2.0
//! Authentification : mot de passe (Argon2id), MFA TOTP, sessions, rôles,
//! invitations (`account`) et SSO OpenID Connect (`sso`).

pub mod account;
pub mod mfa;
pub mod passkeys;
pub mod password;
pub mod session;
pub mod sso;
pub mod webauthn;

use askama::Template;
use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
    Extension, Form, Router,
};
use axum_extra::extract::cookie::CookieJar;
use serde::Deserialize;

pub use session::{
    require_admin, require_manager, require_mfa_if_privileged, CurrentUser, PendingMfa,
};

use crate::{
    db,
    error::AppResult,
    security::{constant_time_eq, throttle, ClientIp},
    state::AppState,
    tenant::Tenant,
    views::{Brand, UserView},
    AppError,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .merge(passkeys::routes())
        .route("/login", get(login_page).post(login_submit))
        .route(
            "/login/mfa",
            get(mfa_challenge_page).post(mfa_challenge_submit),
        )
        .route("/register", get(register_page).post(register_submit))
        .route("/logout", post(logout))
        .route("/account/mfa", get(mfa_setup_page).post(mfa_setup_submit))
        .route("/account/mfa/recovery", post(mfa_recovery_submit))
        .merge(account::routes())
        .merge(sso::routes())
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
    sso_label: Option<String>,
    /// Satellites fournisseurs de connexion (SAML…) actifs pour l'espace.
    login_providers: Vec<crate::views::NavLink>,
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
    let day = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() / 86_400)
        .unwrap_or(0);
    TIPS[(day as usize) % TIPS.len()]
}

#[derive(Template)]
#[template(path = "auth/mfa_challenge.html")]
struct MfaChallengeTpl {
    brand: Brand,
    user: Option<UserView>,
    error: Option<String>,
    /// Le compte a des passkeys : bouton proposé.
    passkeys: bool,
}

#[derive(Template)]
#[template(path = "auth/register.html")]
struct RegisterTpl {
    brand: Brand,
    user: Option<UserView>,
    error: Option<String>,
    needs_token: bool,
}

/// Seuils de limitation (fenêtre glissante de 15 minutes).
const MAX_LOGIN_FAILURES_PER_ACCOUNT: i64 = 10;
const MAX_LOGIN_FAILURES_PER_IP: i64 = 50;
const MAX_MFA_FAILURES: i64 = 5;
/// Au-delà, le mot de passe n'est même pas haché (protection contre l'épuisement CPU).
pub(crate) const MAX_PASSWORD_BYTES: usize = 1024;

#[derive(Template)]
#[template(path = "auth/mfa_setup.html")]
struct MfaSetupTpl {
    brand: Brand,
    user: Option<UserView>,
    enabled: bool,
    secret: String,
    otpauth_url: String,
    /// QR code de l'URL `otpauth://` (SVG, échappement inutile : produit par Vigie).
    qr: String,
    /// Codes de secours à afficher une seule fois (activation ou régénération).
    recovery_codes: Vec<String>,
    /// Codes de secours encore utilisables.
    recovery_left: i64,
    passkeys: Vec<passkeys::PasskeyRow>,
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

/// L'inscription du premier administrateur est-elle ouverte sur cet espace ?
async fn bootstrap_open(state: &AppState, tenant: &Tenant) -> AppResult<bool> {
    Ok(tenant.allow_self_bootstrap && !tenant_has_users(state, tenant).await?)
}

fn login_tpl(tenant: &Tenant, error: Option<String>, can_register: bool) -> LoginTpl {
    LoginTpl {
        brand: tenant.brand(),
        user: None,
        error,
        can_register,
        tip: tip_of_the_day(),
        sso_label: None,
        login_providers: crate::extensions::registry()
            .iter()
            .filter(|e| tenant.has_module(&e.module))
            .filter_map(|e| {
                e.login_label.as_ref().map(|label| crate::views::NavLink {
                    href: format!("/m/{}/public/login", e.slug),
                    label: label.clone(),
                })
            })
            .collect(),
    }
}

#[derive(Deserialize)]
struct LoginQuery {
    sso: Option<String>,
}

/// Message affiché après un échec du SSO (code fixe, jamais repris tel quel).
fn sso_error_message(code: &str) -> &'static str {
    match code {
        "domaine" => "Votre adresse n'appartient pas à un domaine autorisé pour cet espace.",
        "inconnu" => "Aucun compte ne correspond à votre identité. Demandez une invitation à votre administrateur.",
        "non-verifie" => "Le fournisseur d'identité n'a pas confirmé votre adresse e-mail.",
        "desactive" => "Ce compte est désactivé.",
        _ => "La connexion par l'authentification unique a échoué. Réessayez, ou utilisez votre mot de passe.",
    }
}

async fn login_page(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    axum::extract::Query(q): axum::extract::Query<LoginQuery>,
) -> AppResult<Response> {
    let can_register = bootstrap_open(&state, &tenant).await?;
    let error = q.sso.as_deref().map(|c| sso_error_message(c).to_string());
    let mut tpl = login_tpl(&tenant, error, can_register);
    tpl.sso_label = sso::button_label(&state, tenant.id).await?;
    Ok(tpl.into_response())
}

#[derive(Deserialize)]
struct LoginForm {
    email: String,
    password: String,
}

fn too_many_attempts(tenant: &Tenant) -> Response {
    (
        StatusCode::TOO_MANY_REQUESTS,
        login_tpl(
            tenant,
            Some("Trop de tentatives. Réessayez dans 15 minutes.".into()),
            false,
        ),
    )
        .into_response()
}

async fn login_submit(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    ClientIp(ip): ClientIp,
    jar: CookieJar,
    Form(form): Form<LoginForm>,
) -> AppResult<Response> {
    let email = form.email.trim().to_lowercase();
    let account_key = format!("login:{}:{}", tenant.id, email);
    let ip_key = format!("login-ip:{ip}");
    if throttle::exceeded(&state.pool, &account_key, MAX_LOGIN_FAILURES_PER_ACCOUNT).await?
        || throttle::exceeded(&state.pool, &ip_key, MAX_LOGIN_FAILURES_PER_IP).await?
    {
        db::audit(
            &state.pool,
            tenant.id,
            None,
            "auth.login_throttled",
            serde_json::json!({ "email": email, "ip": ip }),
        )
        .await;
        return Ok(too_many_attempts(&tenant));
    }

    let client = state.pool.get().await?;
    let row = client
        .query_opt(
            "SELECT id, password_hash, totp_enabled FROM users \
             WHERE tenant_id = $1 AND lower(email) = $2 AND is_active",
            &[&tenant.id, &email],
        )
        .await?;
    drop(client);

    let ok = if form.password.len() > MAX_PASSWORD_BYTES {
        false
    } else {
        let stored_hash: Option<String> = row.as_ref().and_then(|r| r.get("password_hash"));
        password::verify_async(form.password, stored_hash).await
    };

    let Some(row) = row.filter(|_| ok) else {
        throttle::record(&state.pool, &account_key).await?;
        throttle::record(&state.pool, &ip_key).await?;
        return Ok(
            login_tpl(&tenant, Some("Identifiants incorrects.".into()), false).into_response(),
        );
    };
    throttle::clear(&state.pool, &account_key).await?;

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
        serde_json::json!({ "ip": ip }),
    )
    .await;

    let jar = jar.add(session::cookie(token, state.config.secure_cookies));
    let target = if totp_enabled { "/login/mfa" } else { "/" };
    Ok((jar, Redirect::to(target)).into_response())
}

async fn mfa_challenge_page(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    pending: PendingMfa,
) -> AppResult<MfaChallengeTpl> {
    Ok(MfaChallengeTpl {
        brand: tenant.brand(),
        user: None,
        error: None,
        passkeys: passkeys::count(&state, pending.user.id).await? > 0,
    })
}

#[derive(Deserialize)]
struct CodeForm {
    code: String,
}

/// Vérifie un code TOTP et consomme son pas de temps : un code ne sert qu'une fois.
async fn check_totp(state: &AppState, user_id: uuid::Uuid, code: &str) -> AppResult<bool> {
    let client = state.pool.get().await?;
    let row = client
        .query_one("SELECT totp_secret FROM users WHERE id = $1", &[&user_id])
        .await?;
    let Some(secret) = row.get::<_, Option<String>>(0) else {
        return Ok(false);
    };
    let secret = crate::crypto::open("users.totp_secret", &secret)?;
    let Some(step) = mfa::verify_step(&secret, code)? else {
        return Ok(false);
    };
    let consumed = client
        .execute(
            "UPDATE users SET totp_last_step = $2 \
             WHERE id = $1 AND (totp_last_step IS NULL OR totp_last_step < $2)",
            &[&user_id, &(step as i64)],
        )
        .await?;
    Ok(consumed == 1)
}

async fn mfa_challenge_submit(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    jar: CookieJar,
    pending: PendingMfa,
    Form(form): Form<CodeForm>,
) -> AppResult<Response> {
    let key = format!("mfa:{}", pending.user.id);
    if throttle::exceeded(&state.pool, &key, MAX_MFA_FAILURES).await? {
        // Trop d'échecs : la session en attente est révoquée.
        session::destroy_by_hash(&state.pool, &pending.token_hash).await?;
        db::audit(
            &state.pool,
            tenant.id,
            Some(pending.user.id),
            "auth.mfa_locked",
            serde_json::json!({}),
        )
        .await;
        let jar = jar.remove(session::removal_cookie(state.config.secure_cookies));
        return Ok((jar, too_many_attempts(&tenant)).into_response());
    }
    let mut via_recovery = false;
    let ok = if check_totp(&state, pending.user.id, &form.code).await? {
        true
    } else {
        via_recovery = use_recovery_code(&state, pending.user.id, &form.code).await?;
        via_recovery
    };
    if !ok {
        throttle::record(&state.pool, &key).await?;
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
                "Code invalide ou déjà utilisé. Attendez le code suivant dans votre application, \
                 ou saisissez un code de secours."
                    .into(),
            ),
            passkeys: passkeys::count(&state, pending.user.id).await? > 0,
        }
        .into_response());
    }
    throttle::clear(&state.pool, &key).await?;
    // Nouvelle session à l'élévation de privilège : l'ancien jeton devient inutilisable.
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
        if via_recovery {
            "auth.mfa_recovery_used"
        } else {
            "auth.mfa_verified"
        },
        serde_json::json!({}),
    )
    .await;
    let jar = jar.add(session::cookie(token, state.config.secure_cookies));
    // Après un code de secours, la page MFA indique combien il en reste.
    let target = if via_recovery { "/account/mfa" } else { "/" };
    Ok((jar, Redirect::to(target)).into_response())
}

async fn logout(State(state): State<AppState>, jar: CookieJar) -> AppResult<Response> {
    let secure = state.config.secure_cookies;
    if let Some(c) = jar.get(session::cookie_name(secure)) {
        session::destroy(&state.pool, c.value()).await?;
    }
    let jar = jar.remove(session::removal_cookie(secure));
    Ok((jar, Redirect::to("/login")).into_response())
}

// ---------------------------------------------------------------------------
// Création du premier administrateur de l'espace racine (bootstrap)
// ---------------------------------------------------------------------------

async fn register_page(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
) -> AppResult<Response> {
    if !bootstrap_open(&state, &tenant).await? {
        return Ok(Redirect::to("/login").into_response());
    }
    Ok(RegisterTpl {
        brand: tenant.brand(),
        user: None,
        error: None,
        needs_token: state.config.bootstrap_token.is_some(),
    }
    .into_response())
}

#[derive(Deserialize)]
struct RegisterForm {
    name: String,
    email: String,
    password: String,
    #[serde(default)]
    token: String,
}

async fn register_submit(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    ClientIp(ip): ClientIp,
    jar: CookieJar,
    Form(form): Form<RegisterForm>,
) -> AppResult<Response> {
    // V1 : seul l'espace racine accepte une inscription, et seulement s'il est vide.
    if !tenant.allow_self_bootstrap {
        return Err(AppError::Forbidden);
    }
    let needs_token = state.config.bootstrap_token.is_some();
    let render_error = |msg: String| {
        RegisterTpl {
            brand: tenant.brand(),
            user: None,
            error: Some(msg),
            needs_token,
        }
        .into_response()
    };
    if let Some(expected) = &state.config.bootstrap_token {
        let key = format!("bootstrap-ip:{ip}");
        if throttle::exceeded(&state.pool, &key, MAX_MFA_FAILURES).await? {
            return Ok(too_many_attempts(&tenant));
        }
        if !constant_time_eq(form.token.trim(), expected) {
            throttle::record(&state.pool, &key).await?;
            return Ok(render_error("Jeton d'installation invalide.".into()));
        }
    }
    let name = form.name.trim().to_string();
    let email = form.email.trim().to_lowercase();
    if name.is_empty() || !email.contains('@') {
        return Ok(render_error("Nom et adresse e-mail valides requis.".into()));
    }
    if form.password.len() > MAX_PASSWORD_BYTES {
        return Ok(render_error("Mot de passe trop long.".into()));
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
        serde_json::json!({ "email": email, "ip": ip }),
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

/// Consomme un code de secours s'il est valide et inutilisé.
async fn use_recovery_code(state: &AppState, user_id: uuid::Uuid, code: &str) -> AppResult<bool> {
    let Some(code) = mfa::normalize_recovery(code) else {
        return Ok(false);
    };
    let client = state.pool.get().await?;
    let n = client
        .execute(
            "UPDATE mfa_recovery_codes SET used_at = now() \
             WHERE user_id = $1 AND code_hash = $2 AND used_at IS NULL",
            &[&user_id, &mfa::recovery_hash(user_id, &code)],
        )
        .await?;
    Ok(n == 1)
}

/// Remplace les codes de secours d'un compte et renvoie les nouveaux (en clair, une fois).
async fn new_recovery_codes(state: &AppState, user_id: uuid::Uuid) -> AppResult<Vec<String>> {
    let codes = mfa::generate_recovery_codes();
    let mut client = state.pool.get().await?;
    let tx = client.transaction().await?;
    tx.execute(
        "DELETE FROM mfa_recovery_codes WHERE user_id = $1",
        &[&user_id],
    )
    .await?;
    for code in &codes {
        let n = mfa::normalize_recovery(code).unwrap_or_default();
        tx.execute(
            "INSERT INTO mfa_recovery_codes (user_id, code_hash) VALUES ($1, $2)",
            &[&user_id, &mfa::recovery_hash(user_id, &n)],
        )
        .await?;
    }
    tx.commit().await?;
    Ok(codes)
}

async fn load_or_create_secret(state: &AppState, user: &CurrentUser) -> AppResult<String> {
    let client = state.pool.get().await?;
    let row = client
        .query_one("SELECT totp_secret FROM users WHERE id = $1", &[&user.id])
        .await?;
    if let Some(secret) = row.get::<_, Option<String>>(0) {
        return Ok(crate::crypto::open("users.totp_secret", &secret)?);
    }
    let secret = mfa::generate_secret();
    client
        .execute(
            "UPDATE users SET totp_secret = $2 WHERE id = $1 AND totp_enabled = FALSE",
            &[&user.id, &crate::crypto::seal("users.totp_secret", &secret)],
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
    recovery_codes: Option<Vec<String>>,
) -> AppResult<MfaSetupTpl> {
    let enabled = user.totp_enabled;
    let (secret, otpauth_url, qr) = if enabled {
        (String::new(), String::new(), String::new())
    } else {
        let secret = load_or_create_secret(state, user).await?;
        let url = mfa::provisioning_url(&secret, &tenant.name, &user.email)?;
        let qr = mfa::qr_svg(&url)?;
        (secret, url, qr)
    };
    let recovery_left: i64 = state
        .pool
        .get()
        .await?
        .query_one(
            "SELECT count(*) FROM mfa_recovery_codes WHERE user_id = $1 AND used_at IS NULL",
            &[&user.id],
        )
        .await?
        .get(0);
    Ok(MfaSetupTpl {
        brand: tenant.brand(),
        user: Some(user.view(tenant)),
        enabled,
        secret,
        otpauth_url,
        qr,
        recovery_codes: recovery_codes.unwrap_or_default(),
        recovery_left,
        passkeys: passkeys::list(state, user.id).await?,
        error,
        message,
    })
}

async fn mfa_setup_page(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<MfaSetupTpl> {
    mfa_setup_tpl(&state, &tenant, &user, None, None, None).await
}

async fn mfa_setup_submit(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    mut user: CurrentUser,
    Form(form): Form<CodeForm>,
) -> AppResult<MfaSetupTpl> {
    if user.totp_enabled {
        return mfa_setup_tpl(&state, &tenant, &user, None, None, None).await;
    }
    load_or_create_secret(&state, &user).await?;
    if !check_totp(&state, user.id, &form.code).await? {
        return mfa_setup_tpl(
            &state,
            &tenant,
            &user,
            Some("Code invalide, réessayez.".into()),
            None,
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
    let codes = new_recovery_codes(&state, user.id).await?;
    mfa_setup_tpl(
        &state,
        &tenant,
        &user,
        None,
        Some("La double authentification est activée sur votre compte.".into()),
        Some(codes),
    )
    .await
}

/// Nouveaux codes de secours, contre un code de l'application (les anciens sont révoqués).
async fn mfa_recovery_submit(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Form(form): Form<CodeForm>,
) -> AppResult<MfaSetupTpl> {
    if !user.totp_enabled {
        return mfa_setup_tpl(&state, &tenant, &user, None, None, None).await;
    }
    if !check_totp(&state, user.id, &form.code).await? {
        return mfa_setup_tpl(
            &state,
            &tenant,
            &user,
            Some("Code invalide ou déjà utilisé : attendez le code suivant.".into()),
            None,
            None,
        )
        .await;
    }
    let codes = new_recovery_codes(&state, user.id).await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "auth.mfa_recovery_regenerated",
        serde_json::json!({}),
    )
    .await;
    mfa_setup_tpl(
        &state,
        &tenant,
        &user,
        None,
        Some("Nouveaux codes de secours générés ; les précédents ne fonctionnent plus.".into()),
        Some(codes),
    )
    .await
}
