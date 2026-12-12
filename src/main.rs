// SPDX-License-Identifier: Apache-2.0
//! Vigie — plateforme open source et en marque blanche de sensibilisation
//! à la cybersécurité.

mod auth;
mod config;
mod db;
mod dns;
mod error;
mod mailer;
mod modules;
mod security;
mod state;
mod tenant;
mod views;

use std::{net::SocketAddr, sync::Arc};

use axum::{middleware, routing::get, Router};
use tower_http::{services::ServeDir, trace::TraceLayer};
use tracing_subscriber::EnvFilter;

pub use error::AppError;
use modules::{admin, dashboard, phishing, toolkit, training};
use state::AppState;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("vigie=info,tower_http=info")),
        )
        .init();

    let config = config::Config::from_env()?;
    let pool = db::connect(&config.database_url)?;
    db::migrate(&pool).await?;
    tenant::bootstrap_default(&pool, &config).await?;

    let bind_addr = config.bind_addr.clone();
    let state = AppState {
        pool,
        config: Arc::new(config),
    };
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

fn router(state: AppState) -> Router {
    // Routes rattachées à un tenant (résolu à partir du domaine).
    let tenant_routes = Router::new()
        .route("/", get(views::home))
        .route("/brand.css", get(views::brand_css))
        .merge(auth::routes())
        .merge(training::routes())
        .merge(phishing::routes())
        .merge(toolkit::routes())
        .merge(dashboard::routes())
        .merge(admin::routes())
        .layer(middleware::from_fn_with_state(
            state.clone(),
            tenant::resolve_tenant,
        ));

    Router::new()
        .route("/health", get(|| async { "ok" }))
        .nest_service("/static", ServeDir::new(&state.config.static_dir))
        .merge(phishing::tracking_routes())
        .merge(tenant_routes)
        .layer(middleware::from_fn(security::same_origin_writes))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security::security_headers,
        ))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
