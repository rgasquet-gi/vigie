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
            AppError::Forbidden => (StatusCode::FORBIDDEN, "Accès refusé.".to_string()),
            AppError::NotFound => (StatusCode::NOT_FOUND, "Page introuvable.".to_string()),
            AppError::TenantNotFound => (
                StatusCode::NOT_FOUND,
                "Aucun espace n'est configuré pour ce domaine.".to_string(),
            ),
            AppError::BadRequest(msg) => (StatusCode::BAD_REQUEST, msg),
            AppError::Internal(err) => {
                tracing::error!(error = ?err, "erreur interne");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Une erreur interne est survenue.".to_string(),
                )
            }
        };
        let body = format!(
            "<!doctype html><html lang=\"fr\"><head><meta charset=\"utf-8\"><title>{code}</title>\
             <link rel=\"stylesheet\" href=\"/static/css/app.css\"></head>\
             <body><main class=\"container narrow\"><div class=\"card\"><h1>{code}</h1><p>{msg}</p>\
             <p><a href=\"/\">Retour à l'accueil</a></p></div></main></body></html>",
            code = status.as_u16(),
            msg = html_escape(&message),
        );
        (status, Html(body)).into_response()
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
