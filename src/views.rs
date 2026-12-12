// SPDX-License-Identifier: Apache-2.0
//! Types partagés par les gabarits et page d'accueil.

use askama::Template;
use axum::{
    extract::State,
    http::header,
    response::{IntoResponse, Response},
    Extension,
};

use crate::{
    auth::CurrentUser,
    error::AppResult,
    modules::{
        gamification,
        training::{self, CourseCard},
    },
    state::AppState,
    tenant::{is_hex_color, Tenant},
};

/// Thème de marque blanche injecté dans chaque page.
#[derive(Clone, Debug)]
pub struct Brand {
    pub name: String,
    pub logo_url: Option<String>,
    pub primary_color: String,
    pub accent_color: String,
    pub support_email: Option<String>,
}

impl Brand {
    /// Initiale affichée quand l'espace n'a pas de logo.
    pub fn initial(&self) -> String {
        self.name
            .trim()
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "V".into())
    }
}

/// Vue de l'utilisateur connecté pour les gabarits.
#[derive(Clone, Debug)]
pub struct UserView {
    pub name: String,
    pub email: String,
    pub role_label: String,
    pub is_admin: bool,
    pub is_manager: bool,
    pub is_reseller_admin: bool,
}

#[derive(Template)]
#[template(path = "home.html")]
pub struct HomeTpl {
    pub brand: Brand,
    pub user: Option<UserView>,
    pub mfa_warning: bool,
    pub department: String,
    pub courses: Vec<CourseCard>,
    pub completed: usize,
    pub next: Option<CourseCard>,
    pub points: i64,
    pub level: gamification::Level,
}

pub async fn home(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<HomeTpl> {
    let courses = training::course_cards(&state, &tenant, &user).await?;
    let completed = courses.iter().filter(|c| c.done).count();
    let next = courses.iter().find(|c| !c.done).cloned();
    let points = gamification::total_points(&state.pool, user.id).await?;
    Ok(HomeTpl {
        level: gamification::level(points),
        points,
        brand: tenant.brand(),
        mfa_warning: user.is_manager_or_admin() && !user.totp_enabled,
        department: user.department.clone(),
        user: Some(user.view(&tenant)),
        courses,
        completed,
        next,
    })
}

/// Couleurs de l'espace, servies en feuille de style : aucun style en ligne
/// dans les pages, ce qui autorise une politique CSP stricte.
pub async fn brand_css(Extension(tenant): Extension<Tenant>) -> Response {
    let pick = |c: &str, fallback: &'static str| {
        if is_hex_color(c) {
            c.to_string()
        } else {
            fallback.to_string()
        }
    };
    let css = format!(
        ":root{{--primary:{};--accent:{};}}\n",
        pick(&tenant.primary_color, "#1F4FA0"),
        pick(&tenant.accent_color, "#0E9F6E")
    );
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        css,
    )
        .into_response()
}
