// SPDX-License-Identifier: Apache-2.0
//! Bouton « Signaler » pour Outlook et Gmail.
//!
//! Chaque espace a une **clé de signalement** (aléatoire, révocable) inscrite
//! dans le complément Outlook et le module Gmail. Le bouton envoie les en-têtes
//! du message à `POST /addin/report/<clé>` :
//! - si le message est une simulation (`X-Vigie-Simulation`), le signalement
//!   est compté (événement, points, délai moyen) et la personne félicitée ;
//! - sinon, le message est enregistré comme **suspect** pour l'équipe de
//!   sécurité (Simulations → Signalements), qui est prévenue par e-mail.

use askama::Template;
use axum::{
    extract::{Path, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
    Extension, Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::{
    auth::{require_admin, require_manager, CurrentUser},
    db,
    error::AppResult,
    mailer,
    modules::phishing,
    security::{throttle, ClientIp},
    state::AppState,
    tenant::{self, Tenant},
    views::{Brand, UserView},
    AppError,
};

/// Signalements acceptés par adresse IP en 15 minutes.
const MAX_REPORTS_PER_IP: i64 = 60;
const MAX_HEADERS: usize = 32 * 1024;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/phishing/reports", get(page))
        .route("/phishing/reports/key", post(rotate_key))
        .route("/phishing/reports/:id/handled", post(mark_handled))
        .route("/addin/outlook/manifest.xml", get(outlook_manifest))
        .route("/addin/outlook/:key/commands.html", get(outlook_commands))
        .route("/addin/report/:key", post(report))
}

fn new_key() -> String {
    use rand::RngCore;
    let mut b = [0u8; 24];
    rand::thread_rng().fill_bytes(&mut b);
    hex::encode(b)
}

/// Clé de signalement de l'espace (créée au premier besoin).
async fn key_of(state: &AppState, tenant_id: Uuid) -> AppResult<String> {
    let client = state.pool.get().await?;
    let row = client
        .query_one(
            "UPDATE tenants SET report_key = COALESCE(report_key, $2) WHERE id = $1 RETURNING report_key",
            &[&tenant_id, &new_key()],
        )
        .await?;
    Ok(row.get(0))
}

fn valid_key(stored: Option<&str>, key: &str) -> bool {
    stored.is_some_and(|s| crate::security::constant_time_eq(s, key))
}

async fn stored_key(state: &AppState, tenant_id: Uuid) -> AppResult<Option<String>> {
    let client = state.pool.get().await?;
    Ok(client
        .query_one(
            "SELECT report_key FROM tenants WHERE id = $1",
            &[&tenant_id],
        )
        .await?
        .get(0))
}

// --- Signalement ---------------------------------------------------------------

#[derive(Deserialize)]
struct ReportBody {
    #[serde(default)]
    source: String,
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    headers: String,
    #[serde(default)]
    subject: String,
    #[serde(default)]
    from: String,
    #[serde(default)]
    reporter: String,
}

fn clip(s: &str, max: usize) -> String {
    s.chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .take(max)
        .collect()
}

/// Jeton de simulation dans les en-têtes bruts d'un message.
pub fn token_from_headers(headers: &str) -> Option<String> {
    let mut lines = headers.lines().peekable();
    while let Some(line) = lines.next() {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.trim().eq_ignore_ascii_case("x-vigie-simulation") {
            let mut v = value.trim().to_string();
            // En-tête replié sur plusieurs lignes.
            while lines.peek().is_some_and(|l| l.starts_with([' ', '\t'])) {
                v.push_str(lines.next().unwrap_or_default().trim());
            }
            return Some(v);
        }
    }
    None
}

async fn report(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    ClientIp(ip): ClientIp,
    Path(key): Path<String>,
    Json(body): Json<ReportBody>,
) -> AppResult<Response> {
    let ip_key = format!("report-ip:{ip}");
    if throttle::exceeded(&state.pool, &ip_key, MAX_REPORTS_PER_IP).await? {
        return Ok((
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({ "message": "Trop de signalements : réessayez plus tard." })),
        )
            .into_response());
    }
    throttle::record(&state.pool, &ip_key).await?;
    if !tenant.has_module("simulations")
        || !valid_key(stored_key(&state, tenant.id).await?.as_deref(), &key)
    {
        return Err(AppError::NotFound);
    }
    let source = match body.source.as_str() {
        "outlook" | "gmail" => body.source.clone(),
        _ => "autre".to_string(),
    };
    let token = body
        .token
        .filter(|t| !t.is_empty())
        .or_else(|| token_from_headers(&body.headers));
    if let Some(token) = token {
        if phishing::token_of_tenant(&state, tenant.id, &token).await? {
            phishing::register_report(&state, &token).await?;
            return Ok(Json(json!({
                "result": "simulation",
                "message": "Bien vu ! C'était un exercice de sensibilisation : merci pour ce bon réflexe.",
            }))
            .into_response());
        }
    }
    let reporter = clip(&body.reporter, 254);
    let sender = clip(&body.from, 254);
    let subject = clip(&body.subject, 300);
    let client = state.pool.get().await?;
    let id: i64 = client
        .query_one(
            "INSERT INTO suspicious_reports (tenant_id, source, reporter, sender, subject, headers) \
             VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
            &[&tenant.id, &source, &reporter, &sender, &subject, &clip(&body.headers, MAX_HEADERS)],
        )
        .await?
        .get(0);
    db::audit(
        &state.pool,
        tenant.id,
        None,
        "report.suspicious",
        json!({ "report_id": id, "source": source, "reporter": reporter }),
    )
    .await;
    if let Some(to) = tenant.support_email.as_deref() {
        let base = tenant::public_base_url(&state.pool, &state.config, tenant.id).await?;
        let html = format!(
            "<p>Un message suspect vient d'être signalé par {}.</p><p>Expéditeur : {}<br>Objet : {}</p>\
             <p><a href=\"{base}/phishing/reports\">Voir les signalements</a></p>",
            html_escape(if reporter.is_empty() { "un collaborateur" } else { &reporter }),
            html_escape(&sender),
            html_escape(&subject),
        );
        let sent = mailer::send_for(
            &state,
            tenant.id,
            mailer::OutgoingEmail {
                to,
                to_name: &tenant.name,
                from_name: &tenant.name,
                subject: "Message suspect signalé",
                html: &html,
                simulation: None,
                ephemeral: false,
            },
        )
        .await;
        if let Err(e) = sent {
            tracing::warn!(error = ?e, "alerte de signalement non envoyée");
        }
    }
    Ok(Json(json!({
        "result": "recorded",
        "message": "Merci : le message a été transmis à l'équipe de sécurité. Ne cliquez sur aucun lien en attendant.",
    }))
    .into_response())
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

// --- Outlook ---------------------------------------------------------------------

fn xml_escape(s: &str) -> String {
    html_escape(s).replace('\'', "&apos;")
}

/// Manifeste du complément Outlook de l'espace (à déployer depuis le centre
/// d'administration Microsoft 365).
pub fn manifest(tenant_id: Uuid, name: &str, base: &str, key: &str) -> String {
    let name = xml_escape(name);
    let commands = format!("{base}/addin/outlook/{key}/commands.html");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<OfficeApp xmlns="http://schemas.microsoft.com/office/appforoffice/1.1" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:bt="http://schemas.microsoft.com/office/officeappbasictypes/1.0" xmlns:mailappor="http://schemas.microsoft.com/office/mailappversionoverrides/1.0" xsi:type="MailApp">
  <Id>{tenant_id}</Id>
  <Version>1.0.0.0</Version>
  <ProviderName>{name}</ProviderName>
  <DefaultLocale>fr-FR</DefaultLocale>
  <DisplayName DefaultValue="Signaler à {name}"/>
  <Description DefaultValue="Signale un message suspect à l'équipe de sécurité."/>
  <IconUrl DefaultValue="{base}/static/addin/icon-64.png"/>
  <HighResolutionIconUrl DefaultValue="{base}/static/addin/icon-128.png"/>
  <SupportUrl DefaultValue="{base}/"/>
  <AppDomains>
    <AppDomain>{base}</AppDomain>
  </AppDomains>
  <Hosts>
    <Host Name="Mailbox"/>
  </Hosts>
  <Requirements>
    <Sets>
      <Set Name="Mailbox" MinVersion="1.8"/>
    </Sets>
  </Requirements>
  <FormSettings>
    <Form xsi:type="ItemRead">
      <DesktopSettings>
        <SourceLocation DefaultValue="{commands}"/>
        <RequestedHeight>250</RequestedHeight>
      </DesktopSettings>
    </Form>
  </FormSettings>
  <Permissions>ReadItem</Permissions>
  <Rule xsi:type="RuleCollection" Mode="Or">
    <Rule xsi:type="ItemIs" ItemType="Message" FormType="Read"/>
  </Rule>
  <DisableEntityHighlighting>false</DisableEntityHighlighting>
  <VersionOverrides xmlns="http://schemas.microsoft.com/office/mailappversionoverrides" xsi:type="VersionOverridesV1_0">
    <Requirements>
      <bt:Sets DefaultMinVersion="1.8">
        <bt:Set Name="Mailbox"/>
      </bt:Sets>
    </Requirements>
    <Hosts>
      <Host xsi:type="MailHost">
        <DesktopFormFactor>
          <FunctionFile resid="Commands.Url"/>
          <ExtensionPoint xsi:type="MessageReadCommandSurface">
            <OfficeTab id="TabDefault">
              <Group id="vigieGroup">
                <Label resid="Group.Label"/>
                <Control xsi:type="Button" id="vigieReport">
                  <Label resid="Report.Label"/>
                  <Supertip>
                    <Title resid="Report.Label"/>
                    <Description resid="Report.Tooltip"/>
                  </Supertip>
                  <Icon>
                    <bt:Image size="16" resid="Icon.16"/>
                    <bt:Image size="32" resid="Icon.32"/>
                    <bt:Image size="80" resid="Icon.80"/>
                  </Icon>
                  <Action xsi:type="ExecuteFunction">
                    <FunctionName>report</FunctionName>
                  </Action>
                </Control>
              </Group>
            </OfficeTab>
          </ExtensionPoint>
        </DesktopFormFactor>
      </Host>
    </Hosts>
    <Resources>
      <bt:Images>
        <bt:Image id="Icon.16" DefaultValue="{base}/static/addin/icon-16.png"/>
        <bt:Image id="Icon.32" DefaultValue="{base}/static/addin/icon-32.png"/>
        <bt:Image id="Icon.80" DefaultValue="{base}/static/addin/icon-80.png"/>
      </bt:Images>
      <bt:Urls>
        <bt:Url id="Commands.Url" DefaultValue="{commands}"/>
      </bt:Urls>
      <bt:ShortStrings>
        <bt:String id="Group.Label" DefaultValue="Sécurité"/>
        <bt:String id="Report.Label" DefaultValue="Signaler"/>
      </bt:ShortStrings>
      <bt:LongStrings>
        <bt:String id="Report.Tooltip" DefaultValue="Signale ce message comme suspect à l'équipe de sécurité."/>
      </bt:LongStrings>
    </Resources>
  </VersionOverrides>
</OfficeApp>
"#
    )
}

async fn outlook_manifest(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<Response> {
    require_admin(&user, &state)?;
    let base = tenant::public_base_url(&state.pool, &state.config, tenant.id).await?;
    let key = key_of(&state, tenant.id).await?;
    let body = manifest(tenant.id, &tenant.name, &base, &key);
    Ok((
        [
            (header::CONTENT_TYPE, "application/xml; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"vigie-outlook.xml\"",
            ),
        ],
        body,
    )
        .into_response())
}

/// Politique de la page de fonctions : Office.js, et affichage dans Outlook.
const ADDIN_CSP: &str = "default-src 'none'; \
    script-src 'self' https://appsforoffice.microsoft.com https://*.officeapps.live.com https://*.office.com https://*.microsoft.com; \
    connect-src 'self' https://*.office.com https://*.officeapps.live.com https://*.microsoft.com; \
    frame-src https://*.office.com https://*.officeapps.live.com https://*.microsoft.com; \
    img-src 'self' data:; style-src 'self' 'unsafe-inline'; base-uri 'none'; form-action 'none'; \
    frame-ancestors https://outlook.office.com https://outlook.office365.com https://outlook.live.com \
    https://*.outlook.com https://*.office.com https://*.officeapps.live.com https://*.microsoft.com";

async fn outlook_commands(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    Path(key): Path<String>,
) -> AppResult<Response> {
    if !valid_key(stored_key(&state, tenant.id).await?.as_deref(), &key) {
        return Err(AppError::NotFound);
    }
    let html =
        "<!doctype html>\n<html lang=\"fr\"><head><meta charset=\"utf-8\"><title>Signaler</title>\
        <script src=\"https://appsforoffice.microsoft.com/lib/1/hosted/office.js\"></script>\
        <script src=\"/static/addin/outlook.js\"></script></head><body></body></html>\n";
    let mut res = ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], html).into_response();
    res.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(ADDIN_CSP),
    );
    Ok(res)
}

// --- Page de suivi --------------------------------------------------------------

pub struct ReportRow {
    pub id: i64,
    pub created: String,
    pub source: String,
    pub reporter: String,
    pub sender: String,
    pub subject: String,
    pub headers: String,
    pub handled: Option<String>,
}

#[derive(Template)]
#[template(path = "phishing/reports.html")]
struct ReportsTpl {
    brand: Brand,
    user: Option<UserView>,
    is_admin: bool,
    reports: Vec<ReportRow>,
    key: String,
    base: String,
    report_delay: Option<String>,
    message: Option<String>,
}

async fn reports_tpl(
    state: &AppState,
    tenant: &Tenant,
    user: &CurrentUser,
    message: Option<String>,
) -> AppResult<ReportsTpl> {
    let client = state.pool.get().await?;
    let reports = client
        .query(
            "SELECT r.id, to_char(r.created_at AT TIME ZONE $2, 'DD/MM/YYYY HH24:MI') AS created, r.source, \
                    r.reporter, r.sender, r.subject, r.headers, \
                    to_char(r.handled_at AT TIME ZONE $2, 'DD/MM/YYYY') || COALESCE(' par ' || u.name, '') AS handled \
             FROM suspicious_reports r LEFT JOIN users u ON u.id = r.handled_by \
             WHERE r.tenant_id = $1 ORDER BY r.handled_at IS NOT NULL, r.created_at DESC LIMIT 200",
            &[&tenant.id, &state.config.default_timezone],
        )
        .await?
        .iter()
        .map(|r| ReportRow {
            id: r.get("id"),
            created: r.get("created"),
            source: r.get("source"),
            reporter: r.get("reporter"),
            sender: r.get("sender"),
            subject: r.get("subject"),
            headers: r.get("headers"),
            handled: r.get("handled"),
        })
        .collect();
    let is_admin = user.is_admin();
    Ok(ReportsTpl {
        brand: tenant.brand(),
        user: Some(user.view(tenant)),
        is_admin,
        reports,
        key: if is_admin {
            key_of(state, tenant.id).await?
        } else {
            String::new()
        },
        base: tenant::public_base_url(&state.pool, &state.config, tenant.id).await?,
        report_delay: phishing::mean_report_delay(state, tenant.id, None).await?,
        message,
    })
}

async fn page(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<ReportsTpl> {
    require_manager(&user, &state)?;
    reports_tpl(&state, &tenant, &user, None).await
}

async fn rotate_key(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
) -> AppResult<ReportsTpl> {
    require_admin(&user, &state)?;
    let client = state.pool.get().await?;
    client
        .execute(
            "UPDATE tenants SET report_key = $2 WHERE id = $1",
            &[&tenant.id, &new_key()],
        )
        .await?;
    db::audit(
        &state.pool,
        tenant.id,
        Some(user.id),
        "report.key_rotated",
        json!({}),
    )
    .await;
    reports_tpl(
        &state,
        &tenant,
        &user,
        Some(
            "Nouvelle clé : redéployez le complément Outlook et mettez à jour le module Gmail."
                .into(),
        ),
    )
    .await
}

async fn mark_handled(
    State(state): State<AppState>,
    Extension(tenant): Extension<Tenant>,
    user: CurrentUser,
    Path(id): Path<i64>,
) -> AppResult<Response> {
    require_manager(&user, &state)?;
    let client = state.pool.get().await?;
    client
        .execute(
            "UPDATE suspicious_reports SET handled_at = now(), handled_by = $3 \
             WHERE id = $1 AND tenant_id = $2 AND handled_at IS NULL",
            &[&id, &tenant.id, &user.id],
        )
        .await?;
    Ok(Redirect::to("/phishing/reports").into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_token() {
        let h = "Received: x\r\nX-Vigie-Simulation: abc123\r\nSubject: y\r\n";
        assert_eq!(token_from_headers(h).as_deref(), Some("abc123"));
        let folded = "x-vigie-simulation:\r\n abc\r\n\t123\r\nTo: z";
        assert_eq!(token_from_headers(folded).as_deref(), Some("abc123"));
        assert_eq!(token_from_headers("Subject: X-Vigie-Simulation: non"), None);
    }

    #[test]
    fn manifest_is_escaped() {
        let m = manifest(Uuid::nil(), "Acme & <Cie>", "https://securite.acme.fr", "k");
        assert!(m.contains("Signaler à Acme &amp; &lt;Cie&gt;"));
        assert!(m.contains("https://securite.acme.fr/addin/outlook/k/commands.html"));
    }
}
