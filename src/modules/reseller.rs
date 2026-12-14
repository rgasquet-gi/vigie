// SPDX-License-Identifier: Apache-2.0
//! Revendeurs et MSP : vue consolidée des espaces clients, sièges, et repère
//! anonyme proposé à chaque client.
//!
//! Le repère compare un espace à la **médiane** des autres clients du même
//! revendeur, sans jamais les nommer, et seulement s'ils sont au moins
//! `MIN_PEERS` : en deçà, un client pourrait déduire les résultats d'un autre.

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
    modules::dashboard::{self, Stats},
    state::AppState,
    tenant::Tenant,
    views::{Brand, UserView},
    AppError,
};

/// Nombre minimal d'autres clients pour afficher un repère.
pub const MIN_PEERS: usize = 3;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/admin/tenants/overview", get(overview))
        .route("/admin/tenants/:slug/seats", post(set_seats))
}

/// Indicateurs d'un espace (ligne « Total » du tableau de bord).
async fn totals(state: &AppState, tenant_id: Uuid) -> AppResult<Option<Stats>> {
    Ok(dashboard::compute(state, tenant_id)
        .await?
        .into_iter()
        .find(|s| s.department.is_none()))
}

fn median(mut v: Vec<f64>) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}

fn pct(v: f64) -> String {
    format!("{:.0} %", v * 100.0)
}

pub struct ClientRow {
    pub name: String,
    pub slug: String,
    pub users: i64,
    pub seats: String,
    pub completion: String,
    pub click: String,
    pub report: String,
    pub risk: i64,
    pub level: &'static str,
}

#[derive(Template)]
#[template(path = "admin/tenants_overview.html")]
struct OverviewTpl {
    brand: Brand,
    user: Option<UserView>,
    clients: Vec<ClientRow>,
    median_completion: String,
    median_click: String,
    median_risk: i64,
    seats_used: i64,
    seats_total: String,
}

async fn overview(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<OverviewTpl> {
    require_admin(&user, &state)?;
    if !tenant.is_reseller {
        return Err(AppError::Forbidden);
    }
    let children = state
        .pool
        .get()
        .await?
        .query(
            "SELECT id, name, slug, seat_limit FROM tenants WHERE parent_id = $1 ORDER BY name",
            &[&tenant.id],
        )
        .await?;
    let mut clients = Vec::new();
    let mut all = Vec::new();
    let (mut used, mut total, mut unlimited) = (0i64, 0i64, false);
    for c in &children {
        let Some(s) = totals(&state, c.get("id")).await? else {
            continue;
        };
        let limit: Option<i32> = c.get("seat_limit");
        used += s.users;
        match limit {
            Some(l) => total += l as i64,
            None => unlimited = true,
        }
        let risk = s.risk();
        clients.push(ClientRow {
            name: c.get("name"),
            slug: c.get("slug"),
            users: s.users,
            seats: limit
                .map(|l| l.to_string())
                .unwrap_or_else(|| "illimité".into()),
            completion: pct(s.completion),
            click: if s.phishing_sent > 0.0 {
                pct(s.click_rate)
            } else {
                "—".into()
            },
            report: if s.phishing_sent > 0.0 {
                pct(s.report_rate)
            } else {
                "—".into()
            },
            risk,
            level: match risk {
                0..=33 => "faible",
                34..=66 => "modere",
                _ => "eleve",
            },
        });
        all.push(s);
    }
    let with_phishing: Vec<&Stats> = all.iter().filter(|s| s.phishing_sent > 0.0).collect();
    Ok(OverviewTpl {
        brand: tenant.brand(),
        user: Some(user.view(&tenant)),
        median_completion: pct(median(all.iter().map(|s| s.completion).collect())),
        median_click: if with_phishing.is_empty() {
            "—".into()
        } else {
            pct(median(with_phishing.iter().map(|s| s.click_rate).collect()))
        },
        median_risk: median(all.iter().map(|s| s.risk() as f64).collect()).round() as i64,
        clients,
        seats_used: used,
        seats_total: if unlimited || children.is_empty() {
            "illimité".into()
        } else {
            total.to_string()
        },
    })
}

#[derive(Deserialize)]
struct SeatsForm {
    #[serde(default)]
    seats: String,
}

async fn set_seats(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(slug): Path<String>,
    Form(form): Form<SeatsForm>,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    if !tenant.is_reseller {
        return Err(AppError::Forbidden);
    }
    let seats: Option<i32> = match form.seats.trim() {
        "" => None,
        v => Some(
            v.parse::<i32>()
                .ok()
                .filter(|n| (1..=1_000_000).contains(n))
                .ok_or_else(|| AppError::BadRequest(crate::i18n::t("tenants.err_seats").into()))?,
        ),
    };
    let n = state
        .pool
        .get()
        .await?
        .execute(
            "UPDATE tenants SET seat_limit = $3 WHERE slug = $1 AND parent_id = $2",
            &[&slug, &tenant.id, &seats],
        )
        .await?;
    if n == 0 {
        return Err(AppError::NotFound);
    }
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "reseller.seats_updated",
        serde_json::json!({ "slug": slug, "seats": seats }),
    )
    .await;
    Ok(Redirect::to("/admin/tenants").into_response())
}

/// Repère anonyme d'un espace client : médianes des autres clients du même
/// revendeur (complétion, taux de clic, risque), s'ils sont assez nombreux.
pub struct Benchmark {
    pub peers: usize,
    pub completion: String,
    pub click: String,
    pub risk: i64,
}

pub async fn benchmark(state: &AppState, tenant: &Tenant) -> AppResult<Option<Benchmark>> {
    let Some(parent) = tenant.parent_id else {
        return Ok(None);
    };
    let peers = state
        .pool
        .get()
        .await?
        .query(
            "SELECT id FROM tenants WHERE parent_id = $1 AND id <> $2",
            &[&parent, &tenant.id],
        )
        .await?;
    if peers.len() < MIN_PEERS {
        return Ok(None);
    }
    let mut stats = Vec::new();
    for p in &peers {
        if let Some(s) = totals(state, p.get(0)).await? {
            if s.users > 0 {
                stats.push(s);
            }
        }
    }
    if stats.len() < MIN_PEERS {
        return Ok(None);
    }
    let phishing: Vec<f64> = stats
        .iter()
        .filter(|s| s.phishing_sent > 0.0)
        .map(|s| s.click_rate)
        .collect();
    Ok(Some(Benchmark {
        peers: stats.len(),
        completion: pct(median(stats.iter().map(|s| s.completion).collect())),
        click: if phishing.len() < MIN_PEERS {
            "—".into()
        } else {
            pct(median(phishing))
        },
        risk: median(stats.iter().map(|s| s.risk() as f64).collect()).round() as i64,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn medians() {
        assert_eq!(median(vec![3.0, 1.0, 2.0]), 2.0);
        assert_eq!(median(vec![4.0, 1.0, 2.0, 3.0]), 2.5);
        assert_eq!(median(vec![]), 0.0);
    }
}
