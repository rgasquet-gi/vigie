// SPDX-License-Identifier: Apache-2.0
//! Éditeur de contenus d'un espace : modules de formation (texte et quiz) et
//! modèles de simulation de phishing.
//!
//! Le catalogue commun (tenant_id NULL) n'est jamais modifié : un espace le
//! duplique pour l'adapter, ou masque les modules qui ne lui conviennent pas.
//! Les textes sont saisis en Markdown et convertis par `crate::markdown`, qui
//! neutralise tout HTML : un administrateur ne peut pas injecter de script dans
//! les pages de ses collaborateurs.

use std::collections::HashMap;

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
    auth::{require_admin, CurrentUser},
    db,
    error::AppResult,
    markdown::{self, Question},
    state::AppState,
    tenant::Tenant,
    views::{Brand, UserView},
    AppError,
};

const MAX_TEXT: usize = 50_000;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/admin/content", get(index))
        .route(
            "/admin/content/courses/new",
            get(course_new).post(course_create),
        )
        .route(
            "/admin/content/courses/:id",
            get(course_edit).post(course_save),
        )
        .route("/admin/content/courses/:id/delete", post(course_delete))
        .route(
            "/admin/content/courses/:id/duplicate",
            post(course_duplicate),
        )
        .route(
            "/admin/content/courses/:id/visibility",
            post(course_visibility),
        )
        .route(
            "/admin/content/templates/new",
            get(template_new).post(template_create),
        )
        .route(
            "/admin/content/templates/:id",
            get(template_edit).post(template_save),
        )
        .route("/admin/content/templates/:id/delete", post(template_delete))
        .route("/admin/content/courses/:id/share", post(share_course))
        .route("/admin/content/templates/:id/share", post(share_template))
        .route(
            "/admin/content/templates/:id/duplicate",
            post(template_duplicate),
        )
}

fn parse_id(id: &str) -> AppResult<Uuid> {
    Uuid::parse_str(id).map_err(|_| AppError::NotFound)
}

// --- Vue d'ensemble -----------------------------------------------------------------

pub struct CourseRow {
    pub id: String,
    pub title: String,
    pub questions: i64,
    pub published: bool,
    pub hidden: bool,
    /// Partagé par un revendeur avec ses espaces clients.
    pub shared: bool,
}

pub struct TemplateRow {
    pub id: String,
    pub name: String,
    pub difficulty: String,
    pub shared: bool,
}

#[derive(Template)]
#[template(path = "admin/content.html")]
struct IndexTpl {
    brand: Brand,
    user: Option<UserView>,
    own_courses: Vec<CourseRow>,
    catalog_courses: Vec<CourseRow>,
    own_templates: Vec<TemplateRow>,
    catalog_templates: Vec<TemplateRow>,
    message: Option<String>,
}

async fn index_tpl(
    state: &AppState,
    tenant: &Tenant,
    user: &CurrentUser,
    message: Option<String>,
) -> AppResult<IndexTpl> {
    let client = state.pool.get().await?;
    let courses = client
        .query(
            "SELECT c.id, c.title, c.published, c.shared, (c.tenant_id IS DISTINCT FROM $1) AS catalog, \
                    (SELECT count(*) FROM quiz_questions q WHERE q.course_id = c.id) AS questions, \
                    EXISTS (SELECT 1 FROM tenant_hidden_courses h WHERE h.tenant_id = $1 AND h.course_id = c.id) AS hidden \
             FROM courses c WHERE c.tenant_id = $1 OR catalog_visible(c.tenant_id, c.shared, $1) \
             ORDER BY c.position, c.title",
            &[&tenant.id],
        )
        .await?;
    let (mut own_courses, mut catalog_courses) = (Vec::new(), Vec::new());
    for r in &courses {
        let row = CourseRow {
            id: r.get::<_, Uuid>("id").to_string(),
            title: crate::i18n::content(r.get("title")),
            questions: r.get("questions"),
            published: r.get("published"),
            hidden: r.get("hidden"),
            shared: r.get("shared"),
        };
        if r.get("catalog") {
            catalog_courses.push(row);
        } else {
            own_courses.push(row);
        }
    }
    let templates = client
        .query(
            "SELECT id, name, difficulty, shared, (tenant_id IS DISTINCT FROM $1) AS catalog FROM phishing_templates \
             WHERE tenant_id = $1 OR catalog_visible(tenant_id, shared, $1) ORDER BY name",
            &[&tenant.id],
        )
        .await?;
    let (mut own_templates, mut catalog_templates) = (Vec::new(), Vec::new());
    for r in &templates {
        let row = TemplateRow {
            id: r.get::<_, Uuid>("id").to_string(),
            name: crate::i18n::content(r.get("name")),
            difficulty: r.get("difficulty"),
            shared: r.get("shared"),
        };
        if r.get("catalog") {
            catalog_templates.push(row);
        } else {
            own_templates.push(row);
        }
    }
    Ok(IndexTpl {
        brand: tenant.brand(),
        user: Some(user.view(tenant)),
        own_courses,
        catalog_courses,
        own_templates,
        catalog_templates,
        message,
    })
}

async fn index(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    axum::extract::Query(q): axum::extract::Query<SavedQuery>,
) -> AppResult<IndexTpl> {
    require_admin(&user, &state)?;
    let message = q.saved.map(|_| "Modèle enregistré.".to_string());
    index_tpl(&state, &tenant, &user, message).await
}

// --- Modules de formation -------------------------------------------------------------

#[derive(Template)]
#[template(path = "admin/course_edit.html")]
struct CourseTpl {
    brand: Brand,
    user: Option<UserView>,
    id: Option<String>,
    title: String,
    summary: String,
    duration: i32,
    published: bool,
    content_md: String,
    quiz: String,
    /// Contenu repris du catalogue (avec ses animations), conservé tant
    /// qu'aucun texte n'est saisi.
    keeps_catalog_html: bool,
    preview: Option<String>,
    error: Option<String>,
    message: Option<String>,
}

const QUIZ_EXAMPLE: &str = "? Que faire d'un e-mail qui presse de payer une facture inconnue ?\n- Payer pour éviter les pénalités\n+ Vérifier auprès du fournisseur par un numéro connu\n- Répondre à l'e-mail pour demander confirmation\n> Les fraudeurs jouent sur l'urgence : vérifiez toujours par un autre canal.";

fn empty_course(state: &AppState, tenant: &Tenant, user: &CurrentUser) -> CourseTpl {
    let _ = state;
    CourseTpl {
        brand: tenant.brand(),
        user: Some(user.view(tenant)),
        id: None,
        title: String::new(),
        summary: String::new(),
        duration: 10,
        published: false,
        content_md: String::new(),
        quiz: QUIZ_EXAMPLE.into(),
        keeps_catalog_html: false,
        preview: None,
        error: None,
        message: None,
    }
}

async fn course_new(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<CourseTpl> {
    require_admin(&user, &state)?;
    Ok(empty_course(&state, &tenant, &user))
}

async fn load_questions(state: &AppState, course: Uuid) -> AppResult<Vec<Question>> {
    let client = state.pool.get().await?;
    Ok(client
        .query(
            "SELECT prompt, options, correct_index, explanation FROM quiz_questions \
             WHERE course_id = $1 ORDER BY position",
            &[&course],
        )
        .await?
        .iter()
        .map(|r| {
            let options: serde_json::Value = r.get("options");
            Question {
                prompt: r.get("prompt"),
                options: options
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default(),
                correct: r.get::<_, i32>("correct_index") as usize,
                explanation: r.get("explanation"),
            }
        })
        .collect())
}

#[derive(Deserialize)]
struct SavedQuery {
    saved: Option<String>,
}

async fn course_edit(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<String>,
    axum::extract::Query(q): axum::extract::Query<SavedQuery>,
) -> AppResult<CourseTpl> {
    require_admin(&user, &state)?;
    let id = parse_id(&id)?;
    let client = state.pool.get().await?;
    let r = client
        .query_opt(
            "SELECT title, summary, duration_minutes, published, content_md, content_html FROM courses \
             WHERE id = $1 AND tenant_id = $2",
            &[&id, &tenant.id],
        )
        .await?
        .ok_or(AppError::NotFound)?;
    drop(client);
    let md: Option<String> = r.get("content_md");
    let questions = load_questions(&state, id).await?;
    Ok(CourseTpl {
        brand: tenant.brand(),
        user: Some(user.view(&tenant)),
        id: Some(id.to_string()),
        title: r.get("title"),
        summary: r.get("summary"),
        duration: r.get("duration_minutes"),
        published: r.get("published"),
        keeps_catalog_html: md.is_none(),
        content_md: md.unwrap_or_default(),
        quiz: markdown::format_quiz(&questions),
        preview: None,
        error: None,
        message: q.saved.map(|_| "Module enregistré.".to_string()),
    })
}

#[derive(Deserialize)]
struct CourseForm {
    title: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    duration: String,
    #[serde(default)]
    published: Option<String>,
    #[serde(default)]
    content_md: String,
    #[serde(default)]
    quiz: String,
    /// « preview » : afficher l'aperçu sans enregistrer.
    #[serde(default)]
    action: String,
}

/// Valide le formulaire ; renvoie les questions ou un message d'erreur.
fn validate_course(
    form: &CourseForm,
    has_catalog_html: bool,
) -> Result<(i32, Vec<Question>), String> {
    let title = form.title.trim();
    if title.is_empty() || title.chars().count() > 120 {
        return Err("Titre requis (120 caractères au plus).".into());
    }
    if form.summary.chars().count() > 300 {
        return Err("Résumé : 300 caractères au plus.".into());
    }
    let duration: i32 = form.duration.trim().parse().unwrap_or(10);
    if !(1..=120).contains(&duration) {
        return Err("Durée : entre 1 et 120 minutes.".into());
    }
    if form.content_md.len() > MAX_TEXT || form.quiz.len() > MAX_TEXT {
        return Err("Texte trop long (50 000 caractères au plus).".into());
    }
    if form.content_md.trim().is_empty() && !has_catalog_html {
        return Err("Rédigez le contenu du module.".into());
    }
    let questions = markdown::parse_quiz(&form.quiz)?;
    if form.published.as_deref() == Some("on") && questions.is_empty() {
        return Err(
            "Un module publié doit avoir au moins une question : c'est le quiz qui le valide."
                .into(),
        );
    }
    Ok((duration, questions))
}

async fn save_course(
    state: &AppState,
    tenant: &Tenant,
    user: &CurrentUser,
    id: Option<Uuid>,
    form: CourseForm,
) -> AppResult<Response> {
    let existing_html: Option<(Option<String>, String)> = match id {
        Some(id) => {
            let client = state.pool.get().await?;
            let r = client
                .query_opt(
                    "SELECT content_md, content_html FROM courses WHERE id = $1 AND tenant_id = $2",
                    &[&id, &tenant.id],
                )
                .await?
                .ok_or(AppError::NotFound)?;
            Some((r.get(0), r.get(1)))
        }
        None => None,
    };
    let keeps_catalog_html = matches!(&existing_html, Some((None, _)));
    let published = form.published.as_deref() == Some("on");
    let media = super::media::owned_ids(state, tenant.id).await?;
    let rendered = if form.content_md.trim().is_empty() {
        None
    } else {
        Some(markdown::render_course(&form.content_md, &media))
    };
    let preview_html = match &rendered {
        None => existing_html.as_ref().map(|(_, h)| h.clone()),
        Some(Ok(h)) => Some(h.clone()),
        Some(Err(_)) => None,
    };
    let mut tpl = CourseTpl {
        brand: tenant.brand(),
        user: Some(user.view(tenant)),
        id: id.map(|i| i.to_string()),
        title: form.title.trim().to_string(),
        summary: form.summary.trim().to_string(),
        duration: form.duration.trim().parse().unwrap_or(10),
        published,
        content_md: form.content_md.clone(),
        quiz: form.quiz.clone(),
        keeps_catalog_html: keeps_catalog_html && form.content_md.trim().is_empty(),
        preview: None,
        error: None,
        message: None,
    };
    let (duration, questions) = match validate_course(&form, keeps_catalog_html) {
        Ok(v) => v,
        Err(e) => {
            tpl.error = Some(e);
            return Ok(tpl.into_response());
        }
    };
    if let Some(Err(e)) = &rendered {
        tpl.error = Some(e.clone());
        return Ok(tpl.into_response());
    }
    if form.action == "preview" {
        tpl.preview = preview_html;
        return Ok(tpl.into_response());
    }
    let (md, html) = if form.content_md.trim().is_empty() {
        (None, existing_html.map(|(_, h)| h).unwrap_or_default())
    } else {
        (
            Some(form.content_md.clone()),
            preview_html.clone().unwrap_or_default(),
        )
    };
    let mut client = state.pool.get().await?;
    let tx = client.transaction().await?;
    let id = match id {
        Some(id) => {
            tx.execute(
                "UPDATE courses SET title = $3, summary = $4, duration_minutes = $5, published = $6, \
                 content_md = $7, content_html = $8, updated_at = now() WHERE id = $1 AND tenant_id = $2",
                &[&id, &tenant.id, &tpl.title, &tpl.summary, &duration, &published, &md, &html],
            )
            .await?;
            id
        }
        None => tx
            .query_one(
                "INSERT INTO courses (tenant_id, title, summary, content_md, content_html, duration_minutes, position, published) \
                 VALUES ($1, $2, $3, $4, $5, $6, 1000, $7) RETURNING id",
                &[&tenant.id, &tpl.title, &tpl.summary, &md, &html, &duration, &published],
            )
            .await?
            .get(0),
    };
    tx.execute("DELETE FROM quiz_questions WHERE course_id = $1", &[&id])
        .await?;
    for (i, q) in questions.iter().enumerate() {
        tx.execute(
            "INSERT INTO quiz_questions (course_id, position, prompt, options, correct_index, explanation) \
             VALUES ($1, $2, $3, $4, $5, $6)",
            &[
                &id,
                &(i as i32),
                &q.prompt,
                &serde_json::json!(q.options),
                &(q.correct as i32),
                &q.explanation,
            ],
        )
        .await?;
    }
    tx.commit().await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "content.course_saved",
        serde_json::json!({ "course_id": id, "published": published, "questions": questions.len() }),
    )
    .await;
    Ok(Redirect::to(&format!("/admin/content/courses/{id}?saved=1")).into_response())
}

async fn course_create(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Form(form): Form<CourseForm>,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    save_course(&state, &tenant, &user, None, form).await
}

async fn course_save(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<String>,
    Form(form): Form<CourseForm>,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    let id = parse_id(&id)?;
    save_course(&state, &tenant, &user, Some(id), form).await
}

async fn course_delete(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    let id = parse_id(&id)?;
    let client = state.pool.get().await?;
    let n = client
        .execute(
            "DELETE FROM courses WHERE id = $1 AND tenant_id = $2",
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
        "content.course_deleted",
        serde_json::json!({ "course_id": id }),
    )
    .await;
    Ok(
        index_tpl(&state, &tenant, &user, Some("Module supprimé.".into()))
            .await?
            .into_response(),
    )
}

/// Copie un module du catalogue dans l'espace, non publié, avec son quiz.
#[derive(Deserialize)]
struct ShareForm {
    shared: String,
}

/// Un revendeur partage (ou non) un de ses modules ou modèles avec ses clients.
async fn share_course(
    state: State<AppState>,
    tenant: Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<String>,
    form: Form<ShareForm>,
) -> AppResult<Response> {
    share(state, tenant, user, "courses", id, form).await
}

async fn share_template(
    state: State<AppState>,
    tenant: Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<String>,
    form: Form<ShareForm>,
) -> AppResult<Response> {
    share(state, tenant, user, "templates", id, form).await
}

async fn share(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    kind: &str,
    id: String,
    Form(form): Form<ShareForm>,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    if !tenant.is_reseller {
        return Err(AppError::Forbidden);
    }
    let table = match kind {
        "courses" => "courses",
        "templates" => "phishing_templates",
        _ => return Err(AppError::NotFound),
    };
    let id = parse_id(&id)?;
    let shared = form.shared == "1";
    let n = state
        .pool
        .get()
        .await?
        .execute(
            &format!("UPDATE {table} SET shared = $3 WHERE id = $1 AND tenant_id = $2"),
            &[&id, &tenant.id, &shared],
        )
        .await?;
    if n == 0 {
        return Err(AppError::NotFound);
    }
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "content.shared",
        serde_json::json!({ "kind": kind, "id": id, "shared": shared }),
    )
    .await;
    Ok(Redirect::to("/admin/content").into_response())
}

async fn course_duplicate(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    let id = parse_id(&id)?;
    let mut client = state.pool.get().await?;
    let tx = client.transaction().await?;
    let new_id: Uuid = tx
        .query_opt(
            "INSERT INTO courses (tenant_id, title, summary, content_html, duration_minutes, position, published) \
             SELECT $2, title || ' (copie)', summary, content_html, duration_minutes, position, FALSE \
             FROM courses WHERE id = $1 AND catalog_visible(tenant_id, shared, $2) RETURNING id",
            &[&id, &tenant.id],
        )
        .await?
        .ok_or(AppError::NotFound)?
        .get(0);
    tx.execute(
        "INSERT INTO quiz_questions (course_id, position, prompt, options, correct_index, explanation) \
         SELECT $2, position, prompt, options, correct_index, explanation FROM quiz_questions WHERE course_id = $1",
        &[&id, &new_id],
    )
    .await?;
    tx.commit().await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "content.course_duplicated",
        serde_json::json!({ "from": id, "course_id": new_id }),
    )
    .await;
    Ok(Redirect::to(&format!("/admin/content/courses/{new_id}")).into_response())
}

#[derive(Deserialize)]
struct VisibilityForm {
    hidden: String,
}

async fn course_visibility(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<String>,
    Form(form): Form<VisibilityForm>,
) -> AppResult<IndexTpl> {
    require_admin(&user, &state)?;
    let id = parse_id(&id)?;
    let client = state.pool.get().await?;
    let catalog = client
        .query_opt(
            "SELECT 1 FROM courses WHERE id = $1 AND catalog_visible(tenant_id, shared, $2)",
            &[&id, &tenant.id],
        )
        .await?
        .is_some();
    if !catalog {
        return Err(AppError::NotFound);
    }
    let hide = form.hidden == "1";
    if hide {
        client
            .execute(
                "INSERT INTO tenant_hidden_courses (tenant_id, course_id) VALUES ($1, $2) ON CONFLICT DO NOTHING",
                &[&tenant.id, &id],
            )
            .await?;
    } else {
        client
            .execute(
                "DELETE FROM tenant_hidden_courses WHERE tenant_id = $1 AND course_id = $2",
                &[&tenant.id, &id],
            )
            .await?;
    }
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "content.catalog_visibility",
        serde_json::json!({ "course_id": id, "hidden": hide }),
    )
    .await;
    index_tpl(
        &state,
        &tenant,
        &user,
        Some(
            if hide {
                "Module masqué pour vos collaborateurs."
            } else {
                "Module de nouveau visible."
            }
            .into(),
        ),
    )
    .await
}

// --- Modèles de simulation ------------------------------------------------------------

pub struct CourseChoice {
    pub id: String,
    pub title: String,
    pub selected: bool,
}

#[derive(Template)]
#[template(path = "admin/template_edit.html")]
struct TemplateTpl {
    brand: Brand,
    user: Option<UserView>,
    id: Option<String>,
    name: String,
    subject: String,
    sender_name: String,
    difficulty: String,
    body_md: String,
    keeps_catalog_html: bool,
    courses: Vec<CourseChoice>,
    preview: Option<String>,
    error: Option<String>,
}

const TEMPLATE_EXAMPLE: &str = "Bonjour {{name}},\n\nVotre colis n'a pas pu être livré : l'adresse est incomplète.\n\n[Confirmer l'adresse de livraison]({{link}})\n\nSans réponse sous 48 heures, le colis sera renvoyé à l'expéditeur.";

async fn course_choices(
    state: &AppState,
    tenant: &Tenant,
    selected: Option<Uuid>,
) -> AppResult<Vec<CourseChoice>> {
    let client = state.pool.get().await?;
    Ok(client
        .query(
            "SELECT id, title FROM courses WHERE published AND course_visible(tenant_id, id, $1) \
             ORDER BY position, title",
            &[&tenant.id],
        )
        .await?
        .iter()
        .map(|r| {
            let id: Uuid = r.get(0);
            CourseChoice {
                id: id.to_string(),
                title: r.get(1),
                selected: Some(id) == selected,
            }
        })
        .collect())
}

async fn template_new(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<TemplateTpl> {
    require_admin(&user, &state)?;
    Ok(TemplateTpl {
        brand: tenant.brand(),
        user: Some(user.view(&tenant)),
        id: None,
        name: String::new(),
        subject: String::new(),
        sender_name: String::new(),
        difficulty: "moyen".into(),
        body_md: TEMPLATE_EXAMPLE.into(),
        keeps_catalog_html: false,
        courses: course_choices(&state, &tenant, None).await?,
        preview: None,
        error: None,
    })
}

async fn template_edit(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<TemplateTpl> {
    require_admin(&user, &state)?;
    let id = parse_id(&id)?;
    let client = state.pool.get().await?;
    let r = client
        .query_opt(
            "SELECT name, subject, sender_name, difficulty, body_md, learning_course_id FROM phishing_templates \
             WHERE id = $1 AND tenant_id = $2",
            &[&id, &tenant.id],
        )
        .await?
        .ok_or(AppError::NotFound)?;
    drop(client);
    let md: Option<String> = r.get("body_md");
    Ok(TemplateTpl {
        brand: tenant.brand(),
        user: Some(user.view(&tenant)),
        id: Some(id.to_string()),
        name: r.get("name"),
        subject: r.get("subject"),
        sender_name: r.get("sender_name"),
        difficulty: r.get("difficulty"),
        keeps_catalog_html: md.is_none(),
        body_md: md.unwrap_or_default(),
        courses: course_choices(&state, &tenant, r.get("learning_course_id")).await?,
        preview: None,
        error: None,
    })
}

async fn template_save(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<String>,
    Form(form): Form<HashMap<String, String>>,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    let id = parse_id(&id)?;
    save_template(&state, &tenant, &user, Some(id), form).await
}

async fn template_create(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Form(form): Form<HashMap<String, String>>,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    save_template(&state, &tenant, &user, None, form).await
}

/// Aperçu d'un modèle : variables remplacées par des valeurs d'exemple.
fn sample(html: &str) -> String {
    html.replace("{{name}}", "Camille Martin")
        .replace("{{link}}", "#apercu")
}

async fn save_template(
    state: &AppState,
    tenant: &Tenant,
    user: &CurrentUser,
    id: Option<Uuid>,
    form: HashMap<String, String>,
) -> AppResult<Response> {
    let get = |k: &str| {
        form.get(k)
            .map(|v| v.trim().to_string())
            .unwrap_or_default()
    };
    let existing: Option<(Option<String>, String)> = match id {
        Some(id) => {
            let client = state.pool.get().await?;
            let r = client
                .query_opt(
                    "SELECT body_md, body_html FROM phishing_templates WHERE id = $1 AND tenant_id = $2",
                    &[&id, &tenant.id],
                )
                .await?
                .ok_or(AppError::NotFound)?;
            Some((r.get(0), r.get(1)))
        }
        None => None,
    };
    let keeps_catalog_html = matches!(&existing, Some((None, _)));
    let body_md = form.get("body_md").cloned().unwrap_or_default();
    let learning: Option<Uuid> = Uuid::parse_str(&get("learning_course_id")).ok();
    let mut tpl = TemplateTpl {
        brand: tenant.brand(),
        user: Some(user.view(tenant)),
        id: id.map(|i| i.to_string()),
        name: get("name"),
        subject: get("subject"),
        sender_name: get("sender_name"),
        difficulty: get("difficulty"),
        body_md: body_md.clone(),
        keeps_catalog_html: keeps_catalog_html && body_md.trim().is_empty(),
        courses: course_choices(state, tenant, learning).await?,
        preview: None,
        error: None,
    };
    let error = if tpl.name.is_empty() || tpl.name.chars().count() > 120 {
        Some("Nom requis (120 caractères au plus).")
    } else if tpl.subject.is_empty() || tpl.subject.chars().count() > 200 {
        Some("Objet requis (200 caractères au plus).")
    } else if tpl.sender_name.is_empty() || tpl.sender_name.chars().count() > 80 {
        Some("Nom d'expéditeur requis (80 caractères au plus).")
    } else if !["facile", "moyen", "difficile"].contains(&tpl.difficulty.as_str()) {
        Some("Difficulté inconnue.")
    } else if body_md.len() > MAX_TEXT {
        Some("Texte trop long.")
    } else if body_md.trim().is_empty() && !keeps_catalog_html {
        Some("Rédigez le message.")
    } else if !body_md.trim().is_empty() && !body_md.contains("{{link}}") {
        Some("Le message doit contenir un lien vers {{link}}, par exemple [Voir le document]({{link}}) : c'est lui qui mène à la page pédagogique.")
    } else {
        None
    };
    if let Some(e) = error {
        tpl.error = Some(e.into());
        return Ok(tpl.into_response());
    }
    if let Some(course) = learning {
        if !tpl.courses.iter().any(|c| c.id == course.to_string()) {
            return Err(AppError::BadRequest("Module inconnu.".into()));
        }
    }
    let (md, html) = if body_md.trim().is_empty() {
        (None, existing.map(|(_, h)| h).unwrap_or_default())
    } else {
        (Some(body_md.clone()), markdown::render_template(&body_md))
    };
    if form.get("action").map(String::as_str) == Some("preview") {
        tpl.preview = Some(sample(&html));
        return Ok(tpl.into_response());
    }
    let client = state.pool.get().await?;
    let id: Uuid = match id {
        Some(id) => {
            client
                .execute(
                    "UPDATE phishing_templates SET name = $3, subject = $4, sender_name = $5, difficulty = $6, \
                     body_md = $7, body_html = $8, learning_course_id = $9 WHERE id = $1 AND tenant_id = $2",
                    &[&id, &tenant.id, &tpl.name, &tpl.subject, &tpl.sender_name, &tpl.difficulty, &md, &html, &learning],
                )
                .await?;
            id
        }
        None => client
            .query_one(
                "INSERT INTO phishing_templates (tenant_id, name, subject, sender_name, difficulty, body_md, body_html, learning_course_id) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING id",
                &[&tenant.id, &tpl.name, &tpl.subject, &tpl.sender_name, &tpl.difficulty, &md, &html, &learning],
            )
            .await?
            .get(0),
    };
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "content.template_saved",
        serde_json::json!({ "template_id": id }),
    )
    .await;
    Ok(Redirect::to("/admin/content?saved=1").into_response())
}

async fn template_delete(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<IndexTpl> {
    require_admin(&user, &state)?;
    let id = parse_id(&id)?;
    let client = state.pool.get().await?;
    let used: bool = client
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM phishing_campaigns WHERE template_id = $1)",
            &[&id],
        )
        .await?
        .get(0);
    if used {
        return index_tpl(
            &state,
            &tenant,
            &user,
            Some("Ce modèle a servi à une campagne : il est conservé pour l'historique.".into()),
        )
        .await;
    }
    let n = client
        .execute(
            "DELETE FROM phishing_templates WHERE id = $1 AND tenant_id = $2",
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
        "content.template_deleted",
        serde_json::json!({ "template_id": id }),
    )
    .await;
    index_tpl(&state, &tenant, &user, Some("Modèle supprimé.".into())).await
}

async fn template_duplicate(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<String>,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    let id = parse_id(&id)?;
    let client = state.pool.get().await?;
    let new_id: Uuid = client
        .query_opt(
            "INSERT INTO phishing_templates (tenant_id, name, subject, sender_name, difficulty, body_html, learning_course_id) \
             SELECT $2, name || ' (copie)', subject, sender_name, difficulty, body_html, learning_course_id \
             FROM phishing_templates WHERE id = $1 AND catalog_visible(tenant_id, shared, $2) RETURNING id",
            &[&id, &tenant.id],
        )
        .await?
        .ok_or(AppError::NotFound)?
        .get(0);
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "content.template_duplicated",
        serde_json::json!({ "from": id, "template_id": new_id }),
    )
    .await;
    Ok(Redirect::to(&format!("/admin/content/templates/{new_id}")).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(title: &str, md: &str, quiz: &str, published: bool) -> CourseForm {
        CourseForm {
            title: title.into(),
            summary: String::new(),
            duration: "10".into(),
            published: published.then(|| "on".to_string()),
            content_md: md.into(),
            quiz: quiz.into(),
            action: String::new(),
        }
    }

    #[test]
    fn course_validation() {
        assert!(validate_course(&form("", "x", "", false), false).is_err());
        assert!(validate_course(&form("T", "", "", false), false).is_err());
        assert!(validate_course(&form("T", "", "", false), true).is_ok());
        assert!(validate_course(&form("T", "x", "", true), false)
            .unwrap_err()
            .contains("au moins une question"));
        assert!(validate_course(&form("T", "x", "? Q\n+ a\n- b", true), false).is_ok());
    }

    #[test]
    fn template_sample() {
        assert_eq!(
            sample("<a href=\"{{link}}\">{{name}}</a>"),
            "<a href=\"#apercu\">Camille Martin</a>"
        );
    }
}
