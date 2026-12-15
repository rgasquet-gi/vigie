// SPDX-License-Identifier: Apache-2.0
//! Invitations et réinitialisation du mot de passe par e-mail.
//!
//! Un jeton aléatoire de 256 bits part dans l'e-mail ; seule son empreinte est
//! stockée. Il est à usage unique, expire (7 jours pour une invitation,
//! 1 heure pour une réinitialisation) et son utilisation ferme toutes les
//! sessions ouvertes du compte.

use askama::Template;
use axum::{
    extract::{Path, State},
    response::{IntoResponse, Response},
    routing::get,
    Extension, Form, Router,
};
use serde::Deserialize;
use uuid::Uuid;

use super::{password, session, MAX_PASSWORD_BYTES};
use crate::{
    db,
    error::AppResult,
    mailer::OutgoingEmail,
    security::{throttle, ClientIp},
    state::AppState,
    tenant::{self, Tenant, TENANT_COLS},
    views::{Brand, UserView},
};

pub const INVITE_TTL_HOURS: i32 = 24 * 7;
pub const RESET_TTL_HOURS: i32 = 1;
const MAX_RESET_PER_ACCOUNT: i64 = 3;
const MAX_RESET_PER_IP: i64 = 20;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/password/forgot", get(forgot_page).post(forgot_submit))
        .route("/invitation/:token", get(token_page).post(token_submit))
        .route("/password/reset/:token", get(token_page).post(token_submit))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Invite,
    Reset,
}

impl Purpose {
    fn code(self) -> &'static str {
        match self {
            Purpose::Invite => "invite",
            Purpose::Reset => "reset",
        }
    }
    fn path(self) -> &'static str {
        match self {
            Purpose::Invite => "invitation",
            Purpose::Reset => "password/reset",
        }
    }
    fn ttl_hours(self) -> i32 {
        match self {
            Purpose::Invite => INVITE_TTL_HOURS,
            Purpose::Reset => RESET_TTL_HOURS,
        }
    }
}

/// Crée un jeton (les précédents de même usage sont révoqués) et renvoie le lien.
async fn issue(
    state: &AppState,
    user_id: Uuid,
    tenant_id: Uuid,
    purpose: Purpose,
) -> AppResult<String> {
    let token = session::new_token();
    let client = state.pool.get().await?;
    client
        .execute(
            "UPDATE account_tokens SET used_at = now() \
             WHERE user_id = $1 AND purpose = $2 AND used_at IS NULL",
            &[&user_id, &purpose.code()],
        )
        .await?;
    client
        .execute(
            "INSERT INTO account_tokens (token_hash, user_id, tenant_id, purpose, expires_at) \
             VALUES ($1, $2, $3, $4, now() + make_interval(hours => $5))",
            &[
                &session::hash_token(&token),
                &user_id,
                &tenant_id,
                &purpose.code(),
                &purpose.ttl_hours(),
            ],
        )
        .await?;
    let base = tenant::public_base_url(&state.pool, &state.config, tenant_id).await?;
    Ok(format!("{base}/{}/{token}", purpose.path()))
}

#[derive(Template)]
#[template(path = "mail/invitation.html")]
struct InvitationMail<'a> {
    brand: &'a Brand,
    name: &'a str,
    link: &'a str,
    days: i32,
}

#[derive(Template)]
#[template(path = "mail/reset.html")]
struct ResetMail<'a> {
    brand: &'a Brand,
    name: &'a str,
    link: &'a str,
}

/// Invite une personne à activer son compte. Renvoie le lien quand les
/// e-mails ne partent pas (`MAIL_MODE=log`), pour que l'administrateur le
/// transmette lui-même.
pub async fn invite(
    state: &AppState,
    tenant: &Tenant,
    user_id: Uuid,
    email: &str,
    name: &str,
) -> AppResult<Option<String>> {
    let link = issue(state, user_id, tenant.id, Purpose::Invite).await?;
    let brand = tenant.brand();
    let lang = crate::i18n::mail_lang(None, &tenant.locale);
    let (html, subject) = crate::i18n::with(lang, || {
        let html = InvitationMail {
            brand: &brand,
            name,
            link: &link,
            days: INVITE_TTL_HOURS / 24,
        }
        .render();
        (
            html,
            crate::i18n::t1("mail.invite.subject", "org", &brand.name),
        )
    });
    let html = html?;
    crate::mailer::send_for(
        state,
        tenant.id,
        OutgoingEmail {
            simulation: None,
            ephemeral: false,
            to: email,
            to_name: name,
            from_name: &brand.name,
            subject: &subject,
            html: &html,
        },
    )
    .await?;
    Ok((!state.mailer.delivers()).then_some(link))
}

// --- Mot de passe oublié -----------------------------------------------------

#[derive(Template)]
#[template(path = "auth/forgot.html")]
struct ForgotTpl {
    brand: Brand,
    user: Option<UserView>,
    sent: bool,
}

async fn forgot_page(Extension(tenant): Extension<Tenant>) -> ForgotTpl {
    ForgotTpl {
        brand: tenant.brand(),
        user: None,
        sent: false,
    }
}

#[derive(Deserialize)]
struct ForgotForm {
    email: String,
}

/// Réponse identique que le compte existe ou non : on ne révèle pas qui a un compte.
async fn forgot_submit(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    ClientIp(ip): ClientIp,
    Form(form): Form<ForgotForm>,
) -> AppResult<ForgotTpl> {
    let email = form.email.trim().to_lowercase();
    let done = ForgotTpl {
        brand: tenant.brand(),
        user: None,
        sent: true,
    };
    let account_key = format!("reset:{}:{}", tenant.id, email);
    let ip_key = format!("reset-ip:{ip}");
    if email.len() > 254
        || throttle::exceeded(&state.pool, &account_key, MAX_RESET_PER_ACCOUNT).await?
        || throttle::exceeded(&state.pool, &ip_key, MAX_RESET_PER_IP).await?
    {
        return Ok(done);
    }
    throttle::record(&state.pool, &account_key).await?;
    throttle::record(&state.pool, &ip_key).await?;

    let client = state.pool.get().await?;
    let row = client
        .query_opt(
            "SELECT id, name, locale FROM users WHERE tenant_id = $1 AND lower(email) = $2 AND is_active",
            &[&tenant.id, &email],
        )
        .await?;
    drop(client);
    let Some(row) = row else {
        return Ok(done);
    };
    let user_id: Uuid = row.get("id");
    let name: String = row.get("name");
    let link = issue(&state, user_id, tenant.id, Purpose::Reset).await?;
    let brand = tenant.brand();
    let lang = crate::i18n::mail_lang(row.get("locale"), &tenant.locale);
    let (html, subject) = crate::i18n::with(lang, || {
        let html = ResetMail {
            brand: &brand,
            name: &name,
            link: &link,
        }
        .render();
        (
            html,
            crate::i18n::t1("mail.reset.subject_org", "org", &brand.name),
        )
    });
    let html = html?;
    // Envoi détaché : ni sa durée ni un échec du relais ne doivent révéler
    // qu'un compte existe (même réponse, même délai que pour une adresse inconnue).
    let tenant_id = tenant.id;
    let from_name = brand.name.clone();
    let st = state.clone();
    tokio::spawn(async move {
        let sent = crate::mailer::send_for(
            &st,
            tenant_id,
            OutgoingEmail {
                simulation: None,
                ephemeral: true,
                to: &email,
                to_name: &name,
                from_name: &from_name,
                subject: &subject,
                html: &html,
            },
        )
        .await;
        if let Err(e) = sent {
            tracing::warn!(error = ?e, "lien de réinitialisation non envoyé");
        }
    });
    db::audit(
        &state.pool,
        tenant.id,
        Some(user_id),
        "auth.reset_requested",
        serde_json::json!({ "ip": ip }),
    )
    .await;
    Ok(done)
}

// --- Choix du mot de passe (invitation ou réinitialisation) ------------------

#[derive(Template)]
#[template(path = "auth/set_password.html")]
struct SetPasswordTpl {
    brand: Brand,
    user: Option<UserView>,
    invite: bool,
    email: String,
    action: String,
    error: Option<String>,
    done_login_url: Option<String>,
}

struct ValidToken {
    user_id: Uuid,
    tenant: Tenant,
    email: String,
    purpose: Purpose,
}

/// Le jeton est cherché sur toute l'instance : une invitation peut précéder la
/// vérification du domaine de l'espace. La page prend alors la marque de
/// l'espace du jeton, pas celle du domaine visité.
async fn find_token(state: &AppState, token: &str) -> AppResult<Option<ValidToken>> {
    if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(None);
    }
    let client = state.pool.get().await?;
    let row = client
        .query_opt(
            &format!(
                "SELECT a.user_id, a.purpose, u.email, {TENANT_COLS} FROM account_tokens a \
                 JOIN users u ON u.id = a.user_id AND u.is_active \
                 JOIN tenants t ON t.id = a.tenant_id AND t.id = u.tenant_id \
                 WHERE a.token_hash = $1 AND a.used_at IS NULL AND a.expires_at > now()"
            ),
            &[&session::hash_token(token)],
        )
        .await?;
    Ok(row.map(|r| ValidToken {
        user_id: r.get("user_id"),
        email: r.get("email"),
        purpose: if r.get::<_, String>("purpose") == "invite" {
            Purpose::Invite
        } else {
            Purpose::Reset
        },
        tenant: Tenant::from_row(&r),
    }))
}

fn invalid_link(tenant: &Tenant) -> Response {
    let tpl = SetPasswordTpl {
        brand: tenant.brand(),
        user: None,
        invite: false,
        email: String::new(),
        action: String::new(),
        error: Some(crate::i18n::t("setpw.err_expired").into()),
        done_login_url: None,
    };
    (axum::http::StatusCode::NOT_FOUND, tpl).into_response()
}

async fn token_page(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    Path(token): Path<String>,
) -> AppResult<Response> {
    let Some(t) = find_token(&state, &token).await? else {
        return Ok(invalid_link(&tenant));
    };
    Ok(SetPasswordTpl {
        brand: t.tenant.brand(),
        user: None,
        invite: t.purpose == Purpose::Invite,
        email: t.email,
        action: format!("/{}/{token}", t.purpose.path()),
        error: None,
        done_login_url: None,
    }
    .into_response())
}

#[derive(Deserialize)]
struct SetPasswordForm {
    password: String,
    confirm: String,
}

async fn token_submit(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    Path(token): Path<String>,
    Form(form): Form<SetPasswordForm>,
) -> AppResult<Response> {
    let Some(t) = find_token(&state, &token).await? else {
        return Ok(invalid_link(&tenant));
    };
    let retry = |error: String| SetPasswordTpl {
        brand: t.tenant.brand(),
        user: None,
        invite: t.purpose == Purpose::Invite,
        email: t.email.clone(),
        action: format!("/{}/{token}", t.purpose.path()),
        error: Some(error),
        done_login_url: None,
    };
    if form.password.len() > MAX_PASSWORD_BYTES {
        return Ok(retry(crate::i18n::t("setpw.err_long").into()).into_response());
    }
    if form.password != form.confirm {
        return Ok(retry(crate::i18n::t("setpw.err_mismatch").into()).into_response());
    }
    if let Err(msg) = password::validate_strength(&form.password) {
        return Ok(retry(msg).into_response());
    }
    let hash = password::hash_async(form.password).await?;

    let mut client = state.pool.get().await?;
    let tx = client.transaction().await?;
    // Consommation atomique : deux envois simultanés du même jeton ne passent pas tous les deux.
    let consumed = tx
        .execute(
            "UPDATE account_tokens SET used_at = now() \
             WHERE token_hash = $1 AND used_at IS NULL AND expires_at > now()",
            &[&session::hash_token(&token)],
        )
        .await?;
    if consumed != 1 {
        return Ok(invalid_link(&tenant));
    }
    tx.execute(
        "UPDATE users SET password_hash = $2 WHERE id = $1",
        &[&t.user_id, &hash],
    )
    .await?;
    tx.execute(
        "UPDATE account_tokens SET used_at = now() WHERE user_id = $1 AND used_at IS NULL",
        &[&t.user_id],
    )
    .await?;
    tx.execute("DELETE FROM sessions WHERE user_id = $1", &[&t.user_id])
        .await?;
    tx.commit().await?;
    db::audit(
        &state.pool,
        t.tenant.id,
        Some(t.user_id),
        if t.purpose == Purpose::Invite {
            "auth.invitation_accepted"
        } else {
            "auth.password_reset"
        },
        serde_json::json!({}),
    )
    .await;
    let base = tenant::public_base_url(&state.pool, &state.config, t.tenant.id).await?;
    Ok(SetPasswordTpl {
        brand: t.tenant.brand(),
        user: None,
        invite: t.purpose == Purpose::Invite,
        email: t.email,
        action: String::new(),
        error: None,
        done_login_url: Some(format!("{base}/login")),
    }
    .into_response())
}
