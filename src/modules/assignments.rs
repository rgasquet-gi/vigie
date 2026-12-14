// SPDX-License-Identifier: Apache-2.0
//! Parcours assignés et formation juste à temps.
//!
//! - Un administrateur assigne un module à tout l'espace ou à un service, avec
//!   une échéance ; chaque personne reçoit un e-mail.
//! - Un clic sur une simulation assigne aussitôt le module associé au modèle
//!   (échéance à 7 jours) : la formation arrive au moment où elle est utile.
//! - Une affectation se termine quand la personne valide le quiz du module.
//! - Les relances partent par la tâche de fond (`crate::jobs`).

use askama::Template;
use axum::{
    extract::{Path, State},
    response::IntoResponse,
    routing::{get, post},
    Extension, Form, Router,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    auth::{require_admin, CurrentUser},
    db,
    error::AppResult,
    mailer::OutgoingEmail,
    state::AppState,
    tenant::{self, Tenant},
    views::{Brand, UserView},
    AppError,
};

/// Délai laissé après un clic sur une simulation.
pub const JUST_IN_TIME_DAYS: i32 = 7;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/admin/assignments", get(page).post(create))
        .route("/admin/assignments/:course/cancel", post(cancel))
}

/// Formation juste à temps : appelée après un clic sur le lien d'une simulation.
/// Sans effet si le modèle n'a pas de module associé, si la campagne n'est pas
/// en cours, ou si cette campagne a déjà donné lieu à une affectation.
pub async fn assign_after_click(state: &AppState, token: &str) -> AppResult<()> {
    let client = state.pool.get().await?;
    let inserted = client
        .query(
            "INSERT INTO course_assignments (tenant_id, user_id, course_id, reason, source_id, due_at) \
             SELECT c.tenant_id, pt.user_id, tpl.learning_course_id, 'simulation', c.id, \
                    now() + make_interval(days => $2) \
             FROM phishing_targets pt \
             JOIN phishing_campaigns c ON c.id = pt.campaign_id AND c.status = 'running' \
             JOIN phishing_templates tpl ON tpl.id = c.template_id \
             JOIN courses co ON co.id = tpl.learning_course_id AND co.published \
             WHERE pt.token = $1 AND course_visible(co.tenant_id, co.id, c.tenant_id) \
               AND NOT EXISTS (SELECT 1 FROM course_assignments a WHERE a.user_id = pt.user_id \
                               AND a.course_id = co.id AND a.source_id = c.id) \
             ON CONFLICT DO NOTHING \
             RETURNING tenant_id, user_id, course_id",
            &[&token, &JUST_IN_TIME_DAYS],
        )
        .await?;
    for r in &inserted {
        let (tenant_id, user_id, course_id): (Uuid, Uuid, Uuid) = (r.get(0), r.get(1), r.get(2));
        crate::integrations::emit(
            &state.pool,
            tenant_id,
            "assignment.created",
            serde_json::json!({ "user_id": user_id, "course_id": course_id, "via": "simulation" }),
        )
        .await;
    }
    Ok(())
}

/// Clôt les affectations ouvertes d'un module validé.
pub async fn complete(
    pool: &deadpool_postgres::Pool,
    user_id: Uuid,
    course_id: Uuid,
) -> AppResult<()> {
    let client = pool.get().await?;
    client
        .execute(
            "UPDATE course_assignments SET completed_at = now() \
             WHERE user_id = $1 AND course_id = $2 AND completed_at IS NULL",
            &[&user_id, &course_id],
        )
        .await?;
    Ok(())
}

/// Module à suivre, affiché sur l'accueil.
#[derive(Clone, Debug)]
pub struct Pending {
    pub course_id: String,
    pub title: String,
    pub due: String,
    pub overdue: bool,
    pub after_simulation: bool,
}

pub async fn pending_for(
    state: &AppState,
    tenant: &Tenant,
    user_id: Uuid,
) -> AppResult<Vec<Pending>> {
    let client = state.pool.get().await?;
    Ok(client
        .query(
            "SELECT c.id, c.title, to_char(a.due_at, 'DD/MM/YYYY') AS due, a.due_at < now() AS overdue, \
                    a.reason = 'simulation' AS after_simulation \
             FROM course_assignments a JOIN courses c ON c.id = a.course_id \
             WHERE a.user_id = $1 AND a.tenant_id = $2 AND a.completed_at IS NULL \
               AND c.published AND course_visible(c.tenant_id, c.id, $2) \
             ORDER BY a.due_at",
            &[&user_id, &tenant.id],
        )
        .await?
        .iter()
        .map(|r| Pending {
            course_id: r.get::<_, Uuid>("id").to_string(),
            title: r.get("title"),
            due: r.get("due"),
            overdue: r.get("overdue"),
            after_simulation: r.get("after_simulation"),
        })
        .collect())
}

// --- E-mails ---------------------------------------------------------------------

#[derive(Template)]
#[template(path = "mail/assignment.html")]
pub struct AssignmentMail<'a> {
    pub brand: &'a Brand,
    pub name: &'a str,
    pub title: &'a str,
    pub due: &'a str,
    pub link: &'a str,
    pub reminder: bool,
}

/// Prévient une personne d'un module à suivre (nouvelle affectation ou relance).
#[allow(clippy::too_many_arguments)]
pub async fn notify(
    state: &AppState,
    tenant: &Tenant,
    email: &str,
    name: &str,
    course_id: Uuid,
    title: &str,
    due: &str,
    reminder: bool,
) -> AppResult<()> {
    let base = tenant::public_base_url(&state.pool, &state.config, tenant.id).await?;
    let link = format!("{base}/training/{course_id}");
    let brand = tenant.brand();
    let locale: Option<String> = state
        .pool
        .get()
        .await?
        .query_opt(
            "SELECT locale FROM users WHERE tenant_id = $1 AND lower(email) = lower($2)",
            &[&tenant.id, &email],
        )
        .await?
        .and_then(|r| r.get(0));
    let lang = crate::i18n::mail_lang(locale, &tenant.locale);
    let (html, subject) = crate::i18n::with(lang, || {
        let html = AssignmentMail {
            brand: &brand,
            name,
            title,
            due,
            link: &link,
            reminder,
        }
        .render();
        let key = if reminder {
            "mail.assign.subject_reminder"
        } else {
            "mail.assign.subject_new"
        };
        (html, crate::i18n::t1(key, "title", title))
    });
    let html = html?;
    crate::mailer::send_for(
        state,
        tenant.id,
        OutgoingEmail {
            simulation: None,
            to: email,
            to_name: name,
            from_name: &brand.name,
            subject: &subject,
            html: &html,
        },
    )
    .await
}

// --- Administration --------------------------------------------------------------

pub struct CourseOption {
    pub id: String,
    pub title: String,
}

pub struct AssignmentStat {
    pub course_id: String,
    pub title: String,
    pub assigned: i64,
    pub completed: i64,
    pub overdue: i64,
    pub open: i64,
    pub after_simulation: i64,
    pub percent: i64,
}

#[derive(Template)]
#[template(path = "admin/assignments.html")]
struct PageTpl {
    brand: Brand,
    user: Option<UserView>,
    courses: Vec<CourseOption>,
    departments: Vec<String>,
    stats: Vec<AssignmentStat>,
    seasons: Vec<super::certificates::SeasonRow>,
    message: Option<String>,
    error: Option<String>,
}

async fn page_tpl(
    state: &AppState,
    tenant: &Tenant,
    user: &CurrentUser,
    message: Option<String>,
    error: Option<String>,
) -> AppResult<PageTpl> {
    let client = state.pool.get().await?;
    let courses = client
        .query(
            "SELECT id, title FROM courses WHERE published AND course_visible(tenant_id, id, $1) \
             ORDER BY position, title",
            &[&tenant.id],
        )
        .await?
        .iter()
        .map(|r| CourseOption {
            id: r.get::<_, Uuid>(0).to_string(),
            title: r.get(1),
        })
        .collect();
    let departments = client
        .query(
            "SELECT DISTINCT department FROM users WHERE tenant_id = $1 AND is_active ORDER BY 1",
            &[&tenant.id],
        )
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect();
    let stats = client
        .query(
            "SELECT c.id, c.title, count(*) AS assigned, \
                    count(*) FILTER (WHERE a.completed_at IS NOT NULL) AS completed, \
                    count(*) FILTER (WHERE a.completed_at IS NULL) AS open, \
                    count(*) FILTER (WHERE a.completed_at IS NULL AND a.due_at < now()) AS overdue, \
                    count(*) FILTER (WHERE a.reason = 'simulation') AS after_simulation \
             FROM course_assignments a JOIN courses c ON c.id = a.course_id \
             JOIN users u ON u.id = a.user_id AND u.is_active \
             WHERE a.tenant_id = $1 GROUP BY c.id, c.title ORDER BY c.title",
            &[&tenant.id],
        )
        .await?
        .iter()
        .map(|r| {
            let assigned: i64 = r.get("assigned");
            let completed: i64 = r.get("completed");
            AssignmentStat {
                course_id: r.get::<_, Uuid>("id").to_string(),
                title: r.get("title"),
                assigned,
                completed,
                open: r.get("open"),
                overdue: r.get("overdue"),
                after_simulation: r.get("after_simulation"),
                percent: if assigned > 0 { completed * 100 / assigned } else { 0 },
            }
        })
        .collect();
    Ok(PageTpl {
        brand: tenant.brand(),
        user: Some(user.view(tenant)),
        courses,
        departments,
        stats,
        seasons: super::certificates::list(state, tenant.id).await?,
        message,
        error,
    })
}

async fn page(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<PageTpl> {
    require_admin(&user, &state)?;
    page_tpl(&state, &tenant, &user, None, None).await
}

#[derive(Deserialize)]
struct CreateForm {
    course_id: String,
    #[serde(default)]
    department: String,
    #[serde(default)]
    days: String,
}

async fn create(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Form(form): Form<CreateForm>,
) -> AppResult<PageTpl> {
    require_admin(&user, &state)?;
    let Ok(course_id) = Uuid::parse_str(&form.course_id) else {
        return page_tpl(
            &state,
            &tenant,
            &user,
            None,
            Some("Choisissez un module.".into()),
        )
        .await;
    };
    let days: i32 = form.days.trim().parse().unwrap_or(14);
    if !(1..=180).contains(&days) {
        return page_tpl(
            &state,
            &tenant,
            &user,
            None,
            Some("Échéance : entre 1 et 180 jours.".into()),
        )
        .await;
    }
    let department = Some(form.department.trim().to_string()).filter(|d| !d.is_empty());
    let client = state.pool.get().await?;
    let course = client
        .query_opt(
            "SELECT title FROM courses WHERE id = $1 AND published AND course_visible(tenant_id, id, $2)",
            &[&course_id, &tenant.id],
        )
        .await?
        .ok_or(AppError::NotFound)?;
    let title: String = course.get(0);
    // Personnes actives du périmètre qui n'ont ni validé le module ni d'affectation en cours.
    let rows = client
        .query(
            "INSERT INTO course_assignments (tenant_id, user_id, course_id, reason, assigned_by, due_at) \
             SELECT $1, u.id, $2, 'manual', $3, now() + make_interval(days => $4) FROM users u \
             WHERE u.tenant_id = $1 AND u.is_active AND ($5::text IS NULL OR u.department = $5) \
               AND NOT EXISTS (SELECT 1 FROM course_progress p WHERE p.user_id = u.id \
                               AND p.course_id = $2 AND p.completed_at IS NOT NULL) \
             ON CONFLICT DO NOTHING \
             RETURNING user_id, to_char(due_at, 'DD/MM/YYYY') AS due",
            &[&tenant.id, &course_id, &user.id, &days, &department],
        )
        .await?;
    let mut failures = 0;
    for r in &rows {
        let uid: Uuid = r.get("user_id");
        let due: String = r.get("due");
        let Some(u) = client
            .query_opt("SELECT email, name FROM users WHERE id = $1", &[&uid])
            .await?
        else {
            continue;
        };
        let (email, name): (String, String) = (u.get(0), u.get(1));
        crate::integrations::emit(
            &state.pool,
            tenant.id,
            "assignment.created",
            serde_json::json!({ "user_id": uid, "course_id": course_id, "via": "admin" }),
        )
        .await;
        if let Err(e) = notify(
            &state, &tenant, &email, &name, course_id, &title, &due, false,
        )
        .await
        {
            tracing::warn!(error = ?e, "notification d'affectation non envoyée");
            failures += 1;
        }
    }
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "assignments.created",
        serde_json::json!({ "course_id": course_id, "department": department, "count": rows.len(), "days": days }),
    )
    .await;
    let message = Some(match rows.len() {
        0 => "Personne à ajouter : tout le monde a déjà validé ce module ou l'a déjà à faire."
            .to_string(),
        n => format!("« {title} » assigné à {n} personne(s), échéance dans {days} jours."),
    });
    let error = (failures > 0).then(|| {
        format!(
            "{failures} e-mail(s) de notification non envoyé(s) : vérifiez la configuration SMTP."
        )
    });
    page_tpl(&state, &tenant, &user, message, error).await
}

async fn cancel(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(course): Path<String>,
) -> AppResult<impl IntoResponse> {
    require_admin(&user, &state)?;
    let course_id = Uuid::parse_str(&course).map_err(|_| AppError::NotFound)?;
    let client = state.pool.get().await?;
    let n = client
        .execute(
            "DELETE FROM course_assignments WHERE tenant_id = $1 AND course_id = $2 AND completed_at IS NULL",
            &[&tenant.id, &course_id],
        )
        .await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "assignments.cancelled",
        serde_json::json!({ "course_id": course_id, "count": n }),
    )
    .await;
    page_tpl(
        &state,
        &tenant,
        &user,
        Some(format!("{n} affectation(s) en cours annulée(s).")),
        None,
    )
    .await
}
