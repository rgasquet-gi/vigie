// SPDX-License-Identifier: Apache-2.0
//! Exercices interactifs : repérer les indices, vrai ou faux, mises en
//! situation à embranchements. Ils fonctionnent sans JavaScript, et le score
//! est toujours calculé côté serveur à partir des réponses stockées en base.

use std::collections::{HashMap, HashSet};

use askama::Template;
use axum::{
    extract::{Path, State},
    routing::get,
    Extension, Form, Router,
};
use serde_json::Value;
use uuid::Uuid;

use crate::{
    auth::CurrentUser,
    error::AppResult,
    modules::gamification::{self, points, Reward},
    state::AppState,
    tenant::Tenant,
    views::{Brand, UserView},
    AppError,
};

pub fn routes() -> Router<AppState> {
    Router::new().route(
        "/training/:course/exercises/:exercise",
        get(show).post(submit),
    )
}

/// Résumé d'un exercice, affiché sur la page du cours.
pub struct ExerciseCard {
    pub id: String,
    pub title: String,
    pub kind_label: &'static str,
    pub status: String,
    pub done: bool,
}

pub fn kind_label(kind: &str) -> &'static str {
    match kind {
        "spot" => crate::i18n::t("ex.kind_spot"),
        "truefalse" => crate::i18n::t("ex.kind_truefalse"),
        _ => crate::i18n::t("ex.kind_scenario"),
    }
}

pub async fn cards(
    state: &AppState,
    course_id: Uuid,
    user_id: Uuid,
) -> AppResult<Vec<ExerciseCard>> {
    let client = state.pool.get().await?;
    Ok(client
        .query(
            "SELECT e.id, e.title, e.kind, r.best_score FROM exercises e \
             LEFT JOIN exercise_results r ON r.exercise_id = e.id AND r.user_id = $2 \
             WHERE e.course_id = $1 ORDER BY e.position",
            &[&course_id, &user_id],
        )
        .await?
        .iter()
        .map(|r| {
            let best: Option<i32> = r.get("best_score");
            ExerciseCard {
                id: r.get::<_, Uuid>("id").to_string(),
                title: crate::i18n::content(r.get("title")),
                kind_label: kind_label(&r.get::<_, String>("kind")),
                status: match best {
                    Some(100) => crate::i18n::t("ex.status_perfect").into(),
                    Some(s) => crate::i18n::t1("ex.status_best", "score", s),
                    None => crate::i18n::t1(
                        "ex.status_todo",
                        "points",
                        points::EXERCICE + points::EXERCICE_PARFAIT,
                    ),
                },
                done: best == Some(100),
            }
        })
        .collect())
}

// ---------------------------------------------------------------------------
// Vues
// ---------------------------------------------------------------------------

pub struct SpotPart {
    pub id: String,
    pub text: String,
    /// "" avant validation ; ensuite "found", "missed", "false-positive" ou "ok".
    pub state: &'static str,
    pub why: String,
}

pub struct SpotRow {
    pub label: Option<String>,
    pub parts: Vec<SpotPart>,
}

pub struct TrueFalseItem {
    pub id: String,
    pub statement: String,
    pub answered: bool,
    pub chose_true: bool,
    pub chose_false: bool,
    pub ok: bool,
    pub answer_label: &'static str,
    pub why: String,
}

pub struct ScenarioStep {
    pub text: String,
    pub choice: String,
    pub good: bool,
    pub feedback: String,
}

pub struct ScenarioChoice {
    pub index: usize,
    pub label: String,
}

#[derive(Template)]
#[template(path = "training/exercise.html")]
struct ExerciseTpl {
    brand: Brand,
    user: Option<UserView>,
    course_id: String,
    course_title: String,
    id: String,
    title: String,
    intro: String,
    kind: String,
    kind_label: &'static str,
    submitted: bool,
    score: i32,
    rewards: Vec<Reward>,
    // repérer les indices
    spot_rows: Vec<SpotRow>,
    clue_count: usize,
    // vrai ou faux
    tf_items: Vec<TrueFalseItem>,
    // mise en situation
    history: Vec<ScenarioStep>,
    node_text: String,
    choices: Vec<ScenarioChoice>,
    path: String,
    finished: bool,
}

struct Exercise {
    course_id: Uuid,
    course_title: String,
    kind: String,
    title: String,
    intro: String,
    data: Value,
}

async fn load(
    state: &AppState,
    tenant: &Tenant,
    course: Uuid,
    exercise: Uuid,
) -> AppResult<Exercise> {
    let client = state.pool.get().await?;
    let row = client
        .query_opt(
            "SELECT e.kind, e.title, e.intro, e.data, c.title AS course_title FROM exercises e \
             JOIN courses c ON c.id = e.course_id \
             WHERE e.id = $1 AND e.course_id = $2 AND c.published \
             AND course_visible(c.tenant_id, c.id, $3)",
            &[&exercise, &course, &tenant.id],
        )
        .await?
        .ok_or(AppError::NotFound)?;
    Ok(Exercise {
        course_id: course,
        course_title: crate::i18n::content(row.get("course_title")),
        kind: row.get("kind"),
        title: crate::i18n::content(row.get("title")),
        intro: crate::i18n::content(row.get("intro")),
        data: crate::i18n::content_json(row.get("data")),
    })
}

fn text(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn base_tpl(tenant: &Tenant, user: &CurrentUser, ex: &Exercise, id: Uuid) -> ExerciseTpl {
    ExerciseTpl {
        brand: tenant.brand(),
        user: Some(user.view(tenant)),
        course_id: ex.course_id.to_string(),
        course_title: ex.course_title.clone(),
        id: id.to_string(),
        title: ex.title.clone(),
        intro: ex.intro.clone(),
        kind: ex.kind.clone(),
        kind_label: kind_label(&ex.kind),
        submitted: false,
        score: 0,
        rewards: vec![],
        spot_rows: vec![],
        clue_count: 0,
        tf_items: vec![],
        history: vec![],
        node_text: String::new(),
        choices: vec![],
        path: String::new(),
        finished: false,
    }
}

// --- Repérer les indices ---------------------------------------------------

/// Score : indices trouvés moins fausses alertes, rapporté au nombre d'indices.
fn spot(data: &Value, selected: Option<&HashSet<String>>) -> (Vec<SpotRow>, usize, i32) {
    let mut clues = 0usize;
    let mut found = 0i64;
    let mut false_positives = 0i64;
    let rows = data
        .get("rows")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .map(|row| SpotRow {
                    label: row.get("label").and_then(Value::as_str).map(String::from),
                    parts: row
                        .get("parts")
                        .and_then(Value::as_array)
                        .map(|parts| {
                            parts
                                .iter()
                                .map(|p| {
                                    let id = text(p, "id");
                                    let clue =
                                        p.get("clue").and_then(Value::as_bool).unwrap_or(false);
                                    let checked = selected.is_some_and(|s| s.contains(&id));
                                    if clue {
                                        clues += 1;
                                    }
                                    let state = match (selected.is_some(), clue, checked) {
                                        (false, _, _) => "",
                                        (true, true, true) => {
                                            found += 1;
                                            "found"
                                        }
                                        (true, true, false) => "missed",
                                        (true, false, true) => {
                                            false_positives += 1;
                                            "false-positive"
                                        }
                                        (true, false, false) => "ok",
                                    };
                                    SpotPart {
                                        why: if selected.is_some() {
                                            text(p, "why")
                                        } else {
                                            String::new()
                                        },
                                        id,
                                        text: text(p, "text"),
                                        state,
                                    }
                                })
                                .collect()
                        })
                        .unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();
    let score = if clues == 0 {
        0
    } else {
        (((found - false_positives).max(0) * 100) as f64 / clues as f64).round() as i32
    };
    (rows, clues, score)
}

// --- Vrai ou faux ------------------------------------------------------------

fn truefalse(data: &Value, answers: Option<&HashMap<String, String>>) -> (Vec<TrueFalseItem>, i32) {
    let items: Vec<TrueFalseItem> = data
        .get("items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|it| {
                    let id = text(it, "id");
                    let answer = it.get("answer").and_then(Value::as_bool).unwrap_or(false);
                    let chosen = answers
                        .and_then(|a| a.get(&format!("tf_{id}")))
                        .map(|v| v == "vrai");
                    TrueFalseItem {
                        statement: text(it, "statement"),
                        answered: answers.is_some(),
                        chose_true: chosen == Some(true),
                        chose_false: chosen == Some(false),
                        ok: chosen == Some(answer),
                        answer_label: if answer {
                            crate::i18n::t("ex.True")
                        } else {
                            crate::i18n::t("ex.False")
                        },
                        why: if answers.is_some() {
                            text(it, "why")
                        } else {
                            String::new()
                        },
                        id,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let score = if items.is_empty() {
        0
    } else {
        (items.iter().filter(|i| i.ok).count() * 100 / items.len()) as i32
    };
    (items, score)
}

// --- Mise en situation ----------------------------------------------------------

struct ScenarioState {
    history: Vec<ScenarioStep>,
    node_text: String,
    choices: Vec<ScenarioChoice>,
    finished: bool,
    score: i32,
}

/// Rejoue le chemin (indices de choix) depuis le nœud de départ.
fn scenario(data: &Value, path: &[usize]) -> Option<ScenarioState> {
    let nodes = data.get("nodes")?;
    let mut current = data.get("start")?.as_str()?.to_string();
    let mut history = Vec::new();
    for &choice_index in path {
        let node = nodes.get(&current)?;
        let choice = node.get("choices")?.as_array()?.get(choice_index)?;
        history.push(ScenarioStep {
            text: text(node, "text"),
            choice: text(choice, "label"),
            good: choice.get("good").and_then(Value::as_bool).unwrap_or(false),
            feedback: text(choice, "feedback"),
        });
        current = choice.get("next")?.as_str()?.to_string();
    }
    let node = nodes.get(&current)?;
    let choices: Vec<ScenarioChoice> = node
        .get("choices")
        .and_then(Value::as_array)
        .map(|cs| {
            cs.iter()
                .enumerate()
                .map(|(index, c)| ScenarioChoice {
                    index,
                    label: text(c, "label"),
                })
                .collect()
        })
        .unwrap_or_default();
    let finished = choices.is_empty();
    let score = if history.is_empty() {
        0
    } else {
        (history.iter().filter(|s| s.good).count() * 100 / history.len()) as i32
    };
    Some(ScenarioState {
        history,
        node_text: text(node, "text"),
        choices,
        finished,
        score,
    })
}

fn parse_path(raw: &str) -> Vec<usize> {
    raw.split(',')
        .filter_map(|s| s.trim().parse().ok())
        .take(20)
        .collect()
}

// ---------------------------------------------------------------------------
// Gestionnaires
// ---------------------------------------------------------------------------

async fn show(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path((course, exercise)): Path<(Uuid, Uuid)>,
) -> AppResult<ExerciseTpl> {
    let ex = load(&state, &tenant, course, exercise).await?;
    let mut tpl = base_tpl(&tenant, &user, &ex, exercise);
    match ex.kind.as_str() {
        "spot" => {
            let (rows, clues, _) = spot(&ex.data, None);
            tpl.spot_rows = rows;
            tpl.clue_count = clues;
        }
        "truefalse" => tpl.tf_items = truefalse(&ex.data, None).0,
        _ => {
            let s = scenario(&ex.data, &[]).ok_or(AppError::NotFound)?;
            tpl.node_text = s.node_text;
            tpl.choices = s.choices;
        }
    }
    Ok(tpl)
}

async fn record(
    state: &AppState,
    tenant: &Tenant,
    user: &CurrentUser,
    exercise: Uuid,
    score: i32,
) -> AppResult<Vec<Reward>> {
    let client = state.pool.get().await?;
    client
        .execute(
            "INSERT INTO exercise_results (user_id, exercise_id, best_score) VALUES ($1, $2, $3) \
             ON CONFLICT (user_id, exercise_id) DO UPDATE SET \
               best_score = GREATEST(exercise_results.best_score, EXCLUDED.best_score), \
               attempts = exercise_results.attempts + 1, updated_at = now()",
            &[&user.id, &exercise, &score],
        )
        .await?;
    let reference = exercise.to_string();
    let mut rewards = Vec::new();
    if score >= 50
        && gamification::award(
            &state.pool,
            user.id,
            tenant.id,
            "exercice",
            &reference,
            points::EXERCICE,
        )
        .await?
    {
        rewards.push(Reward {
            label: crate::i18n::t("reward.exercice").into(),
            points: points::EXERCICE,
        });
    }
    if score == 100
        && gamification::award(
            &state.pool,
            user.id,
            tenant.id,
            "exercice_parfait",
            &reference,
            points::EXERCICE_PARFAIT,
        )
        .await?
    {
        rewards.push(Reward {
            label: crate::i18n::t("reward.exercice_parfait").into(),
            points: points::EXERCICE_PARFAIT,
        });
    }
    rewards.extend(gamification::evaluate_badges(&state.pool, user.id, tenant.id).await?);
    Ok(rewards)
}

async fn submit(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path((course, exercise)): Path<(Uuid, Uuid)>,
    Form(fields): Form<HashMap<String, String>>,
) -> AppResult<ExerciseTpl> {
    let ex = load(&state, &tenant, course, exercise).await?;
    let mut tpl = base_tpl(&tenant, &user, &ex, exercise);
    match ex.kind.as_str() {
        "spot" => {
            let selected: HashSet<String> = fields
                .keys()
                .filter_map(|k| k.strip_prefix("part_").map(String::from))
                .collect();
            let (rows, clues, score) = spot(&ex.data, Some(&selected));
            tpl.spot_rows = rows;
            tpl.clue_count = clues;
            tpl.score = score;
            tpl.submitted = true;
            tpl.rewards = record(&state, &tenant, &user, exercise, score).await?;
        }
        "truefalse" => {
            let (items, score) = truefalse(&ex.data, Some(&fields));
            tpl.tf_items = items;
            tpl.score = score;
            tpl.submitted = true;
            tpl.rewards = record(&state, &tenant, &user, exercise, score).await?;
        }
        _ => {
            let mut path = parse_path(fields.get("path").map(String::as_str).unwrap_or(""));
            if let Some(choice) = fields.get("choice").and_then(|c| c.parse().ok()) {
                path.push(choice);
            }
            let s = scenario(&ex.data, &path)
                .ok_or_else(|| AppError::BadRequest("Choix invalide.".into()))?;
            tpl.path = path
                .iter()
                .map(|i| i.to_string())
                .collect::<Vec<_>>()
                .join(",");
            tpl.history = s.history;
            tpl.node_text = s.node_text;
            tpl.choices = s.choices;
            tpl.finished = s.finished;
            tpl.score = s.score;
            if s.finished {
                tpl.submitted = true;
                tpl.rewards = record(&state, &tenant, &user, exercise, s.score).await?;
            }
        }
    }
    Ok(tpl)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn spot_data() -> Value {
        json!({"rows": [{"label": "De", "parts": [
            {"id": "a", "text": "x", "clue": true, "why": "w"},
            {"id": "b", "text": "y", "clue": false, "why": "w"},
            {"id": "c", "text": "z", "clue": true, "why": "w"}]}]})
    }

    #[test]
    fn spot_scoring() {
        let all: HashSet<String> = ["a", "c"].iter().map(|s| s.to_string()).collect();
        assert_eq!(spot(&spot_data(), Some(&all)).2, 100);
        let half: HashSet<String> = ["a"].iter().map(|s| s.to_string()).collect();
        assert_eq!(spot(&spot_data(), Some(&half)).2, 50);
        // Cocher tout ne rapporte pas tout : chaque fausse alerte coûte un indice.
        let everything: HashSet<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        assert_eq!(spot(&spot_data(), Some(&everything)).2, 50);
        assert_eq!(spot(&spot_data(), None).1, 2);
    }

    #[test]
    fn truefalse_scoring() {
        let data = json!({"items": [{"id": "t1", "statement": "s", "answer": true, "why": "w"},
                                    {"id": "t2", "statement": "s", "answer": false, "why": "w"}]});
        let mut answers = HashMap::new();
        answers.insert("tf_t1".to_string(), "vrai".to_string());
        answers.insert("tf_t2".to_string(), "vrai".to_string());
        assert_eq!(truefalse(&data, Some(&answers)).1, 50);
    }

    #[test]
    fn scenario_walk() {
        let data = json!({"start": "n1", "nodes": {
            "n1": {"text": "début", "choices": [
                {"label": "bon", "next": "fin", "good": true, "feedback": "f"},
                {"label": "mauvais", "next": "fin", "good": false, "feedback": "f"}]},
            "fin": {"text": "fin", "choices": []}}});
        let start = scenario(&data, &[]).unwrap();
        assert!(!start.finished);
        assert_eq!(start.choices.len(), 2);
        let good = scenario(&data, &[0]).unwrap();
        assert!(good.finished);
        assert_eq!(good.score, 100);
        assert_eq!(scenario(&data, &[1]).unwrap().score, 0);
        assert!(scenario(&data, &[5]).is_none());
        assert_eq!(parse_path("0, 1,x,2"), vec![0, 1, 2]);
    }
}
