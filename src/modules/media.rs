// SPDX-License-Identifier: Apache-2.0
//! Vidéos et sous-titres des contenus de formation.
//!
//! Les fichiers sont stockés en base (aucun volume à prévoir) et servis par
//! `/media/<id>` aux seules personnes connectées de l'espace, avec prise en
//! charge des requêtes partielles (`Range`) pour la lecture et l'avance rapide.
//! Dans l'éditeur, une ligne `::video <id>` (ou `::video <id> <id des
//! sous-titres>`) insère le lecteur.

use askama::Template;
use axum::{
    extract::{DefaultBodyLimit, Multipart, Path, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Router,
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{
    auth::{require_admin, CurrentUser},
    db,
    error::AppResult,
    state::AppState,
    tenant::Tenant,
    views::{Brand, UserView},
    AppError,
};

/// Taille maximale d'une vidéo.
pub const MAX_VIDEO: usize = 64 * 1024 * 1024;
const MAX_CAPTIONS: usize = 512 * 1024;
/// Plage servie au plus par réponse (le lecteur redemande la suite).
const MAX_CHUNK: i64 = 4 * 1024 * 1024;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/admin/content/media", get(page))
        .route(
            "/admin/content/media/upload",
            post(upload).layer(DefaultBodyLimit::max(MAX_VIDEO + 64 * 1024)),
        )
        .route("/admin/content/media/:id/delete", post(delete))
        .route("/media/:id", get(serve))
}

/// Type reconnu par le contenu : (type MIME, nature).
pub fn detect(data: &[u8]) -> Result<(&'static str, &'static str), &'static str> {
    if data.len() > 12 && &data[4..8] == b"ftyp" {
        if data.len() > MAX_VIDEO {
            return Err("Vidéo trop lourde : 64 Mo au plus. Réduisez sa résolution ou sa durée.");
        }
        return Ok(("video/mp4", "video"));
    }
    if data.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        if data.len() > MAX_VIDEO {
            return Err("Vidéo trop lourde : 64 Mo au plus. Réduisez sa résolution ou sa durée.");
        }
        return Ok(("video/webm", "video"));
    }
    let text = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(data);
    if text.starts_with(b"WEBVTT") {
        if data.len() > MAX_CAPTIONS {
            return Err("Fichier de sous-titres trop lourd.");
        }
        if std::str::from_utf8(text).is_err() {
            return Err("Sous-titres : encodage UTF-8 attendu.");
        }
        return Ok(("text/vtt", "captions"));
    }
    Err("Format non reconnu : vidéo MP4 ou WebM, sous-titres WebVTT (.vtt).")
}

/// Lecture d'un en-tête `Range: bytes=a-b` (une seule plage).
pub fn parse_range(header: &str, size: i64) -> Option<(i64, i64)> {
    let spec = header.strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (a, b) = spec.split_once('-')?;
    let (start, end) = if a.is_empty() {
        let n: i64 = b.parse().ok()?;
        ((size - n).max(0), size - 1)
    } else {
        let start: i64 = a.parse().ok()?;
        let end = if b.is_empty() {
            size - 1
        } else {
            b.parse::<i64>().ok()?.min(size - 1)
        };
        (start, end)
    };
    (start <= end && start < size).then_some((start, end))
}

// --- Administration ---------------------------------------------------------------

pub struct MediaRow {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub size: String,
}

#[derive(Template)]
#[template(path = "admin/media.html")]
struct PageTpl {
    brand: Brand,
    user: Option<UserView>,
    media: Vec<MediaRow>,
    message: Option<String>,
    error: Option<String>,
}

async fn page_tpl(
    state: &AppState,
    tenant: &Tenant,
    user: &CurrentUser,
    message: Option<String>,
    error: Option<String>,
) -> AppResult<PageTpl> {
    let client = state.pool.get().await?;
    let media = client
        .query(
            "SELECT id, name, kind, size FROM media WHERE tenant_id = $1 ORDER BY created_at DESC",
            &[&tenant.id],
        )
        .await?
        .iter()
        .map(|r| {
            let size: i64 = r.get("size");
            MediaRow {
                id: r.get::<_, Uuid>("id").to_string(),
                name: r.get("name"),
                kind: r.get("kind"),
                size: if size >= 1024 * 1024 {
                    format!("{:.1} Mo", size as f64 / 1048576.0)
                } else {
                    format!("{} Ko", (size + 1023) / 1024)
                },
            }
        })
        .collect();
    Ok(PageTpl {
        brand: tenant.brand(),
        user: Some(user.view(tenant)),
        media,
        message,
        error,
    })
}

async fn page(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<PageTpl> {
    require_admin(&user, &state)?;
    page_tpl(&state, &tenant, &user, None, None).await
}

async fn upload(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    mut form: Multipart,
) -> AppResult<PageTpl> {
    require_admin(&user, &state)?;
    let mut file = None;
    let mut name = String::new();
    while let Some(field) = form
        .next_field()
        .await
        .map_err(|_| AppError::BadRequest("Envoi invalide ou trop lourd (64 Mo au plus).".into()))?
    {
        match field.name() {
            Some("file") => {
                let fname = field.file_name().unwrap_or("").to_string();
                let bytes = field
                    .bytes()
                    .await
                    .map_err(|_| AppError::BadRequest("Envoi interrompu ou trop lourd.".into()))?;
                if name.is_empty() {
                    name = fname;
                }
                file = Some(bytes);
            }
            Some("name") => {
                let v = field.text().await.unwrap_or_default();
                if !v.trim().is_empty() {
                    name = v;
                }
            }
            _ => {}
        }
    }
    let Some(data) = file.filter(|d| !d.is_empty()) else {
        return page_tpl(
            &state,
            &tenant,
            &user,
            None,
            Some("Choisissez un fichier.".into()),
        )
        .await;
    };
    let (content_type, kind) = match detect(&data) {
        Ok(v) => v,
        Err(e) => return page_tpl(&state, &tenant, &user, None, Some(e.into())).await,
    };
    let name: String = name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect();
    let name = if name.is_empty() {
        "Sans titre".to_string()
    } else {
        name
    };
    let sha = hex::encode(Sha256::digest(&data));
    let client = state.pool.get().await?;
    let id: Uuid = client
        .query_one(
            "INSERT INTO media (tenant_id, kind, name, content_type, size, sha256, data) \
             VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
            &[
                &tenant.id,
                &kind,
                &name,
                &content_type,
                &(data.len() as i64),
                &sha,
                &data.as_ref(),
            ],
        )
        .await?
        .get(0);
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "content.media_uploaded",
        serde_json::json!({ "media_id": id, "kind": kind, "bytes": data.len() }),
    )
    .await;
    page_tpl(
        &state,
        &tenant,
        &user,
        Some(format!("« {name} » enregistré.")),
        None,
    )
    .await
}

async fn delete(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> AppResult<PageTpl> {
    require_admin(&user, &state)?;
    let client = state.pool.get().await?;
    let n = client
        .execute(
            "DELETE FROM media WHERE id = $1 AND tenant_id = $2",
            &[&id, &tenant.id],
        )
        .await?;
    if n == 0 {
        return Err(AppError::NotFound);
    }
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "content.media_deleted",
        serde_json::json!({ "media_id": id }),
    )
    .await;
    page_tpl(&state, &tenant, &user, Some("Média supprimé.".into()), None).await
}

/// Médias d'un espace (pour valider les références saisies dans l'éditeur).
pub async fn owned_ids(state: &AppState, tenant_id: Uuid) -> AppResult<Vec<(Uuid, String)>> {
    let client = state.pool.get().await?;
    Ok(client
        .query(
            "SELECT id, kind FROM media WHERE tenant_id = $1",
            &[&tenant_id],
        )
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect())
}

// --- Diffusion --------------------------------------------------------------------

async fn serve(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    _user: CurrentUser,
    Path(id): Path<Uuid>,
    headers: HeaderMap,
) -> AppResult<Response> {
    let client = state.pool.get().await?;
    let meta = client
        .query_opt(
            "SELECT content_type, size, sha256 FROM media WHERE id = $1 AND tenant_id = $2",
            &[&id, &tenant.id],
        )
        .await?
        .ok_or(AppError::NotFound)?;
    let content_type: String = meta.get(0);
    let size: i64 = meta.get(1);
    let sha: String = meta.get(2);
    let range = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(|h| parse_range(h, size));
    let (status, start, end) = match range {
        None => (StatusCode::OK, 0, (size - 1).min(MAX_CHUNK * 16 - 1)),
        Some(Some((s, e))) => (StatusCode::PARTIAL_CONTENT, s, e.min(s + MAX_CHUNK - 1)),
        Some(None) => {
            let mut res = StatusCode::RANGE_NOT_SATISFIABLE.into_response();
            res.headers_mut().insert(
                header::CONTENT_RANGE,
                HeaderValue::from_str(&format!("bytes */{size}"))
                    .unwrap_or(HeaderValue::from_static("")),
            );
            return Ok(res);
        }
    };
    // Sans Range, un fichier plus gros que la limite est servi en partiel.
    let status = if status == StatusCode::OK && end < size - 1 {
        StatusCode::PARTIAL_CONTENT
    } else {
        status
    };
    let chunk: Vec<u8> = client
        .query_one(
            "SELECT substring(data FROM $2 FOR $3) FROM media WHERE id = $1",
            &[&id, &((start + 1) as i32), &((end - start + 1) as i32)],
        )
        .await?
        .get(0);
    let mut res = (status, chunk).into_response();
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&content_type)
            .unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    h.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400"),
    );
    h.insert(
        header::ETAG,
        HeaderValue::from_str(&format!("\"{}\"", &sha[..16]))
            .unwrap_or(HeaderValue::from_static("")),
    );
    if status == StatusCode::PARTIAL_CONTENT {
        h.insert(
            header::CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes {start}-{end}/{size}"))
                .unwrap_or(HeaderValue::from_static("")),
        );
    }
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        assert_eq!(detect(b"\0\0\0\x18ftypmp42xxxx").unwrap().0, "video/mp4");
        assert_eq!(
            detect(&[0x1A, 0x45, 0xDF, 0xA3, 1, 2]).unwrap().0,
            "video/webm"
        );
        assert_eq!(
            detect(b"WEBVTT\n\n00:00.000 --> 00:01.000\nBonjour")
                .unwrap()
                .1,
            "captions"
        );
        assert!(detect(b"<svg></svg>").is_err());
        assert!(detect(b"GIF89a....").is_err());
    }

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-99", 1000), Some((0, 99)));
        assert_eq!(parse_range("bytes=900-", 1000), Some((900, 999)));
        assert_eq!(parse_range("bytes=-100", 1000), Some((900, 999)));
        assert_eq!(parse_range("bytes=0-5000", 1000), Some((0, 999)));
        assert_eq!(parse_range("bytes=1000-", 1000), None);
        assert_eq!(parse_range("bytes=5-2", 1000), None);
        assert_eq!(parse_range("bytes=0-1,5-6", 1000), None);
        assert_eq!(parse_range("items=0-1", 1000), None);
    }
}
