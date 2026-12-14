// SPDX-License-Identifier: Apache-2.0
//! Provisionnement SCIM 2.0 (RFC 7643, RFC 7644) : l'annuaire de l'entreprise
//! (Entra ID, Okta, Google, Keycloak…) crée, met à jour et désactive les
//! comptes de l'espace.
//!
//! - Authentification par jeton porteur propre à l'espace (empreinte seule en base).
//! - Ressource `User` uniquement ; pas de groupes.
//! - L'annuaire ne fixe jamais le rôle : un compte créé est collaborateur, et
//!   seul un administrateur Vigie peut promouvoir. Une compromission de
//!   l'annuaire ne donne donc pas d'accès administrateur.
//! - `DELETE` désactive le compte (l'historique de formation est conservé).

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Extension, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{
    auth::session::hash_token, db, error::AppResult, security::throttle, security::ClientIp,
    state::AppState, tenant::Tenant,
};

const USER_SCHEMA: &str = "urn:ietf:params:scim:schemas:core:2.0:User";
const ENTERPRISE_SCHEMA: &str = "urn:ietf:params:scim:schemas:extension:enterprise:2.0:User";
pub(crate) const LIST_SCHEMA: &str = "urn:ietf:params:scim:api:messages:2.0:ListResponse";
const ERROR_SCHEMA: &str = "urn:ietf:params:scim:api:messages:2.0:Error";
pub(crate) const PATCH_SCHEMA: &str = "urn:ietf:params:scim:api:messages:2.0:PatchOp";
pub(crate) const MAX_PAGE: i64 = 200;
const MAX_AUTH_FAILURES_PER_IP: i64 = 30;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/scim/v2/ServiceProviderConfig",
            get(service_provider_config),
        )
        .route("/scim/v2/ResourceTypes", get(resource_types))
        .route("/scim/v2/Schemas", get(schemas))
        .route("/scim/v2/Users", get(list_users).post(create_user))
        .route(
            "/scim/v2/Users/:id",
            get(get_user)
                .put(replace_user)
                .patch(patch_user)
                .delete(delete_user),
        )
        .merge(super::scim_groups::routes())
}

// --- Réponses ---------------------------------------------------------------

pub(crate) fn scim(status: StatusCode, body: Value) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/scim+json")],
        body.to_string(),
    )
        .into_response()
}

pub(crate) fn error(status: StatusCode, scim_type: Option<&str>, detail: &str) -> Response {
    let mut body = json!({
        "schemas": [ERROR_SCHEMA],
        "status": status.as_u16().to_string(),
        "detail": detail,
    });
    if let Some(t) = scim_type {
        body["scimType"] = json!(t);
    }
    scim(status, body)
}

// --- Authentification ---------------------------------------------------------

/// Contrôle le jeton porteur ; `Err` contient la réponse d'erreur à renvoyer.
pub(crate) async fn authorize(
    state: &AppState,
    tenant: &Tenant,
    headers: &HeaderMap,
    ip: &str,
) -> AppResult<Result<(), Response>> {
    let ip_key = format!("scim-ip:{ip}");
    if throttle::exceeded(&state.pool, &ip_key, MAX_AUTH_FAILURES_PER_IP).await? {
        return Ok(Err(error(
            StatusCode::TOO_MANY_REQUESTS,
            None,
            "Trop d'échecs d'authentification.",
        )));
    }
    // Satellite actif pour l'espace (pont LDAP → SCIM) : signature HMAC.
    if let Some(h) = headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .filter(|h| h.starts_with("Extension "))
    {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if crate::extensions::verify_api_auth(h, &tenant.slug, now)
            .is_some_and(|e| tenant.has_module(&e.module))
        {
            return Ok(Ok(()));
        }
    }
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|t| t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit()));
    let valid = match token {
        Some(t) => {
            let client = state.pool.get().await?;
            client
                .execute(
                    "UPDATE scim_tokens SET last_used_at = now() \
                     WHERE token_hash = $1 AND tenant_id = $2",
                    &[&hash_token(t), &tenant.id],
                )
                .await?
                == 1
        }
        None => false,
    };
    if valid {
        Ok(Ok(()))
    } else {
        throttle::record(&state.pool, &ip_key).await?;
        Ok(Err(error(
            StatusCode::UNAUTHORIZED,
            None,
            "Jeton SCIM absent ou invalide.",
        )))
    }
}

macro_rules! guard {
    ($state:expr, $tenant:expr, $headers:expr, $ip:expr) => {
        if let Err(resp) = authorize(&$state, &$tenant, &$headers, &$ip).await? {
            return Ok(resp);
        }
    };
}

// --- Découverte ---------------------------------------------------------------

async fn service_provider_config(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
) -> AppResult<Response> {
    guard!(state, tenant, headers, ip);
    Ok(scim(
        StatusCode::OK,
        json!({
            "schemas": ["urn:ietf:params:scim:schemas:core:2.0:ServiceProviderConfig"],
            "documentationUri": "https://rgasquet-gi.github.io/vigie/docs/utiliser/sso.html",
            "patch": { "supported": true },
            "bulk": { "supported": false, "maxOperations": 0, "maxPayloadSize": 0 },
            "filter": { "supported": true, "maxResults": MAX_PAGE },
            "changePassword": { "supported": false },
            "sort": { "supported": false },
            "etag": { "supported": false },
            "authenticationSchemes": [{
                "type": "oauthbearertoken",
                "name": "Jeton porteur",
                "description": "Jeton créé dans Administration → Authentification unique.",
                "primary": true
            }],
            "meta": { "resourceType": "ServiceProviderConfig" }
        }),
    ))
}

async fn resource_types(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
) -> AppResult<Response> {
    guard!(state, tenant, headers, ip);
    Ok(scim(
        StatusCode::OK,
        json!({
            "schemas": [LIST_SCHEMA],
            "totalResults": 2,
            "Resources": [{
                "schemas": ["urn:ietf:params:scim:schemas:core:2.0:ResourceType"],
                "id": "Group",
                "name": "Group",
                "endpoint": "/Groups",
                "schema": super::scim_groups::GROUP_SCHEMA,
                "meta": { "resourceType": "ResourceType" }
            }, {
                "schemas": ["urn:ietf:params:scim:schemas:core:2.0:ResourceType"],
                "id": "User",
                "name": "User",
                "endpoint": "/Users",
                "schema": USER_SCHEMA,
                "schemaExtensions": [{ "schema": ENTERPRISE_SCHEMA, "required": false }],
                "meta": { "resourceType": "ResourceType" }
            }]
        }),
    ))
}

async fn schemas(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
) -> AppResult<Response> {
    guard!(state, tenant, headers, ip);
    let attr = |name: &str, kind: &str, required: bool| {
        json!({ "name": name, "type": kind, "multiValued": false, "required": required,
                "mutability": "readWrite", "returned": "default", "uniqueness": "none" })
    };
    Ok(scim(
        StatusCode::OK,
        json!({
            "schemas": [LIST_SCHEMA],
            "totalResults": 2,
            "Resources": [
                { "id": USER_SCHEMA, "name": "User", "attributes": [
                    attr("userName", "string", true), attr("displayName", "string", false),
                    attr("active", "boolean", false), attr("externalId", "string", false),
                    { "name": "name", "type": "complex", "multiValued": false, "required": false },
                    { "name": "emails", "type": "complex", "multiValued": true, "required": false },
                    { "name": "phoneNumbers", "type": "complex", "multiValued": true, "required": false }
                ]},
                { "id": ENTERPRISE_SCHEMA, "name": "EnterpriseUser", "attributes": [
                    attr("department", "string", false)
                ]}
            ]
        }),
    ))
}

// --- Correspondance compte Vigie ↔ ressource SCIM ------------------------------

const USER_COLS: &str =
    "id, email, name, department, is_active, scim_external_id, role, phone, created_at, updated_at";

fn to_resource(r: &tokio_postgres::Row) -> Value {
    let id: Uuid = r.get("id");
    let email: String = r.get("email");
    let created: std::time::SystemTime = r.get("created_at");
    let updated: std::time::SystemTime = r.get("updated_at");
    let mut v = json!({
        "schemas": [USER_SCHEMA, ENTERPRISE_SCHEMA],
        "id": id.to_string(),
        "userName": email,
        "displayName": r.get::<_, String>("name"),
        "name": { "formatted": r.get::<_, String>("name") },
        "emails": [{ "value": email, "type": "work", "primary": true }],
        "active": r.get::<_, bool>("is_active"),
        ENTERPRISE_SCHEMA: { "department": r.get::<_, String>("department") },
        "meta": {
            "resourceType": "User",
            "created": rfc3339(created),
            "lastModified": rfc3339(updated),
            "location": format!("/scim/v2/Users/{id}"),
        }
    });
    if let Some(phone) = r.get::<_, Option<String>>("phone") {
        v["phoneNumbers"] = json!([{ "value": phone, "type": "mobile" }]);
    }
    if let Some(ext) = r.get::<_, Option<String>>("scim_external_id") {
        v["externalId"] = json!(ext);
    }
    v
}

/// Date au format RFC 3339 (UTC), sans dépendance supplémentaire.
pub(crate) fn rfc3339(t: std::time::SystemTime) -> String {
    let secs = t
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Algorithme de Howard Hinnant (jours depuis 1970 → date civile).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Champs d'un compte extraits d'une ressource SCIM.
#[derive(Debug, Default, PartialEq)]
struct Fields {
    email: Option<String>,
    name: Option<String>,
    department: Option<String>,
    active: Option<bool>,
    external_id: Option<String>,
    phone: Option<String>,
}

/// Numéro mobile d'une liste `phoneNumbers` (le type `mobile` d'abord) ;
/// un numéro hors format international est ignoré.
fn phone_from(list: &Value) -> Option<String> {
    let list = list.as_array()?;
    let pick = list
        .iter()
        .find(|p| p["type"].as_str() == Some("mobile"))
        .or_else(|| list.iter().find(|p| p["primary"].as_bool() == Some(true)))
        .or_else(|| list.first())?;
    let raw = pick["value"].as_str().or_else(|| pick.as_str())?;
    crate::modules::admin::normalize_phone(raw).ok().flatten()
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

fn valid_email(s: &str) -> Option<String> {
    let s = s.trim().to_lowercase();
    (s.len() <= 254 && s.contains('@') && !s.contains(char::is_whitespace)).then_some(s)
}

/// Lit une ressource `User` complète (POST, PUT).
fn fields_from_resource(v: &Value) -> Fields {
    let primary_email = v["emails"].as_array().and_then(|list| {
        list.iter()
            .find(|e| e["primary"].as_bool() == Some(true))
            .or_else(|| list.first())
            .and_then(|e| e["value"].as_str())
            .and_then(valid_email)
    });
    let user_name = v["userName"].as_str().and_then(valid_email);
    let name = v["displayName"]
        .as_str()
        .and_then(|s| clean(s, 200))
        .or_else(|| v["name"]["formatted"].as_str().and_then(|s| clean(s, 200)))
        .or_else(|| {
            let given = v["name"]["givenName"].as_str().unwrap_or("");
            let family = v["name"]["familyName"].as_str().unwrap_or("");
            clean(&format!("{given} {family}"), 200)
        });
    Fields {
        email: user_name.or(primary_email),
        name,
        department: v[ENTERPRISE_SCHEMA]["department"]
            .as_str()
            .and_then(|s| clean(s, 120)),
        active: v["active"]
            .as_bool()
            .or_else(|| match v["active"].as_str() {
                Some("true" | "True") => Some(true),
                Some("false" | "False") => Some(false),
                _ => None,
            }),
        external_id: v["externalId"].as_str().and_then(|s| clean(s, 255)),
        phone: phone_from(&v["phoneNumbers"]),
    }
}

/// Applique les opérations d'un PATCH (RFC 7644 §3.5.2) aux champs.
fn fields_from_patch(v: &Value) -> Result<Fields, String> {
    if !v["schemas"]
        .as_array()
        .is_some_and(|s| s.iter().any(|x| x == PATCH_SCHEMA))
    {
        return Err("Schéma PatchOp attendu.".into());
    }
    let ops = v["Operations"]
        .as_array()
        .ok_or("Liste Operations attendue.")?;
    let mut f = Fields::default();
    for op in ops {
        let kind = op["op"].as_str().unwrap_or("").to_ascii_lowercase();
        if kind != "replace" && kind != "add" {
            // « remove » n'a pas de sens pour les attributs gérés (tous obligatoires ou booléens).
            continue;
        }
        let value = &op["value"];
        match op["path"].as_str() {
            // Sans chemin : la valeur est un objet d'attributs (forme d'Entra ID).
            None => {
                let partial = fields_from_resource(value);
                let mut partial = partial;
                // Entra ID envoie parfois les clés à plat : « name.givenName », etc.
                if let Some(obj) = value.as_object() {
                    for (k, val) in obj {
                        apply_path(&mut partial, k, val);
                    }
                }
                merge(&mut f, partial);
            }
            Some(path) => apply_path(&mut f, path, value),
        }
    }
    Ok(f)
}

fn apply_path(f: &mut Fields, path: &str, value: &Value) {
    let text = || value.as_str().map(str::to_string);
    match path {
        "active" => {
            f.active = value.as_bool().or_else(|| match value.as_str() {
                Some("true" | "True") => Some(true),
                Some("false" | "False") => Some(false),
                _ => None,
            })
        }
        "userName" => f.email = text().as_deref().and_then(valid_email),
        "displayName" | "name.formatted" => f.name = text().as_deref().and_then(|s| clean(s, 200)),
        "externalId" => f.external_id = text().as_deref().and_then(|s| clean(s, 255)),
        p if p.starts_with("emails") => {
            let v = value
                .as_array()
                .and_then(|l| l.first())
                .map(|e| e["value"].clone())
                .unwrap_or_else(|| value.clone());
            if let Some(e) = v.as_str().and_then(valid_email) {
                f.email = Some(e);
            }
        }
        p if p.starts_with("phoneNumbers") => {
            let list = if value.is_array() {
                value.clone()
            } else {
                json!([{ "value": value.clone(), "type": "mobile" }])
            };
            if let Some(p) = phone_from(&list) {
                f.phone = Some(p);
            }
        }
        p if p.eq_ignore_ascii_case(&format!("{ENTERPRISE_SCHEMA}:department")) => {
            f.department = text().as_deref().and_then(|s| clean(s, 120))
        }
        _ => {}
    }
}

fn merge(into: &mut Fields, from: Fields) {
    if from.email.is_some() {
        into.email = from.email;
    }
    if from.name.is_some() {
        into.name = from.name;
    }
    if from.department.is_some() {
        into.department = from.department;
    }
    if from.active.is_some() {
        into.active = from.active;
    }
    if from.external_id.is_some() {
        into.external_id = from.external_id;
    }
    if from.phone.is_some() {
        into.phone = from.phone;
    }
}

pub(crate) fn parse_json(body: &Bytes) -> Result<Value, Response> {
    serde_json::from_slice(body).map_err(|_| {
        error(
            StatusCode::BAD_REQUEST,
            Some("invalidSyntax"),
            "JSON invalide.",
        )
    })
}

// --- Opérations -----------------------------------------------------------------

#[derive(Deserialize)]
struct ListQuery {
    filter: Option<String>,
    #[serde(rename = "startIndex")]
    start_index: Option<i64>,
    count: Option<i64>,
}

/// Filtres pris en charge : `userName eq "…"` et `externalId eq "…"`.
fn parse_filter(filter: &str) -> Option<(&'static str, String)> {
    let mut parts = filter.trim().splitn(3, ' ');
    let attr = parts.next()?;
    let op = parts.next()?;
    let value = parts.next()?.trim();
    if !op.eq_ignore_ascii_case("eq")
        || value.len() < 2
        || !value.starts_with('"')
        || !value.ends_with('"')
    {
        return None;
    }
    let value = value[1..value.len() - 1].replace("\\\"", "\"");
    match attr {
        a if a.eq_ignore_ascii_case("userName") => Some(("lower(email) = lower($2)", value)),
        a if a.eq_ignore_ascii_case("externalId") => Some(("scim_external_id = $2", value)),
        a if a.eq_ignore_ascii_case("emails.value")
            || a.eq_ignore_ascii_case("emails[type eq \"work\"].value") =>
        {
            Some(("lower(email) = lower($2)", value))
        }
        _ => None,
    }
}

async fn list_users(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Query(q): Query<ListQuery>,
) -> AppResult<Response> {
    guard!(state, tenant, headers, ip);
    let start = q.start_index.unwrap_or(1).max(1);
    let count = q.count.unwrap_or(100).clamp(0, MAX_PAGE);
    let client = state.pool.get().await?;
    let (rows, total) = match q.filter.as_deref().filter(|f| !f.trim().is_empty()) {
        Some(f) => {
            let Some((clause, value)) = parse_filter(f) else {
                return Ok(error(
                    StatusCode::BAD_REQUEST,
                    Some("invalidFilter"),
                    "Filtre non pris en charge (userName eq \"…\" ou externalId eq \"…\").",
                ));
            };
            let rows = client
                .query(
                    &format!("SELECT {USER_COLS} FROM users WHERE tenant_id = $1 AND {clause}"),
                    &[&tenant.id, &value],
                )
                .await?;
            let n = rows.len() as i64;
            (rows, n)
        }
        None => {
            let total: i64 = client
                .query_one(
                    "SELECT count(*) FROM users WHERE tenant_id = $1",
                    &[&tenant.id],
                )
                .await?
                .get(0);
            let rows = client
                .query(
                    &format!(
                        "SELECT {USER_COLS} FROM users WHERE tenant_id = $1 \
                         ORDER BY created_at, id OFFSET $2 LIMIT $3"
                    ),
                    &[&tenant.id, &(start - 1), &count],
                )
                .await?;
            (rows, total)
        }
    };
    let resources: Vec<Value> = rows.iter().map(to_resource).collect();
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

async fn find(
    state: &AppState,
    tenant: &Tenant,
    id: &str,
) -> AppResult<Option<tokio_postgres::Row>> {
    let Ok(id) = Uuid::parse_str(id) else {
        return Ok(None);
    };
    let client = state.pool.get().await?;
    Ok(client
        .query_opt(
            &format!("SELECT {USER_COLS} FROM users WHERE id = $1 AND tenant_id = $2"),
            &[&id, &tenant.id],
        )
        .await?)
}

async fn get_user(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path(id): Path<String>,
) -> AppResult<Response> {
    guard!(state, tenant, headers, ip);
    Ok(match find(&state, &tenant, &id).await? {
        Some(r) => scim(StatusCode::OK, to_resource(&r)),
        None => error(StatusCode::NOT_FOUND, None, "Utilisateur introuvable."),
    })
}

async fn create_user(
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
    let f = fields_from_resource(&v);
    let Some(email) = f.email.clone() else {
        return Ok(error(
            StatusCode::BAD_REQUEST,
            Some("invalidValue"),
            "userName doit être une adresse e-mail.",
        ));
    };
    let client = state.pool.get().await?;
    let row = client
        .query_opt(
            &format!(
                "INSERT INTO users (tenant_id, email, name, department, role, is_active, scim_external_id, phone) \
                 VALUES ($1, $2, $3, $4, 'learner', $5, $6, $7) \
                 ON CONFLICT (tenant_id, lower(email)) DO NOTHING RETURNING {USER_COLS}"
            ),
            &[
                &tenant.id,
                &email,
                &f.name.clone().unwrap_or_else(|| email.clone()),
                &f.department.clone().unwrap_or_else(|| "Général".into()),
                &f.active.unwrap_or(true),
                &f.external_id,
                &f.phone,
            ],
        )
        .await?;
    let Some(row) = row else {
        return Ok(error(
            StatusCode::CONFLICT,
            Some("uniqueness"),
            "Un compte existe déjà avec cette adresse.",
        ));
    };
    let id: Uuid = row.get("id");
    db::audit(
        &state.pool,
        tenant.id,
        Some(id),
        "scim.user_created",
        json!({ "email": email }),
    )
    .await;
    Ok(scim(StatusCode::CREATED, to_resource(&row)))
}

/// Applique des champs à un compte existant ; refuse de désactiver le dernier
/// administrateur actif (l'espace resterait sans administration).
async fn apply(
    state: &AppState,
    tenant: &Tenant,
    row: &tokio_postgres::Row,
    f: Fields,
) -> AppResult<Response> {
    let id: Uuid = row.get("id");
    let client = state.pool.get().await?;
    if f.active == Some(false)
        && row.get::<_, String>("role") == "admin"
        && row.get::<_, bool>("is_active")
    {
        let admins: i64 = client
            .query_one(
                "SELECT count(*) FROM users WHERE tenant_id = $1 AND role = 'admin' AND is_active",
                &[&tenant.id],
            )
            .await?
            .get(0);
        if admins <= 1 {
            return Ok(error(
                StatusCode::CONFLICT,
                Some("mutability"),
                "Dernier administrateur actif de l'espace : désactivation refusée.",
            ));
        }
    }
    let updated = client
        .query_opt(
            &format!(
                "UPDATE users SET email = COALESCE($3, email), name = COALESCE($4, name), \
                 department = COALESCE($5, department), is_active = COALESCE($6, is_active), \
                 scim_external_id = COALESCE($7, scim_external_id), phone = COALESCE($8, phone), \
                 updated_at = now() \
                 WHERE id = $1 AND tenant_id = $2 RETURNING {USER_COLS}"
            ),
            &[
                &id,
                &tenant.id,
                &f.email,
                &f.name,
                &f.department,
                &f.active,
                &f.external_id,
                &f.phone,
            ],
        )
        .await;
    let updated = match updated {
        Ok(Some(r)) => r,
        Ok(None) => {
            return Ok(error(
                StatusCode::NOT_FOUND,
                None,
                "Utilisateur introuvable.",
            ))
        }
        Err(e) if e.code() == Some(&tokio_postgres::error::SqlState::UNIQUE_VIOLATION) => {
            return Ok(error(
                StatusCode::CONFLICT,
                Some("uniqueness"),
                "Un autre compte utilise déjà cette adresse.",
            ))
        }
        Err(e) => return Err(e.into()),
    };
    if f.active == Some(false) {
        client
            .execute("DELETE FROM sessions WHERE user_id = $1", &[&id])
            .await?;
    }
    db::audit(
        &state.pool,
        tenant.id,
        Some(id),
        "scim.user_updated",
        json!({ "active": f.active, "email": f.email }),
    )
    .await;
    Ok(scim(StatusCode::OK, to_resource(&updated)))
}

async fn replace_user(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<Response> {
    guard!(state, tenant, headers, ip);
    let v = match parse_json(&body) {
        Ok(v) => v,
        Err(r) => return Ok(r),
    };
    let Some(row) = find(&state, &tenant, &id).await? else {
        return Ok(error(
            StatusCode::NOT_FOUND,
            None,
            "Utilisateur introuvable.",
        ));
    };
    let mut f = fields_from_resource(&v);
    // PUT remplace : un « active » absent vaut vrai (RFC 7643, valeur par défaut).
    f.active = Some(f.active.unwrap_or(true));
    apply(&state, &tenant, &row, f).await
}

async fn patch_user(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path(id): Path<String>,
    body: Bytes,
) -> AppResult<Response> {
    guard!(state, tenant, headers, ip);
    let v = match parse_json(&body) {
        Ok(v) => v,
        Err(r) => return Ok(r),
    };
    let f = match fields_from_patch(&v) {
        Ok(f) => f,
        Err(msg) => return Ok(error(StatusCode::BAD_REQUEST, Some("invalidSyntax"), &msg)),
    };
    let Some(row) = find(&state, &tenant, &id).await? else {
        return Ok(error(
            StatusCode::NOT_FOUND,
            None,
            "Utilisateur introuvable.",
        ));
    };
    apply(&state, &tenant, &row, f).await
}

async fn delete_user(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    headers: HeaderMap,
    ClientIp(ip): ClientIp,
    Path(id): Path<String>,
) -> AppResult<Response> {
    guard!(state, tenant, headers, ip);
    let Some(row) = find(&state, &tenant, &id).await? else {
        return Ok(error(
            StatusCode::NOT_FOUND,
            None,
            "Utilisateur introuvable.",
        ));
    };
    let resp = apply(
        &state,
        &tenant,
        &row,
        Fields {
            active: Some(false),
            ..Fields::default()
        },
    )
    .await?;
    if resp.status() == StatusCode::OK {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    Ok(resp)
}

// --- Jetons (administration) -----------------------------------------------------

pub struct TokenRow {
    pub prefix: String,
    pub label: String,
    pub created: String,
    pub last_used: String,
}

pub async fn list_tokens(state: &AppState, tenant_id: Uuid) -> AppResult<Vec<TokenRow>> {
    let client = state.pool.get().await?;
    Ok(client
        .query(
            "SELECT token_hash, label, to_char(created_at, 'DD/MM/YYYY') AS created, \
                    COALESCE(to_char(last_used_at, 'DD/MM/YYYY HH24:MI'), 'jamais') AS last_used \
             FROM scim_tokens WHERE tenant_id = $1 ORDER BY created_at",
            &[&tenant_id],
        )
        .await?
        .iter()
        .map(|r| TokenRow {
            prefix: r.get::<_, String>("token_hash")[..12].to_string(),
            label: r.get("label"),
            created: r.get("created"),
            last_used: r.get("last_used"),
        })
        .collect())
}

/// Crée un jeton et le renvoie en clair (affiché une seule fois).
pub async fn create_token(state: &AppState, tenant_id: Uuid, label: &str) -> AppResult<String> {
    let token = crate::auth::session::new_token();
    let client = state.pool.get().await?;
    client
        .execute(
            "INSERT INTO scim_tokens (token_hash, tenant_id, label) VALUES ($1, $2, $3)",
            &[&hash_token(&token), &tenant_id, &label],
        )
        .await?;
    Ok(token)
}

/// Révoque un jeton désigné par le début de son empreinte.
pub async fn revoke_token(state: &AppState, tenant_id: Uuid, prefix: &str) -> AppResult<bool> {
    if prefix.len() != 12 || !prefix.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(false);
    }
    let client = state.pool.get().await?;
    Ok(client
        .execute(
            "DELETE FROM scim_tokens WHERE tenant_id = $1 AND left(token_hash, 12) = $2",
            &[&tenant_id, &prefix],
        )
        .await?
        > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_765_630_800);
        assert_eq!(rfc3339(t), "2025-12-13T13:00:00Z");
        assert_eq!(rfc3339(std::time::UNIX_EPOCH), "1970-01-01T00:00:00Z");
    }

    #[test]
    fn resource_fields() {
        let v = json!({
            "userName": "Alice@Acme.fr",
            "name": { "givenName": "Alice", "familyName": "Martin" },
            "active": "False",
            "externalId": "a1",
            ENTERPRISE_SCHEMA: { "department": "Finance" }
        });
        let f = fields_from_resource(&v);
        assert_eq!(f.email.as_deref(), Some("alice@acme.fr"));
        assert_eq!(f.name.as_deref(), Some("Alice Martin"));
        assert_eq!(f.active, Some(false));
        assert_eq!(f.department.as_deref(), Some("Finance"));
        assert_eq!(f.external_id.as_deref(), Some("a1"));
    }

    #[test]
    fn patch_forms() {
        // Forme d'Entra ID : chemin absent, valeur objet.
        let v = json!({ "schemas": [PATCH_SCHEMA], "Operations": [
            { "op": "Replace", "value": { "active": false, "displayName": "Bob" } }
        ]});
        let f = fields_from_patch(&v).unwrap();
        assert_eq!(f.active, Some(false));
        assert_eq!(f.name.as_deref(), Some("Bob"));
        // Forme d'Okta : chemins explicites.
        let v = json!({ "schemas": [PATCH_SCHEMA], "Operations": [
            { "op": "replace", "path": "active", "value": "True" },
            { "op": "replace", "path": "emails[type eq \"work\"].value", "value": "b@x.fr" },
            { "op": "replace", "path": format!("{ENTERPRISE_SCHEMA}:department"), "value": "RH" }
        ]});
        let f = fields_from_patch(&v).unwrap();
        assert_eq!(f.active, Some(true));
        assert_eq!(f.email.as_deref(), Some("b@x.fr"));
        assert_eq!(f.department.as_deref(), Some("RH"));
        assert!(fields_from_patch(&json!({ "Operations": [] })).is_err());
    }

    #[test]
    fn phone_numbers() {
        let v = json!({ "userName": "a@b.fr", "phoneNumbers": [
            { "value": "+33 1 23 45 67 89", "type": "work" },
            { "value": "+33 6 12 34 56 78", "type": "mobile" }
        ]});
        assert_eq!(
            fields_from_resource(&v).phone.as_deref(),
            Some("+33612345678")
        );
        let v = json!({ "userName": "a@b.fr", "phoneNumbers": [{ "value": "06 12 34 56 78" }] });
        assert_eq!(fields_from_resource(&v).phone, None);
        // Forme d'Entra ID : chemin filtré, valeur texte.
        let v = json!({ "schemas": [PATCH_SCHEMA], "Operations": [
            { "op": "replace", "path": "phoneNumbers[type eq \"mobile\"].value", "value": "+32470123456" }
        ]});
        assert_eq!(
            fields_from_patch(&v).unwrap().phone.as_deref(),
            Some("+32470123456")
        );
    }

    #[test]
    fn filters() {
        assert_eq!(
            parse_filter("userName eq \"a@b.fr\""),
            Some(("lower(email) = lower($2)", "a@b.fr".into()))
        );
        assert!(parse_filter("externalId eq \"x\"").is_some());
        assert!(parse_filter("userName co \"a\"").is_none());
        assert!(parse_filter("role eq \"admin\"").is_none());
        assert!(parse_filter("userName eq a").is_none());
    }

    #[test]
    fn control_characters_removed() {
        assert_eq!(clean("  Bob\u{0}\n  ", 50).as_deref(), Some("Bob"));
        assert_eq!(clean("   ", 50), None);
    }
}
