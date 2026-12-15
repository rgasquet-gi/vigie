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
        .route("/phishing/:id/schedule", post(schedule))
        .route("/phishing/:id/unschedule", post(unschedule))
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
    scheduled: Option<String>,
    spread_hours: i32,
    recurrence: Option<String>,
    timezone: String,
    /// Délai moyen de signalement après l'envoi.
    report_delay: Option<String>,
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
        "draft" => crate::i18n::t("campaign.draft"),
        "scheduled" => crate::i18n::t("campaign.scheduled"),
        "running" => crate::i18n::t("campaign.running"),
        "completed" => crate::i18n::t("campaign.completed"),
        _ => status,
    }
    .to_string()
}

fn status_class(status: &str) -> &'static str {
    match status {
        "running" => "info",
        "scheduled" => "warn",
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
                template_name: crate::i18n::content(r.get("template_name")),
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
             WHERE tenant_id = $1 OR catalog_visible(tenant_id, shared, $1) ORDER BY name",
            &[&tenant.id],
        )
        .await?
        .iter()
        .map(|r| TemplateOption {
            id: r.get::<_, Uuid>("id").to_string(),
            name: crate::i18n::content(r.get("name")),
            subject: crate::i18n::content(r.get("subject")),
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
            Some(crate::i18n::t("phish.err_name").into()),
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
            "SELECT 1 FROM phishing_templates WHERE id = $1 AND (tenant_id = $2 OR catalog_visible(tenant_id, shared, $2))",
            &[&form.template_id, &tenant.id],
        )
        .await?
        .is_some();
    if !visible {
        return Err(AppError::BadRequest(
            crate::i18n::t("phish.err_template").into(),
        ));
    }
    let campaign_id: Uuid = tx
        .query_one(
            "INSERT INTO phishing_campaigns (tenant_id, name, template_id, created_by, target_department) \
             VALUES ($1, $2, $3, $4, $5) RETURNING id",
            &[&tenant.id, &name, &form.template_id, &user.id, &department],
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
            Some(crate::i18n::t("phish.err_nobody").into()),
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
            "SELECT c.name, c.status, tpl.name AS template_name, tpl.subject, tpl.sender_name, tpl.body_html, \
                    to_char(c.scheduled_at AT TIME ZONE $3, 'DD/MM/YYYY à HH24:MI') AS scheduled, \
                    c.spread_hours, c.recurrence_months, c.rotate_templates \
             FROM phishing_campaigns c JOIN phishing_templates tpl ON tpl.id = c.template_id \
             WHERE c.id = $1 AND c.tenant_id = $2",
            &[&id, &tenant.id, &state.config.default_timezone],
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
    let body = crate::i18n::content(c.get("body_html"));
    Ok(DetailTpl {
        brand: tenant.brand(),
        user: Some(user.view(&tenant)),
        id: id.to_string(),
        name: c.get("name"),
        status_label: status_label(&status),
        status_class: status_class(&status),
        status,
        template_name: crate::i18n::content(c.get("template_name")),
        subject: crate::i18n::content(c.get("subject")),
        sender_name: crate::i18n::content(c.get("sender_name")),
        preview_html: render_body(&body, &user.name, "#"),
        sent: targets.iter().filter(|t| t.sent).count(),
        opened: targets.iter().filter(|t| t.opened).count(),
        clicked: targets.iter().filter(|t| t.clicked).count(),
        reported: targets.iter().filter(|t| t.reported).count(),
        targets,
        mail_mode: state.mailer.mode().to_string(),
        scheduled: c.get("scheduled"),
        spread_hours: c.get("spread_hours"),
        recurrence: c.get::<_, Option<i32>>("recurrence_months").map(|m| {
            let every = if m == 1 {
                crate::i18n::t("phish.rec_monthly").to_string()
            } else {
                crate::i18n::t1("phish.rec_every", "n", m)
            };
            if c.get::<_, bool>("rotate_templates") {
                crate::i18n::t1("phish.rec_rotate", "every", every)
            } else {
                every
            }
        }),
        timezone: state.config.default_timezone.clone(),
        report_delay: mean_report_delay(&state, tenant.id, Some(id)).await?,
    })
}

/// Remplace les variables du modèle. Le nom est échappé ; le lien est généré par le serveur.
fn render_body(body_html: &str, name: &str, link: &str) -> String {
    body_html
        .replace("{{name}}", &html_escape(name))
        .replace("{{link}}", link)
}

#[derive(Deserialize)]
struct LaunchForm {
    #[serde(default)]
    spread_hours: String,
}

fn parse_spread(v: &str) -> AppResult<i32> {
    let h: i32 = v.trim().parse().unwrap_or(0);
    if (0..=168).contains(&h) {
        Ok(h)
    } else {
        Err(AppError::BadRequest(
            "Étalement : entre 0 et 168 heures.".into(),
        ))
    }
}

async fn launch(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
    form: Option<Form<LaunchForm>>,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    // Sans formulaire (ancien bouton, API) : envoi immédiat.
    let spread = match form {
        Some(Form(f)) => parse_spread(&f.spread_hours)?,
        None => 0,
    };
    let client = state.pool.get().await?;
    let updated = client
        .execute(
            "UPDATE phishing_campaigns SET spread_hours = $3 WHERE id = $1 AND tenant_id = $2 \
             AND status IN ('draft', 'scheduled')",
            &[&id, &tenant.id, &spread],
        )
        .await?;
    if updated == 0 {
        client
            .query_opt(
                "SELECT 1 FROM phishing_campaigns WHERE id = $1 AND tenant_id = $2",
                &[&id, &tenant.id],
            )
            .await?
            .ok_or(AppError::NotFound)?;
        return Err(AppError::BadRequest(
            "Cette campagne a déjà été lancée.".into(),
        ));
    }
    drop(client);
    let sent = start_campaign(&state, id).await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "phishing.campaign_launched",
        serde_json::json!({ "campaign_id": id, "sent": sent, "spread_hours": spread, "mail_mode": state.mailer.mode() }),
    )
    .await;
    Ok(Redirect::to(&format!("/phishing/{id}")).into_response())
}

#[derive(Deserialize)]
struct ScheduleForm {
    /// Date et heure locales (champ datetime-local), fuseau `DEFAULT_TIMEZONE`.
    at: String,
    #[serde(default)]
    spread_hours: String,
    #[serde(default)]
    recurrence_months: String,
    #[serde(default)]
    rotate_templates: Option<String>,
}

async fn schedule(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
    Form(form): Form<ScheduleForm>,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    let spread = parse_spread(&form.spread_hours)?;
    let recurrence: Option<i32> = match form.recurrence_months.trim() {
        "" | "0" => None,
        v => match v.parse::<i32>() {
            Ok(n) if [1, 2, 3, 6, 12].contains(&n) => Some(n),
            _ => {
                return Err(AppError::BadRequest(
                    crate::i18n::t("phish.err_recurrence").into(),
                ))
            }
        },
    };
    let at = form.at.trim();
    // Forme attendue : AAAA-MM-JJTHH:MM (champ datetime-local).
    let valid = at.len() == 16
        && at.as_bytes()[4] == b'-'
        && at.as_bytes()[10] == b'T'
        && at.chars().filter(|c| c.is_ascii_digit()).count() == 12;
    if !valid {
        return Err(AppError::BadRequest(
            crate::i18n::t("phish.err_date").into(),
        ));
    }
    let client = state.pool.get().await?;
    let row = client
        .query_opt(
            "UPDATE phishing_campaigns SET status = 'scheduled', \
                    scheduled_at = ($3::text::timestamp AT TIME ZONE $4), spread_hours = $5, \
                    recurrence_months = $6, rotate_templates = $7 \
             WHERE id = $1 AND tenant_id = $2 AND status IN ('draft', 'scheduled') \
               AND ($3::text::timestamp AT TIME ZONE $4) > now() - interval '5 minutes' \
             RETURNING id",
            &[
                &id,
                &tenant.id,
                &at,
                &state.config.default_timezone,
                &spread,
                &recurrence,
                &(form.rotate_templates.as_deref() == Some("on")),
            ],
        )
        .await
        .map_err(|_| AppError::BadRequest(crate::i18n::t("phish.err_date").into()))?;
    if row.is_none() {
        return Err(AppError::BadRequest(
            "Planification impossible : campagne déjà lancée, ou date passée.".into(),
        ));
    }
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "phishing.campaign_scheduled",
        serde_json::json!({ "campaign_id": id, "at": at, "spread_hours": spread, "recurrence_months": recurrence }),
    )
    .await;
    Ok(Redirect::to(&format!("/phishing/{id}")).into_response())
}

async fn unschedule(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    let client = state.pool.get().await?;
    let n = client
        .execute(
            "UPDATE phishing_campaigns SET status = 'draft', scheduled_at = NULL, recurrence_months = NULL \
             WHERE id = $1 AND tenant_id = $2 AND status = 'scheduled'",
            &[&id, &tenant.id],
        )
        .await?;
    if n == 0 {
        return Err(AppError::NotFound);
    }
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "phishing.campaign_unscheduled",
        serde_json::json!({ "campaign_id": id }),
    )
    .await;
    Ok(Redirect::to(&format!("/phishing/{id}")).into_response())
}

/// Lance une campagne brouillon ou planifiée : cibles calculées si besoin
/// (occurrence récurrente), heure d'envoi tirée au hasard dans la fenêtre
/// d'étalement, occurrence suivante planifiée. Renvoie le nombre d'envois
/// immédiats.
pub async fn start_campaign(state: &AppState, id: Uuid) -> AppResult<u32> {
    let client = state.pool.get().await?;
    // Passage atomique vers « en cours » : un seul lancement possible.
    let Some(c) = client
        .query_opt(
            "UPDATE phishing_campaigns SET status = 'running', launched_at = now() \
             WHERE id = $1 AND status IN ('draft', 'scheduled') \
             RETURNING tenant_id, spread_hours, recurrence_months, target_department",
            &[&id],
        )
        .await?
    else {
        return Ok(0);
    };
    let tenant_id: Uuid = c.get("tenant_id");
    let spread: i32 = c.get("spread_hours");
    let recurrence: Option<i32> = c.get("recurrence_months");
    let department: Option<String> = c.get("target_department");
    // Occurrence créée par la récurrence : cibles calculées au lancement,
    // pour inclure les arrivées récentes.
    client
        .execute(
            "INSERT INTO phishing_targets (campaign_id, user_id, token) \
             SELECT $1, u.id, replace(gen_random_uuid()::text || gen_random_uuid()::text, '-', '') \
             FROM users u WHERE u.tenant_id = $2 AND u.is_active \
               AND ($3::text IS NULL OR u.department = $3) \
               AND NOT EXISTS (SELECT 1 FROM phishing_targets t WHERE t.campaign_id = $1)",
            &[&id, &tenant_id, &department],
        )
        .await?;
    client
        .execute(
            "UPDATE phishing_targets SET send_after = now() + random() * make_interval(hours => $2) \
             WHERE campaign_id = $1 AND sent_at IS NULL",
            &[&id, &spread],
        )
        .await?;
    if let Some(months) = recurrence {
        schedule_next(&client, id, months).await?;
    }
    drop(client);
    if spread == 0 {
        send_due(state, Some(id)).await
    } else {
        Ok(0)
    }
}

/// Planifie l'occurrence suivante d'une campagne récurrente.
async fn schedule_next(client: &deadpool_postgres::Object, id: Uuid, months: i32) -> AppResult<()> {
    client
        .execute(
            "INSERT INTO phishing_campaigns (tenant_id, name, template_id, status, created_by, scheduled_at, \
                    spread_hours, recurrence_months, rotate_templates, target_department) \
             SELECT c.tenant_id, \
                    regexp_replace(c.name, ' \\(\\d\\d/\\d{4}\\)$', '') || ' (' || \
                      to_char(COALESCE(c.scheduled_at, now()) + make_interval(months => $2), 'MM/YYYY') || ')', \
                    CASE WHEN c.rotate_templates THEN COALESCE( \
                        (SELECT t.id FROM phishing_templates t JOIN phishing_templates cur ON cur.id = c.template_id \
                         WHERE (t.tenant_id = c.tenant_id OR catalog_visible(t.tenant_id, t.shared, c.tenant_id)) AND t.difficulty = cur.difficulty \
                           AND t.id <> c.template_id ORDER BY random() LIMIT 1), c.template_id) \
                         ELSE c.template_id END, \
                    'scheduled', c.created_by, COALESCE(c.scheduled_at, now()) + make_interval(months => $2), \
                    c.spread_hours, c.recurrence_months, c.rotate_templates, c.target_department \
             FROM phishing_campaigns c WHERE c.id = $1",
            &[&id, &months],
        )
        .await?;
    Ok(())
}

/// Envoie les messages dont l'heure est venue (toutes campagnes en cours, ou
/// une seule). Un échec du relais interrompt le tour : les messages restants
/// partiront au suivant.
pub async fn send_due(state: &AppState, campaign: Option<Uuid>) -> AppResult<u32> {
    let client = state.pool.get().await?;
    let rows = client
        .query(
            "SELECT pt.id, pt.token, u.email, u.name, u.locale, te.locale AS tenant_locale, c.tenant_id, \
                    tpl.subject, tpl.sender_name, tpl.body_html \
             FROM phishing_targets pt \
             JOIN phishing_campaigns c ON c.id = pt.campaign_id AND c.status = 'running' \
             JOIN tenants te ON te.id = c.tenant_id \
               AND module_active(te.licensed_modules, te.disabled_modules, 'simulations') \
             JOIN phishing_templates tpl ON tpl.id = c.template_id \
             JOIN users u ON u.id = pt.user_id AND u.is_active \
             WHERE pt.sent_at IS NULL AND pt.send_attempts < 5 \
               AND (pt.send_after IS NULL OR pt.send_after <= now()) \
               AND ($1::uuid IS NULL OR c.id = $1) \
             ORDER BY pt.send_after NULLS FIRST LIMIT 1000",
            &[&campaign],
        )
        .await?;
    let mut bases: std::collections::HashMap<Uuid, String> = std::collections::HashMap::new();
    let mut sent = 0u32;
    for t in &rows {
        let tenant_id: Uuid = t.get("tenant_id");
        let base = match bases.get(&tenant_id) {
            Some(b) => b.clone(),
            None => {
                let b = tenant::public_base_url(&state.pool, &state.config, tenant_id).await?;
                bases.insert(tenant_id, b.clone());
                b
            }
        };
        let target_id: Uuid = t.get("id");
        let token: String = t.get("token");
        let email: String = t.get("email");
        let name: String = t.get("name");
        // Modèle du catalogue : dans la langue de la personne visée.
        let lang = crate::i18n::mail_lang(t.get("locale"), t.get("tenant_locale"));
        let (body, subject, sender_name) = crate::i18n::with(lang, || {
            (
                crate::i18n::content(t.get("body_html")),
                crate::i18n::content(t.get("subject")),
                crate::i18n::content(t.get("sender_name")),
            )
        });
        let html = format!(
            "{}<img src=\"{base}/t/o/{token}.gif\" width=\"1\" height=\"1\" alt=\"\">",
            render_body(&body, &name, &format!("{base}/t/c/{token}"))
        );
        let result = mailer::send_for(
            state,
            tenant_id,
            mailer::OutgoingEmail {
                to: &email,
                to_name: &name,
                from_name: &sender_name,
                subject: &subject,
                html: &html,
                simulation: Some(&token),
                ephemeral: false,
            },
        )
        .await;
        match result {
            Ok(()) => {
                client
                    .execute(
                        "UPDATE phishing_targets SET sent_at = now(), send_error = NULL, \
                         send_attempts = send_attempts + 1 WHERE id = $1",
                        &[&target_id],
                    )
                    .await?;
                sent += 1;
            }
            // Un échec n'arrête pas la campagne : nouvelle tentative au tour
            // suivant, cinq au plus.
            Err(e) => {
                let error: String = format!("{e:?}").chars().take(300).collect();
                tracing::warn!(target = %target_id, %error, "simulation non envoyée");
                client
                    .execute(
                        "UPDATE phishing_targets SET send_attempts = send_attempts + 1, send_error = $2 \
                         WHERE id = $1",
                        &[&target_id, &error],
                    )
                    .await?;
            }
        }
    }
    Ok(sent)
}

/// Tâche de fond : lance les campagnes dont l'heure est venue, puis envoie les
/// messages étalés.
pub async fn run_scheduled(state: &AppState) -> AppResult<()> {
    let due: Vec<Uuid> = {
        let client = state.pool.get().await?;
        client
            .query(
                "SELECT c.id FROM phishing_campaigns c JOIN tenants t ON t.id = c.tenant_id \
                 WHERE c.status = 'scheduled' AND c.scheduled_at <= now() \
                   AND module_active(t.licensed_modules, t.disabled_modules, 'simulations') \
                 ORDER BY c.scheduled_at LIMIT 50",
                &[],
            )
            .await?
            .iter()
            .map(|r| r.get(0))
            .collect()
    };
    for id in due {
        let sent = start_campaign(state, id).await?;
        let client = state.pool.get().await?;
        if let Some(r) = client
            .query_opt(
                "SELECT tenant_id FROM phishing_campaigns WHERE id = $1",
                &[&id],
            )
            .await?
        {
            db::audit(
                &state.pool,
                r.get(0),
                None,
                "phishing.campaign_launched",
                serde_json::json!({ "campaign_id": id, "sent": sent, "scheduled": true }),
            )
            .await;
        }
    }
    send_due(state, None).await?;
    Ok(())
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
/// Enregistre un événement de suivi ; renvoie vrai s'il est nouveau
/// (premier clic, premier signalement…).
async fn record(state: &AppState, token: &str, column: &str) -> AppResult<bool> {
    let (set, first) = match column {
        "opened" => ("opened_at = COALESCE(pt.opened_at, now())", "pt.opened_at IS NULL"),
        "clicked" => (
            "clicked_at = COALESCE(pt.clicked_at, now()), opened_at = COALESCE(pt.opened_at, now())",
            "pt.clicked_at IS NULL",
        ),
        "reported" => ("reported_at = COALESCE(pt.reported_at, now())", "pt.reported_at IS NULL"),
        _ => return Err(AppError::BadRequest("événement inconnu".into())),
    };
    let client = state.pool.get().await?;
    let updated = client
        .execute(
            &format!(
                "UPDATE phishing_targets pt SET {set} FROM phishing_campaigns c \
                 WHERE c.id = pt.campaign_id AND c.status = 'running' AND pt.token = $1 AND {first}"
            ),
            &[&token],
        )
        .await?;
    Ok(updated == 1)
}

/// Publie un événement de simulation (personne, campagne) aux intégrations.
async fn emit_target_event(state: &AppState, token: &str, event: &str) -> AppResult<()> {
    let client = state.pool.get().await?;
    if let Some(r) = client
        .query_opt(
            "SELECT c.tenant_id, pt.user_id, c.id FROM phishing_targets pt \
             JOIN phishing_campaigns c ON c.id = pt.campaign_id WHERE pt.token = $1",
            &[&token],
        )
        .await?
    {
        let (tenant_id, user_id, campaign_id): (Uuid, Uuid, Uuid) = (r.get(0), r.get(1), r.get(2));
        crate::integrations::emit(
            &state.pool,
            tenant_id,
            event,
            serde_json::json!({ "user_id": user_id, "campaign_id": campaign_id }),
        )
        .await;
    }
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

async fn landing(
    state: &AppState,
    headers: &axum::http::HeaderMap,
    token: &str,
    reported: bool,
) -> AppResult<LandingTpl> {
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
    crate::i18n::adopt(headers, &tenant.locale);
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
    headers: axum::http::HeaderMap,
    Path(token): Path<String>,
) -> AppResult<LandingTpl> {
    let tpl = landing(&state, &headers, &token, false).await?;
    let first = record(&state, &token, "clicked").await?;
    if first {
        emit_target_event(&state, &token, "simulation.clicked").await?;
    }
    // Formation juste à temps : le module associé au modèle est assigné.
    super::assignments::assign_after_click(&state, &token).await?;
    Ok(tpl)
}

async fn track_report(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(token): Path<String>,
) -> AppResult<LandingTpl> {
    let tpl = landing(&state, &headers, &token, true).await?;
    register_report(&state, &token).await?;
    Ok(tpl)
}

/// Jeton de simulation appartenant à l'espace (bouton « Signaler »).
pub async fn token_of_tenant(state: &AppState, tenant_id: Uuid, token: &str) -> AppResult<bool> {
    if !valid_token(token) {
        return Ok(false);
    }
    let client = state.pool.get().await?;
    Ok(client
        .query_opt(
            "SELECT 1 FROM phishing_targets pt JOIN phishing_campaigns c ON c.id = pt.campaign_id \
             WHERE pt.token = $1 AND c.tenant_id = $2",
            &[&token, &tenant_id],
        )
        .await?
        .is_some())
}

/// Enregistre le signalement d'une simulation : événement, points et badges.
pub async fn register_report(state: &AppState, token: &str) -> AppResult<()> {
    if record(state, token, "reported").await? {
        emit_target_event(state, token, "simulation.reported").await?;
    }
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
    Ok(())
}

/// Durée lisible : « 4 min », « 2 h 05 », « 3 j ».
pub fn format_delay(secs: f64) -> String {
    let m = (secs / 60.0).round().max(1.0) as i64;
    match m {
        m if m < 60 => format!("{m} min"),
        m if m < 48 * 60 => format!("{} h {:02}", m / 60, m % 60),
        m => crate::i18n::t1("unit.days", "n", (m + 720) / 1440),
    }
}

/// Délai moyen entre l'envoi et le signalement (une campagne, ou tout l'espace).
pub async fn mean_report_delay(
    state: &AppState,
    tenant_id: Uuid,
    campaign: Option<Uuid>,
) -> AppResult<Option<String>> {
    let client = state.pool.get().await?;
    let secs: Option<f64> = client
        .query_one(
            "SELECT avg(extract(epoch FROM pt.reported_at - pt.sent_at))::float8 \
             FROM phishing_targets pt JOIN phishing_campaigns c ON c.id = pt.campaign_id \
             WHERE c.tenant_id = $1 AND ($2::uuid IS NULL OR c.id = $2) \
               AND pt.reported_at >= pt.sent_at",
            &[&tenant_id, &campaign],
        )
        .await?
        .get(0);
    Ok(secs.map(format_delay))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delays() {
        assert_eq!(format_delay(20.0), "1 min");
        assert_eq!(format_delay(14.0 * 60.0), "14 min");
        assert_eq!(format_delay(125.0 * 60.0), "2 h 05");
        assert_eq!(format_delay(3.0 * 86400.0), "3 j");
    }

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
