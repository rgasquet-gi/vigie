// SPDX-License-Identifier: Apache-2.0
//! Multi-tenant : résolution du tenant à partir du domaine de la requête,
//! et thème de marque blanche associé.

use axum::{
    extract::{Request, State},
    http::header,
    middleware::Next,
    response::Response,
};
use deadpool_postgres::Pool;
use tokio_postgres::Row;
use uuid::Uuid;

use crate::{config::Config, error::AppResult, state::AppState, views::Brand, AppError};

/// Colonnes d'un tenant, à utiliser avec l'alias `t`.
pub const TENANT_COLS: &str = "t.id, t.parent_id, t.slug, t.name, t.logo_url, t.primary_color, \
                               t.accent_color, t.support_email, t.is_reseller, t.allow_self_bootstrap, \
                               t.licensed_modules, t.disabled_modules, t.locale";

/// Modules activables : (code, libellé, description, préfixes d'URL).
pub const MODULES: [(&str, &str, &str, &[&str]); 4] = [
    (
        "formation",
        "Formation",
        "Modules, quiz, exercices, progression, parcours et certificats.",
        &[
            "/training",
            "/progression",
            "/admin/assignments",
            "/admin/seasons",
        ],
    ),
    (
        "simulations",
        "Simulations",
        "Campagnes d'hameçonnage par e-mail, affiches QR et bouton « Signaler ».",
        &["/phishing", "/addin"],
    ),
    (
        "boite_a_outils",
        "Boîte à outils",
        "Testeur de mot de passe, analyseur de lien et fiches réflexes.",
        &["/toolkit"],
    ),
    (
        "tableau_de_bord",
        "Tableau de bord",
        "Indicateurs par service, export CSV et rapport de conformité.",
        &["/dashboard"],
    ),
];

/// Module dont relève une adresse, s'il y en a un.
pub fn module_for_path(path: &str) -> Option<&'static str> {
    MODULES.iter().find_map(|(code, _, _, prefixes)| {
        prefixes
            .iter()
            .any(|p| path == *p || path.starts_with(&format!("{p}/")))
            .then_some(*code)
    })
}

#[derive(Clone, Debug)]
#[allow(dead_code)] // champs exposés pour les modules à venir
pub struct Tenant {
    pub id: Uuid,
    pub parent_id: Option<Uuid>,
    pub slug: String,
    pub name: String,
    pub logo_url: Option<String>,
    pub primary_color: String,
    pub accent_color: String,
    pub support_email: Option<String>,
    pub is_reseller: bool,
    /// Le premier administrateur peut-il s'inscrire lui-même (espace racine) ?
    pub allow_self_bootstrap: bool,
    /// Modules ouverts par le parent ou l'opérateur (None : tous).
    pub licensed_modules: Option<Vec<String>>,
    /// Modules désactivés par l'espace lui-même.
    pub disabled_modules: Vec<String>,
    /// Langue de l'interface : fr, en, es, de, ou auto (navigateur).
    pub locale: String,
}

impl Tenant {
    pub fn from_row(row: &Row) -> Self {
        Self {
            id: row.get("id"),
            parent_id: row.get("parent_id"),
            slug: row.get("slug"),
            name: row.get("name"),
            logo_url: row.get("logo_url"),
            primary_color: row.get("primary_color"),
            accent_color: row.get("accent_color"),
            support_email: row.get("support_email"),
            is_reseller: row.get("is_reseller"),
            allow_self_bootstrap: row.get("allow_self_bootstrap"),
            licensed_modules: row.get("licensed_modules"),
            disabled_modules: row.get("disabled_modules"),
            locale: row.get("locale"),
        }
    }

    /// Le module est-il ouvert (licence) à cet espace ?
    pub fn licensed(&self, code: &str) -> bool {
        self.licensed_modules
            .as_ref()
            .map_or(true, |l| l.iter().any(|m| m == code))
    }

    /// Le module est-il actif (ouvert et non désactivé) ?
    pub fn has_module(&self, code: &str) -> bool {
        self.licensed(code) && !self.disabled_modules.iter().any(|m| m == code)
    }

    pub fn brand(&self) -> Brand {
        Brand {
            name: self.name.clone(),
            logo_url: self.logo_url.clone(),
            primary_color: self.primary_color.clone(),
            accent_color: self.accent_color.clone(),
            support_email: self.support_email.clone(),
        }
    }
}

pub async fn find_by_domain(pool: &Pool, domain: &str) -> AppResult<Option<Tenant>> {
    let client = pool.get().await?;
    let sql = format!(
        "SELECT {TENANT_COLS} FROM tenants t JOIN tenant_domains d ON d.tenant_id = t.id \
         WHERE d.domain = $1 AND d.verified"
    );
    Ok(client
        .query_opt(&sql, &[&domain])
        .await?
        .map(|r| Tenant::from_row(&r)))
}

pub async fn find_by_slug(pool: &Pool, slug: &str) -> AppResult<Option<Tenant>> {
    let client = pool.get().await?;
    let sql = format!("SELECT {TENANT_COLS} FROM tenants t WHERE t.slug = $1");
    Ok(client
        .query_opt(&sql, &[&slug])
        .await?
        .map(|r| Tenant::from_row(&r)))
}

/// Normalise l'en-tête Host : minuscules, sans port.
pub fn normalize_host(host: &str) -> String {
    let host = host.trim().to_lowercase();
    if let Some(rest) = host.strip_prefix('[') {
        // IPv6 littéral : [::1]:8080
        return rest.split(']').next().unwrap_or_default().to_string();
    }
    host.split(':').next().unwrap_or_default().to_string()
}

/// Middleware : place le `Tenant` courant dans les extensions de la requête.
pub async fn resolve_tenant(
    State(state): State<AppState>,
    mut req: Request,
    next: Next,
) -> Result<Response, AppError> {
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .map(normalize_host)
        .unwrap_or_default();

    let tenant = match find_by_domain(&state.pool, &host).await? {
        Some(t) => t,
        None if state.config.strict_tenant_domains => return Err(AppError::TenantNotFound),
        None => find_by_slug(&state.pool, &state.config.default_tenant_slug)
            .await?
            .ok_or(AppError::TenantNotFound)?,
    };
    // Un module inactif n'existe pas pour l'espace : 404, comme une page inconnue.
    if let Some(module) = module_for_path(req.uri().path()) {
        if !tenant.has_module(module) {
            return Err(AppError::NotFound);
        }
    }
    crate::i18n::adopt(req.headers(), &tenant.locale);
    req.extensions_mut().insert(tenant);
    Ok(next.run(req).await)
}

/// Crée le tenant par défaut et ses domaines s'ils n'existent pas
/// (mode auto-hébergé mono-client « prêt à l'emploi »).
pub async fn bootstrap_default(pool: &Pool, config: &Config) -> anyhow::Result<()> {
    let client = pool.get().await?;
    client
        .execute(
            "INSERT INTO tenants (slug, name, is_reseller, allow_self_bootstrap) VALUES ($1, $2, $3, TRUE) \
             ON CONFLICT (slug) DO NOTHING",
            &[
                &config.default_tenant_slug,
                &config.default_tenant_name,
                &config.default_tenant_is_reseller,
            ],
        )
        .await?;
    for domain in &config.default_tenant_domains {
        client
            .execute(
                "INSERT INTO tenant_domains (domain, tenant_id, verified) \
                 SELECT $1, id, TRUE FROM tenants WHERE slug = $2 \
                 ON CONFLICT (domain) DO NOTHING",
                &[domain, &config.default_tenant_slug],
            )
            .await?;
    }
    Ok(())
}

/// URL publique d'un tenant (premier domaine déclaré), pour les liens envoyés par e-mail.
pub async fn public_base_url(pool: &Pool, config: &Config, tenant_id: Uuid) -> AppResult<String> {
    let client = pool.get().await?;
    let row = client
        .query_opt(
            "SELECT domain FROM tenant_domains WHERE tenant_id = $1 AND verified \
             AND domain NOT IN ('localhost', '127.0.0.1') ORDER BY created_at LIMIT 1",
            &[&tenant_id],
        )
        .await?;
    Ok(match row {
        Some(r) => {
            let domain: String = r.get(0);
            let scheme = if config.secure_cookies {
                "https"
            } else {
                "http"
            };
            format!("{scheme}://{domain}")
        }
        None => config.public_base_url.clone(),
    })
}

/// Validation d'une couleur hexadécimale `#rrggbb`.
pub fn is_hex_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

/// Rapport de contraste WCAG entre une couleur `#rrggbb` et le blanc
/// (texte blanc sur les boutons de la couleur de marque).
pub fn contrast_with_white(hex: &str) -> f64 {
    if !is_hex_color(hex) {
        return 1.0;
    }
    let channel = |i: usize| {
        let v = u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0) as f64 / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5);
    1.05 / (luminance + 0.05)
}

/// Validation d'un slug de tenant.
pub fn is_valid_slug(s: &str) -> bool {
    (2..=63).contains(&s.len())
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !s.starts_with('-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_normalization() {
        assert_eq!(
            normalize_host("Securite.Client.fr:443"),
            "securite.client.fr"
        );
        assert_eq!(normalize_host("localhost"), "localhost");
        assert_eq!(normalize_host("[::1]:8080"), "::1");
    }

    #[test]
    fn color_and_slug_validation() {
        assert!(is_hex_color("#1f4fd1"));
        assert!(!is_hex_color("red"));
        assert!(!is_hex_color("#12345g"));
        assert!(is_valid_slug("client-acme"));
        assert!(!is_valid_slug("-acme"));
        assert!(!is_valid_slug("Acme"));
    }

    #[test]
    fn white_text_contrast() {
        assert!(contrast_with_white("#12324a") > 12.0);
        assert!(contrast_with_white("#1f4fa0") >= 4.5);
        assert!(contrast_with_white("#f2b800") < 4.5);
        assert!((contrast_with_white("#ffffff") - 1.0).abs() < 1e-9);
    }
}
