// SPDX-License-Identifier: Apache-2.0
//! Affiches QR de sensibilisation (quishing).
//!
//! L'administrateur imprime une affiche réaliste (Wi-Fi invités, enquête,
//! badge, parking) et l'expose dans les locaux. Un scan mène à une page
//! pédagogique ; il est compté de façon anonyme (date seulement) : une affiche
//! ne sait pas qui la scanne, et Vigie ne cherche pas à le savoir.

use askama::Template;
use axum::{
    extract::{Path, State},
    http::{header, HeaderValue},
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Form, Router,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    auth::{require_admin, require_manager, session::new_token, CurrentUser},
    db,
    error::AppResult,
    report::pdf::{self, Color, Layout, INK, MUTED},
    state::AppState,
    tenant::{self, Tenant, TENANT_COLS},
    views::{Brand, UserView, DEFAULT_PRIMARY},
    AppError,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/phishing/qr", get(page).post(create))
        .route("/phishing/qr/:id/poster.pdf", get(poster))
        .route("/phishing/qr/:id/close", post(close))
}

/// Route publique du scan (hors résolution de l'espace par le domaine).
pub fn public_routes() -> Router<AppState> {
    Router::new().route("/q/:token", get(scan))
}

/// Accroches disponibles : (code, libellé, titre de l'affiche, texte, signature).
pub const LURES: [(&str, &str, &str, &str, &str); 4] = [
    (
        "wifi",
        "Wi-Fi invités",
        "Wi-Fi invités",
        "Connexion rapide et gratuite au réseau sans fil : scannez ce code avec votre téléphone.",
        "Service informatique",
    ),
    (
        "enquete",
        "Enquête de satisfaction",
        "Votre avis compte !",
        "Répondez en 2 minutes à l'enquête sur la vie au bureau et tentez de gagner un bon d'achat de 50 €.",
        "Direction des ressources humaines",
    ),
    (
        "badge",
        "Renouvellement des badges",
        "Badges d'accès : action requise",
        "Pour conserver l'accès aux locaux après le 1er du mois, enregistrez votre badge en scannant ce code.",
        "Services généraux",
    ),
    (
        "parking",
        "Parking",
        "Parking : nouvelle réglementation",
        "Enregistrez votre plaque d'immatriculation avant vendredi pour éviter la mise en fourrière.",
        "Gestion du site",
    ),
];

fn lure(
    code: &str,
) -> Option<&'static (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
)> {
    LURES.iter().find(|l| l.0 == code)
}

// --- Administration ---------------------------------------------------------------

pub struct PosterRow {
    pub id: String,
    pub name: String,
    pub lure_label: String,
    pub location: String,
    pub active: bool,
    pub scans: i64,
    pub last_scan: String,
}

pub struct LureOption {
    pub code: &'static str,
    pub label: &'static str,
}

#[derive(Template)]
#[template(path = "phishing/qr.html")]
struct PageTpl {
    brand: Brand,
    user: Option<UserView>,
    posters: Vec<PosterRow>,
    lures: Vec<LureOption>,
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
    let posters = client
        .query(
            "SELECT p.id, p.name, p.lure, p.location, p.active, count(s.id) AS scans, \
                    COALESCE(to_char(max(s.scanned_at) AT TIME ZONE $2, 'DD/MM/YYYY HH24:MI'), '—') AS last_scan \
             FROM qr_posters p LEFT JOIN qr_scans s ON s.poster_id = p.id \
             WHERE p.tenant_id = $1 GROUP BY p.id ORDER BY p.created_at DESC",
            &[&tenant.id, &state.config.default_timezone],
        )
        .await?
        .iter()
        .map(|r| {
            let code: String = r.get("lure");
            PosterRow {
                id: r.get::<_, Uuid>("id").to_string(),
                name: r.get("name"),
                lure_label: lure(&code)
                    .map(|l| crate::i18n::t_static(&format!("lure.{}.label", l.0)))
                    .unwrap_or("")
                    .to_string(),
                location: r.get("location"),
                active: r.get("active"),
                scans: r.get("scans"),
                last_scan: r.get("last_scan"),
            }
        })
        .collect();
    Ok(PageTpl {
        brand: tenant.brand(),
        user: Some(user.view(tenant)),
        posters,
        lures: LURES
            .iter()
            .map(|l| LureOption {
                code: l.0,
                label: crate::i18n::t_static(&format!("lure.{}.label", l.0)),
            })
            .collect(),
        message,
        error,
    })
}

async fn page(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<PageTpl> {
    require_manager(&user, &state)?;
    page_tpl(&state, &tenant, &user, None, None).await
}

#[derive(Deserialize)]
struct CreateForm {
    name: String,
    lure: String,
    #[serde(default)]
    location: String,
}

async fn create(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Form(form): Form<CreateForm>,
) -> AppResult<PageTpl> {
    require_admin(&user, &state)?;
    let name: String = form.name.trim().chars().take(120).collect();
    let location: String = form.location.trim().chars().take(120).collect();
    if name.is_empty() || lure(&form.lure).is_none() {
        return page_tpl(
            &state,
            &tenant,
            &user,
            None,
            Some(crate::i18n::t("qr.err_required").into()),
        )
        .await;
    }
    let client = state.pool.get().await?;
    let id: Uuid = client
        .query_one(
            "INSERT INTO qr_posters (tenant_id, name, lure, location, token, created_by) \
             VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
            &[
                &tenant.id,
                &name,
                &form.lure,
                &location,
                &new_token(),
                &user.id,
            ],
        )
        .await?
        .get(0);
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "qr.poster_created",
        serde_json::json!({ "poster_id": id, "lure": form.lure }),
    )
    .await;
    page_tpl(
        &state,
        &tenant,
        &user,
        Some(crate::i18n::t1("qr.created", "name", name)),
        None,
    )
    .await
}

async fn close(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> AppResult<PageTpl> {
    require_admin(&user, &state)?;
    let client = state.pool.get().await?;
    let n = client
        .execute(
            "UPDATE qr_posters SET active = FALSE WHERE id = $1 AND tenant_id = $2",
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
        "qr.poster_closed",
        serde_json::json!({ "poster_id": id }),
    )
    .await;
    page_tpl(
        &state,
        &tenant,
        &user,
        Some(crate::i18n::t("qr.closed_msg").into()),
        None,
    )
    .await
}

/// Affiche A4 au format PDF.
async fn poster(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    let client = state.pool.get().await?;
    let row = client
        .query_opt(
            "SELECT lure, token FROM qr_posters WHERE id = $1 AND tenant_id = $2",
            &[&id, &tenant.id],
        )
        .await?
        .ok_or(AppError::NotFound)?;
    let code: String = row.get("lure");
    let token: String = row.get("token");
    let (code, ..) = *lure(&code).ok_or(AppError::NotFound)?;
    let title = crate::i18n::t_static(&format!("lure.{code}.title"));
    let text = crate::i18n::t_static(&format!("lure.{code}.text"));
    let signature = crate::i18n::t_static(&format!("lure.{code}.from"));
    let base = tenant::public_base_url(&state.pool, &state.config, tenant.id).await?;
    let url = format!("{base}/q/{token}");
    let qr = qrcode::QrCode::with_error_correction_level(url.as_bytes(), qrcode::EcLevel::M)
        .map_err(|e| anyhow::anyhow!("QR : {e:?}"))?;
    let width = qr.width();
    let dark: Vec<bool> = qr
        .to_colors()
        .into_iter()
        .map(|c| c == qrcode::Color::Dark)
        .collect();

    // L'affiche ne doit pas porter la marque de l'espace : elle imite une
    // communication interne ordinaire.
    let accent = Color::from_hex(DEFAULT_PRIMARY).unwrap_or(INK);
    let mut l = Layout::new(accent, String::new()).without_footer();
    l.space(40.0);
    l.paragraph(title, 34.0, true, INK);
    l.space(16.0);
    l.paragraph(text, 16.0, false, INK);
    l.space(30.0);
    let size = 300.0;
    let x = (pdf::PAGE_W - size) / 2.0;
    l.qr(x, l.y(), size, width, &dark);
    l.space(size + 30.0);
    l.paragraph(signature, 13.0, true, MUTED);
    let pdf = l.render(title, signature)?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "qr.poster_downloaded",
        serde_json::json!({ "poster_id": id }),
    )
    .await;
    let mut res = pdf.into_response();
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/pdf"),
    );
    h.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment; filename=\"affiche.pdf\""),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(res)
}

// --- Scan -------------------------------------------------------------------------

#[derive(Template)]
#[template(path = "phishing/qr_landing.html")]
struct LandingTpl {
    brand: Brand,
    user: Option<UserView>,
}

async fn scan(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(token): Path<String>,
) -> AppResult<Response> {
    if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::NotFound);
    }
    let client = state.pool.get().await?;
    let row = client
        .query_opt(
            &format!(
                "SELECT p.id, p.active, {TENANT_COLS} FROM qr_posters p \
                 JOIN tenants t ON t.id = p.tenant_id WHERE p.token = $1"
            ),
            &[&token],
        )
        .await?
        .ok_or(AppError::NotFound)?;
    let tenant = Tenant::from_row(&row);
    crate::i18n::adopt(&headers, &tenant.locale);
    if row.get::<_, bool>("active") {
        let id: Uuid = row.get("id");
        client
            .execute("INSERT INTO qr_scans (poster_id) VALUES ($1)", &[&id])
            .await?;
    }
    Ok(LandingTpl {
        brand: tenant.brand(),
        user: None,
    }
    .into_response())
}
