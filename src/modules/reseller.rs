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

/// Licences consommées par un client pour un module : comptes actifs dont le
/// rôle a accès au module (tous pour les modules du cœur, `roles` de la
/// déclaration pour un satellite).
pub struct Licence {
    pub client: String,
    pub slug: String,
    pub module: String,
    pub label: String,
    pub used: i64,
    pub seat_limit: Option<i32>,
}

/// Licences de tous les clients d'un revendeur, module par module.
pub async fn licences(state: &AppState, reseller: &Tenant) -> AppResult<Vec<Licence>> {
    let client = state.pool.get().await?;
    let rows = client
        .query(
            &format!(
                "SELECT {}, t.seat_limit, \
                        (SELECT count(*) FROM users u WHERE u.tenant_id = t.id AND u.is_active AND u.role = 'admin') AS admins, \
                        (SELECT count(*) FROM users u WHERE u.tenant_id = t.id AND u.is_active AND u.role = 'manager') AS managers, \
                        (SELECT count(*) FROM users u WHERE u.tenant_id = t.id AND u.is_active AND u.role = 'learner') AS learners \
                 FROM tenants t WHERE t.parent_id = $1 ORDER BY t.name",
                crate::tenant::TENANT_COLS
            ),
            &[&reseller.id],
        )
        .await?;
    let mut out = Vec::new();
    for r in rows {
        let t = Tenant::from_row(&r);
        let by_role = |role: &str| -> i64 {
            match role {
                "admin" => r.get("admins"),
                "manager" => r.get("managers"),
                _ => r.get("learners"),
            }
        };
        let all = by_role("admin") + by_role("manager") + by_role("learner");
        let mut modules: Vec<(String, String, i64)> = crate::tenant::MODULES
            .iter()
            .map(|(code, ..)| {
                (
                    code.to_string(),
                    crate::i18n::t_static(&format!("module.{code}.label")).to_string(),
                    all,
                )
            })
            .collect();
        for e in crate::extensions::registry() {
            let used = e.roles.iter().map(|r| by_role(r)).sum();
            modules.push((e.module.clone(), e.name.clone(), used));
        }
        for (code, label, used) in modules {
            if t.has_module(&code) {
                out.push(Licence {
                    client: t.name.clone(),
                    slug: t.slug.clone(),
                    module: code,
                    label,
                    used,
                    seat_limit: r.get("seat_limit"),
                });
            }
        }
    }
    Ok(out)
}

/// Total par module, tous clients confondus.
pub struct ModuleTotal {
    pub label: String,
    pub clients: usize,
    pub used: i64,
}

fn module_totals(licences: &[Licence]) -> Vec<ModuleTotal> {
    let mut totals: Vec<(String, ModuleTotal)> = Vec::new();
    for l in licences {
        match totals.iter_mut().find(|(m, _)| *m == l.module) {
            Some((_, t)) => {
                t.clients += 1;
                t.used += l.used;
            }
            None => totals.push((
                l.module.clone(),
                ModuleTotal {
                    label: l.label.clone(),
                    clients: 1,
                    used: l.used,
                },
            )),
        }
    }
    totals.into_iter().map(|(_, t)| t).collect()
}

/// Export CSV des licences (facturation) : une ligne par client et par module.
async fn licences_csv(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    if !tenant.is_reseller {
        return Err(AppError::Forbidden);
    }
    let field = |s: &str| {
        // Pas de formule interprétée par un tableur (injection CSV).
        let s = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) {
            format!("'{s}")
        } else {
            s.to_string()
        };
        format!("\"{}\"", s.replace('"', "\"\""))
    };
    let mut csv = String::from("client;identifiant;module;sieges_utilises;sieges_max\r\n");
    for l in licences(&state, &tenant).await? {
        csv.push_str(&format!(
            "{};{};{};{};{}\r\n",
            field(&l.client),
            field(&l.slug),
            field(&l.module),
            l.used,
            l.seat_limit.map(|s| s.to_string()).unwrap_or_default()
        ));
    }
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "admin.licences_exported",
        serde_json::json!({}),
    )
    .await;
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                axum::http::header::CONTENT_DISPOSITION,
                "attachment; filename=\"licences.csv\"",
            ),
        ],
        csv,
    )
        .into_response())
}

/// Nombre minimal d'autres clients pour afficher un repère.
pub const MIN_PEERS: usize = 3;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/admin/tenants/overview", get(overview))
        .route("/admin/tenants/licences.csv", get(licences_csv))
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
    modules: Vec<ModuleTotal>,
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
                .unwrap_or_else(|| crate::i18n::t("tenants.unlimited").into()),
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
    let modules = module_totals(&licences(&state, &tenant).await?);
    Ok(OverviewTpl {
        modules,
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
            crate::i18n::t("tenants.unlimited").into()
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
