// SPDX-License-Identifier: Apache-2.0
//! Gamification : points, grades, badges et défi par service.
//!
//! Principes : une récompense n'est jamais attribuée deux fois (contrainte
//! d'unicité en base) ; aucune pénalité, en particulier pour un clic sur une
//! simulation ; le défi par service n'affiche aucun nom et ignore les services
//! de moins de 3 personnes.

use askama::Template;
use axum::{extract::State, routing::get, Extension, Router};
use deadpool_postgres::Pool;
use uuid::Uuid;

use crate::{
    auth::CurrentUser,
    error::AppResult,
    state::AppState,
    tenant::Tenant,
    views::{Brand, UserView},
};

pub fn routes() -> Router<AppState> {
    Router::new().route("/progression", get(progression))
}

/// Barème des points.
pub mod points {
    pub const MODULE_VALIDE: i32 = 100;
    pub const SANS_FAUTE: i32 = 50;
    pub const EXERCICE: i32 = 15;
    pub const EXERCICE_PARFAIT: i32 = 15;
    pub const SIGNALEMENT: i32 = 150;
    pub const BADGE: i32 = 25;
}

/// Grades, du premier au dernier, avec le nombre de points requis.
const LEVELS: [(i64, &str); 5] = [
    (0, "Mousse"),
    (150, "Matelot"),
    (400, "Gabier"),
    (800, "Quartier-maître"),
    (1300, "Vigie"),
];

pub struct Level {
    pub name: &'static str,
    pub next_name: Option<&'static str>,
    /// Points restant avant le grade suivant.
    pub to_next: i64,
    /// Progression vers le grade suivant, de 0 à 100.
    pub percent: i64,
}

pub fn level(points: i64) -> Level {
    let idx = LEVELS
        .iter()
        .rposition(|(min, _)| points >= *min)
        .unwrap_or(0);
    let (min, _) = LEVELS[idx];
    let name = crate::i18n::t_static(&format!("level.{idx}"));
    match LEVELS.get(idx + 1) {
        Some(&(next_min, _)) => Level {
            name,
            next_name: Some(crate::i18n::t_static(&format!("level.{}", idx + 1))),
            to_next: next_min - points,
            percent: ((points - min) * 100 / (next_min - min)).clamp(0, 100),
        },
        None => Level {
            name,
            next_name: None,
            to_next: 0,
            percent: 100,
        },
    }
}

/// Badges : code, nom, description, pictogramme.
pub const BADGES: [(&str, &str, &str, &str); 6] = [
    (
        "premier_pas",
        "Premier pas",
        "Valider un premier module",
        "steps",
    ),
    (
        "sans_faute",
        "Sans faute",
        "Obtenir 100 % à un quiz",
        "check",
    ),
    (
        "oeil_de_lynx",
        "Œil de lynx",
        "Repérer tous les indices d'un message, sans erreur",
        "eye",
    ),
    (
        "bon_reflexe",
        "Bon réflexe",
        "Signaler une simulation de phishing",
        "bolt",
    ),
    (
        "assidu",
        "Assidu",
        "Progresser trois jours de suite",
        "streak",
    ),
    (
        "equipage_complet",
        "Équipage complet",
        "Valider tous les modules",
        "crew",
    ),
];

/// Récompense affichée après une action.
pub struct Reward {
    pub label: String,
    pub points: i32,
}

/// Attribue des points, une seule fois par (raison, objet). Renvoie vrai si attribués.
pub async fn award(
    pool: &Pool,
    user_id: Uuid,
    tenant_id: Uuid,
    reason: &str,
    reference: &str,
    amount: i32,
) -> AppResult<bool> {
    let client = pool.get().await?;
    let inserted = client
        .execute(
            "INSERT INTO user_points (user_id, tenant_id, points, reason, ref) VALUES ($1, $2, $3, $4, $5) \
             ON CONFLICT (user_id, reason, ref) DO NOTHING",
            &[&user_id, &tenant_id, &amount, &reason, &reference],
        )
        .await?;
    Ok(inserted == 1)
}

/// Évalue les conditions des badges et attribue ceux nouvellement gagnés.
pub async fn evaluate_badges(
    pool: &Pool,
    user_id: Uuid,
    tenant_id: Uuid,
) -> AppResult<Vec<Reward>> {
    let client = pool.get().await?;
    let row = client
        .query_one(
            "SELECT \
               EXISTS (SELECT 1 FROM course_progress WHERE user_id = $1 AND completed_at IS NOT NULL) AS premier_pas, \
               EXISTS (SELECT 1 FROM course_progress WHERE user_id = $1 AND best_score = 100) AS sans_faute, \
               EXISTS (SELECT 1 FROM exercise_results r JOIN exercises e ON e.id = r.exercise_id \
                       WHERE r.user_id = $1 AND e.kind = 'spot' AND r.best_score = 100) AS oeil_de_lynx, \
               EXISTS (SELECT 1 FROM phishing_targets WHERE user_id = $1 AND reported_at IS NOT NULL) AS bon_reflexe, \
               EXISTS (WITH d AS (SELECT DISTINCT created_at::date AS day FROM user_points WHERE user_id = $1) \
                       SELECT 1 FROM d a JOIN d b ON b.day = a.day + 1 JOIN d c ON c.day = a.day + 2) AS assidu, \
               NOT EXISTS (SELECT 1 FROM courses c WHERE c.published AND course_visible(c.tenant_id, c.id, $2) \
                           AND NOT EXISTS (SELECT 1 FROM course_progress p WHERE p.course_id = c.id \
                                           AND p.user_id = $1 AND p.completed_at IS NOT NULL)) AS equipage_complet",
            &[&user_id, &tenant_id],
        )
        .await?;
    let mut rewards = Vec::new();
    for (code, _, _, _) in BADGES {
        if !row.get::<_, bool>(code) {
            continue;
        }
        let granted = client
            .execute(
                "INSERT INTO user_badges (user_id, badge) VALUES ($1, $2) ON CONFLICT DO NOTHING",
                &[&user_id, &code],
            )
            .await?;
        if granted == 1 {
            award(pool, user_id, tenant_id, "badge", code, points::BADGE).await?;
            rewards.push(Reward {
                label: crate::i18n::t1(
                    "badge.reward",
                    "name",
                    crate::i18n::t_static(&format!("badge.{code}.name")),
                ),
                points: points::BADGE,
            });
        }
    }
    Ok(rewards)
}

pub async fn total_points(pool: &Pool, user_id: Uuid) -> AppResult<i64> {
    let client = pool.get().await?;
    let row = client
        .query_one(
            "SELECT COALESCE(sum(points), 0)::int8 FROM user_points WHERE user_id = $1",
            &[&user_id],
        )
        .await?;
    Ok(row.get(0))
}

// ---------------------------------------------------------------------------
// Page « Ma progression »
// ---------------------------------------------------------------------------

pub struct BadgeView {
    pub name: &'static str,
    pub description: &'static str,
    pub shape: &'static str,
    pub earned: bool,
}

pub struct HistoryRow {
    pub label: String,
    pub points: i32,
    pub date: String,
}

pub struct TeamRow {
    pub rank: usize,
    pub department: String,
    pub average: i64,
    pub mine: bool,
}

#[derive(Template)]
#[template(path = "progression.html")]
struct ProgressionTpl {
    brand: Brand,
    user: Option<UserView>,
    points: i64,
    level: Level,
    badges: Vec<BadgeView>,
    earned: usize,
    history: Vec<HistoryRow>,
    teams: Vec<TeamRow>,
    /// Saison en cours : nom, date de fin, jours restants.
    season: Option<(String, String, i32)>,
    modules_done: i64,
    modules_total: i64,
    /// Formations suivies hors de Vigie : (titre, date, score).
    external: Vec<(String, String, Option<String>)>,
    certificate_ready: bool,
}

fn reason_label(reason: &str) -> &'static str {
    match reason {
        "module_valide" => crate::i18n::t("reward.module_valide"),
        "sans_faute" => crate::i18n::t("reward.sans_faute"),
        "exercice" => crate::i18n::t("reward.exercice"),
        "exercice_parfait" => crate::i18n::t("reward.exercice_parfait"),
        "signalement" => crate::i18n::t("reward.signalement"),
        "badge" => crate::i18n::t("reward.badge"),
        _ => crate::i18n::t("reward.other"),
    }
}

async fn progression(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<ProgressionTpl> {
    let points = total_points(&state.pool, user.id).await?;
    let client = state.pool.get().await?;
    let owned: Vec<String> = client
        .query(
            "SELECT badge FROM user_badges WHERE user_id = $1",
            &[&user.id],
        )
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect();
    let badges: Vec<BadgeView> = BADGES
        .iter()
        .map(|(code, _, _, shape)| BadgeView {
            name: crate::i18n::t_static(&format!("badge.{code}.name")),
            description: crate::i18n::t_static(&format!("badge.{code}.desc")),
            shape,
            earned: owned.iter().any(|o| o == code),
        })
        .collect();
    let history = client
        .query(
            "SELECT reason, points, to_char(created_at, 'DD/MM/YYYY') AS day FROM user_points \
             WHERE user_id = $1 ORDER BY created_at DESC, id DESC LIMIT 10",
            &[&user.id],
        )
        .await?
        .iter()
        .map(|r| HistoryRow {
            label: reason_label(&r.get::<_, String>("reason")).to_string(),
            points: r.get("points"),
            date: r.get("day"),
        })
        .collect();
    // Défi par service : moyenne par personne, services d'au moins 3 personnes.
    // Pendant une saison, seuls les points gagnés depuis son début comptent.
    let season = super::certificates::current(&state, tenant.id).await?;
    let teams = client
        .query(
            "SELECT u.department, (COALESCE(sum(p.points), 0) / count(DISTINCT u.id))::int8 AS average \
             FROM users u LEFT JOIN user_points p ON p.user_id = u.id AND ( \
               NOT EXISTS (SELECT 1 FROM seasons s WHERE s.tenant_id = $1 \
                           AND (now() AT TIME ZONE $2)::date BETWEEN s.starts_on AND s.ends_on) \
               OR (p.created_at AT TIME ZONE $2)::date >= (SELECT s.starts_on FROM seasons s WHERE s.tenant_id = $1 \
                           AND (now() AT TIME ZONE $2)::date BETWEEN s.starts_on AND s.ends_on LIMIT 1)) \
             WHERE u.tenant_id = $1 AND u.is_active \
             GROUP BY u.department HAVING count(DISTINCT u.id) >= 3 \
             ORDER BY average DESC, u.department LIMIT 10",
            &[&tenant.id, &state.config.default_timezone],
        )
        .await?
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let department: String = r.get("department");
            TeamRow {
                rank: i + 1,
                mine: department == user.department,
                department,
                average: r.get("average"),
            }
        })
        .collect();
    let (modules_done, modules_total) =
        super::certificates::progress(&state, tenant.id, user.id).await?;
    Ok(ProgressionTpl {
        brand: tenant.brand(),
        user: Some(user.view(&tenant)),
        level: level(points),
        earned: badges.iter().filter(|b| b.earned).count(),
        points,
        badges,
        history,
        teams,
        season,
        modules_done,
        modules_total,
        external: client
            .query(
                "SELECT title, to_char(completed_at, 'DD/MM/YYYY'), score FROM external_completions \
                 WHERE user_id = $1 AND tenant_id = $2 ORDER BY completed_at DESC LIMIT 100",
                &[&user.id, &tenant.id],
            )
            .await?
            .iter()
            .map(|r| {
                (
                    r.get(0),
                    r.get(1),
                    r.get::<_, Option<f32>>(2).map(|s| format!("{} %", s.round())),
                )
            })
            .collect(),
        certificate_ready: modules_total > 0 && modules_done == modules_total,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels() {
        assert_eq!(level(0).name, "Mousse");
        assert_eq!(level(149).name, "Mousse");
        assert_eq!(level(150).name, "Matelot");
        assert_eq!(level(275).percent, 50);
        assert_eq!(level(275).to_next, 125);
        let top = level(5000);
        assert_eq!(top.name, "Vigie");
        assert!(top.next_name.is_none());
        assert_eq!(top.percent, 100);
    }
}
