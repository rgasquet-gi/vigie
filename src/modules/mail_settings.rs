// SPDX-License-Identifier: Apache-2.0
//! Messagerie d'un espace : expéditeur et relais SMTP propres (marque
//! blanche complète : les e-mails partent du domaine du client, signés par
//! son propre relais SPF/DKIM).

use askama::Template;
use axum::{
    extract::State,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
    Extension, Form, Router,
};
use serde::Deserialize;

use crate::{
    auth::{require_admin, CurrentUser},
    db,
    error::AppResult,
    mailer,
    state::AppState,
    tenant::Tenant,
    views::{Brand, UserView},
    AppError,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/admin/mail", get(page).post(save))
        .route("/admin/mail/delete", post(delete))
        .route("/admin/mail/test", post(test))
}

#[derive(Template)]
#[template(path = "admin/mail.html")]
struct MailTpl {
    brand: Brand,
    user: Option<UserView>,
    from_address: String,
    has_relay: bool,
    instance_mode: &'static str,
    queued: i64,
    abandoned: i64,
    message: Option<String>,
    error: Option<String>,
}

async fn mail_tpl(
    state: &AppState,
    tenant: &Tenant,
    user: &CurrentUser,
    message: Option<String>,
    error: Option<String>,
) -> AppResult<MailTpl> {
    let row = state
        .pool
        .get()
        .await?
        .query_opt(
            "SELECT from_address FROM tenant_mail WHERE tenant_id = $1",
            &[&tenant.id],
        )
        .await?;
    let (queued, abandoned) = crate::mailer::queue_counts(state, tenant.id).await?;
    Ok(MailTpl {
        queued,
        abandoned,
        brand: tenant.brand(),
        user: Some(user.view(tenant)),
        has_relay: row.is_some(),
        from_address: row.map(|r| r.get(0)).unwrap_or_default(),
        instance_mode: state.mailer.mode(),
        message,
        error,
    })
}

async fn page(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<MailTpl> {
    require_admin(&user, &state)?;
    mail_tpl(&state, &tenant, &user, None, None).await
}

#[derive(Deserialize)]
struct MailForm {
    from_address: String,
    #[serde(default)]
    smtp_url: String,
}

async fn save(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Form(form): Form<MailForm>,
) -> AppResult<MailTpl> {
    require_admin(&user, &state)?;
    let fail = |msg: String| mail_tpl(&state, &tenant, &user, None, Some(msg));
    let from = form.from_address.trim().to_lowercase();
    if from.parse::<lettre::Address>().is_err() {
        return fail(crate::i18n::t("mailset.err_from").into()).await;
    }
    let client = state.pool.get().await?;
    let url = if form.smtp_url.trim().is_empty() {
        match client
            .query_opt(
                "SELECT smtp_url FROM tenant_mail WHERE tenant_id = $1",
                &[&tenant.id],
            )
            .await?
        {
            Some(r) => crate::crypto::open("tenant_mail.smtp_url", r.get(0))?,
            None => return fail(crate::i18n::t("mailset.err_relay").into()).await,
        }
    } else {
        form.smtp_url.trim().to_string()
    };
    if url.len() > 1000 {
        return fail(crate::i18n::t("mailset.err_long").into()).await;
    }
    if let Err(e) = mailer::check_relay_url(&url).await {
        return fail(e).await;
    }
    client
        .execute(
            "INSERT INTO tenant_mail (tenant_id, smtp_url, from_address) VALUES ($1, $2, $3) \
             ON CONFLICT (tenant_id) DO UPDATE SET smtp_url = $2, from_address = $3, updated_at = now()",
            &[&tenant.id, &crate::crypto::seal("tenant_mail.smtp_url", &url), &from],
        )
        .await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "admin.mail_relay_saved",
        serde_json::json!({ "from_address": from }),
    )
    .await;
    mail_tpl(
        &state,
        &tenant,
        &user,
        Some(crate::i18n::t("mailset.saved").into()),
        None,
    )
    .await
}

async fn delete(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    state
        .pool
        .get()
        .await?
        .execute(
            "DELETE FROM tenant_mail WHERE tenant_id = $1",
            &[&tenant.id],
        )
        .await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "admin.mail_relay_deleted",
        serde_json::json!({}),
    )
    .await;
    Ok(Redirect::to("/admin/mail").into_response())
}

async fn test(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<MailTpl> {
    require_admin(&user, &state)?;
    let html = format!(
        "<p>Bonjour {},</p><p>Cet e-mail de test confirme que la messagerie de l'espace {} fonctionne.</p>",
        crate::error::html_escape(&user.name),
        crate::error::html_escape(&tenant.name)
    );
    let result = mailer::send_for(
        &state,
        tenant.id,
        mailer::OutgoingEmail {
            to: &user.email,
            to_name: &user.name,
            from_name: &tenant.name,
            subject: "E-mail de test",
            html: &html,
            simulation: None,
            ephemeral: false,
        },
    )
    .await;
    match result {
        Ok(()) => {
            mail_tpl(
                &state,
                &tenant,
                &user,
                Some(crate::i18n::t1("mailset.sent", "email", &user.email)),
                None,
            )
            .await
        }
        Err(AppError::Internal(e)) => {
            mail_tpl(
                &state,
                &tenant,
                &user,
                None,
                Some(crate::i18n::t1("mailset.failed", "error", e)),
            )
            .await
        }
        Err(e) => Err(e),
    }
}
