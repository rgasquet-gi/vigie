// SPDX-License-Identifier: Apache-2.0
//! Boîte à outils : guides, procédures, ressources externes et outils
//! d'auto-diagnostic exécutés entièrement dans le navigateur.

use askama::Template;
use axum::{
    extract::{Path, State},
    routing::get,
    Extension, Router,
};
use uuid::Uuid;

use crate::{
    auth::CurrentUser,
    error::AppResult,
    state::AppState,
    tenant::Tenant,
    views::{Brand, UserView},
    AppError,
};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/toolkit", get(list))
        .route("/toolkit/tools/password", get(tool_password))
        .route("/toolkit/tools/url", get(tool_url))
        .route("/toolkit/:id", get(resource))
}

pub struct ResourceCard {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub external_url: Option<String>,
}

pub struct CategoryGroup {
    pub name: String,
    pub items: Vec<ResourceCard>,
}

#[derive(Template)]
#[template(path = "toolkit/list.html")]
struct ListTpl {
    brand: Brand,
    user: Option<UserView>,
    groups: Vec<CategoryGroup>,
}

#[derive(Template)]
#[template(path = "toolkit/resource.html")]
struct ResourceTpl {
    brand: Brand,
    user: Option<UserView>,
    category: String,
    title: String,
    summary: String,
    body_html: String,
    external_url: Option<String>,
}

#[derive(Template)]
#[template(path = "toolkit/tool_password.html")]
struct PasswordToolTpl {
    brand: Brand,
    user: Option<UserView>,
}

#[derive(Template)]
#[template(path = "toolkit/tool_url.html")]
struct UrlToolTpl {
    brand: Brand,
    user: Option<UserView>,
}

async fn list(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<ListTpl> {
    let client = state.pool.get().await?;
    let rows = client
        .query(
            "SELECT id, category, title, summary, external_url FROM toolkit_resources \
             WHERE tenant_id IS NULL OR tenant_id = $1 ORDER BY category, position, title",
            &[&tenant.id],
        )
        .await?;
    let mut groups: Vec<CategoryGroup> = Vec::new();
    for r in &rows {
        let category: String = r.get("category");
        let card = ResourceCard {
            id: r.get::<_, Uuid>("id").to_string(),
            title: crate::i18n::content(r.get("title")),
            summary: crate::i18n::content(r.get("summary")),
            external_url: r.get("external_url"),
        };
        match groups.last_mut() {
            Some(g) if g.name == category => g.items.push(card),
            _ => groups.push(CategoryGroup {
                name: category,
                items: vec![card],
            }),
        }
    }
    Ok(ListTpl {
        brand: tenant.brand(),
        user: Some(user.view(&tenant)),
        groups,
    })
}

async fn resource(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<Uuid>,
) -> AppResult<ResourceTpl> {
    let client = state.pool.get().await?;
    let r = client
        .query_opt(
            "SELECT category, title, summary, body_html, external_url FROM toolkit_resources \
             WHERE id = $1 AND (tenant_id IS NULL OR tenant_id = $2)",
            &[&id, &tenant.id],
        )
        .await?
        .ok_or(AppError::NotFound)?;
    Ok(ResourceTpl {
        brand: tenant.brand(),
        user: Some(user.view(&tenant)),
        category: r.get("category"),
        title: crate::i18n::content(r.get("title")),
        summary: crate::i18n::content(r.get("summary")),
        body_html: crate::i18n::content(r.get("body_html")),
        external_url: r.get("external_url"),
    })
}

async fn tool_password(Extension(tenant): Extension<Tenant>, user: CurrentUser) -> PasswordToolTpl {
    PasswordToolTpl {
        brand: tenant.brand(),
        user: Some(user.view(&tenant)),
    }
}

async fn tool_url(Extension(tenant): Extension<Tenant>, user: CurrentUser) -> UrlToolTpl {
    UrlToolTpl {
        brand: tenant.brand(),
        user: Some(user.view(&tenant)),
    }
}
