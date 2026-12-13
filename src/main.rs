// SPDX-License-Identifier: Apache-2.0
//! Vigie — plateforme open source et en marque blanche de sensibilisation
//! à la cybersécurité.

mod auth;
mod config;
mod crypto;
mod db;
mod dns;
mod error;
mod extensions;
mod integrations;
mod jobs;
mod mailer;
mod markdown;
mod metrics;
mod modules;
mod report;
mod security;
mod state;
mod tenant;
mod views;

use std::{net::SocketAddr, sync::Arc};

use axum::{middleware, routing::get, Router};
use tower_http::{services::ServeDir, trace::TraceLayer};
use tracing_subscriber::EnvFilter;

pub use error::AppError;
use modules::{
    admin, assignments, certificates, content, dashboard, exercises, gamification, logos,
    mail_settings, media, phishing, privacy, qr, reports, reseller, scim, toolkit, training,
};
use state::AppState;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // `vigie healthcheck [URL]` : sonde de santé utilisable sans shell
    // (image distroless, HEALTHCHECK Docker, test Helm).
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("healthcheck") {
        let url = args
            .get(2)
            .map(String::as_str)
            .unwrap_or("http://127.0.0.1:8080/health");
        std::process::exit(if healthcheck(url).await { 0 } else { 1 });
    }

    dotenvy::dotenv().ok();
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("vigie=info,tower_http=info"));
    // LOG_FORMAT=json : une ligne JSON par événement (Loki, Elastic, Datadog…).
    if std::env::var("LOG_FORMAT").is_ok_and(|f| f == "json") {
        tracing_subscriber::fmt()
            .json()
            .with_current_span(false)
            .with_env_filter(filter)
            .init();
    } else {
        tracing_subscriber::fmt().with_env_filter(filter).init();
    }

    let config = config::Config::from_env()?;
    extensions::init()?;
    crypto::init()?;
    let pool = db::connect(&config.database_url)?;
    db::migrate(&pool).await?;
    crypto::migrate(&pool).await?;
    tenant::bootstrap_default(&pool, &config).await?;
    // Le fuseau des dates planifiées doit être connu de PostgreSQL.
    pool.get()
        .await?
        .query_one("SELECT now() AT TIME ZONE $1", &[&config.default_timezone])
        .await
        .map_err(|_| anyhow::anyhow!("DEFAULT_TIMEZONE inconnu : {}", config.default_timezone))?;

    let mailer = mailer::Mailer::from_config(&config)?;
    tracing::info!(mode = mailer.mode(), "envoi des e-mails");
    let bind_addr = config.bind_addr.clone();
    let state = AppState {
        pool,
        config: Arc::new(config),
        mailer: Arc::new(mailer),
    };
    jobs::spawn(state.clone());
    metrics::spawn(state.clone()).await?;
    let app = router(state);

    let listener = tokio::net::TcpListener::bind(&bind_addr).await?;
    tracing::info!(%bind_addr, "Vigie démarré");
    // L'adresse du client sert à limiter les tentatives de connexion.
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}

/// Requête HTTP minimale : `http://hôte[:port]/chemin` doit répondre `ok`.
async fn healthcheck(url: &str) -> bool {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let Some(rest) = url.strip_prefix("http://") else {
        eprintln!("seules les URL http:// sont prises en charge");
        return false;
    };
    let (authority, path) = rest
        .split_once('/')
        .map(|(a, p)| (a, format!("/{p}")))
        .unwrap_or((rest, "/".into()));
    let addr = if authority.contains(':') {
        authority.to_string()
    } else {
        format!("{authority}:80")
    };
    let attempt = async {
        let mut stream = tokio::net::TcpStream::connect(&addr).await?;
        let request =
            format!("GET {path} HTTP/1.0\r\nHost: {authority}\r\nConnection: close\r\n\r\n");
        stream.write_all(request.as_bytes()).await?;
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await?;
        anyhow::Ok(String::from_utf8_lossy(&response).into_owned())
    };
    match tokio::time::timeout(std::time::Duration::from_secs(3), attempt).await {
        Ok(Ok(response)) => {
            let healthy = response.starts_with("HTTP/1.")
                && response.contains(" 200 ")
                && response.ends_with("ok");
            println!(
                "{}",
                if healthy {
                    "Vigie répond"
                } else {
                    "réponse inattendue"
                }
            );
            healthy
        }
        Ok(Err(err)) => {
            eprintln!("connexion impossible : {err}");
            false
        }
        Err(_) => {
            eprintln!("délai dépassé");
            false
        }
    }
}

fn router(state: AppState) -> Router {
    // Routes rattachées à un tenant (résolu à partir du domaine).
    let tenant_routes = Router::new()
        .route("/", get(views::home))
        .route("/brand.css", get(views::brand_css))
        .route("/favicon.svg", get(views::favicon))
        .merge(auth::routes())
        .merge(training::routes())
        .merge(exercises::routes())
        .merge(gamification::routes())
        .merge(phishing::routes())
        .merge(toolkit::routes())
        .merge(dashboard::routes())
        .merge(admin::routes())
        .merge(scim::routes())
        .merge(logos::routes())
        .merge(content::routes())
        .merge(assignments::routes())
        .merge(report::routes())
        .merge(qr::routes())
        .merge(reports::routes())
        .merge(privacy::routes())
        .merge(reseller::routes())
        .merge(mail_settings::routes())
        .merge(certificates::routes())
        .merge(media::routes())
        .merge(integrations::api::routes())
        .merge(integrations::admin::routes())
        .merge(extensions::gateway::routes())
        .layer(middleware::from_fn_with_state(
            state.clone(),
            tenant::resolve_tenant,
        ));

    Router::new()
        .route("/health", get(|| async { "ok" }))
        .nest_service("/static", ServeDir::new(&state.config.static_dir))
        .merge(phishing::tracking_routes())
        .merge(qr::public_routes())
        .merge(certificates::public_routes())
        .merge(tenant_routes)
        .layer(middleware::from_fn(security::same_origin_writes))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security::security_headers,
        ))
        .layer(TraceLayer::new_for_http())
        .layer(middleware::from_fn(metrics::track))
        .with_state(state)
}
