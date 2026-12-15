// SPDX-License-Identifier: Apache-2.0
//! Traductions de l'interface (français, anglais, espagnol, allemand).
//!
//! Les catalogues `locales/<langue>.json` associent une clé (`nav.home`) à un
//! texte ; le français fait référence et sert de repli. La langue de la
//! requête est portée par une variable locale à la tâche : les gabarits
//! appellent `crate::i18n::t("clé")` sans champ supplémentaire.
//!
//! Choix de la langue : cookie `vigie_lang` (sélecteur du pied de page), puis
//! réglage de l'espace (`fr`, `en`, `es`, `de`, ou `auto` : langue du
//! navigateur), puis le français.

use std::{collections::HashMap, sync::LazyLock};

use axum::{
    extract::{Form, State},
    http::{header, HeaderMap},
    response::{IntoResponse, Redirect, Response},
    routing::post,
    Router,
};
use axum_extra::extract::{cookie::Cookie, CookieJar};
use serde::Deserialize;

use crate::{auth::CurrentUser, error::AppResult, state::AppState};

/// Langues proposées, avec leur nom dans leur propre langue.
pub const LOCALES: [(&str, &str); 4] = [
    ("fr", "Français"),
    ("en", "English"),
    ("es", "Español"),
    ("de", "Deutsch"),
];
pub const COOKIE: &str = "vigie_lang";

type Catalog = HashMap<String, String>;

static CATALOGS: LazyLock<HashMap<&'static str, Catalog>> = LazyLock::new(|| {
    let raw = [
        ("fr", include_str!("../locales/fr.json")),
        ("en", include_str!("../locales/en.json")),
        ("es", include_str!("../locales/es.json")),
        ("de", include_str!("../locales/de.json")),
    ];
    raw.into_iter()
        .map(|(lang, json)| {
            let catalog: Catalog = serde_json::from_str(json)
                .unwrap_or_else(|e| panic!("locales/{lang}.json invalide : {e}"));
            (lang, catalog)
        })
        .collect()
});

/// Contexte de la requête en cours : langue et adresse (sélecteur de langue).
struct Ctx {
    lang: std::cell::Cell<&'static str>,
    path: String,
}

tokio::task_local! {
    static CTX: Ctx;
}

/// Code d'une langue prise en charge (`"en-GB"` → `"en"`).
pub fn supported(code: &str) -> Option<&'static str> {
    let base = code.trim().split(['-', '_']).next()?.to_ascii_lowercase();
    LOCALES.iter().map(|(c, _)| *c).find(|c| *c == base)
}

/// Langue de la requête en cours (français hors requête).
pub fn current() -> &'static str {
    CTX.try_with(|c| c.lang.get()).unwrap_or("fr")
}

/// Adresse de la page en cours (retour après changement de langue).
pub fn here() -> String {
    CTX.try_with(|c| c.path.clone())
        .unwrap_or_else(|_| "/".into())
}

/// Texte traduit ; repli sur le français, puis sur la clé elle-même.
pub fn t(key: &str) -> &str {
    lookup(current(), key)
}

pub fn lookup<'a>(lang: &str, key: &'a str) -> &'a str {
    let get = |l: &str| CATALOGS.get(l).and_then(|c| c.get(key)).map(String::as_str);
    match get(lang).or_else(|| get("fr")) {
        Some(s) => s,
        None => {
            tracing::warn!(key, "texte à traduire absent du catalogue");
            // Clé introuvable : on la rend visible plutôt que vide.
            key
        }
    }
}

/// Texte traduit à durée de vie statique, pour une clé construite à la volée.
pub fn t_static(key: &str) -> &'static str {
    let get = |l: &str| CATALOGS.get(l).and_then(|c| c.get(key)).map(String::as_str);
    get(current()).or_else(|| get("fr")).unwrap_or_else(|| {
        tracing::warn!(key, "texte à traduire absent du catalogue");
        "?"
    })
}

/// Texte traduit avec des paramètres `{nom}`.
pub fn tf(key: &str, args: &[(&str, &str)]) -> String {
    let mut s = t(key).to_string();
    for (name, value) in args {
        s = s.replace(&format!("{{{name}}}"), value);
    }
    s
}

/// Texte traduit avec un paramètre `{nom}` (appel depuis les gabarits).
pub fn t1(key: &str, name: &str, value: impl std::fmt::Display) -> String {
    tf(key, &[(name, &value.to_string())])
}

/// Texte traduit avec deux paramètres.
pub fn t2(
    key: &str,
    n1: &str,
    v1: impl std::fmt::Display,
    n2: &str,
    v2: impl std::fmt::Display,
) -> String {
    tf(key, &[(n1, &v1.to_string()), (n2, &v2.to_string())])
}

/// Texte traduit avec trois paramètres.
pub fn t3(
    key: &str,
    n1: &str,
    v1: impl std::fmt::Display,
    n2: &str,
    v2: impl std::fmt::Display,
    n3: &str,
    v3: impl std::fmt::Display,
) -> String {
    tf(
        key,
        &[
            (n1, &v1.to_string()),
            (n2, &v2.to_string()),
            (n3, &v3.to_string()),
        ],
    )
}

/// Texte traduit avec quatre paramètres.
#[allow(clippy::too_many_arguments)]
pub fn t4(
    key: &str,
    n1: &str,
    v1: impl std::fmt::Display,
    n2: &str,
    v2: impl std::fmt::Display,
    n3: &str,
    v3: impl std::fmt::Display,
    n4: &str,
    v4: impl std::fmt::Display,
) -> String {
    tf(
        key,
        &[
            (n1, &v1.to_string()),
            (n2, &v2.to_string()),
            (n3, &v3.to_string()),
            (n4, &v4.to_string()),
        ],
    )
}

/// Langue d'un e-mail : préférence du compte, sinon réglage de l'espace
/// (« auto » : langue de la requête en cours, français hors requête).
pub fn mail_lang(user_locale: Option<String>, tenant_locale: &str) -> &'static str {
    if let Some(l) = user_locale.as_deref().and_then(supported) {
        return l;
    }
    if tenant_locale == "auto" {
        return current();
    }
    supported(tenant_locale).unwrap_or("fr")
}

/// Textes d'un préfixe (`tools.`) en JSON, pour les scripts de la page ;
/// `<` est échappé pour ne jamais fermer le bloc `<script>` qui les porte.
pub fn json_subset(prefix: &str) -> String {
    let lang = current();
    let fr = &CATALOGS["fr"];
    let map: std::collections::BTreeMap<&str, &str> = fr
        .keys()
        .filter_map(|k| k.strip_prefix(prefix).map(|short| (short, lookup(lang, k))))
        .collect();
    serde_json::to_string(&map)
        .unwrap_or_else(|_| "{}".into())
        .replace('<', "\\u003c")
}

/// Traductions du catalogue fourni (modules, quiz, exercices, modèles de
/// simulation, fiches) : `locales/catalog/<langue>.json` associe l'empreinte
/// d'un texte français (16 premiers chiffres hexadécimaux de son SHA-256) à
/// sa traduction. Un texte inconnu (contenu propre à un espace, module
/// modifié) reste tel quel.
static CONTENT: LazyLock<HashMap<&'static str, Catalog>> = LazyLock::new(|| {
    [
        ("en", include_str!("../locales/catalog/en.json")),
        ("es", include_str!("../locales/catalog/es.json")),
        ("de", include_str!("../locales/catalog/de.json")),
    ]
    .into_iter()
    .map(|(lang, json)| {
        let catalog: Catalog = serde_json::from_str(json)
            .unwrap_or_else(|e| panic!("locales/catalog/{lang}.json invalide : {e}"));
        (lang, catalog)
    })
    .collect()
});

fn content_key(text: &str) -> String {
    use sha2::Digest;
    hex::encode(&sha2::Sha256::digest(text.as_bytes())[..8])
}

/// Texte du catalogue dans la langue de la requête.
pub fn content(text: &str) -> String {
    let lang = current();
    if lang == "fr" || text.is_empty() {
        return text.to_string();
    }
    CONTENT
        .get(lang)
        .and_then(|c| c.get(&content_key(text)))
        .cloned()
        .unwrap_or_else(|| text.to_string())
}

/// Textes d'un exercice (JSON) dans la langue de la requête.
pub fn content_json(value: serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    const KEYS: [&str; 5] = ["why", "text", "label", "statement", "feedback"];
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(k, v)| {
                    let v = match v {
                        Value::String(s) if KEYS.contains(&k.as_str()) => {
                            Value::String(content(&s))
                        }
                        other => content_json(other),
                    };
                    (k, v)
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(content_json).collect()),
        other => other,
    }
}

/// Intergiciel : ouvre le contexte de langue de la requête (cookie, sinon
/// français) ; l'espace, une fois connu, l'affine avec [`adopt`].
pub async fn middleware(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let lang = negotiate(req.headers(), "fr");
    let path = req
        .uri()
        .path_and_query()
        .map(|p| p.as_str().to_string())
        .unwrap_or_else(|| "/".into());
    let ctx = Ctx {
        lang: std::cell::Cell::new(lang),
        path,
    };
    CTX.scope(ctx, next.run(req)).await
}

/// Applique le réglage de langue de l'espace à la requête en cours.
pub fn adopt(headers: &HeaderMap, tenant_locale: &str) {
    let lang = negotiate(headers, tenant_locale);
    let _ = CTX.try_with(|c| c.lang.set(lang));
}

/// Exécute `f` (rendu d'un gabarit hors requête : e-mails) dans une langue.
pub fn with<R>(lang: &str, f: impl FnOnce() -> R) -> R {
    let ctx = Ctx {
        lang: std::cell::Cell::new(supported(lang).unwrap_or("fr")),
        path: "/".into(),
    };
    CTX.sync_scope(ctx, f)
}

/// Première langue prise en charge de l'en-tête Accept-Language, par poids.
pub fn from_accept_language(value: &str) -> Option<&'static str> {
    let mut candidates: Vec<(f32, &'static str)> = value
        .split(',')
        .filter_map(|part| {
            let mut it = part.split(';');
            let code = supported(it.next()?)?;
            let q = it
                .find_map(|p| p.trim().strip_prefix("q="))
                .and_then(|q| q.parse::<f32>().ok())
                .unwrap_or(1.0);
            (q > 0.0).then_some((q, code))
        })
        .collect();
    // Tri stable : à poids égal, l'ordre de l'en-tête est conservé.
    candidates.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    candidates.first().map(|(_, c)| *c)
}

/// Langue d'une requête : cookie, réglage de l'espace, navigateur, français.
pub fn negotiate(headers: &HeaderMap, tenant_locale: &str) -> &'static str {
    let jar = CookieJar::from_headers(headers);
    if let Some(l) = jar.get(COOKIE).and_then(|c| supported(c.value())) {
        return l;
    }
    if tenant_locale == "auto" {
        return headers
            .get(header::ACCEPT_LANGUAGE)
            .and_then(|v| v.to_str().ok())
            .and_then(from_accept_language)
            .unwrap_or("fr");
    }
    supported(tenant_locale).unwrap_or("fr")
}

pub fn routes() -> Router<AppState> {
    Router::new().route("/lang", post(set_lang))
}

/// Adresse de retour du sélecteur : chemin local, en ASCII imprimable.
/// Les navigateurs retirent tabulations et sauts de ligne d'une adresse
/// (« /\t/site.example » deviendrait « //site.example ») : tout caractère de
/// contrôle, espace ou non-ASCII ramène à l'accueil.
fn safe_back(back: &str) -> String {
    let printable = back.bytes().all(|b| (0x21..0x7f).contains(&b));
    if printable && back.starts_with('/') && !back.starts_with("//") && !back.contains('\\') {
        back.to_string()
    } else {
        "/".to_string()
    }
}

#[derive(Deserialize)]
struct LangForm {
    lang: String,
    #[serde(default)]
    back: String,
}

/// Sélecteur de langue : cookie d'un an, et préférence du compte connecté
/// (langue de ses e-mails).
async fn set_lang(
    State(state): State<AppState>,
    user: Option<CurrentUser>,
    jar: CookieJar,
    Form(f): Form<LangForm>,
) -> AppResult<Response> {
    let back = safe_back(&f.back);
    let Some(lang) = supported(&f.lang) else {
        return Ok(Redirect::to(&back).into_response());
    };
    if let Some(u) = user {
        state
            .pool
            .get()
            .await?
            .execute(
                "UPDATE users SET locale = $2 WHERE id = $1",
                &[&u.id, &lang],
            )
            .await?;
    }
    // Valable un an.
    let cookie = Cookie::parse(format!(
        "{COOKIE}={lang}; Path=/; Max-Age=31536000; HttpOnly; SameSite=Lax{}",
        if state.config.secure_cookies {
            "; Secure"
        } else {
            ""
        }
    ))
    .map_err(|e| crate::error::AppError::Internal(e.into()))?;
    Ok((jar.add(cookie), Redirect::to(&back)).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn language_switch_return() {
        assert_eq!(safe_back("/training?x=1"), "/training?x=1");
        for bad in [
            "//evil.example",
            "/\t/evil.example",
            "/x\r\nSet-Cookie: a=b",
            "/\\evil",
            "https://evil",
            "/é",
            "/a b",
            "",
        ] {
            assert_eq!(safe_back(bad), "/", "{bad:?}");
        }
    }

    #[test]
    fn negotiation() {
        assert_eq!(supported("en-GB"), Some("en"));
        assert_eq!(supported("pt"), None);
        assert_eq!(
            from_accept_language("pt-BR, de;q=0.8, en;q=0.9"),
            Some("en")
        );
        assert_eq!(from_accept_language("it, fr-CH;q=0.5"), Some("fr"));
        assert_eq!(from_accept_language("de;q=0, es"), Some("es"));
        assert_eq!(from_accept_language("ja"), None);
        let mut h = HeaderMap::new();
        h.insert(header::ACCEPT_LANGUAGE, "es-ES,es;q=0.9".parse().unwrap());
        assert_eq!(negotiate(&h, "fr"), "fr");
        assert_eq!(negotiate(&h, "auto"), "es");
        assert_eq!(negotiate(&h, "de"), "de");
        h.insert(header::COOKIE, "vigie_lang=en".parse().unwrap());
        assert_eq!(negotiate(&h, "de"), "en");
    }

    /// Chaque langue traduit tout le catalogue fourni, avec les mêmes balises.
    #[test]
    fn catalog_content_complete() {
        let sources: Catalog =
            serde_json::from_str(include_str!("../locales/catalog/sources.json")).unwrap();
        let tags = |s: &str| -> Vec<String> {
            s.split('<')
                .skip(1)
                .filter_map(|p| p.split([' ', '>', '/']).next().map(str::to_string))
                .collect()
        };
        for (lang, c) in CONTENT.iter() {
            for (k, fr) in &sources {
                assert_eq!(content_key(fr), *k, "empreinte de {k}");
                let t = c
                    .get(k)
                    .unwrap_or_else(|| panic!("{lang} : {k} non traduit"));
                assert_eq!(tags(t), tags(fr), "{lang} : balises de {k}");
            }
            let extra: Vec<_> = c.keys().filter(|k| !sources.contains_key(*k)).collect();
            assert!(extra.is_empty(), "{lang} : empreintes inconnues {extra:?}");
        }
        // Texte le plus long : choix stable (l'ordre d'une table de hachage varie
        // d'une exécution à l'autre) et forcément traduit, contrairement à un numéro.
        let fr = sources.values().max_by_key(|v| v.len()).unwrap();
        assert_eq!(with("fr", || content(fr)), *fr);
        assert_ne!(with("en", || content(fr)), *fr);
        assert_eq!(
            with("en", || content("Texte propre à un espace")),
            "Texte propre à un espace"
        );
    }

    #[test]
    fn script_texts() {
        let json = json_subset("tools.");
        let map: HashMap<String, String> = serde_json::from_str(&json).unwrap();
        assert_eq!(map["pw_weak"], "Faible");
        assert!(!json.contains('<'));
        let en = with("en", || json_subset("tools."));
        assert!(en.contains("Very weak"));
    }

    fn placeholders(s: &str) -> BTreeSet<String> {
        s.split('{')
            .skip(1)
            .filter_map(|p| p.split_once('}').map(|(n, _)| n.to_string()))
            .collect()
    }

    /// Mêmes clés et mêmes paramètres dans toutes les langues.
    #[test]
    fn catalogs_are_complete() {
        let fr = &CATALOGS["fr"];
        for (lang, _) in LOCALES {
            let c = &CATALOGS[lang];
            let missing: Vec<_> = fr.keys().filter(|k| !c.contains_key(*k)).collect();
            let extra: Vec<_> = c.keys().filter(|k| !fr.contains_key(*k)).collect();
            assert!(missing.is_empty(), "{lang} : clés absentes {missing:?}");
            assert!(extra.is_empty(), "{lang} : clés en trop {extra:?}");
            for (k, v) in c {
                assert_eq!(
                    placeholders(v),
                    placeholders(&fr[k]),
                    "{lang} : paramètres de {k}"
                );
                assert!(!v.trim().is_empty(), "{lang} : {k} vide");
            }
        }
    }

    /// Toute clé citée par un gabarit ou le code existe en français.
    #[test]
    fn used_keys_exist() {
        let fr = &CATALOGS["fr"];
        let mut files = Vec::new();
        for dir in ["templates", "src"] {
            let mut stack = vec![std::path::PathBuf::from(dir)];
            while let Some(p) = stack.pop() {
                for e in std::fs::read_dir(&p).unwrap() {
                    let path = e.unwrap().path();
                    if path.is_dir() {
                        stack.push(path);
                    } else {
                        files.push(path);
                    }
                }
            }
        }
        let mut unknown = Vec::new();
        for f in files.into_iter().filter(|f| !f.ends_with("i18n.rs")) {
            let text = std::fs::read_to_string(&f).unwrap_or_default();
            for marker in [
                "i18n::t(\"",
                "i18n::tf(\"",
                "i18n::t1(\"",
                "i18n::t2(\"",
                "i18n::t3(\"",
                "i18n::t4(\"",
            ] {
                for part in text.split(marker).skip(1) {
                    let key = part.split('"').next().unwrap_or_default();
                    if !fr.contains_key(key) {
                        unknown.push(format!("{} : {key}", f.display()));
                    }
                }
            }
        }
        assert!(unknown.is_empty(), "clés inconnues : {unknown:?}");
    }
}
