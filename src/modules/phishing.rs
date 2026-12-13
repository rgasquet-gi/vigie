// SPDX-License-Identifier: Apache-2.0
//! Simulations de phishing à des fins de SENSIBILISATION INTERNE.
//!
//! Garde-fous intégrés par conception :
//! - les cibles sont exclusivement des utilisateurs actifs du tenant (aucune adresse libre) ;
//! - seuls les administrateurs (avec MFA) créent et lancent des campagnes, et chaque
//!   lancement est tracé dans le journal d'audit ;
//! - la page d'atterrissage révèle immédiatement la simulation et oriente vers une
//!   formation ; elle ne contient aucun formulaire et ne collecte aucune saisie.

use std::collections::BTreeSet;

use askama::Template;
use axum::{
    extract::{Path, State},
    http::header,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
    Extension, Form, Router,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    auth::{require_admin, require_manager, CurrentUser},
    db,
    error::{html_escape, AppResult},
    mailer,
    modules::gamification::{self, points},
    state::AppState,
    tenant::{self, Tenant, TENANT_COLS},
    views::{Brand, UserView},
    AppError,
};

/// Routes d'administration (dans le contexte d'un tenant).
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/phishing", get(list))
        .route("/phishing/new", get(new_page).post(new_submit))
        .route("/phishing/:id", get(detail))
        .route("/phishing/:id/launch", post(launch))
        .route("/phishing/:id/complete", post(complete))
}

/// Routes publiques de suivi (le tenant est déduit du jeton).
pub fn tracking_routes() -> Router<AppState> {
    Router::new()
        .route("/t/o/:token", get(track_open))
        .route("/t/c/:token", get(track_click))
        .route("/t/r/:token", get(track_report))
}

// ---------------------------------------------------------------------------
// Vues
// ---------------------------------------------------------------------------

pub struct CampaignRow {
    pub id: String,
    pub name: String,
    pub status_label: String,
    pub status_class: &'static str,
    pub template_name: String,
    pub targets: i64,
    pub sent: i64,
    pub click_pct: String,
    pub report_pct: String,
}

pub struct TemplateOption {
    pub id: String,
    pub name: String,
    pub subject: String,
    pub difficulty: String,
}

pub struct TargetRow {
    pub name: String,
    pub department: String,
    pub sent: bool,
    pub opened: bool,
    pub clicked: bool,
    pub reported: bool,
}

#[derive(Template)]
#[template(path = "phishing/list.html")]
struct ListTpl {
    brand: Brand,
    user: Option<UserView>,
    campaigns: Vec<CampaignRow>,
}

#[derive(Template)]
#[template(path = "phishing/new.html")]
struct NewTpl {
    brand: Brand,
    user: Option<UserView>,
    templates: Vec<TemplateOption>,
    departments: Vec<String>,
    error: Option<String>,
}

#[derive(Template)]
#[template(path = "phishing/detail.html")]
struct DetailTpl {
    brand: Brand,
    user: Option<UserView>,
    id: String,
    name: String,
    status: String,
    status_label: String,
    status_class: &'static str,
    template_name: String,
    subject: String,
    sender_name: String,
    preview_html: String,
    targets: Vec<TargetRow>,
    sent: usize,
    opened: usize,
    clicked: usize,
    reported: usize,
    mail_mode: String,
}

#[derive(Template)]
#[template(path = "phishing/landing.html")]
struct LandingTpl {
    brand: Brand,
    user: Option<UserView>,
    reported: bool,
    course_url: Option<String>,
}

fn status_label(status: &str) -> String {
    match status {
        "draft" => "Brouillon",
        "running" => "En cours",
        "completed" => "Terminée",
        _ => status,
    }
    .to_string()
}

fn status_class(status: &str) -> &'static str {
    match status {
        "running" => "info",
        "completed" => "ok",
        _ => "",
    }
}

fn pct(part: i64, total: i64) -> String {
    if total == 0 {
        "—".into()
    } else {
        format!("{:.0} %", part as f64 * 100.0 / total as f64)
    }
}

// ---------------------------------------------------------------------------
// Administration des campagnes
// ---------------------------------------------------------------------------

async fn list(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<ListTpl> {
    require_manager(&user, &state)?;
    let client = state.pool.get().await?;
    let rows = client
        .query(
            "SELECT c.id, c.name, c.status, tpl.name AS template_name, \
                    count(pt.id) AS targets, count(pt.sent_at) AS sent, \
                    count(pt.clicked_at) AS clicked, count(pt.reported_at) AS reported \
             FROM phishing_campaigns c \
             JOIN phishing_templates tpl ON tpl.id = c.template_id \
             LEFT JOIN phishing_targets pt ON pt.campaign_id = c.id \
             WHERE c.tenant_id = $1 \
             GROUP BY c.id, tpl.name ORDER BY c.created_at DESC",
            &[&tenant.id],
        )
        .await?;
    let campaigns = rows
        .iter()
        .map(|r| {
            let status: String = r.get("status");
            let sent: i64 = r.get("sent");
            CampaignRow {
                id: r.get::<_, Uuid>("id").to_string(),
                name: r.get("name"),
                status_label: status_label(&status),
                status_class: status_class(&status),
                template_name: r.get("template_name"),
                targets: r.get("targets"),
                sent,
                click_pct: pct(r.get("clicked"), sent),
                report_pct: pct(r.get("reported"), sent),
            }
        })
        .collect();
    Ok(ListTpl {
        brand: tenant.brand(),
        user: Some(user.view(&tenant)),
        campaigns,
    })
}

async fn new_tpl(
    state: &AppState,
    tenant: &Tenant,
    user: &CurrentUser,
    error: Option<String>,
) -> AppResult<NewTpl> {
    let client = state.pool.get().await?;
    let templates = client
        .query(
            "SELECT id, name, subject, difficulty FROM phishing_templates \
             WHERE tenant_id IS NULL OR tenant_id = $1 ORDER BY name",
            &[&tenant.id],
        )
        .await?
        .iter()
        .map(|r| TemplateOption {
            id: r.get::<_, Uuid>("id").to_string(),
            name: r.get("name"),
            subject: r.get("subject"),
            difficulty: r.get("difficulty"),
        })
        .collect();
    let departments: BTreeSet<String> = client
        .query(
            "SELECT DISTINCT department FROM users WHERE tenant_id = $1 AND is_active",
            &[&tenant.id],
        )
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect();
    Ok(NewTpl {
        brand: tenant.brand(),
        user: Some(user.view(tenant)),
        templates,
        departments: departments.into_iter().collect(),
        error,
    })
}

async fn new_page(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<NewTpl> {
    require_admin(&user, &state)?;
    new_tpl(&state, &tenant, &user, None).await
}

#[derive(Deserialize)]
struct NewForm {
    name: String,
    template_id: Uuid,
    #[serde(default)]
    department: String,
}

async fn new_submit(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Form(form): Form<NewForm>,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    let name = form.name.trim();
    if name.is_empty() {
        return Ok(new_tpl(
            &state,
            &tenant,
            &user,
            Some("Donnez un nom à la campagne.".into()),
        )
        .await?
        .into_response());
    }
    let department: Option<String> =
        Some(form.department.trim().to_string()).filter(|d| !d.is_empty());

    let mut client = state.pool.get().await?;
    let tx = client.transaction().await?;
    let visible = tx
        .query_opt(
            "SELECT 1 FROM phishing_templates WHERE id = $1 AND (tenant_id IS NULL OR tenant_id = $2)",
            &[&form.template_id, &tenant.id],
        )
        .await?
        .is_some();
    if !visible {
        return Err(AppError::BadRequest("Modèle inconnu.".into()));
    }
    let campaign_id: Uuid = tx
        .query_one(
            "INSERT INTO phishing_campaigns (tenant_id, name, template_id, created_by) \
             VALUES ($1, $2, $3, $4) RETURNING id",
            &[&tenant.id, &name, &form.template_id, &user.id],
        )
        .await?
        .get(0);
    // Cibles : uniquement les utilisateurs actifs du tenant (filtre service facultatif).
    // Jeton : deux UUID v4 aléatoires concaténés (≈ 244 bits d'aléa).
    let inserted = tx
        .execute(
            "INSERT INTO phishing_targets (campaign_id, user_id, token) \
             SELECT $1, u.id, replace(gen_random_uuid()::text || gen_random_uuid()::text, '-', '') \
             FROM users u \
             WHERE u.tenant_id = $2 AND u.is_active AND ($3::text IS NULL OR u.department = $3)",
            &[&campaign_id, &tenant.id, &department],
        )
        .await?;
    if inserted == 0 {
        return Ok(new_tpl(
            &state,
            &tenant,
            &user,
            Some("Aucun utilisateur actif ne correspond à cette sélection.".into()),
        )
        .await?
        .into_response());
    }
    tx.commit().await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "phishing.campaign_created",
        serde_json::json!({ "campaign_id": campaign_id, "targets": inserted }),
    )
    .await;
    Ok(Redirect::to(&format!("/phishing/{campaign_id}")).into_response())
}

async fn detail(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> AppResult<DetailTpl> {
    require_manager(&user, &state)?;
    let client = state.pool.get().await?;
    let c = client
        .query_opt(
            "SELECT c.name, c.status, tpl.name AS template_name, tpl.subject, tpl.sender_name, tpl.body_html \
             FROM phishing_campaigns c JOIN phishing_templates tpl ON tpl.id = c.template_id \
             WHERE c.id = $1 AND c.tenant_id = $2",
            &[&id, &tenant.id],
        )
        .await?
        .ok_or(AppError::NotFound)?;
    let targets: Vec<TargetRow> = client
        .query(
            "SELECT u.name, u.department, pt.sent_at IS NOT NULL AS sent, pt.opened_at IS NOT NULL AS opened, \
                    pt.clicked_at IS NOT NULL AS clicked, pt.reported_at IS NOT NULL AS reported \
             FROM phishing_targets pt JOIN users u ON u.id = pt.user_id \
             WHERE pt.campaign_id = $1 ORDER BY u.department, u.name",
            &[&id],
        )
        .await?
        .iter()
        .map(|r| TargetRow {
            name: r.get("name"),
            department: r.get("department"),
            sent: r.get("sent"),
            opened: r.get("opened"),
            clicked: r.get("clicked"),
            reported: r.get("reported"),
        })
        .collect();
    let status: String = c.get("status");
    let body: String = c.get("body_html");
    Ok(DetailTpl {
        brand: tenant.brand(),
        user: Some(user.view(&tenant)),
        id: id.to_string(),
        name: c.get("name"),
        status_label: status_label(&status),
        status_class: status_class(&status),
        status,
        template_name: c.get("template_name"),
        subject: c.get("subject"),
        sender_name: c.get("sender_name"),
        preview_html: render_body(&body, &user.name, "#"),
        sent: targets.iter().filter(|t| t.sent).count(),
        opened: targets.iter().filter(|t| t.opened).count(),
        clicked: targets.iter().filter(|t| t.clicked).count(),
        reported: targets.iter().filter(|t| t.reported).count(),
        targets,
        mail_mode: state.mailer.mode().to_string(),
    })
}

/// Remplace les variables du modèle. Le nom est échappé ; le lien est généré par le serveur.
fn render_body(body_html: &str, name: &str, link: &str) -> String {
    body_html
        .replace("{{name}}", &html_escape(name))
        .replace("{{link}}", link)
}

async fn launch(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    let client = state.pool.get().await?;
    client
        .query_opt(
            "SELECT 1 FROM phishing_campaigns WHERE id = $1 AND tenant_id = $2",
            &[&id, &tenant.id],
        )
        .await?
        .ok_or(AppError::NotFound)?;
    // Passage atomique brouillon -> en cours (empêche un double lancement).
    let started = client
        .execute(
            "UPDATE phishing_campaigns SET status = 'running', launched_at = now() \
             WHERE id = $1 AND tenant_id = $2 AND status = 'draft'",
            &[&id, &tenant.id],
        )
        .await?;
    if started == 0 {
        return Err(AppError::BadRequest(
            "Cette campagne a déjà été lancée.".into(),
        ));
    }
    let tpl = client
        .query_one(
            "SELECT tpl.subject, tpl.sender_name, tpl.body_html \
             FROM phishing_campaigns c JOIN phishing_templates tpl ON tpl.id = c.template_id WHERE c.id = $1",
            &[&id],
        )
        .await?;
    let subject: String = tpl.get(0);
    let sender_name: String = tpl.get(1);
    let body: String = tpl.get(2);
    let base = tenant::public_base_url(&state.pool, &state.config, tenant.id).await?;

    let targets = client
        .query(
            "SELECT pt.id, pt.token, u.email, u.name FROM phishing_targets pt \
             JOIN users u ON u.id = pt.user_id \
             WHERE pt.campaign_id = $1 AND pt.sent_at IS NULL AND u.is_active",
            &[&id],
        )
        .await?;
    let mut sent = 0u32;
    for t in &targets {
        let target_id: Uuid = t.get("id");
        let token: String = t.get("token");
        let email: String = t.get("email");
        let name: String = t.get("name");
        let html = format!(
            "{}<img src=\"{base}/t/o/{token}.gif\" width=\"1\" height=\"1\" alt=\"\">",
            render_body(&body, &name, &format!("{base}/t/c/{token}"))
        );
        state
            .mailer
            .send(mailer::OutgoingEmail {
                to: &email,
                to_name: &name,
                from_name: &sender_name,
                subject: &subject,
                html: &html,
            })
            .await?;
        client
            .execute(
                "UPDATE phishing_targets SET sent_at = now() WHERE id = $1",
                &[&target_id],
            )
            .await?;
        sent += 1;
    }
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "phishing.campaign_launched",
        serde_json::json!({ "campaign_id": id, "sent": sent, "mail_mode": state.mailer.mode() }),
    )
    .await;
    Ok(Redirect::to(&format!("/phishing/{id}")).into_response())
}

async fn complete(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    let client = state.pool.get().await?;
    client
        .execute(
            "UPDATE phishing_campaigns SET status = 'completed', completed_at = now() \
             WHERE id = $1 AND tenant_id = $2 AND status = 'running'",
            &[&id, &tenant.id],
        )
        .await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "phishing.campaign_completed",
        serde_json::json!({ "campaign_id": id }),
    )
    .await;
    Ok(Redirect::to(&format!("/phishing/{id}")).into_response())
}

// ---------------------------------------------------------------------------
// Suivi public
// ---------------------------------------------------------------------------

/// GIF transparent 1×1.
const PIXEL_GIF: [u8; 43] = [
    0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x01, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xff, 0xff, 0xff, 0x21, 0xf9, 0x04, 0x01, 0x00, 0x00, 0x00, 0x00, 0x2c, 0x00, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x01, 0x00, 0x00, 0x02, 0x02, 0x44, 0x01, 0x00, 0x3b,
];

fn valid_token(token: &str) -> bool {
    token.len() == 64 && token.chars().all(|c| c.is_ascii_hexdigit())
}

/// Les événements ne sont enregistrés que pendant qu'une campagne est en cours.
async fn record(state: &AppState, token: &str, column: &str) -> AppResult<()> {
    let set = match column {
        "opened" => "opened_at = COALESCE(pt.opened_at, now())",
        "clicked" => {
            "clicked_at = COALESCE(pt.clicked_at, now()), opened_at = COALESCE(pt.opened_at, now())"
        }
        "reported" => "reported_at = COALESCE(pt.reported_at, now())",
        _ => return Err(AppError::BadRequest("événement inconnu".into())),
    };
    let client = state.pool.get().await?;
    client
        .execute(
            &format!(
                "UPDATE phishing_targets pt SET {set} FROM phishing_campaigns c \
                 WHERE c.id = pt.campaign_id AND c.status = 'running' AND pt.token = $1"
            ),
            &[&token],
        )
        .await?;
    Ok(())
}

async fn track_open(State(state): State<AppState>, Path(token): Path<String>) -> Response {
    let token = token.trim_end_matches(".gif");
    if valid_token(token) {
        if let Err(err) = record(&state, token, "opened").await {
            tracing::warn!(error = ?err, "suivi d'ouverture impossible");
        }
    }
    (
        [
            (header::CONTENT_TYPE, "image/gif"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        PIXEL_GIF,
    )
        .into_response()
}

async fn landing(state: &AppState, token: &str, reported: bool) -> AppResult<LandingTpl> {
    if !valid_token(token) {
        return Err(AppError::NotFound);
    }
    let client = state.pool.get().await?;
    let row = client
        .query_opt(
            &format!(
                "SELECT {TENANT_COLS}, tpl.learning_course_id FROM phishing_targets pt \
                 JOIN phishing_campaigns c ON c.id = pt.campaign_id \
                 JOIN tenants t ON t.id = c.tenant_id \
                 JOIN phishing_templates tpl ON tpl.id = c.template_id \
                 WHERE pt.token = $1"
            ),
            &[&token],
        )
        .await?
        .ok_or(AppError::NotFound)?;
    let tenant = Tenant::from_row(&row);
    let course: Option<Uuid> = row.get("learning_course_id");
    Ok(LandingTpl {
        brand: tenant.brand(),
        user: None,
        reported,
        course_url: course.map(|c| format!("/training/{c}")),
    })
}

async fn track_click(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> AppResult<LandingTpl> {
    let tpl = landing(&state, &token, false).await?;
    record(&state, &token, "clicked").await?;
    // Formation juste à temps : le module associé au modèle est assigné.
    super::assignments::assign_after_click(&state, &token).await?;
    Ok(tpl)
}

async fn track_report(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> AppResult<LandingTpl> {
    let tpl = landing(&state, &token, true).await?;
    record(&state, &token, "reported").await?;
    // Le bon réflexe est récompensé (le clic, lui, n'est jamais pénalisé).
    let client = state.pool.get().await?;
    if let Some(row) = client
        .query_opt(
            "SELECT pt.id, pt.user_id, c.tenant_id FROM phishing_targets pt \
             JOIN phishing_campaigns c ON c.id = pt.campaign_id \
             WHERE pt.token = $1 AND pt.reported_at IS NOT NULL",
            &[&token],
        )
        .await?
    {
        let target: Uuid = row.get(0);
        let (user_id, tenant_id): (Uuid, Uuid) = (row.get(1), row.get(2));
        gamification::award(
            &state.pool,
            user_id,
            tenant_id,
            "signalement",
            &target.to_string(),
            points::SIGNALEMENT,
        )
        .await?;
        gamification::evaluate_badges(&state.pool, user_id, tenant_id).await?;
    }
    Ok(tpl)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_rendering_escapes_name() {
        let out = render_body(
            "<p>{{name}}</p><a href=\"{{link}}\">x</a>",
            "<b>Alice</b>",
            "https://x/t/c/abc",
        );
        assert!(out.contains("&lt;b&gt;Alice&lt;/b&gt;"));
        assert!(out.contains("https://x/t/c/abc"));
    }

    #[test]
    fn token_validation() {
        assert!(valid_token(&"a".repeat(64)));
        assert!(!valid_token("abc"));
        assert!(!valid_token(&"z".repeat(64)));
    }
}
