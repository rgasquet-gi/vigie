// SPDX-License-Identifier: Apache-2.0
//! Groupes SCIM 2.0 (RFC 7643, 7644) : le fournisseur d'identité pousse ses
//! groupes et leurs membres ; l'administrateur associe à un groupe un rôle et
//! un service, appliqués à ses membres.
//!
//! Règles : le rôle le plus élevé parmi les groupes d'une personne l'emporte
//! (administrateur, responsable, collaborateur) ; le service est celui du
//! premier groupe qui en porte un (ordre alphabétique). Une personne sans
//! groupe associé garde son rôle et son service. Le dernier administrateur
//! actif n'est jamais rétrogradé.

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::get,
    Extension, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::scim::{
    authorize, error, parse_json, rfc3339, scim, LIST_SCHEMA, MAX_PAGE, PATCH_SCHEMA,
};
use crate::{db, error::AppResult, security::ClientIp, state::AppState, tenant::Tenant};

pub const GROUP_SCHEMA: &str = "urn:ietf:params:scim:schemas:core:2.0:Group";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/admin/scim/groups/:id", axum::routing::post(map_group))
        .route("/scim/v2/Groups", get(list).post(create))
        .route(
            "/scim/v2/Groups/:id",
            get(read).put(replace).patch(patch).delete(remove),
        )
}

macro_rules! guard {
    ($state:expr, $tenant:expr, $headers:expr, $ip:expr) => {
        if let Err(resp) = authorize(&$state, &$tenant, &$headers, &$ip).await? {
            return Ok(resp);
        }
    };
}

fn clean(s: &str, max: usize) -> Option<String> {
    let s: String = s
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect();
    (!s.is_empty()).then_some(s)
}

async fn resource(
    state: &AppState,
    tenant_id: Uuid,
    id: Uuid,
    with_members: bool,
) -> AppResult<Option<Value>> {
    let client = state.pool.get().await?;
    let Some(g) = client
        .query_opt(
            "SELECT id, display_name, external_id, created_at, updated_at FROM scim_groups \
             WHERE id = $1 AND tenant_id = $2",
            &[&id, &tenant_id],
        )
        .await?
    else {
        return Ok(None);
    };
    let mut v = json!({
        "schemas": [GROUP_SCHEMA],
        "id": id.to_string(),
        "displayName": g.get::<_, String>("display_name"),
        "meta": {
            "resourceType": "Group",
            "created": rfc3339(g.get("created_at")),
            "lastModified": rfc3339(g.get("updated_at")),
            "location": format!("/scim/v2/Groups/{id}"),
        }
    });
    if let Some(ext) = g.get::<_, Option<String>>("external_id") {
        v["externalId"] = json!(ext);
    }
    if with_members {
        let members: Vec<Value> = client
            .query(
                "SELECT u.id, u.name FROM scim_group_members m JOIN users u ON u.id = m.user_id \
                 WHERE m.group_id = $1 ORDER BY u.name",
                &[&id],
            )
            .await?
            .iter()
            .map(|r| {
                let uid: Uuid = r.get(0);
                json!({ "value": uid.to_string(), "display": r.get::<_, String>(1), "$ref": format!("/scim/v2/Users/{uid}") })
            })
            .collect();
        v["members"] = json!(members);
    }
    Ok(Some(v))
}

/// Identifiants des membres d'une liste SCIM `[{ "value": "…" }]`.
fn member_ids(v: &Value) -> Vec<Uuid> {
    v.as_array()
        .map(|l| {
            l.iter()
                .filter_map(|m| m["value"].as_str().or_else(|| m.as_str()))
                .filter_map(|s| Uuid::parse_str(s).ok())
                .collect()
        })
        .unwrap_or_default()
}

/// Ajoute des membres (comptes de l'espace uniquement) ; renvoie les comptes touchés.
async fn add_members(
    state: &AppState,
    tenant_id: Uuid,
    group: Uuid,
    ids: &[Uuid],
) -> AppResult<Vec<Uuid>> {
    let client = state.pool.get().await?;
    let rows = client
        .query(
            "INSERT INTO scim_group_members (group_id, user_id) \
             SELECT $1, u.id FROM users u WHERE u.id = ANY($2) AND u.tenant_id = $3 \
             ON CONFLICT DO NOTHING RETURNING user_id",
            &[&group, &ids, &tenant_id],
        )
        .await?;
    Ok(rows.iter().map(|r| r.get(0)).collect())
}

async fn remove_members(
    state: &AppState,
    group: Uuid,
    ids: Option<&[Uuid]>,
) -> AppResult<Vec<Uuid>> {
    let client = state.pool.get().await?;
    let rows = match ids {
        Some(ids) => {
            client
                .query(
                    "DELETE FROM scim_group_members WHERE group_id = $1 AND user_id = ANY($2) RETURNING user_id",
                    &[&group, &ids],
                )
                .await?
        }
        None => {
            client
                .query(
                    "DELETE FROM scim_group_members WHERE group_id = $1 RETURNING user_id",
                    &[&group],
                )
                .await?
        }
    };
    Ok(rows.iter().map(|r| r.get(0)).collect())
}

/// Applique aux comptes le rôle et le service déduits de leurs groupes.
pub async fn recompute(state: &AppState, tenant_id: Uuid, users: &[Uuid]) -> AppResult<()> {
    if users.is_empty() {
        return Ok(());
    }
    let client = state.pool.get().await?;
    let rows = client
        .query(
            "SELECT u.id, u.role, u.department, u.is_active, \
                    (SELECT g.role FROM scim_group_members m JOIN scim_groups g ON g.id = m.group_id \
                     WHERE m.user_id = u.id AND g.role IS NOT NULL \
                     ORDER BY CASE g.role WHEN 'admin' THEN 0 WHEN 'manager' THEN 1 ELSE 2 END LIMIT 1) AS group_role, \
                    (SELECT g.department FROM scim_group_members m JOIN scim_groups g ON g.id = m.group_id \
                     WHERE m.user_id = u.id AND g.department IS NOT NULL ORDER BY g.display_name LIMIT 1) AS group_department \
             FROM users u WHERE u.id = ANY($1) AND u.tenant_id = $2",
            &[&users, &tenant_id],
        )
        .await?;
    for r in rows {
        let id: Uuid = r.get("id");
        let role: String = r.get("role");
        let department: String = r.get("department");
        let new_role = r
            .get::<_, Option<String>>("group_role")
            .unwrap_or_else(|| role.clone());
        let new_department = r
            .get::<_, Option<String>>("group_department")
            .unwrap_or_else(|| department.clone());
        let mut final_role = new_role;
        if role == "admin" && final_role != "admin" && r.get::<_, bool>("is_active") {
            let admins: i64 = client
                .query_one(
                    "SELECT count(*) FROM users WHERE tenant_id = $1 AND role = 'admin' AND is_active",
                    &[&tenant_id],
                )
                .await?
                .get(0);
            if admins <= 1 {
                final_role = role.clone();
            }
        }
        if final_role != role || new_department != department {
            client
                .execute(
                    "UPDATE users SET role = $2, department = $3, updated_at = now() WHERE id = $1",
                    &[&id, &final_role, &new_department],
                )
                .await?;
            if final_role != role {
                // Un changement de rôle ferme les sessions ouvertes.
                client
                    .execute("DELETE FROM sessions WHERE user_id = $1", &[&id])
                    .await?;
            }
            db::audit(
                &state.pool,
                tenant_id,
                Some(id),
                "scim.user_mapped",
                json!({ "role": final_role, "department": new_department }),
            )
            .await;
        }
    }
    Ok(())
}

// --- Opérations -----------------------------------------------------------------

#[derive(Deserialize)]
struct ListQuery {
    filter: Option<String>,
    #[serde(rename = "startIndex")]
    start_index: Option<i64>,
    count: Option<i64>,
    #[serde(rename = "excludedAttributes")]
    excluded: Option<String>,
}

async fn list(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Query(q): Query<ListQuery>,
) -> AppResult<Response> {
    guard!(state, tenant, headers, ip);
    let (column, value) = match q.filter.as_deref().map(str::trim) {
        None | Some("") => (None, None),
        Some(f) => {
            let mut parts = f.splitn(3, ' ');
            let (attr, op, val) = (
                parts.next().unwrap_or(""),
                parts.next().unwrap_or(""),
                parts.next().unwrap_or(""),
            );
            let val = val.trim();
            if !op.eq_ignore_ascii_case("eq")
                || val.len() < 2
                || !val.starts_with('"')
                || !val.ends_with('"')
            {
                return Ok(error(
                    StatusCode::BAD_REQUEST,
                    Some("invalidFilter"),
                    "Filtre non pris en charge.",
                ));
            }
            let col = if attr.eq_ignore_ascii_case("displayName") {
                "display_name"
            } else if attr.eq_ignore_ascii_case("externalId") {
                "external_id"
            } else {
                return Ok(error(
                    StatusCode::BAD_REQUEST,
                    Some("invalidFilter"),
                    "Filtre non pris en charge.",
                ));
            };
            (Some(col), Some(val[1..val.len() - 1].replace("\\\"", "\"")))
        }
    };
    let start = q.start_index.unwrap_or(1).max(1);
    let count = q.count.unwrap_or(100).clamp(0, MAX_PAGE);
    let client = state.pool.get().await?;
    let filter_sql = column.map(|c| format!("AND {c} = $2")).unwrap_or_default();
    let ids: Vec<Uuid> = client
        .query(
            &format!(
                "SELECT id FROM scim_groups WHERE tenant_id = $1 {filter_sql} ORDER BY display_name \
                 LIMIT {count} OFFSET {}",
                start - 1
            ),
            &match &value {
                Some(v) => vec![&tenant.id as &(dyn tokio_postgres::types::ToSql + Sync), v],
                None => vec![&tenant.id as &(dyn tokio_postgres::types::ToSql + Sync)],
            },
        )
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect();
    let total: i64 = client
        .query_one(
            &format!("SELECT count(*) FROM scim_groups WHERE tenant_id = $1 {filter_sql}"),
            &match &value {
                Some(v) => vec![&tenant.id as &(dyn tokio_postgres::types::ToSql + Sync), v],
                None => vec![&tenant.id as &(dyn tokio_postgres::types::ToSql + Sync)],
            },
        )
        .await?
        .get(0);
    let with_members = !q.excluded.as_deref().is_some_and(|e| {
        e.split(',')
            .any(|a| a.trim().eq_ignore_ascii_case("members"))
    });
    let mut resources = Vec::new();
    for id in ids {
        if let Some(v) = resource(&state, tenant.id, id, with_members).await? {
            resources.push(v);
        }
    }
    Ok(scim(
        StatusCode::OK,
        json!({
            "schemas": [LIST_SCHEMA],
            "totalResults": total,
            "startIndex": start,
            "itemsPerPage": resources.len(),
            "Resources": resources,
        }),
    ))
}

async fn create(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    body: Bytes,
) -> AppResult<Response> {
    guard!(state, tenant, headers, ip);
    let v = match parse_json(&body) {
        Ok(v) => v,
        Err(r) => return Ok(r),
    };
    let Some(name) = v["displayName"].as_str().and_then(|s| clean(s, 200)) else {
        return Ok(error(
            StatusCode::BAD_REQUEST,
            Some("invalidValue"),
            "displayName est requis.",
        ));
    };
    let external = v["externalId"].as_str().and_then(|s| clean(s, 255));
    let row = state
        .pool
        .get()
        .await?
        .query_opt(
            "INSERT INTO scim_groups (tenant_id, display_name, external_id) VALUES ($1, $2, $3) \
             ON CONFLICT (tenant_id, display_name) DO NOTHING RETURNING id",
            &[&tenant.id, &name, &external],
        )
        .await?;
    let Some(row) = row else {
        return Ok(error(
            StatusCode::CONFLICT,
            Some("uniqueness"),
            "Un groupe porte déjà ce nom.",
        ));
    };
    let id: Uuid = row.get(0);
    let touched = add_members(&state, tenant.id, id, &member_ids(&v["members"])).await?;
    recompute(&state, tenant.id, &touched).await?;
    db::audit(
        &state.pool,
        tenant.id,
        None,
        "scim.group_created",
        json!({ "group": name }),
    )
    .await;
    let res = resource(&state, tenant.id, id, true)
        .await?
        .unwrap_or_default();
    Ok(scim(StatusCode::CREATED, res))
}

async fn read(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path(id): Path<String>,
) -> AppResult<Response> {
    guard!(state, tenant, headers, ip);
    let Ok(id) = Uuid::parse_str(&id) else {
        return Ok(error(StatusCode::NOT_FOUND, None, "Groupe introuvable."));
    };
    Ok(match resource(&state, tenant.id, id, true).await? {
        Some(v) => scim(StatusCode::OK, v),
        None => error(StatusCode::NOT_FOUND, None, "Groupe introuvable."),
    })
}

async fn exists(state: &AppState, tenant_id: Uuid, id: &str) -> AppResult<Option<Uuid>> {
    let Ok(id) = Uuid::parse_str(id) else {
        return Ok(None);
    };
    Ok(state
        .pool
        .get()
        .await?
        .query_opt(
            "SELECT id FROM scim_groups WHERE id = $1 AND tenant_id = $2",
            &[&id, &tenant_id],
        )
        .await?
        .map(|r| r.get(0)))
}

async fn rename(state: &AppState, id: Uuid, name: Option<String>) -> AppResult<()> {
    if let Some(name) = name {
        state
            .pool
            .get()
            .await?
            .execute(
                "UPDATE scim_groups SET display_name = $2, updated_at = now() WHERE id = $1",
                &[&id, &name],
            )
            .await?;
    }
    Ok(())
}

async fn replace(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<Response> {
    guard!(state, tenant, headers, ip);
    let Some(id) = exists(&state, tenant.id, &id).await? else {
        return Ok(error(StatusCode::NOT_FOUND, None, "Groupe introuvable."));
    };
    let v = match parse_json(&body) {
        Ok(v) => v,
        Err(r) => return Ok(r),
    };
    rename(
        &state,
        id,
        v["displayName"].as_str().and_then(|s| clean(s, 200)),
    )
    .await?;
    let mut touched = remove_members(&state, id, None).await?;
    touched.extend(add_members(&state, tenant.id, id, &member_ids(&v["members"])).await?);
    recompute(&state, tenant.id, &touched).await?;
    let res = resource(&state, tenant.id, id, true)
        .await?
        .unwrap_or_default();
    Ok(scim(StatusCode::OK, res))
}

/// `members[value eq "…"]` → l'identifiant.
fn member_in_path(path: &str) -> Option<Uuid> {
    let inner = path.strip_prefix("members[")?.strip_suffix(']')?;
    let value = inner
        .trim()
        .strip_prefix("value")?
        .trim()
        .strip_prefix("eq")?
        .trim();
    Uuid::parse_str(value.trim_matches('"')).ok()
}

async fn patch(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<Response> {
    guard!(state, tenant, headers, ip);
    let Some(id) = exists(&state, tenant.id, &id).await? else {
        return Ok(error(StatusCode::NOT_FOUND, None, "Groupe introuvable."));
    };
    let v = match parse_json(&body) {
        Ok(v) => v,
        Err(r) => return Ok(r),
    };
    let ok_schema = v["schemas"]
        .as_array()
        .is_some_and(|s| s.iter().any(|x| x.as_str() == Some(PATCH_SCHEMA)));
    let Some(ops) = v["Operations"]
        .as_array()
        .filter(|o| ok_schema && !o.is_empty())
    else {
        return Ok(error(
            StatusCode::BAD_REQUEST,
            Some("invalidSyntax"),
            "Opérations PATCH attendues.",
        ));
    };
    let mut touched = Vec::new();
    for op in ops {
        let kind = op["op"].as_str().unwrap_or("").to_ascii_lowercase();
        let path = op["path"].as_str().unwrap_or("");
        let value = &op["value"];
        match (kind.as_str(), path) {
            ("add", "members") => {
                touched.extend(add_members(&state, tenant.id, id, &member_ids(value)).await?)
            }
            ("remove", "members") if value.is_array() => {
                touched.extend(remove_members(&state, id, Some(&member_ids(value))).await?)
            }
            ("remove", "members") => touched.extend(remove_members(&state, id, None).await?),
            ("remove", p) if member_in_path(p).is_some() => {
                let uid = member_in_path(p).unwrap_or_default();
                touched.extend(remove_members(&state, id, Some(&[uid])).await?)
            }
            ("replace", "members") => {
                touched.extend(remove_members(&state, id, None).await?);
                touched.extend(add_members(&state, tenant.id, id, &member_ids(value)).await?);
            }
            ("replace", "displayName") => {
                rename(&state, id, value.as_str().and_then(|s| clean(s, 200))).await?
            }
            // Forme d'Entra ID : remplacement sans chemin, valeur objet.
            ("replace", "") => {
                rename(
                    &state,
                    id,
                    value["displayName"].as_str().and_then(|s| clean(s, 200)),
                )
                .await?;
                if value.get("members").is_some() {
                    touched.extend(remove_members(&state, id, None).await?);
                    touched.extend(
                        add_members(&state, tenant.id, id, &member_ids(&value["members"])).await?,
                    );
                }
            }
            ("replace", "externalId") => {
                state
                    .pool
                    .get()
                    .await?
                    .execute(
                        "UPDATE scim_groups SET external_id = $2, updated_at = now() WHERE id = $1",
                        &[&id, &value.as_str().and_then(|s| clean(s, 255))],
                    )
                    .await?;
            }
            _ => {}
        }
    }
    state
        .pool
        .get()
        .await?
        .execute(
            "UPDATE scim_groups SET updated_at = now() WHERE id = $1",
            &[&id],
        )
        .await?;
    touched.sort();
    touched.dedup();
    recompute(&state, tenant.id, &touched).await?;
    let res = resource(&state, tenant.id, id, true)
        .await?
        .unwrap_or_default();
    Ok(scim(StatusCode::OK, res))
}

async fn remove(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path(id): Path<String>,
) -> AppResult<Response> {
    guard!(state, tenant, headers, ip);
    let Some(id) = exists(&state, tenant.id, &id).await? else {
        return Ok(error(StatusCode::NOT_FOUND, None, "Groupe introuvable."));
    };
    let touched = remove_members(&state, id, None).await?;
    state
        .pool
        .get()
        .await?
        .execute("DELETE FROM scim_groups WHERE id = $1", &[&id])
        .await?;
    recompute(&state, tenant.id, &touched).await?;
    Ok(axum::response::IntoResponse::into_response(
        StatusCode::NO_CONTENT,
    ))
}

// --- Associations (administration) ---------------------------------------------------

/// Groupe et son association, pour la page SSO.
pub struct GroupRow {
    pub id: String,
    pub name: String,
    pub members: i64,
    pub role: String,
    pub department: String,
}

pub async fn list_for_admin(state: &AppState, tenant_id: Uuid) -> AppResult<Vec<GroupRow>> {
    Ok(state
        .pool
        .get()
        .await?
        .query(
            "SELECT g.id, g.display_name, COALESCE(g.role, '') AS role, COALESCE(g.department, '') AS department, \
                    (SELECT count(*) FROM scim_group_members m WHERE m.group_id = g.id) AS members \
             FROM scim_groups g WHERE g.tenant_id = $1 ORDER BY g.display_name",
            &[&tenant_id],
        )
        .await?
        .iter()
        .map(|r| GroupRow {
            id: r.get::<_, Uuid>("id").to_string(),
            name: r.get("display_name"),
            members: r.get("members"),
            role: r.get("role"),
            department: r.get("department"),
        })
        .collect())
}

#[derive(Deserialize)]
struct MapForm {
    #[serde(default)]
    role: String,
    #[serde(default)]
    department: String,
}

async fn map_group(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: crate::auth::CurrentUser,
    Path(id): Path<Uuid>,
    axum::Form(form): axum::Form<MapForm>,
) -> AppResult<axum::response::Response> {
    crate::auth::require_admin(&user, &state)?;
    let role = match form.role.as_str() {
        "" => None,
        r @ ("admin" | "manager" | "learner") => Some(r.to_string()),
        _ => return Err(crate::AppError::BadRequest("Rôle invalide.".into())),
    };
    let department = clean(&form.department, 100);
    let client = state.pool.get().await?;
    let n = client
        .execute(
            "UPDATE scim_groups SET role = $3, department = $4, updated_at = now() WHERE id = $1 AND tenant_id = $2",
            &[&id, &tenant.id, &role, &department],
        )
        .await?;
    if n == 0 {
        return Err(crate::AppError::NotFound);
    }
    let members: Vec<Uuid> = client
        .query(
            "SELECT user_id FROM scim_group_members WHERE group_id = $1",
            &[&id],
        )
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect();
    recompute(&state, tenant.id, &members).await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "admin.scim_group_mapped",
        json!({ "group": id, "role": role, "department": department }),
    )
    .await;
    Ok(axum::response::IntoResponse::into_response(
        axum::response::Redirect::to("/admin/sso#h-groups"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_and_members() {
        let u = Uuid::new_v4();
        assert_eq!(
            member_in_path(&format!("members[value eq \"{u}\"]")),
            Some(u)
        );
        assert_eq!(member_in_path("members"), None);
        let v = json!([{ "value": u.to_string() }, { "value": "pas-un-uuid" }]);
        assert_eq!(member_ids(&v), vec![u]);
    }
}
