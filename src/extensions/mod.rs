// SPDX-License-Identifier: Apache-2.0
//! Modules satellites : contrat d'extension.
//!
//! Un satellite est un service HTTP déployé à côté de Vigie (n'importe quel
//! langage), déclaré par l'**opérateur** de l'instance dans `EXTENSIONS` (JSON)
//! avec son secret dans `EXTENSION_SECRET_<SLUG>`. Il s'active espace par
//! espace comme un module (`ext:<slug>`).
//!
//! - **Passerelle** : `/m/<slug>/…` est relayé vers le satellite, avec
//!   l'identité de la personne connectée dans `X-Vigie-Identity` (jeton signé
//!   HMAC-SHA256, valable 60 s). `/m/<slug>/public/…` est relayé sans
//!   identité (liens de suivi, par exemple). Une réponse HTML portant
//!   `X-Vigie-Layout: fragment` est insérée dans la mise en page de l'espace.
//! - **Événements** : livrés en `POST <url>/vigie/events`, au format des
//!   webhooks signés.
//! - **API** : le satellite appelle `/api/v1` avec
//!   `Authorization: Extension <slug>:<horodatage>:<HMAC("<slug>:<espace>:<horodatage>")>`.

pub mod bridge;
pub mod gateway;

use std::sync::OnceLock;

use base64::Engine;
use serde::Deserialize;

/// Un satellite déclaré par l'opérateur.
#[derive(Clone, Debug)]
pub struct Extension {
    pub slug: String,
    /// Code du module de l'espace : `ext:<slug>`.
    pub module: String,
    pub name: String,
    pub url: String,
    pub secret: String,
    pub menu: Option<String>,
    pub roles: Vec<String>,
    /// Rôles qui voient l'entrée de menu (par défaut : `roles`).
    pub menu_roles: Vec<String>,
    pub events: Vec<String>,
    /// Origines que ses pages peuvent afficher dans un cadre (contenus isolés).
    pub frame_origins: Vec<String>,
    /// Taille maximale d'une requête relayée, en octets.
    pub max_body: usize,
    /// Fournisseur de connexion (SAML…) : libellé du bouton de connexion.
    pub login_label: Option<String>,
}

impl Extension {
    pub fn allows(&self, role: &str) -> bool {
        self.roles.iter().any(|r| r == role)
    }

    /// L'entrée de menu est-elle affichée pour ce rôle ?
    pub fn shows_menu(&self, role: &str) -> bool {
        self.menu_roles.iter().any(|r| r == role)
    }
}

#[derive(Deserialize)]
struct Declared {
    slug: String,
    name: String,
    url: String,
    #[serde(default)]
    menu: Option<String>,
    #[serde(default)]
    roles: Option<Vec<String>>,
    #[serde(default)]
    menu_roles: Option<Vec<String>>,
    #[serde(default)]
    events: Vec<String>,
    #[serde(default)]
    frame_origins: Vec<String>,
    #[serde(default)]
    max_body_mb: Option<usize>,
    #[serde(default)]
    login_label: Option<String>,
}

/// Origine `http(s)://hôte[:port]`, sans chemin ni caractère de politique.
fn valid_origin(o: &str) -> bool {
    let rest = o
        .strip_prefix("https://")
        .or_else(|| o.strip_prefix("http://"));
    rest.is_some_and(|r| {
        !r.is_empty()
            && r.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b':')
    })
}

static REGISTRY: OnceLock<Vec<Extension>> = OnceLock::new();

/// Satellites déclarés (vide tant que `init` n'a pas été appelée).
pub fn registry() -> &'static [Extension] {
    REGISTRY.get().map(Vec::as_slice).unwrap_or(&[])
}

pub fn find(slug: &str) -> Option<&'static Extension> {
    registry().iter().find(|e| e.slug == slug)
}

/// Lit `EXTENSIONS` et les secrets ; à appeler une fois au démarrage.
pub fn init() -> anyhow::Result<()> {
    let raw = std::env::var("EXTENSIONS").unwrap_or_default();
    let list = parse(&raw, |slug| {
        std::env::var(format!(
            "EXTENSION_SECRET_{}",
            slug.to_uppercase().replace('-', "_")
        ))
        .ok()
    })?;
    for e in &list {
        tracing::info!(slug = %e.slug, url = %e.url, "module satellite déclaré");
    }
    let _ = REGISTRY.set(list);
    Ok(())
}

pub fn parse(
    raw: &str,
    secret_of: impl Fn(&str) -> Option<String>,
) -> anyhow::Result<Vec<Extension>> {
    if raw.trim().is_empty() {
        return Ok(vec![]);
    }
    let declared: Vec<Declared> = serde_json::from_str(raw)
        .map_err(|e| anyhow::anyhow!("EXTENSIONS : JSON invalide ({e})"))?;
    let mut out = Vec::new();
    for d in declared {
        let slug_ok = !d.slug.is_empty()
            && d.slug.len() <= 32
            && d.slug
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !slug_ok {
            anyhow::bail!(
                "EXTENSIONS : identifiant « {} » invalide (minuscules, chiffres, tirets)",
                d.slug
            );
        }
        if out.iter().any(|e: &Extension| e.slug == d.slug) {
            anyhow::bail!("EXTENSIONS : identifiant « {} » en double", d.slug);
        }
        if !(d.url.starts_with("http://") || d.url.starts_with("https://")) {
            anyhow::bail!("EXTENSIONS : adresse de « {} » invalide", d.slug);
        }
        let secret = secret_of(&d.slug).unwrap_or_default();
        if secret.len() < 32 {
            anyhow::bail!(
                "EXTENSION_SECRET_{} : secret de 32 caractères au moins requis",
                d.slug.to_uppercase().replace('-', "_")
            );
        }
        let roles = d
            .roles
            .unwrap_or_else(|| vec!["admin".into(), "manager".into(), "learner".into()]);
        if roles
            .iter()
            .any(|r| !["admin", "manager", "learner"].contains(&r.as_str()))
        {
            anyhow::bail!("EXTENSIONS : rôle inconnu pour « {} »", d.slug);
        }
        let menu_roles = d.menu_roles.unwrap_or_else(|| roles.clone());
        if menu_roles.iter().any(|r| !roles.contains(r)) {
            anyhow::bail!(
                "EXTENSIONS : menu_roles de « {} » doit être inclus dans roles",
                d.slug
            );
        }
        if let Some(o) = d.frame_origins.iter().find(|o| !valid_origin(o)) {
            anyhow::bail!("EXTENSIONS : origine « {o} » invalide pour « {} »", d.slug);
        }
        let max_body_mb = d.max_body_mb.unwrap_or(2);
        if !(1..=1024).contains(&max_body_mb) {
            anyhow::bail!("EXTENSIONS : max_body_mb de « {} » entre 1 et 1024", d.slug);
        }
        out.push(Extension {
            module: format!("ext:{}", d.slug),
            slug: d.slug,
            name: d.name.chars().take(60).collect(),
            url: d.url.trim_end_matches('/').to_string(),
            secret,
            menu: d.menu.map(|m| m.chars().take(40).collect()),
            roles,
            menu_roles,
            events: d.events,
            frame_origins: d.frame_origins,
            max_body: max_body_mb * 1024 * 1024,
            login_label: d
                .login_label
                .map(|l| l.trim().chars().take(60).collect::<String>())
                .filter(|l| !l.is_empty()),
        });
    }
    Ok(out)
}

fn b64(data: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(data)
}

/// Jeton d'identité transmis au satellite : `<charge utile base64url>.<HMAC hex>`.
pub fn identity_token(ext: &Extension, payload: &serde_json::Value) -> String {
    let body = b64(payload.to_string().as_bytes());
    let mac = crate::integrations::webhooks::hmac_hex(&ext.secret, &body);
    format!("{body}.{mac}")
}

/// Vérifie l'en-tête `Authorization: Extension <slug>:<horodatage>:<signature>`
/// pour un espace ; renvoie le satellite authentifié.
pub fn verify_api_auth(header: &str, tenant_slug: &str, now: u64) -> Option<&'static Extension> {
    let rest = header.strip_prefix("Extension ")?;
    let mut parts = rest.trim().splitn(3, ':');
    let (slug, ts, sig) = (parts.next()?, parts.next()?, parts.next()?);
    let ext = find(slug)?;
    let ts: u64 = ts.parse().ok()?;
    if now.abs_diff(ts) > 300 {
        return None;
    }
    let expected =
        crate::integrations::webhooks::hmac_hex(&ext.secret, &format!("{slug}:{tenant_slug}:{ts}"));
    crate::security::constant_time_eq(&expected, sig).then_some(ext)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn declarations() {
        let raw = r#"[{"slug":"sms","name":"SMS","url":"http://sms:8000/","menu":"Simulations SMS","roles":["admin"],"events":["simulation.clicked"]}]"#;
        let list = parse(raw, |_| Some(SECRET.into())).unwrap();
        assert_eq!(list[0].url, "http://sms:8000");
        assert_eq!(list[0].module, "ext:sms");
        assert!(list[0].allows("admin") && !list[0].allows("learner"));
        assert!(parse(raw, |_| Some("court".into())).is_err());
        assert!(parse(
            r#"[{"slug":"SMS!","name":"x","url":"http://x"}]"#,
            |_| Some(SECRET.into())
        )
        .is_err());
        assert!(
            parse(r#"[{"slug":"a","name":"x","url":"ftp://x"}]"#, |_| Some(
                SECRET.into()
            ))
            .is_err()
        );
        assert!(parse("", |_| None).unwrap().is_empty());
        let framed = r#"[{"slug":"scorm","name":"SCORM","url":"http://s","frame_origins":["https://contenu.exemple.fr"],"max_body_mb":200}]"#;
        let e = parse(framed, |_| Some(SECRET.into())).unwrap().remove(0);
        assert_eq!(e.max_body, 200 * 1024 * 1024);
        let bad = r#"[{"slug":"s","name":"x","url":"http://s","frame_origins":["https://x.fr; script-src *"]}]"#;
        assert!(parse(bad, |_| Some(SECRET.into())).is_err());
        // Menu réservé aux administrateurs, pages ouvertes à tous.
        let quiz =
            r#"[{"slug":"n","name":"N","url":"http://n","menu":"N","menu_roles":["admin"]}]"#;
        let e = parse(quiz, |_| Some(SECRET.into())).unwrap().remove(0);
        assert!(e.allows("learner") && !e.shows_menu("learner") && e.shows_menu("admin"));
        assert!(list[0].shows_menu("admin") && !list[0].shows_menu("manager"));
        let wider = r#"[{"slug":"n","name":"N","url":"http://n","roles":["admin"],"menu_roles":["learner"]}]"#;
        assert!(parse(wider, |_| Some(SECRET.into())).is_err());
    }

    #[test]
    fn identity_is_signed() {
        let ext = parse(
            r#"[{"slug":"sms","name":"SMS","url":"http://sms"}]"#,
            |_| Some(SECRET.into()),
        )
        .unwrap()
        .remove(0);
        let token = identity_token(&ext, &serde_json::json!({"user": "a"}));
        let (body, mac) = token.split_once('.').unwrap();
        assert_eq!(mac, crate::integrations::webhooks::hmac_hex(SECRET, body));
    }
}
