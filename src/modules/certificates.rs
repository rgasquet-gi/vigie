// SPDX-License-Identifier: Apache-2.0
//! Certificats de fin de parcours et saisons de défis.
//!
//! - Une personne qui a validé tous les modules de son espace télécharge un
//!   certificat PDF. Il porte un code de vérification : la page publique
//!   `/certificat/<code>` confirme qu'il a bien été délivré (nom, organisation,
//!   date), sans rien révéler d'autre.
//! - Une saison borne le défi des services dans le temps : le classement ne
//!   compte que les points gagnés pendant la saison, ce qui relance l'intérêt.

use askama::Template;
use axum::{
    extract::{Path, State},
    http::{header, HeaderValue},
    response::{IntoResponse, Response},
    routing::{get, post},
    Extension, Form, Router,
};
use rand::Rng;
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    auth::{require_admin, CurrentUser},
    db,
    error::AppResult,
    modules::gamification,
    report::pdf::{self, Color, Layout, INK, MUTED},
    state::AppState,
    tenant::{self, Tenant, TENANT_COLS},
    views::{Brand, UserView, DEFAULT_PRIMARY},
    AppError,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/progression/certificate.pdf", get(certificate_pdf))
        .route("/admin/seasons", post(season_create))
        .route("/admin/seasons/:id/delete", post(season_delete))
}

pub fn public_routes() -> Router<AppState> {
    Router::new().route("/certificat/:code", get(verify))
}

/// Alphabet sans caractères ambigus (ni 0/O, ni 1/I/L).
const ALPHABET: &[u8] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";

fn new_code() -> String {
    let mut rng = rand::rngs::OsRng;
    let raw: String = (0..16)
        .map(|_| ALPHABET[rng.gen_range(0..ALPHABET.len())] as char)
        .collect();
    format!(
        "{}-{}-{}-{}",
        &raw[0..4],
        &raw[4..8],
        &raw[8..12],
        &raw[12..16]
    )
}

fn valid_code(code: &str) -> bool {
    code.len() == 19
        && code
            .split('-')
            .all(|g| g.len() == 4 && g.bytes().all(|b| ALPHABET.contains(&b)))
}

/// Nombre de modules visibles et validés par la personne.
pub async fn progress(state: &AppState, tenant_id: Uuid, user_id: Uuid) -> AppResult<(i64, i64)> {
    let client = state.pool.get().await?;
    let r = client
        .query_one(
            "SELECT count(*) AS total, \
                    count(*) FILTER (WHERE EXISTS (SELECT 1 FROM course_progress p WHERE p.course_id = c.id \
                                     AND p.user_id = $2 AND p.completed_at IS NOT NULL)) AS done \
             FROM courses c WHERE c.published AND course_visible(c.tenant_id, c.id, $1)",
            &[&tenant_id, &user_id],
        )
        .await?;
    Ok((r.get("done"), r.get("total")))
}

async fn certificate_pdf(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<Response> {
    let (done, total) = progress(&state, tenant.id, user.id).await?;
    if total == 0 || done < total {
        return Err(AppError::BadRequest(format!(
            "Le certificat est délivré une fois tous les modules validés ({done} sur {total} pour l'instant)."
        )));
    }
    // Un certificat par étape franchie : réutilisé tant que le parcours n'a pas grandi.
    let client = state.pool.get().await?;
    let existing = client
        .query_opt(
            "SELECT code, to_char(issued_at AT TIME ZONE $3, 'DD/MM/YYYY') AS day FROM certificates \
             WHERE user_id = $1 AND tenant_id = $2 AND modules = $4 ORDER BY issued_at DESC LIMIT 1",
            &[&user.id, &tenant.id, &state.config.default_timezone, &(total as i32)],
        )
        .await?;
    let (code, day) = match existing {
        Some(r) => (r.get::<_, String>(0), r.get::<_, String>(1)),
        None => {
            let code = new_code();
            let r = client
                .query_one(
                    "INSERT INTO certificates (tenant_id, user_id, code, modules) VALUES ($1, $2, $3, $4) \
                     RETURNING to_char(issued_at AT TIME ZONE $5, 'DD/MM/YYYY')",
                    &[&tenant.id, &user.id, &code, &(total as i32), &state.config.default_timezone],
                )
                .await?;
            db::audit(
                &state.pool,
                tenant.id,
                Some(user.id),
                "certificate.issued",
                serde_json::json!({ "code": code, "modules": total }),
            )
            .await;
            (code, r.get(0))
        }
    };
    let points = gamification::total_points(&state.pool, user.id).await?;
    let grade = gamification::level(points).name;
    let base = tenant::public_base_url(&state.pool, &state.config, tenant.id).await?;
    let accent = Color::from_hex(&tenant.primary_color)
        .or_else(|| Color::from_hex(DEFAULT_PRIMARY))
        .unwrap_or(INK);

    let mut l = Layout::new(accent, String::new()).without_footer();
    l.rect(pdf::MARGIN, l.y(), pdf::CONTENT_W, 8.0, accent);
    l.space(70.0);
    l.paragraph(&tenant.name, 14.0, true, MUTED);
    l.space(10.0);
    l.paragraph(
        "Certificat de sensibilisation à la cybersécurité",
        28.0,
        true,
        INK,
    );
    l.space(36.0);
    l.paragraph("décerné à", 13.0, false, MUTED);
    l.space(4.0);
    l.paragraph(&user.name, 26.0, true, INK);
    l.space(24.0);
    l.paragraph(
        &format!(
            "pour avoir validé les {total} modules du parcours de sensibilisation de {}, chacun conclu par un quiz réussi à 80 % au moins.",
            tenant.name
        ),
        13.0,
        false,
        INK,
    );
    l.space(10.0);
    l.paragraph(
        &format!("Grade atteint : {grade}. Délivré le {day}."),
        13.0,
        false,
        INK,
    );
    l.space(220.0);
    l.rect(pdf::MARGIN, l.y(), pdf::CONTENT_W, 0.5, MUTED);
    l.space(8.0);
    l.paragraph(
        &format!(
            "Code de vérification : {code}. Authenticité vérifiable sur {base}/certificat/{code}"
        ),
        9.5,
        false,
        MUTED,
    );
    let pdf = l.render(
        "Certificat de sensibilisation à la cybersécurité",
        &tenant.name,
    )?;
    let mut res = pdf.into_response();
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/pdf"),
    );
    h.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment; filename=\"certificat-cybersecurite.pdf\""),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(res)
}

#[derive(Template)]
#[template(path = "certificate_verify.html")]
struct VerifyTpl {
    brand: Brand,
    user: Option<UserView>,
    found: Option<(String, String, i32)>,
}

/// Vérification publique : confirme seulement nom, organisation, date et nombre de modules.
async fn verify(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(code): Path<String>,
) -> AppResult<Response> {
    let code = code.trim().to_uppercase();
    if !valid_code(&code) {
        return Err(AppError::NotFound);
    }
    let client = state.pool.get().await?;
    let row = client
        .query_opt(
            &format!(
                "SELECT u.name AS holder, c.modules, to_char(c.issued_at AT TIME ZONE $2, 'DD/MM/YYYY') AS day, {TENANT_COLS} \
                 FROM certificates c JOIN users u ON u.id = c.user_id JOIN tenants t ON t.id = c.tenant_id \
                 WHERE c.code = $1"
            ),
            &[&code, &state.config.default_timezone],
        )
        .await?;
    let Some(r) = row else {
        return Ok((
            axum::http::StatusCode::NOT_FOUND,
            VerifyTpl {
                brand: Brand {
                    name: "Vigie".into(),
                    logo_url: None,
                    primary_color: DEFAULT_PRIMARY.into(),
                    accent_color: DEFAULT_PRIMARY.into(),
                    support_email: None,
                },
                user: None,
                found: None,
            },
        )
            .into_response());
    };
    let tenant = Tenant::from_row(&r);
    crate::i18n::adopt(&headers, &tenant.locale);
    Ok(VerifyTpl {
        brand: tenant.brand(),
        user: None,
        found: Some((r.get("holder"), r.get("day"), r.get("modules"))),
    }
    .into_response())
}

// --- Saisons ----------------------------------------------------------------------

pub struct SeasonRow {
    pub id: String,
    pub name: String,
    pub period: String,
    pub current: bool,
    pub winner: Option<String>,
}

/// Saison en cours : (nom, date de fin, jours restants).
pub async fn current(
    state: &AppState,
    tenant_id: Uuid,
) -> AppResult<Option<(String, String, i32)>> {
    let client = state.pool.get().await?;
    let today = "(now() AT TIME ZONE $2)::date";
    Ok(client
        .query_opt(
            &format!(
                "SELECT name, to_char(ends_on, 'DD/MM/YYYY'), (ends_on - {today})::int + 1 FROM seasons \
                 WHERE tenant_id = $1 AND {today} BETWEEN starts_on AND ends_on ORDER BY starts_on LIMIT 1"
            ),
            &[&tenant_id, &state.config.default_timezone],
        )
        .await?
        .map(|r| (r.get(0), r.get(1), r.get(2))))
}

/// Saisons de l'espace, avec le service vainqueur des saisons terminées
/// (moyenne de points par personne, services d'au moins 3 personnes).
pub async fn list(state: &AppState, tenant_id: Uuid) -> AppResult<Vec<SeasonRow>> {
    let client = state.pool.get().await?;
    Ok(client
        .query(
            "SELECT s.id, s.name, to_char(s.starts_on, 'DD/MM/YYYY') || ' au ' || to_char(s.ends_on, 'DD/MM/YYYY') AS period, \
                    (now() AT TIME ZONE $2)::date BETWEEN s.starts_on AND s.ends_on AS current, \
                    CASE WHEN s.ends_on < (now() AT TIME ZONE $2)::date THEN ( \
                      SELECT u.department FROM users u LEFT JOIN user_points p ON p.user_id = u.id \
                        AND (p.created_at AT TIME ZONE $2)::date BETWEEN s.starts_on AND s.ends_on \
                      WHERE u.tenant_id = $1 AND u.is_active GROUP BY u.department \
                      HAVING count(DISTINCT u.id) >= 3 AND COALESCE(sum(p.points), 0) > 0 \
                      ORDER BY COALESCE(sum(p.points), 0)::float8 / count(DISTINCT u.id) DESC LIMIT 1) END AS winner \
             FROM seasons s WHERE s.tenant_id = $1 ORDER BY s.starts_on DESC",
            &[&tenant_id, &state.config.default_timezone],
        )
        .await?
        .iter()
        .map(|r| SeasonRow {
            id: r.get::<_, Uuid>("id").to_string(),
            name: r.get("name"),
            period: r.get("period"),
            current: r.get("current"),
            winner: r.get("winner"),
        })
        .collect())
}

#[derive(Deserialize)]
struct SeasonForm {
    name: String,
    starts_on: String,
    ends_on: String,
}

fn valid_date(d: &str) -> bool {
    d.len() == 10
        && d.as_bytes()[4] == b'-'
        && d.as_bytes()[7] == b'-'
        && d.bytes().filter(u8::is_ascii_digit).count() == 8
}

async fn season_create(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Form(form): Form<SeasonForm>,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    let name: String = form.name.trim().chars().take(80).collect();
    if name.is_empty() || !valid_date(&form.starts_on) || !valid_date(&form.ends_on) {
        return Err(AppError::BadRequest("Nom et dates requis.".into()));
    }
    let client = state.pool.get().await?;
    // Pas de chevauchement : une seule saison à la fois.
    let inserted = client
        .query_opt(
            "INSERT INTO seasons (tenant_id, name, starts_on, ends_on) \
             SELECT $1, $2, $3::text::date, $4::text::date \
             WHERE $4::text::date >= $3::text::date AND NOT EXISTS ( \
               SELECT 1 FROM seasons s WHERE s.tenant_id = $1 \
               AND daterange(s.starts_on, s.ends_on, '[]') && daterange($3::text::date, $4::text::date, '[]')) \
             RETURNING id",
            &[&tenant.id, &name, &form.starts_on, &form.ends_on],
        )
        .await
        .map_err(|_| AppError::BadRequest("Dates invalides.".into()))?;
    if inserted.is_none() {
        return Err(AppError::BadRequest(
            "Dates invalides, ou chevauchement avec une autre saison.".into(),
        ));
    }
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "season.created",
        serde_json::json!({ "name": name }),
    )
    .await;
    Ok(axum::response::Redirect::to("/admin/assignments").into_response())
}

async fn season_delete(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    let client = state.pool.get().await?;
    let n = client
        .execute(
            "DELETE FROM seasons WHERE id = $1 AND tenant_id = $2",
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
        "season.deleted",
        serde_json::json!({ "season_id": id }),
    )
    .await;
    Ok(axum::response::Redirect::to("/admin/assignments").into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes() {
        let c = new_code();
        assert!(valid_code(&c), "{c}");
        assert_ne!(new_code(), c);
        assert!(!valid_code("ABCD-EFGH-IJKL-MNOP")); // I, L, O exclus
        assert!(!valid_code("abcd"));
    }

    #[test]
    fn dates() {
        assert!(valid_date("2027-01-31"));
        assert!(!valid_date("31/01/2027"));
        assert!(!valid_date("2027-1-31"));
    }
}
