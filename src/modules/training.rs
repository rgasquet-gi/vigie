// SPDX-License-Identifier: Apache-2.0
//! Module d'auto-formation : cours, quiz et suivi de progression.

use std::collections::HashMap;

use askama::Template;
use axum::{
    extract::{Path, State},
    routing::{get, post},
    Extension, Form, Router,
};
use uuid::Uuid;

use crate::{
    auth::CurrentUser,
    error::AppResult,
    state::AppState,
    tenant::Tenant,
    views::{Brand, UserView},
    AppError,
};

/// Score minimal (en %) pour valider un cours.
pub const PASS_THRESHOLD: i32 = 80;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/training", get(list))
        .route("/training/:id", get(course))
        .route("/training/:id/quiz", post(submit_quiz))
}

pub struct CourseCard {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub duration: i32,
    pub status_label: String,
    pub done: bool,
}

pub struct QuestionView {
    pub id: String,
    pub prompt: String,
    pub options: Vec<String>,
}

pub struct ResultItem {
    pub prompt: String,
    pub your_answer: String,
    pub correct_answer: String,
    pub ok: bool,
    pub explanation: String,
}

#[derive(Template)]
#[template(path = "training/list.html")]
struct ListTpl {
    brand: Brand,
    user: Option<UserView>,
    courses: Vec<CourseCard>,
    completed: usize,
}

#[derive(Template)]
#[template(path = "training/course.html")]
struct CourseTpl {
    brand: Brand,
    user: Option<UserView>,
    id: String,
    title: String,
    content_html: String,
    duration: i32,
    questions: Vec<QuestionView>,
}

#[derive(Template)]
#[template(path = "training/result.html")]
struct ResultTpl {
    brand: Brand,
    user: Option<UserView>,
    id: String,
    title: String,
    score: i32,
    passed: bool,
    threshold: i32,
    items: Vec<ResultItem>,
}

async fn list(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<ListTpl> {
    let client = state.pool.get().await?;
    let rows = client
        .query(
            "SELECT c.id, c.title, c.summary, c.duration_minutes, p.best_score, \
                    (p.completed_at IS NOT NULL) AS done \
             FROM courses c \
             LEFT JOIN course_progress p ON p.course_id = c.id AND p.user_id = $2 \
             WHERE c.published AND (c.tenant_id IS NULL OR c.tenant_id = $1) \
             ORDER BY c.position, c.title",
            &[&tenant.id, &user.id],
        )
        .await?;
    let courses: Vec<CourseCard> = rows
        .iter()
        .map(|r| {
            let best: Option<i32> = r.get("best_score");
            let done: Option<bool> = r.get("done");
            let done = done.unwrap_or(false);
            CourseCard {
                id: r.get::<_, Uuid>("id").to_string(),
                title: r.get("title"),
                summary: r.get("summary"),
                duration: r.get("duration_minutes"),
                status_label: match (done, best) {
                    (true, Some(s)) => format!("Validé · {s} %"),
                    (false, Some(s)) => format!("À retenter · {s} %"),
                    _ => "À faire".to_string(),
                },
                done,
            }
        })
        .collect();
    let completed = courses.iter().filter(|c| c.done).count();
    Ok(ListTpl {
        brand: tenant.brand(),
        user: Some(user.view(&tenant)),
        courses,
        completed,
    })
}

async fn load_questions(
    state: &AppState,
    course_id: Uuid,
) -> AppResult<Vec<(QuestionView, i32, String)>> {
    let client = state.pool.get().await?;
    let rows = client
        .query(
            "SELECT id, prompt, options, correct_index, explanation FROM quiz_questions \
             WHERE course_id = $1 ORDER BY position",
            &[&course_id],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| {
            let options: serde_json::Value = r.get("options");
            let options = options
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            (
                QuestionView {
                    id: r.get::<_, Uuid>("id").to_string(),
                    prompt: r.get("prompt"),
                    options,
                },
                r.get::<_, i32>("correct_index"),
                r.get::<_, String>("explanation"),
            )
        })
        .collect())
}

async fn load_course(
    state: &AppState,
    tenant: &Tenant,
    id: Uuid,
) -> AppResult<(String, String, i32)> {
    let client = state.pool.get().await?;
    let row = client
        .query_opt(
            "SELECT title, content_html, duration_minutes FROM courses \
             WHERE id = $1 AND published AND (tenant_id IS NULL OR tenant_id = $2)",
            &[&id, &tenant.id],
        )
        .await?
        .ok_or(AppError::NotFound)?;
    Ok((row.get(0), row.get(1), row.get(2)))
}

async fn course(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> AppResult<CourseTpl> {
    let (title, content_html, duration) = load_course(&state, &tenant, id).await?;
    let questions = load_questions(&state, id)
        .await?
        .into_iter()
        .map(|(q, _, _)| q)
        .collect();
    Ok(CourseTpl {
        brand: tenant.brand(),
        user: Some(user.view(&tenant)),
        id: id.to_string(),
        title,
        content_html,
        duration,
        questions,
    })
}

async fn submit_quiz(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
    Form(answers): Form<HashMap<String, String>>,
) -> AppResult<ResultTpl> {
    let (title, _, _) = load_course(&state, &tenant, id).await?;
    let questions = load_questions(&state, id).await?;
    if questions.is_empty() {
        return Err(AppError::BadRequest(
            "Ce cours ne comporte pas de quiz.".into(),
        ));
    }

    let mut correct = 0usize;
    let items: Vec<ResultItem> = questions
        .into_iter()
        .map(|(q, correct_index, explanation)| {
            let chosen: Option<usize> = answers
                .get(&format!("q_{}", q.id))
                .and_then(|v| v.parse().ok());
            let ok = chosen == Some(correct_index as usize);
            if ok {
                correct += 1;
            }
            ResultItem {
                your_answer: chosen
                    .and_then(|i| q.options.get(i).cloned())
                    .unwrap_or_else(|| "Sans réponse".into()),
                correct_answer: q
                    .options
                    .get(correct_index as usize)
                    .cloned()
                    .unwrap_or_default(),
                prompt: q.prompt,
                ok,
                explanation,
            }
        })
        .collect();

    let score = ((correct as f64 / items.len() as f64) * 100.0).round() as i32;
    let passed = score >= PASS_THRESHOLD;

    let client = state.pool.get().await?;
    client
        .execute(
            "INSERT INTO course_progress (user_id, course_id, best_score, attempts, completed_at, updated_at) \
             VALUES ($1, $2, $3, 1, CASE WHEN $4::bool THEN now() END, now()) \
             ON CONFLICT (user_id, course_id) DO UPDATE SET \
               best_score   = GREATEST(course_progress.best_score, EXCLUDED.best_score), \
               attempts     = course_progress.attempts + 1, \
               completed_at = COALESCE(course_progress.completed_at, EXCLUDED.completed_at), \
               updated_at   = now()",
            &[&user.id, &id, &score, &passed],
        )
        .await?;

    Ok(ResultTpl {
        brand: tenant.brand(),
        user: Some(user.view(&tenant)),
        id: id.to_string(),
        title,
        score,
        passed,
        threshold: PASS_THRESHOLD,
        items,
    })
}
