// SPDX-License-Identifier: Apache-2.0
//! Configuration lue depuis l'environnement (ou un fichier `.env`).

use anyhow::Context;

#[derive(Clone, Debug)]
pub struct Config {
    pub database_url: String,
    pub bind_addr: String,
    /// URL publique de repli, utilisée quand un tenant n'a pas de domaine.
    pub public_base_url: String,
    /// Cookies `Secure` (à activer derrière HTTPS en production).
    pub secure_cookies: bool,
    pub default_tenant_slug: String,
    pub default_tenant_name: String,
    pub default_tenant_domains: Vec<String>,
    pub default_tenant_is_reseller: bool,
    /// Si vrai, un domaine inconnu renvoie 404 au lieu du tenant par défaut.
    pub strict_tenant_domains: bool,
    /// Exige la MFA pour les rôles admin et manager.
    pub require_mfa_for_privileged: bool,
    pub session_ttl_hours: i64,
    pub static_dir: String,
    /// `log` (par défaut) : les e-mails sont journalisés, pas envoyés ;
    /// `smtp` : envoyés par le relais `smtp_url`.
    pub mail_mode: String,
    /// Relais SMTP, ex. `smtp://utilisateur:secret@relais:587`.
    pub smtp_url: Option<String>,
    /// Adresse d'expédition des e-mails (le nom affiché est celui de l'espace).
    pub mail_from: String,
    /// Jeton exigé pour créer le premier administrateur de l'espace racine.
    pub bootstrap_token: Option<String>,
    /// Lit l'adresse du client dans X-Forwarded-For (derrière un proxy de confiance).
    pub trust_proxy_headers: bool,
    /// `dns` : un domaine ajouté n'est routé qu'après vérification TXT ;
    /// `trust` : routé aussitôt (développement, opérateur unique).
    pub domain_verification: String,
    /// Autorise un fournisseur OIDC en http:// (tests uniquement).
    pub oidc_allow_http: bool,
    /// Autorise un fournisseur OIDC sur un réseau privé (Keycloak interne…).
    pub oidc_allow_private_networks: bool,
    /// Autorise les logos hébergés sur d'autres sites (CSP `img-src https:`).
    pub allow_external_logos: bool,
    /// Période des tâches de fond (relances), en secondes.
    pub jobs_interval_seconds: u64,
    /// Unité des délais de la file d'envoi (1, 5, 30, 120, 720 fois), en secondes.
    pub mail_retry_base_seconds: i64,
    /// Première relance d'un module assigné, en heures après l'affectation.
    pub reminder_after_hours: i32,
    /// Intervalle entre deux relances, en heures.
    pub reminder_every_hours: i32,
    /// Fuseau des dates saisies et affichées (planification des campagnes).
    pub default_timezone: String,
    /// Webhooks : autorise http:// (tests) et les adresses privées (SIEM interne).
    pub webhook_allow_http: bool,
    pub webhook_allow_private_networks: bool,
    /// Export syslog du journal d'audit et des événements (udp:// ou tcp://hôte:port).
    pub syslog_target: Option<String>,
    /// Adresse du serveur des métriques Prometheus (désactivé si absent).
    pub metrics_addr: Option<String>,
    /// Jeton exigé pour lire les métriques (`Authorization: Bearer`).
    pub metrics_token: Option<String>,
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        Ok(Self {
            database_url: std::env::var("DATABASE_URL").context("DATABASE_URL doit être défini")?,
            bind_addr: env_or("BIND_ADDR", "0.0.0.0:8080"),
            public_base_url: env_or("PUBLIC_BASE_URL", "http://localhost:8080")
                .trim_end_matches('/')
                .to_string(),
            secure_cookies: env_bool("SECURE_COOKIES", false),
            default_tenant_slug: env_or("DEFAULT_TENANT_SLUG", "default"),
            default_tenant_name: env_or("DEFAULT_TENANT_NAME", "Vigie"),
            default_tenant_domains: env_or("DEFAULT_TENANT_DOMAINS", "localhost,127.0.0.1")
                .split(',')
                .map(|d| d.trim().to_lowercase())
                .filter(|d| !d.is_empty())
                .collect(),
            default_tenant_is_reseller: env_bool("DEFAULT_TENANT_IS_RESELLER", false),
            strict_tenant_domains: env_bool("STRICT_TENANT_DOMAINS", false),
            require_mfa_for_privileged: env_bool("REQUIRE_MFA_FOR_PRIVILEGED", true),
            session_ttl_hours: env_or("SESSION_TTL_HOURS", "12").parse().unwrap_or(12),
            static_dir: env_or("STATIC_DIR", "static"),
            mail_mode: env_or("MAIL_MODE", "log"),
            smtp_url: std::env::var("SMTP_URL")
                .ok()
                .filter(|u| !u.trim().is_empty()),
            mail_from: env_or("MAIL_FROM", "vigie@localhost"),
            bootstrap_token: std::env::var("BOOTSTRAP_TOKEN")
                .ok()
                .filter(|t| !t.trim().is_empty()),
            trust_proxy_headers: env_bool("TRUST_PROXY_HEADERS", false),
            domain_verification: env_or("DOMAIN_VERIFICATION", "dns"),
            oidc_allow_http: env_bool("OIDC_ALLOW_HTTP", false),
            oidc_allow_private_networks: env_bool("OIDC_ALLOW_PRIVATE_NETWORKS", false),
            allow_external_logos: env_bool("ALLOW_EXTERNAL_LOGOS", false),
            jobs_interval_seconds: env_or("JOBS_INTERVAL_SECONDS", "60").parse().unwrap_or(60),
            mail_retry_base_seconds: env_or("MAIL_RETRY_BASE_SECONDS", "60")
                .parse()
                .unwrap_or(60)
                .clamp(1, 3600),
            reminder_after_hours: env_or("REMINDER_AFTER_HOURS", "48").parse().unwrap_or(48),
            reminder_every_hours: env_or("REMINDER_EVERY_HOURS", "72").parse().unwrap_or(72),
            default_timezone: env_or("DEFAULT_TIMEZONE", "Europe/Paris"),
            webhook_allow_http: env_bool("WEBHOOK_ALLOW_HTTP", false),
            webhook_allow_private_networks: env_bool("WEBHOOK_ALLOW_PRIVATE_NETWORKS", false),
            syslog_target: std::env::var("SYSLOG_TARGET")
                .ok()
                .filter(|s| !s.trim().is_empty()),
            metrics_addr: std::env::var("METRICS_ADDR")
                .ok()
                .filter(|s| !s.trim().is_empty()),
            metrics_token: std::env::var("METRICS_TOKEN")
                .ok()
                .filter(|s| !s.trim().is_empty()),
        })
    }
}

#[cfg(test)]
impl Config {
    /// Configuration par défaut pour les tests unitaires.
    pub fn from_env_for_tests() -> Self {
        Self {
            database_url: String::new(),
            bind_addr: "127.0.0.1:0".into(),
            public_base_url: "http://localhost:8080".into(),
            secure_cookies: false,
            default_tenant_slug: "default".into(),
            default_tenant_name: "Vigie".into(),
            default_tenant_domains: vec![],
            default_tenant_is_reseller: false,
            strict_tenant_domains: false,
            require_mfa_for_privileged: true,
            session_ttl_hours: 12,
            static_dir: "static".into(),
            mail_mode: "log".into(),
            smtp_url: None,
            mail_from: "vigie@localhost".into(),
            bootstrap_token: None,
            trust_proxy_headers: false,
            domain_verification: "dns".into(),
            oidc_allow_http: false,
            oidc_allow_private_networks: false,
            allow_external_logos: false,
            jobs_interval_seconds: 900,
            mail_retry_base_seconds: 60,
            reminder_after_hours: 48,
            reminder_every_hours: 72,
            default_timezone: "Europe/Paris".into(),
            webhook_allow_http: false,
            webhook_allow_private_networks: false,
            syslog_target: None,
            metrics_addr: None,
            metrics_token: None,
        }
    }
}

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

fn env_bool(key: &str, default: bool) -> bool {
    match std::env::var(key) {
        Ok(v) => matches!(v.to_lowercase().as_str(), "1" | "true" | "yes" | "on"),
        Err(_) => default,
    }
}
