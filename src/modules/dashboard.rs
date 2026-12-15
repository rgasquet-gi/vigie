// SPDX-License-Identifier: Apache-2.0
//! Tableau de bord RSSI : indicateurs par service et score de risque.
//!
//! Score de risque (0 = faible, 100 = élevé), par service :
//!
//! ```text
//!   45 % × taux de clic phishing
//! + 30 % × (1 − taux de complétion des formations)
//! + 15 % × (1 − score moyen aux quiz)
//! + 10 % × (1 − taux de signalement)
//! ```
//!
//! Les deux termes phishing sont ignorés (et les poids renormalisés) tant
//! qu'aucune simulation n'a été envoyée au service.

use askama::Template;
use axum::{
    extract::State,
    http::header,
    response::{IntoResponse, Response},
    routing::get,
    Extension, Router,
};
use uuid::Uuid;

use crate::{
    auth::{require_manager, CurrentUser},
    error::AppResult,
    state::AppState,
    tenant::Tenant,
    views::{Brand, UserView},
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/dashboard", get(index))
        .route("/dashboard/export.csv", get(export_csv))
}

#[derive(Clone, Debug)]
pub struct Stats {
    pub department: Option<String>,
    pub users: i64,
    pub completion: f64,
    pub avg_score: f64,
    pub phishing_sent: f64,
    pub click_rate: f64,
    pub report_rate: f64,
}

impl Stats {
    pub fn risk(&self) -> i64 {
        let training = 0.30 * (1.0 - self.completion) + 0.15 * (1.0 - self.avg_score / 100.0);
        let risk = if self.phishing_sent > 0.0 {
            training + 0.45 * self.click_rate + 0.10 * (1.0 - self.report_rate)
        } else {
            training / 0.45
        };
        (risk * 100.0).round().clamp(0.0, 100.0) as i64
    }
}

pub struct DeptRow {
    pub department: String,
    pub users: i64,
    pub completion: String,
    pub score: String,
    pub click: String,
    pub report: String,
    pub risk: i64,
    pub level: String,
    pub level_label: String,
}

fn level(risk: i64) -> &'static str {
    match risk {
        0..=33 => "faible",
        34..=66 => "modere",
        _ => "eleve",
    }
}

fn level_label(risk: i64) -> &'static str {
    match level(risk) {
        "faible" => crate::i18n::t("risk.low"),
        "modere" => crate::i18n::t("risk.medium"),
        _ => crate::i18n::t("risk.high"),
    }
}

fn pct(v: f64) -> String {
    format!("{:.0} %", v * 100.0)
}

fn to_row(s: &Stats) -> DeptRow {
    let has_phishing = s.phishing_sent > 0.0;
    let risk = s.risk();
    DeptRow {
        department: s.department.clone().unwrap_or_else(|| "Total".into()),
        users: s.users,
        completion: pct(s.completion),
        score: format!("{:.0} %", s.avg_score),
        click: if has_phishing {
            pct(s.click_rate)
        } else {
            "—".into()
        },
        report: if has_phishing {
            pct(s.report_rate)
        } else {
            "—".into()
        },
        risk,
        level: level(risk).into(),
        level_label: level_label(risk).into(),
    }
}

pub async fn compute(state: &AppState, tenant_id: Uuid) -> AppResult<Vec<Stats>> {
    let client = state.pool.get().await?;
    let rows = client
        .query(
            "WITH c AS ( \
                 SELECT count(*)::float8 AS n FROM courses \
                 WHERE published AND course_visible(tenant_id, id, $1)), \
             u AS (SELECT id, department FROM users WHERE tenant_id = $1 AND is_active), \
             prog AS ( \
                 SELECT p.user_id, \
                        count(*) FILTER (WHERE p.completed_at IS NOT NULL)::float8 AS done, \
                        avg(p.best_score)::float8 AS score \
                 FROM course_progress p JOIN u ON u.id = p.user_id GROUP BY p.user_id), \
             ph AS ( \
                 SELECT t.user_id, count(*)::float8 AS sent, \
                        count(t.clicked_at)::float8 AS clicked, count(t.reported_at)::float8 AS reported \
                 FROM phishing_targets t JOIN u ON u.id = t.user_id \
                 WHERE t.sent_at IS NOT NULL GROUP BY t.user_id) \
             SELECT u.department, count(*)::int8 AS users, \
                    COALESCE(avg(COALESCE(prog.done, 0) / NULLIF((SELECT n FROM c), 0)), 0)::float8 AS completion, \
                    COALESCE(avg(prog.score), 0)::float8 AS avg_score, \
                    COALESCE(sum(ph.sent), 0)::float8 AS sent, \
                    COALESCE(sum(ph.clicked) / NULLIF(sum(ph.sent), 0), 0)::float8 AS click_rate, \
                    COALESCE(sum(ph.reported) / NULLIF(sum(ph.sent), 0), 0)::float8 AS report_rate \
             FROM u LEFT JOIN prog ON prog.user_id = u.id LEFT JOIN ph ON ph.user_id = u.id \
             GROUP BY GROUPING SETS ((u.department), ()) \
             ORDER BY u.department NULLS LAST",
            &[&tenant_id],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| Stats {
            department: r.get("department"),
            users: r.get("users"),
            completion: r.get("completion"),
            avg_score: r.get("avg_score"),
            phishing_sent: r.get("sent"),
            click_rate: r.get("click_rate"),
            report_rate: r.get("report_rate"),
        })
        .collect())
}

#[derive(Template)]
#[template(path = "dashboard/index.html")]
struct IndexTpl {
    brand: Brand,
    user: Option<UserView>,
    total: Option<DeptRow>,
    departments: Vec<DeptRow>,
    campaigns: i64,
    report_delay: Option<String>,
    benchmark: Option<super::reseller::Benchmark>,
}

async fn index(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<IndexTpl> {
    require_manager(&user, &state)?;
    let stats = compute(&state, tenant.id).await?;
    let (total, departments): (Vec<&Stats>, Vec<&Stats>) =
        stats.iter().partition(|s| s.department.is_none());
    let client = state.pool.get().await?;
    let campaigns: i64 = client
        .query_one(
            "SELECT count(*) FROM phishing_campaigns WHERE tenant_id = $1",
            &[&tenant.id],
        )
        .await?
        .get(0);
    Ok(IndexTpl {
        brand: tenant.brand(),
        user: Some(user.view(&tenant)),
        total: total.first().map(|s| to_row(s)),
        departments: departments.into_iter().map(to_row).collect(),
        campaigns,
        report_delay: super::phishing::mean_report_delay(&state, tenant.id, None).await?,
        benchmark: super::reseller::benchmark(&state, &tenant).await?,
    })
}

fn csv_field(s: &str) -> String {
    // Échappement CSV + neutralisation des injections de formules tableur.
    let s = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{s}")
    } else {
        s.to_string()
    };
    format!("\"{}\"", s.replace('"', "\"\""))
}

async fn export_csv(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<Response> {
    require_manager(&user, &state)?;
    let stats = compute(&state, tenant.id).await?;
    let mut out = String::from(
        "service;utilisateurs;completion_formation;score_moyen_quiz;simulations_envoyees;taux_clic;taux_signalement;score_risque\n",
    );
    for s in &stats {
        out.push_str(&format!(
            "{};{};{:.3};{:.1};{};{:.3};{:.3};{}\n",
            csv_field(s.department.as_deref().unwrap_or("Total")),
            s.users,
            s.completion,
            s.avg_score,
            s.phishing_sent as i64,
            s.click_rate,
            s.report_rate,
            s.risk()
        ));
    }
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"vigie-indicateurs.csv\"",
            ),
        ],
        out,
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(completion: f64, score: f64, sent: f64, click: f64, report: f64) -> Stats {
        Stats {
            department: None,
            users: 10,
            completion,
            avg_score: score,
            phishing_sent: sent,
            click_rate: click,
            report_rate: report,
        }
    }

    #[test]
    fn risk_bounds() {
        assert_eq!(stats(1.0, 100.0, 10.0, 0.0, 1.0).risk(), 0);
        assert_eq!(stats(0.0, 0.0, 10.0, 1.0, 0.0).risk(), 100);
        assert_eq!(stats(0.0, 0.0, 0.0, 0.0, 0.0).risk(), 100);
        assert_eq!(stats(1.0, 100.0, 0.0, 0.0, 0.0).risk(), 0);
    }

    #[test]
    fn csv_escaping() {
        assert_eq!(csv_field("R&D"), "\"R&D\"");
        assert_eq!(csv_field("=cmd"), "\"'=cmd\"");
        assert_eq!(csv_field("a\"b"), "\"a\"\"b\"");
    }
}
