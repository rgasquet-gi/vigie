// SPDX-License-Identifier: Apache-2.0
//! Vérification de propriété d'un domaine par enregistrement DNS TXT (V4).
//!
//! Le propriétaire publie `_vigie-challenge.<domaine>` avec le jeton affiché
//! dans l'interface. Tant que ce n'est pas fait, le domaine n'est pas routé.

use hickory_resolver::{proto::rr::RData, TokioResolver};

use crate::security::constant_time_eq;

pub fn challenge_name(domain: &str) -> String {
    format!("_vigie-challenge.{domain}")
}

/// Le jeton figure-t-il dans les enregistrements TXT du domaine ?
/// Le résolveur est celui du système (en Kubernetes, le DNS du cluster).
pub async fn txt_contains(domain: &str, token: &str) -> bool {
    let resolver = match TokioResolver::builder_tokio().and_then(|b| b.build()) {
        Ok(r) => r,
        Err(err) => {
            tracing::warn!(error = %err, "résolveur DNS indisponible");
            return false;
        }
    };
    match resolver
        .txt_lookup(format!("{}.", challenge_name(domain)))
        .await
    {
        Ok(lookup) => lookup.answers().iter().any(|record| match &record.data {
            RData::TXT(txt) => txt
                .txt_data
                .iter()
                .any(|part| constant_time_eq(&String::from_utf8_lossy(part), token)),
            _ => false,
        }),
        Err(err) => {
            tracing::info!(domain, error = %err, "vérification DNS : enregistrement introuvable");
            false
        }
    }
}
