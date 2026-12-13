// SPDX-License-Identifier: Apache-2.0
//! Logos hébergés par Vigie.
//!
//! Le logo d'un espace est stocké en base et servi par `/brand/logo`. Les pages
//! n'ont ainsi plus à charger d'images depuis d'autres sites : la politique CSP
//! peut se limiter à `img-src 'self'` (voir `ALLOW_EXTERNAL_LOGOS`).
//!
//! Formats acceptés : PNG, JPEG, WebP et SVG, 512 Ko au plus, reconnus par leur
//! contenu (pas par l'extension). Un SVG contenant du script, des gestionnaires
//! d'événements, des références externes ou des entités XML est refusé ; il est
//! de plus servi avec une CSP `sandbox` qui interdit toute exécution.

use axum::{
    extract::{Multipart, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Extension, Router,
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{error::AppResult, state::AppState, tenant::Tenant, AppError};

pub const MAX_BYTES: usize = 512 * 1024;

pub fn routes() -> Router<AppState> {
    Router::new().route("/brand/logo", get(serve))
}

/// Type d'image reconnu à partir des premiers octets.
pub fn detect(data: &[u8]) -> Result<&'static str, &'static str> {
    if data.is_empty() {
        return Err("Fichier vide.");
    }
    if data.len() > MAX_BYTES {
        return Err("Logo trop lourd : 512 Ko au plus.");
    }
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Ok("image/png");
    }
    if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Ok("image/jpeg");
    }
    if data.len() > 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        return Ok("image/webp");
    }
    let text =
        std::str::from_utf8(data).map_err(|_| "Format non reconnu : PNG, JPEG, WebP ou SVG.")?;
    check_svg(text)?;
    Ok("image/svg+xml")
}

/// Contrôle défensif d'un SVG : on refuse plutôt que de tenter de nettoyer.
pub fn check_svg(text: &str) -> Result<(), &'static str> {
    let lower = text.to_ascii_lowercase();
    let start = lower.trim_start_matches('\u{feff}').trim_start();
    if !(start.starts_with("<svg") || start.starts_with("<?xml") || start.starts_with("<!--"))
        || !lower.contains("<svg")
    {
        return Err("Format non reconnu : PNG, JPEG, WebP ou SVG.");
    }
    let forbidden = [
        "<script",
        "javascript:",
        "<foreignobject",
        "<!entity",
        "<!doctype",
        "<iframe",
        "<embed",
        "<object",
        "<use",
        "<image",
        "<a ",
        "<animate",
        "<set",
        "@import",
        "url(",
        "href=",
        "data:",
    ];
    if forbidden.iter().any(|f| lower.contains(f)) {
        return Err("Ce SVG contient du script, des liens ou des ressources externes : exportez-le en « SVG simple » ou en PNG.");
    }
    // Gestionnaires d'événements : onload=, onclick=… (précédés d'un blanc ou d'un /).
    let bytes = lower.as_bytes();
    for i in 1..bytes.len().saturating_sub(3) {
        if (bytes[i - 1].is_ascii_whitespace() || bytes[i - 1] == b'/')
            && bytes[i] == b'o'
            && bytes[i + 1] == b'n'
            && bytes[i + 2].is_ascii_alphabetic()
        {
            let rest = &lower[i + 2..];
            let name_len = rest.bytes().take_while(|b| b.is_ascii_alphabetic()).count();
            if rest[name_len..].trim_start().starts_with('=') {
                return Err("Ce SVG contient des gestionnaires d'événements : refusé.");
            }
        }
    }
    Ok(())
}

/// Enregistre le logo envoyé (champ `logo` du formulaire) et renvoie l'adresse
/// versionnée à placer dans `tenants.logo_url`.
pub async fn store(
    state: &AppState,
    tenant_id: Uuid,
    mut form: Multipart,
) -> AppResult<Result<String, String>> {
    let mut data = None;
    while let Some(field) = form
        .next_field()
        .await
        .map_err(|e| AppError::BadRequest(format!("Envoi invalide : {e}")))?
    {
        if field.name() == Some("logo") {
            let bytes = field
                .bytes()
                .await
                .map_err(|_| AppError::BadRequest("Envoi interrompu.".into()))?;
            data = Some(bytes);
        }
    }
    let Some(data) = data.filter(|d| !d.is_empty()) else {
        return Ok(Err("Choisissez un fichier.".into()));
    };
    let content_type = match detect(&data) {
        Ok(t) => t,
        Err(e) => return Ok(Err(e.into())),
    };
    let sha = hex::encode(Sha256::digest(&data));
    let client = state.pool.get().await?;
    client
        .execute(
            "INSERT INTO tenant_logos (tenant_id, content_type, data, sha256) VALUES ($1, $2, $3, $4) \
             ON CONFLICT (tenant_id) DO UPDATE SET content_type = $2, data = $3, sha256 = $4, updated_at = now()",
            &[&tenant_id, &content_type, &data.as_ref(), &sha],
        )
        .await?;
    let url = format!("/brand/logo?v={}", &sha[..12]);
    client
        .execute(
            "UPDATE tenants SET logo_url = $2 WHERE id = $1",
            &[&tenant_id, &url],
        )
        .await?;
    Ok(Ok(url))
}

pub async fn remove(state: &AppState, tenant_id: Uuid) -> AppResult<()> {
    let client = state.pool.get().await?;
    client
        .execute(
            "DELETE FROM tenant_logos WHERE tenant_id = $1",
            &[&tenant_id],
        )
        .await?;
    client
        .execute(
            "UPDATE tenants SET logo_url = NULL WHERE id = $1 AND logo_url LIKE '/brand/logo%'",
            &[&tenant_id],
        )
        .await?;
    Ok(())
}

async fn serve(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
) -> AppResult<Response> {
    let client = state.pool.get().await?;
    let Some(row) = client
        .query_opt(
            "SELECT content_type, data FROM tenant_logos WHERE tenant_id = $1",
            &[&tenant.id],
        )
        .await?
    else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let content_type: String = row.get("content_type");
    let data: Vec<u8> = row.get("data");
    let mut res = data.into_response();
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&content_type)
            .unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    // L'adresse est versionnée (?v=…) : le navigateur peut la garder longtemps.
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000, immutable"),
    );
    // Ouvert directement, un SVG ne peut rien exécuter (respectée par security_headers).
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; style-src 'unsafe-inline'; sandbox"),
    );
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(detect(b"\x89PNG\r\n\x1a\nxxxx"), Ok("image/png"));
        assert_eq!(detect(&[0xFF, 0xD8, 0xFF, 0xE0]), Ok("image/jpeg"));
        assert_eq!(detect(b"RIFF\0\0\0\0WEBPVP8 "), Ok("image/webp"));
        assert_eq!(
            detect(br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1"><rect width="1" height="1"/></svg>"#),
            Ok("image/svg+xml")
        );
        assert!(detect(b"GIF89a").is_err());
        assert!(detect(b"").is_err());
        assert!(detect(&vec![0x89; MAX_BYTES + 1]).is_err());
        assert!(detect(b"<html><svg></svg></html>").is_err());
    }

    #[test]
    fn dangerous_svg() {
        for bad in [
            r#"<svg><script>alert(1)</script></svg>"#,
            r#"<svg onload="alert(1)"></svg>"#,
            r#"<svg><rect ONCLICK = "x"/></svg>"#,
            r#"<svg><a href="javascript:alert(1)"><text>x</text></a></svg>"#,
            r#"<svg><image href="https://traceur.example/p.png"/></svg>"#,
            r#"<svg><use xlink:href="https://x/#a"/></svg>"#,
            r#"<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY x SYSTEM "file:///etc/passwd">]><svg>&x;</svg>"#,
            r#"<svg><style>@import url(https://x/a.css);</style></svg>"#,
            r#"<svg><foreignObject><div/></foreignObject></svg>"#,
            r#"<svg><set attributeName="href" to="javascript:alert(1)"/></svg>"#,
        ] {
            assert!(check_svg(bad).is_err(), "{bad}");
        }
        // « on » au milieu d'un mot ou d'une valeur n'est pas un gestionnaire.
        assert!(check_svg(
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g id="fond" fill="#123"/></svg>"##
        )
        .is_ok());
    }
}
