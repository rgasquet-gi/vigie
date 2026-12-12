// SPDX-License-Identifier: Apache-2.0
//! Types partagés par les gabarits et page d'accueil.

use askama::Template;
use axum::{extract::State, Extension};

use crate::{auth::CurrentUser, state::AppState, tenant::Tenant};

/// Thème de marque blanche injecté dans chaque page.
#[derive(Clone, Debug)]
pub struct Brand {
    pub name: String,
    pub logo_url: Option<String>,
    pub primary_color: String,
    pub accent_color: String,
    pub support_email: Option<String>,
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
}

pub async fn home(
    State(_state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> HomeTpl {
    HomeTpl {
        brand: tenant.brand(),
        mfa_warning: user.is_manager_or_admin() && !user.totp_enabled,
        user: Some(user.view(&tenant)),
    }
}
