// SPDX-License-Identifier: Apache-2.0
//! Rapport de sensibilisation en PDF, conçu comme pièce justificative pour
//! NIS 2 (article 21, § 2, g ; article 20, § 2) et ISO/IEC 27001:2022
//! (clauses 7.2 et 7.3, mesure 6.3 de l'annexe A).
//!
//! Le rapport est réservé aux responsables et administrateurs. Son empreinte
//! SHA-256 est inscrite au journal d'audit : un auditeur peut vérifier qu'un
//! exemplaire n'a pas été modifié.

pub mod pdf;

use axum::{
    extract::{Query, State},
    http::{header, HeaderValue},
    response::{IntoResponse, Response},
    routing::get,
    Extension, Router,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use self::pdf::{Color, Column, Layout, INK, KO, MUTED, OK, WARN};
use crate::{
    auth::{require_manager, CurrentUser},
    db,
    error::AppResult,
    modules::dashboard,
    state::AppState,
    tenant::Tenant,
    views::DEFAULT_PRIMARY,
};

pub fn routes() -> Router<AppState> {
    Router::new().route("/dashboard/report.pdf", get(download))
}

#[derive(Deserialize)]
struct ReportQuery {
    months: Option<i32>,
}

fn pct(v: f64) -> String {
    format!("{:.0} %", (v * 100.0).round())
}

fn rate_color(v: f64, good_high: bool) -> Color {
    let score = if good_high { v } else { 1.0 - v };
    if score >= 0.75 {
        OK
    } else if score >= 0.5 {
        WARN
    } else {
        KO
    }
}

struct Campaign {
    name: String,
    launched: String,
    targets: i64,
    clicked: i64,
    reported: i64,
}

struct Month {
    label: String,
    completed: i64,
    sent: i64,
    clicked: i64,
    reported: i64,
}

struct Assignment {
    title: String,
    assigned: i64,
    completed: i64,
    overdue: i64,
}

async fn download(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Query(q): Query<ReportQuery>,
) -> AppResult<Response> {
    require_manager(&user, &state)?;
    let months = q.months.unwrap_or(12).clamp(1, 36);
    let pdf = build(&state, &tenant, &user, months).await?;
    let sha = hex::encode(Sha256::digest(&pdf));
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "report.generated",
        serde_json::json!({ "months": months, "sha256": sha, "bytes": pdf.len() }),
    )
    .await;
    let date = chrono_like_today(&state).await?;
    let filename = format!("rapport-sensibilisation-{}-{date}.pdf", tenant.slug);
    let mut res = pdf.into_response();
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/pdf"),
    );
    h.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
            .unwrap_or(HeaderValue::from_static("attachment")),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        axum::http::HeaderName::from_static("x-report-sha256"),
        HeaderValue::from_str(&sha).unwrap_or(HeaderValue::from_static("")),
    );
    Ok(res)
}

/// Date du jour selon la base (AAAA-MM-JJ), sans dépendance de date côté Rust.
async fn chrono_like_today(state: &AppState) -> AppResult<String> {
    let client = state.pool.get().await?;
    Ok(client
        .query_one("SELECT to_char(now(), 'YYYY-MM-DD')", &[])
        .await?
        .get(0))
}

async fn build(
    state: &AppState,
    tenant: &Tenant,
    user: &CurrentUser,
    months: i32,
) -> AppResult<Vec<u8>> {
    let client = state.pool.get().await?;
    let id: Uuid = tenant.id;
    let r = client
        .query_one(
            "SELECT to_char(now() AT TIME ZONE 'UTC', 'DD/MM/YYYY à HH24:MI') || ' UTC' AS now, \
                    to_char(now() - make_interval(months => $2), 'DD/MM/YYYY') AS since, \
                    (SELECT count(*) FROM users WHERE tenant_id = $1 AND is_active) AS users, \
                    (SELECT count(*) FROM courses WHERE published AND course_visible(tenant_id, id, $1)) AS courses, \
                    (SELECT count(*) FROM users WHERE tenant_id = $1 AND is_active AND role IN ('admin', 'manager')) AS privileged, \
                    (SELECT count(*) FROM users WHERE tenant_id = $1 AND is_active AND role IN ('admin', 'manager') AND totp_enabled) AS privileged_mfa, \
                    EXISTS (SELECT 1 FROM tenant_sso WHERE tenant_id = $1 AND enabled) AS sso, \
                    (SELECT count(*) FROM course_progress p JOIN users u ON u.id = p.user_id \
                       WHERE u.tenant_id = $1 AND p.completed_at > now() - make_interval(months => $2)) AS validated_period, \
                    (SELECT count(*) FROM users u WHERE u.tenant_id = $1 AND u.is_active AND NOT EXISTS ( \
                       SELECT 1 FROM courses c WHERE c.published AND course_visible(c.tenant_id, c.id, $1) \
                       AND NOT EXISTS (SELECT 1 FROM course_progress p WHERE p.course_id = c.id AND p.user_id = u.id \
                                       AND p.completed_at IS NOT NULL))) AS fully_trained",
            &[&id, &months],
        )
        .await?;
    let now: String = r.get("now");
    let since: String = r.get("since");
    let users: i64 = r.get("users");
    let courses: i64 = r.get("courses");
    let privileged: i64 = r.get("privileged");
    let privileged_mfa: i64 = r.get("privileged_mfa");
    let sso: bool = r.get("sso");
    let validated_period: i64 = r.get("validated_period");
    let fully_trained: i64 = r.get("fully_trained");

    let stats = dashboard::compute(state, id).await?;
    let total = stats.iter().find(|s| s.department.is_none()).cloned();
    let departments: Vec<_> = stats
        .iter()
        .filter(|s| s.department.is_some())
        .cloned()
        .collect();

    let campaigns: Vec<Campaign> = client
        .query(
            "SELECT c.name, to_char(c.launched_at, 'DD/MM/YYYY') AS launched, \
                    count(t.id) FILTER (WHERE t.sent_at IS NOT NULL) AS targets, \
                    count(t.clicked_at) AS clicked, count(t.reported_at) AS reported \
             FROM phishing_campaigns c LEFT JOIN phishing_targets t ON t.campaign_id = c.id \
             WHERE c.tenant_id = $1 AND c.launched_at > now() - make_interval(months => $2) \
             GROUP BY c.id ORDER BY c.launched_at",
            &[&id, &months],
        )
        .await?
        .iter()
        .map(|r| Campaign {
            name: r.get("name"),
            launched: r.get("launched"),
            targets: r.get("targets"),
            clicked: r.get("clicked"),
            reported: r.get("reported"),
        })
        .collect();

    let trend: Vec<Month> = client
        .query(
            "WITH m AS (SELECT generate_series(date_trunc('month', now()) - make_interval(months => $2 - 1), \
                                               date_trunc('month', now()), interval '1 month') AS start) \
             SELECT to_char(m.start, 'MM/YYYY') AS label, \
                    (SELECT count(*) FROM course_progress p JOIN users u ON u.id = p.user_id \
                     WHERE u.tenant_id = $1 AND date_trunc('month', p.completed_at) = m.start) AS completed, \
                    (SELECT count(*) FROM phishing_targets t JOIN phishing_campaigns c ON c.id = t.campaign_id \
                     WHERE c.tenant_id = $1 AND date_trunc('month', t.sent_at) = m.start) AS sent, \
                    (SELECT count(t.clicked_at) FROM phishing_targets t JOIN phishing_campaigns c ON c.id = t.campaign_id \
                     WHERE c.tenant_id = $1 AND date_trunc('month', t.sent_at) = m.start) AS clicked, \
                    (SELECT count(t.reported_at) FROM phishing_targets t JOIN phishing_campaigns c ON c.id = t.campaign_id \
                     WHERE c.tenant_id = $1 AND date_trunc('month', t.sent_at) = m.start) AS reported \
             FROM m ORDER BY m.start",
            &[&id, &months],
        )
        .await?
        .iter()
        .map(|r| Month {
            label: r.get("label"),
            completed: r.get("completed"),
            sent: r.get("sent"),
            clicked: r.get("clicked"),
            reported: r.get("reported"),
        })
        .collect();

    let assignments: Vec<Assignment> = client
        .query(
            "SELECT c.title, count(*) AS assigned, count(a.completed_at) AS completed, \
                    count(*) FILTER (WHERE a.completed_at IS NULL AND a.due_at < now()) AS overdue \
             FROM course_assignments a JOIN courses c ON c.id = a.course_id \
             WHERE a.tenant_id = $1 AND a.assigned_at > now() - make_interval(months => $2) \
             GROUP BY c.title ORDER BY c.title",
            &[&id, &months],
        )
        .await?
        .iter()
        .map(|r| Assignment {
            title: r.get("title"),
            assigned: r.get("assigned"),
            completed: r.get("completed"),
            overdue: r.get("overdue"),
        })
        .collect();
    drop(client);

    // --- Mise en page -----------------------------------------------------------
    let accent = Color::from_hex(&tenant.primary_color)
        .or_else(|| Color::from_hex(DEFAULT_PRIMARY))
        .unwrap_or(INK);
    let mut l = Layout::new(
        accent,
        format!("{} : rapport de sensibilisation du {now}", tenant.name),
    );

    // Page de titre
    l.rect(pdf::MARGIN, l.y(), 48.0, 6.0, accent);
    l.space(40.0);
    l.paragraph(&tenant.name, 13.0, true, MUTED);
    l.space(4.0);
    l.paragraph(
        "Rapport de sensibilisation à la cybersécurité",
        24.0,
        true,
        INK,
    );
    l.space(8.0);
    l.paragraph(
        &format!(
            "Période : du {since} au {}. Généré le {now} par {} ({}).",
            &now[..10],
            user.name,
            user.email
        ),
        10.0,
        false,
        MUTED,
    );
    l.space(10.0);
    l.paragraph(
        "Ce rapport rassemble les preuves de sensibilisation et de formation du personnel : participation aux modules, résultats aux quiz, exercices de simulation d'hameçonnage et suivi des parcours assignés. Il répond aux exigences de formation de NIS 2 et d'ISO/IEC 27001 (voir la dernière section).",
        10.5,
        false,
        INK,
    );

    let completion = total.as_ref().map_or(0.0, |t| t.completion);
    let avg_score = total.as_ref().map_or(0.0, |t| t.avg_score);
    let sent: i64 = campaigns.iter().map(|c| c.targets).sum();
    let clicked: i64 = campaigns.iter().map(|c| c.clicked).sum();
    let reported: i64 = campaigns.iter().map(|c| c.reported).sum();
    let ratio = |a: i64, b: i64| if b > 0 { a as f64 / b as f64 } else { 0.0 };

    l.heading("Synthèse");
    l.key_figures(&[
        (users.to_string(), "personnes actives dans l'espace".into()),
        (
            pct(completion),
            format!("de complétion des {courses} modules"),
        ),
        (format!("{:.0} %", avg_score), "score moyen aux quiz".into()),
        (
            fully_trained.to_string(),
            format!(
                "personnes à jour ({} de l'effectif)",
                pct(ratio(fully_trained, users))
            ),
        ),
        (
            validated_period.to_string(),
            "modules validés sur la période".into(),
        ),
        (
            campaigns.len().to_string(),
            "campagnes de simulation sur la période".into(),
        ),
        (
            if sent > 0 {
                pct(ratio(clicked, sent))
            } else {
                "—".into()
            },
            "taux de clic aux simulations".into(),
        ),
        (
            if sent > 0 {
                pct(ratio(reported, sent))
            } else {
                "—".into()
            },
            "taux de signalement des simulations".into(),
        ),
        (
            if privileged > 0 {
                pct(ratio(privileged_mfa, privileged))
            } else {
                "—".into()
            },
            format!(
                "des comptes privilégiés avec double authentification{}",
                if sso { " (SSO actif)" } else { "" }
            ),
        ),
    ]);

    l.heading("Par service");
    l.paragraph(
        "Situation à la date du rapport. Le niveau de risque combine la complétion, les scores, le taux de clic et le taux de signalement (0 : faible, 100 : élevé).",
        9.5,
        false,
        MUTED,
    );
    l.space(6.0);
    let rows: Vec<Vec<String>> = departments
        .iter()
        .chain(total.iter())
        .map(|s| {
            let has = s.phishing_sent > 0.0;
            vec![
                s.department.clone().unwrap_or_else(|| "Ensemble".into()),
                s.users.to_string(),
                pct(s.completion),
                format!("{:.0} %", s.avg_score),
                if has { pct(s.click_rate) } else { "—".into() },
                if has {
                    pct(s.report_rate)
                } else {
                    "—".into()
                },
                s.risk().to_string(),
            ]
        })
        .collect();
    l.table(
        &[
            Column {
                title: "Service",
                weight: 3.0,
                right: false,
            },
            Column {
                title: "Personnes",
                weight: 1.3,
                right: true,
            },
            Column {
                title: "Complétion",
                weight: 1.5,
                right: true,
            },
            Column {
                title: "Score",
                weight: 1.1,
                right: true,
            },
            Column {
                title: "Clic",
                weight: 1.0,
                right: true,
            },
            Column {
                title: "Signalement",
                weight: 1.6,
                right: true,
            },
            Column {
                title: "Risque",
                weight: 1.1,
                right: true,
            },
        ],
        &rows,
    );
    // Les barres restent groupées sur une même page.
    l.ensure(20.0 * departments.len().min(30) as f32);
    for s in &departments {
        l.bar(
            s.department.as_deref().unwrap_or(""),
            s.completion,
            &pct(s.completion),
            rate_color(s.completion, true),
        );
    }

    l.heading("Évolution mois par mois");
    l.table(
        &[
            Column {
                title: "Mois",
                weight: 1.4,
                right: false,
            },
            Column {
                title: "Modules validés",
                weight: 1.8,
                right: true,
            },
            Column {
                title: "Simulations reçues",
                weight: 2.0,
                right: true,
            },
            Column {
                title: "Clics",
                weight: 1.2,
                right: true,
            },
            Column {
                title: "Signalements",
                weight: 1.6,
                right: true,
            },
        ],
        &trend
            .iter()
            .map(|m| {
                vec![
                    m.label.clone(),
                    m.completed.to_string(),
                    m.sent.to_string(),
                    if m.sent > 0 {
                        format!("{} ({})", m.clicked, pct(ratio(m.clicked, m.sent)))
                    } else {
                        "—".into()
                    },
                    if m.sent > 0 {
                        format!("{} ({})", m.reported, pct(ratio(m.reported, m.sent)))
                    } else {
                        "—".into()
                    },
                ]
            })
            .collect::<Vec<_>>(),
    );

    l.heading("Campagnes de simulation");
    if campaigns.is_empty() {
        l.paragraph("Aucune campagne lancée sur la période.", 10.0, false, MUTED);
    } else {
        l.paragraph(
            "Exercices internes, sans collecte de données : un clic mène à une page pédagogique et peut déclencher un module de formation.",
            9.5,
            false,
            MUTED,
        );
        l.space(6.0);
        l.table(
            &[
                Column {
                    title: "Campagne",
                    weight: 3.2,
                    right: false,
                },
                Column {
                    title: "Lancée le",
                    weight: 1.5,
                    right: false,
                },
                Column {
                    title: "Envois",
                    weight: 1.1,
                    right: true,
                },
                Column {
                    title: "Clics",
                    weight: 1.3,
                    right: true,
                },
                Column {
                    title: "Signalements",
                    weight: 1.6,
                    right: true,
                },
            ],
            &campaigns
                .iter()
                .map(|c| {
                    vec![
                        c.name.clone(),
                        c.launched.clone(),
                        c.targets.to_string(),
                        format!("{} ({})", c.clicked, pct(ratio(c.clicked, c.targets))),
                        format!("{} ({})", c.reported, pct(ratio(c.reported, c.targets))),
                    ]
                })
                .collect::<Vec<_>>(),
        );
    }

    l.heading("Parcours assignés");
    if assignments.is_empty() {
        l.paragraph("Aucun module assigné sur la période.", 10.0, false, MUTED);
    } else {
        l.table(
            &[
                Column {
                    title: "Module",
                    weight: 3.6,
                    right: false,
                },
                Column {
                    title: "Assignés",
                    weight: 1.2,
                    right: true,
                },
                Column {
                    title: "Validés",
                    weight: 1.6,
                    right: true,
                },
                Column {
                    title: "En retard",
                    weight: 1.3,
                    right: true,
                },
            ],
            &assignments
                .iter()
                .map(|a| {
                    vec![
                        a.title.clone(),
                        a.assigned.to_string(),
                        format!("{} ({})", a.completed, pct(ratio(a.completed, a.assigned))),
                        a.overdue.to_string(),
                    ]
                })
                .collect::<Vec<_>>(),
        );
    }

    l.heading("Correspondance avec les référentiels");
    l.table(
        &[
            Column { title: "Exigence", weight: 2.6, right: false },
            Column { title: "Éléments de preuve dans ce rapport", weight: 4.0, right: false },
        ],
        &[
            vec![
                "NIS 2, article 21, § 2, g : cyberhygiène et formation à la cybersécurité".into(),
                "Modules suivis et validés, scores aux quiz, exercices de simulation, évolution mensuelle.".into(),
            ],
            vec![
                "NIS 2, article 20, § 2 : formation des organes de direction".into(),
                "Complétion par service ; affectez les modules aux dirigeants depuis les Parcours.".into(),
            ],
            vec![
                "ISO/IEC 27001:2022, clause 7.2 : compétences".into(),
                "Résultats aux quiz (80 % requis pour valider un module), parcours assignés et échéances.".into(),
            ],
            vec![
                "ISO/IEC 27001:2022, clause 7.3 : sensibilisation".into(),
                "Taux de complétion, simulations d'hameçonnage, taux de signalement.".into(),
            ],
            vec![
                "ISO/IEC 27001:2022, annexe A, mesure 6.3 : sensibilisation, enseignement et formation".into(),
                "Programme continu : modules, formation juste à temps après un clic, relances.".into(),
            ],
        ],
    );
    l.paragraph(
        "Intégrité : l'empreinte SHA-256 de ce fichier est enregistrée dans le journal d'audit de l'espace au moment de sa génération (action « report.generated »). Elle permet de vérifier qu'un exemplaire n'a pas été modifié.",
        9.0,
        false,
        MUTED,
    );

    Ok(l.render(
        &format!("Rapport de sensibilisation : {}", tenant.name),
        &tenant.name,
    )?)
}
