// SPDX-License-Identifier: Apache-2.0
//! Journaux (texte ou JSON) et traces OpenTelemetry.
//!
//! Les traces sont exportées en OTLP/HTTP (protobuf) si
//! `OTEL_EXPORTER_OTLP_ENDPOINT` est défini (par exemple
//! `http://otel-collector:4318`) ; les variables standard `OTEL_*`
//! s'appliquent (`OTEL_SERVICE_NAME`, `OTEL_EXPORTER_OTLP_HEADERS`…). Chaque
//! requête HTTP devient une trace, avec ses requêtes vers les satellites et
//! les fournisseurs d'identité.

use opentelemetry::trace::TracerProvider as _;
use opentelemetry_sdk::{trace::SdkTracerProvider, Resource};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter, Layer};

/// À garder jusqu'à l'arrêt : vide la file des traces.
pub struct Guard(Option<SdkTracerProvider>);

impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = p.shutdown();
        }
    }
}

pub fn init() -> anyhow::Result<Guard> {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("vigie=info,tower_http=info"));
    // LOG_FORMAT=json : une ligne JSON par événement (Loki, Elastic, Datadog…).
    let fmt = if std::env::var("LOG_FORMAT").is_ok_and(|f| f == "json") {
        tracing_subscriber::fmt::layer()
            .json()
            .with_current_span(false)
            .boxed()
    } else {
        tracing_subscriber::fmt::layer().boxed()
    };
    let provider = match std::env::var("OTEL_EXPORTER_OTLP_ENDPOINT") {
        Ok(endpoint) if !endpoint.trim().is_empty() => {
            let exporter = opentelemetry_otlp::SpanExporter::builder()
                .with_http()
                .build()
                .map_err(|e| anyhow::anyhow!("OTEL_EXPORTER_OTLP_ENDPOINT : {e}"))?;
            let name = std::env::var("OTEL_SERVICE_NAME").unwrap_or_else(|_| "vigie".into());
            Some(
                SdkTracerProvider::builder()
                    .with_batch_exporter(exporter)
                    .with_resource(
                        Resource::builder()
                            .with_service_name(name)
                            .with_attribute(opentelemetry::KeyValue::new(
                                "service.version",
                                env!("CARGO_PKG_VERSION"),
                            ))
                            .build(),
                    )
                    .build(),
            )
        }
        _ => None,
    };
    let otel = provider
        .as_ref()
        .map(|p| tracing_opentelemetry::layer().with_tracer(p.tracer("vigie")));
    tracing_subscriber::registry()
        .with(filter)
        .with(fmt)
        .with(otel)
        .init();
    if provider.is_some() {
        tracing::info!("traces OpenTelemetry exportées (OTLP/HTTP)");
    }
    Ok(Guard(provider))
}
