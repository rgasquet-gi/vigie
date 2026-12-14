// SPDX-License-Identifier: Apache-2.0
//! Métriques Prometheus, servies sur une adresse distincte (`METRICS_ADDR`),
//! jamais sur celle de l'application : elles ne doivent pas être publiques.
//!
//! Compteurs en mémoire (requêtes, durées, tâches de fond) et jauges lues en
//! base à chaque collecte (espaces, comptes, campagnes, files de livraison).

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use axum::{
    extract::{Request, State},
    http::{header, HeaderMap, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::get,
    Router,
};

use crate::state::AppState;

/// Bornes de l'histogramme des durées de requête, en secondes.
const BUCKETS: [f64; 10] = [0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0];

static REQUESTS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];
static DURATION_BUCKETS: [AtomicU64; 10] = [const { AtomicU64::new(0) }; 10];
static DURATION_COUNT: AtomicU64 = AtomicU64::new(0);
static DURATION_SUM_MICROS: AtomicU64 = AtomicU64::new(0);
static JOB_RUNS: AtomicU64 = AtomicU64::new(0);
static MAIL_QUEUED: AtomicU64 = AtomicU64::new(0);
static JOB_FAILURES: AtomicU64 = AtomicU64::new(0);
static JOB_LAST_SUCCESS: AtomicU64 = AtomicU64::new(0);

/// Middleware : compte les requêtes par classe de statut et mesure leur durée.
pub async fn track(req: Request, next: Next) -> Response {
    let start = Instant::now();
    let res = next.run(req).await;
    let class = (res.status().as_u16() / 100).clamp(1, 5) as usize - 1;
    REQUESTS[class].fetch_add(1, Ordering::Relaxed);
    let secs = start.elapsed().as_secs_f64();
    for (i, bound) in BUCKETS.iter().enumerate() {
        if secs <= *bound {
            DURATION_BUCKETS[i].fetch_add(1, Ordering::Relaxed);
        }
    }
    DURATION_COUNT.fetch_add(1, Ordering::Relaxed);
    DURATION_SUM_MICROS.fetch_add((secs * 1e6) as u64, Ordering::Relaxed);
    res
}

/// Résultat d'un tour des tâches de fond.
/// Un e-mail a échoué au premier envoi et rejoint la file d'envoi.
pub fn mail_queued() {
    MAIL_QUEUED.fetch_add(1, Ordering::Relaxed);
}

pub fn job_run(ok: bool) {
    JOB_RUNS.fetch_add(1, Ordering::Relaxed);
    if ok {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        JOB_LAST_SUCCESS.store(now, Ordering::Relaxed);
    } else {
        JOB_FAILURES.fetch_add(1, Ordering::Relaxed);
    }
}

fn metric(out: &mut String, name: &str, kind: &str, help: &str, samples: &[(String, f64)]) {
    out.push_str(&format!("# HELP {name} {help}\n# TYPE {name} {kind}\n"));
    for (labels, value) in samples {
        out.push_str(&format!("{name}{labels} {value}\n"));
    }
}

/// Texte d'exposition Prometheus.
pub async fn render(state: &AppState) -> anyhow::Result<String> {
    let mut out = String::new();
    metric(
        &mut out,
        "vigie_build_info",
        "gauge",
        "Version de Vigie.",
        &[(
            format!("{{version=\"{}\"}}", env!("CARGO_PKG_VERSION")),
            1.0,
        )],
    );
    let classes = ["1xx", "2xx", "3xx", "4xx", "5xx"];
    metric(
        &mut out,
        "vigie_http_requests_total",
        "counter",
        "Requêtes HTTP traitées, par classe de statut.",
        &classes
            .iter()
            .enumerate()
            .map(|(i, c)| {
                (
                    format!("{{status=\"{c}\"}}"),
                    REQUESTS[i].load(Ordering::Relaxed) as f64,
                )
            })
            .collect::<Vec<_>>(),
    );
    let mut hist: Vec<(String, f64)> = BUCKETS
        .iter()
        .enumerate()
        .map(|(i, b)| {
            (
                format!("_bucket{{le=\"{b}\"}}"),
                DURATION_BUCKETS[i].load(Ordering::Relaxed) as f64,
            )
        })
        .collect();
    let count = DURATION_COUNT.load(Ordering::Relaxed) as f64;
    hist.push(("_bucket{le=\"+Inf\"}".into(), count));
    hist.push((
        "_sum".into(),
        DURATION_SUM_MICROS.load(Ordering::Relaxed) as f64 / 1e6,
    ));
    hist.push(("_count".into(), count));
    out.push_str("# HELP vigie_http_request_duration_seconds Durée de traitement des requêtes.\n");
    out.push_str("# TYPE vigie_http_request_duration_seconds histogram\n");
    for (suffix, v) in hist {
        out.push_str(&format!(
            "vigie_http_request_duration_seconds{suffix} {v}\n"
        ));
    }
    metric(
        &mut out,
        "vigie_mail_queued_total",
        "counter",
        "E-mails placés dans la file d'envoi après un premier échec.",
        &[(String::new(), MAIL_QUEUED.load(Ordering::Relaxed) as f64)],
    );
    metric(
        &mut out,
        "vigie_jobs_runs_total",
        "counter",
        "Tours des tâches de fond.",
        &[(String::new(), JOB_RUNS.load(Ordering::Relaxed) as f64)],
    );
    metric(
        &mut out,
        "vigie_jobs_failures_total",
        "counter",
        "Tours des tâches de fond interrompus par une erreur.",
        &[(String::new(), JOB_FAILURES.load(Ordering::Relaxed) as f64)],
    );
    metric(
        &mut out,
        "vigie_jobs_last_success_timestamp_seconds",
        "gauge",
        "Fin du dernier tour réussi des tâches de fond (0 : aucun).",
        &[(
            String::new(),
            JOB_LAST_SUCCESS.load(Ordering::Relaxed) as f64,
        )],
    );
    let pool = state.pool.status();
    metric(
        &mut out,
        "vigie_db_pool_connections",
        "gauge",
        "Connexions PostgreSQL du pool.",
        &[
            ("{state=\"open\"}".into(), pool.size as f64),
            ("{state=\"idle\"}".into(), pool.available as f64),
        ],
    );
    let client = state.pool.get().await?;
    let r = client
        .query_one(
            "SELECT (SELECT count(*) FROM tenants)::float8, \
                    (SELECT count(*) FROM users WHERE is_active)::float8, \
                    (SELECT count(*) FROM users WHERE is_active AND role IN ('admin', 'manager') AND NOT totp_enabled)::float8, \
                    (SELECT count(*) FROM phishing_campaigns WHERE status = 'running')::float8, \
                    (SELECT count(*) FROM webhook_deliveries WHERE delivered_at IS NULL AND attempts < 6)::float8, \
                    (SELECT count(*) FROM webhook_deliveries WHERE delivered_at IS NULL AND attempts >= 6)::float8, \
                    (SELECT count(*) FROM suspicious_reports WHERE handled_at IS NULL)::float8, \
                    (SELECT count(*) FROM sessions WHERE expires_at > now())::float8",
            &[],
        )
        .await?;
    let gauges: [(&str, &str); 8] = [
        ("vigie_tenants", "Espaces."),
        ("vigie_users_active", "Comptes actifs."),
        (
            "vigie_privileged_users_without_mfa",
            "Responsables et administrateurs actifs sans double authentification.",
        ),
        (
            "vigie_campaigns_running",
            "Campagnes de simulation en cours.",
        ),
        (
            "vigie_webhook_deliveries_pending",
            "Livraisons d'événements en attente.",
        ),
        (
            "vigie_webhook_deliveries_failed",
            "Livraisons d'événements abandonnées après six tentatives.",
        ),
        (
            "vigie_suspicious_reports_open",
            "Messages suspects signalés, non traités.",
        ),
        ("vigie_sessions_active", "Sessions ouvertes."),
    ];
    for (i, (name, help)) in gauges.iter().enumerate() {
        metric(
            &mut out,
            name,
            "gauge",
            help,
            &[(String::new(), r.get::<_, f64>(i))],
        );
    }
    Ok(out)
}

async fn handler(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(expected) = state.config.metrics_token.as_deref() {
        let given = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or("");
        if !crate::security::constant_time_eq(expected, given) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
    }
    match render(&state).await {
        Ok(body) => (
            [(
                header::CONTENT_TYPE,
                "text/plain; version=0.0.4; charset=utf-8",
            )],
            body,
        )
            .into_response(),
        Err(e) => {
            tracing::warn!(error = ?e, "métriques indisponibles");
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    }
}

/// Démarre le serveur des métriques si `METRICS_ADDR` est défini.
pub async fn spawn(state: AppState) -> anyhow::Result<()> {
    let Some(addr) = state.config.metrics_addr.clone() else {
        return Ok(());
    };
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!(%addr, "métriques Prometheus");
    let app = Router::new()
        .route("/metrics", get(handler))
        .with_state(state);
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            tracing::warn!(error = ?e, "serveur des métriques arrêté");
        }
    });
    Ok(())
}
