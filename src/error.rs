// SPDX-License-Identifier: Apache-2.0
//! Erreur applicative unique, convertie en réponse HTTP.

use axum::{
    http::StatusCode,
    response::{Html, IntoResponse, Redirect, Response},
};

#[derive(Debug)]
pub enum AppError {
    /// Pas de session valide : redirection vers la connexion.
    Unauthorized,
    /// Session ouverte mais second facteur non encore vérifié.
    MfaChallenge,
    /// Rôle privilégié sans MFA activée : redirection vers l'enrôlement.
    MfaRequired,
    Forbidden,
    NotFound,
    TenantNotFound,
    BadRequest(String),
    Internal(anyhow::Error),
}

impl<E: Into<anyhow::Error>> From<E> for AppError {
    fn from(err: E) -> Self {
        AppError::Internal(err.into())
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            AppError::Unauthorized => return Redirect::to("/login").into_response(),
            AppError::MfaChallenge => return Redirect::to("/login/mfa").into_response(),
            AppError::MfaRequired => return Redirect::to("/account/mfa").into_response(),
            AppError::Forbidden => (
                StatusCode::FORBIDDEN,
                crate::i18n::t("error.forbidden").to_string(),
            ),
            AppError::NotFound => (
                StatusCode::NOT_FOUND,
                crate::i18n::t("error.not_found").to_string(),
            ),
            AppError::TenantNotFound => (
                StatusCode::NOT_FOUND,
                crate::i18n::t("error.no_tenant").to_string(),
            ),
            AppError::BadRequest(msg) => (StatusCode::BAD_REQUEST, msg),
            AppError::Internal(ref err) if seat_limit_of(err).is_some() => (
                StatusCode::CONFLICT,
                format!(
                    "Nombre maximal de comptes actifs atteint pour votre offre ({}). \
                     Désactivez des comptes ou contactez votre fournisseur.",
                    seat_limit_of(err).unwrap_or_default()
                ),
            ),
            AppError::Internal(err) => {
                tracing::error!(error = ?err, "erreur interne");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    crate::i18n::t("error.internal").to_string(),
                )
            }
        };
        let body = format!(
            "<!doctype html><html lang=\"{lang}\"><head><meta charset=\"utf-8\"><title>{code}</title>\
             <link rel=\"stylesheet\" href=\"/static/css/app.css\"></head>\
             <body><main class=\"page narrow\"><div class=\"panel\"><h1>{code}</h1><p>{msg}</p>\
             <p><a href=\"/\">{home}</a></p></div></main></body></html>",
            code = status.as_u16(),
            msg = html_escape(&message),
            lang = crate::i18n::current(),
            home = html_escape(crate::i18n::t("nav.back_home")),
        );
        (status, Html(body)).into_response()
    }
}

/// Plafond de sièges dépassé (déclencheur `users_check_seats`) : renvoie le plafond.
pub fn seat_limit_of(err: &anyhow::Error) -> Option<String> {
    err.chain().find_map(|e| {
        let db = e.downcast_ref::<tokio_postgres::Error>()?.as_db_error()?;
        (db.message() == "vigie:seat_limit").then(|| db.detail().unwrap_or_default().to_string())
    })
}

impl AppError {
    /// Plafond de sièges dépassé.
    pub fn seat_limit(&self) -> Option<String> {
        match self {
            AppError::Internal(e) => seat_limit_of(e),
            _ => None,
        }
    }
}

pub fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub type AppResult<T> = Result<T, AppError>;
