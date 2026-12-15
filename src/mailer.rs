// SPDX-License-Identifier: Apache-2.0
//! Envoi d'e-mails.
//!
//! Deux modes, choisis par `MAIL_MODE` :
//! - `log` (par défaut) : les messages sont journalisés sans être envoyés
//!   (le corps est visible au niveau `debug`, pratique en local) ;
//! - `smtp` : envoi par un relais SMTP décrit par `SMTP_URL`, toujours chiffré
//!   (STARTTLS exigé ou TLS implicite), avec `MAIL_FROM` pour expéditeur.

use anyhow::{bail, Context};
use lettre::{
    message::{header::ContentType, Mailbox, MultiPart, SinglePart},
    transport::smtp::AsyncSmtpTransport,
    AsyncTransport, Message, Tokio1Executor,
};

use crate::{config::Config, error::AppResult, AppError};

#[derive(Clone, Copy)]
pub struct OutgoingEmail<'a> {
    pub to: &'a str,
    pub to_name: &'a str,
    pub from_name: &'a str,
    pub subject: &'a str,
    pub html: &'a str,
    /// Jeton d'une simulation : en-tête `X-Vigie-Simulation`, lu par le bouton
    /// « Signaler » d'Outlook et de Gmail (et par les filtres anti-spam).
    pub simulation: Option<&'a str>,
    /// Message à durée de vie courte (lien de réinitialisation valable une
    /// heure) : jamais placé dans la file d'envoi.
    pub ephemeral: bool,
}

/// En-tête `X-Vigie-Simulation`.
#[derive(Clone)]
struct SimulationHeader(String);

impl lettre::message::header::Header for SimulationHeader {
    fn name() -> lettre::message::header::HeaderName {
        lettre::message::header::HeaderName::new_from_ascii_str("X-Vigie-Simulation")
    }

    fn parse(s: &str) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        Ok(Self(s.to_string()))
    }

    fn display(&self) -> lettre::message::header::HeaderValue {
        lettre::message::header::HeaderValue::new(Self::name(), self.0.clone())
    }
}

enum Transport {
    Log,
    Smtp(AsyncSmtpTransport<Tokio1Executor>),
}

pub struct Mailer {
    transport: Transport,
    from_address: lettre::Address,
}

impl Mailer {
    pub fn from_config(config: &Config) -> anyhow::Result<Self> {
        let from_address: lettre::Address = config
            .mail_from
            .parse()
            .with_context(|| format!("MAIL_FROM invalide : « {} »", config.mail_from))?;
        let transport = match config.mail_mode.as_str() {
            "log" => Transport::Log,
            "smtp" => {
                let url = config
                    .smtp_url
                    .as_deref()
                    .context("MAIL_MODE=smtp exige SMTP_URL (ex. smtp://user:pass@relais:587)")?;
                Transport::Smtp(smtp_transport(url)?)
            }
            other => bail!("MAIL_MODE « {other} » inconnu (valeurs acceptées : log, smtp)"),
        };
        Ok(Self {
            transport,
            from_address,
        })
    }

    /// `log` ou `smtp`, pour l'audit et l'affichage.
    pub fn mode(&self) -> &'static str {
        match self.transport {
            Transport::Log => "log",
            Transport::Smtp(_) => "smtp",
        }
    }

    /// Vrai si les messages partent réellement.
    pub fn delivers(&self) -> bool {
        matches!(self.transport, Transport::Smtp(_))
    }

    pub async fn send(&self, mail: OutgoingEmail<'_>) -> AppResult<()> {
        self.send_from(mail, None).await
    }

    async fn send_from(
        &self,
        mail: OutgoingEmail<'_>,
        relay: Option<(&AsyncSmtpTransport<Tokio1Executor>, &lettre::Address)>,
    ) -> AppResult<()> {
        if let Some((transport, from)) = relay {
            let message = self.build_from(&mail, from)?;
            transport.send(message).await.map_err(|e| {
                AppError::Internal(anyhow::anyhow!("envoi SMTP (relais de l'espace) : {e}"))
            })?;
            tracing::info!(
                to = mail.to,
                subject = mail.subject,
                "[mail:espace] e-mail envoyé"
            );
            return Ok(());
        }
        match &self.transport {
            Transport::Log => {
                tracing::info!(
                    to = mail.to,
                    from_name = mail.from_name,
                    subject = mail.subject,
                    "[mail:log] e-mail journalisé (non envoyé)"
                );
                tracing::debug!(
                    to = mail.to,
                    to_name = mail.to_name,
                    html = mail.html,
                    "[mail:log] corps"
                );
                Ok(())
            }
            Transport::Smtp(transport) => {
                let message = self.build(&mail)?;
                transport
                    .send(message)
                    .await
                    .map_err(|e| AppError::Internal(anyhow::anyhow!("envoi SMTP : {e}")))?;
                tracing::info!(
                    to = mail.to,
                    subject = mail.subject,
                    "[mail:smtp] e-mail envoyé"
                );
                Ok(())
            }
        }
    }

    fn build(&self, mail: &OutgoingEmail<'_>) -> AppResult<Message> {
        self.build_from(mail, &self.from_address)
    }

    fn build_from(
        &self,
        mail: &OutgoingEmail<'_>,
        from_address: &lettre::Address,
    ) -> AppResult<Message> {
        let to_address: lettre::Address = mail
            .to
            .parse()
            .map_err(|_| AppError::BadRequest(format!("Adresse invalide : {}", mail.to)))?;
        let from = Mailbox::new(Some(clean_header(mail.from_name)), from_address.clone());
        let to = Mailbox::new(Some(clean_header(mail.to_name)), to_address);
        let mut builder = Message::builder()
            .from(from)
            .to(to)
            .subject(clean_header(mail.subject));
        if let Some(token) = mail.simulation {
            builder = builder.header(SimulationHeader(clean_header(token)));
        }
        builder
            .multipart(
                MultiPart::alternative()
                    .singlepart(
                        SinglePart::builder()
                            .header(ContentType::TEXT_PLAIN)
                            .body(html_to_text(mail.html)),
                    )
                    .singlepart(
                        SinglePart::builder()
                            .header(ContentType::TEXT_HTML)
                            .body(mail.html.to_string()),
                    ),
            )
            .map_err(|e| AppError::Internal(anyhow::anyhow!("construction de l'e-mail : {e}")))
    }
}

/// Transport SMTP chiffré. `smtp://` impose STARTTLS (sauf `?tls=none`, réservé
/// aux relais locaux de test), `smtps://` utilise le TLS implicite (port 465).
fn smtp_transport(url: &str) -> anyhow::Result<AsyncSmtpTransport<Tokio1Executor>> {
    let url = if url.starts_with("smtp://") && url.contains("tls=none") {
        tracing::warn!(
            "SMTP_URL avec tls=none : e-mails envoyés en clair (tests locaux uniquement)"
        );
        url.replace("?tls=none&", "?")
            .replace("?tls=none", "")
            .replace("&tls=none", "")
    } else if url.starts_with("smtp://") && !url.contains("tls=") {
        let sep = if url.contains('?') { '&' } else { '?' };
        format!("{url}{sep}tls=required")
    } else {
        url.to_string()
    };
    AsyncSmtpTransport::<Tokio1Executor>::from_url(&url)
        .map(|b| b.build())
        .map_err(|e| anyhow::anyhow!("SMTP_URL invalide : {e}"))
}

/// Retire les retours à la ligne d'une valeur d'en-tête.
fn clean_header(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .trim()
        .to_string()
}

/// Version texte d'un corps HTML simple : liens conservés entre crochets,
/// balises retirées, entités courantes décodées.
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    // L'en-tête (<title>…) n'a pas sa place dans la version texte.
    let mut rest = match html.find("<body") {
        Some(i) => &html[i..],
        None => html,
    };
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('>') else {
            break;
        };
        let tag = &rest[start + 1..start + end];
        let lower = tag.to_ascii_lowercase();
        if lower.starts_with("a ") {
            if let Some(href) = attr(tag, "href") {
                out.push_str(&format!("[{href}] "));
            }
        } else if lower.starts_with("br")
            || lower == "/p"
            || lower == "/div"
            || lower == "/h1"
            || lower == "/li"
            || lower == "/tr"
        {
            out.push('\n');
        } else if lower == "li" {
            out.push_str("- ");
        }
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    let decoded = out
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    decoded
        .lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .join("\n")
        .split("\n\n\n")
        .collect::<Vec<_>>()
        .join("\n\n")
        .trim()
        .to_string()
}

fn attr(tag: &str, name: &str) -> Option<String> {
    let key = format!("{name}=\"");
    let i = tag.find(&key)? + key.len();
    let j = tag[i..].find('"')?;
    Some(tag[i..i + j].to_string())
}

// --- Relais propre à un espace ----------------------------------------------------

use std::collections::HashMap;
use std::sync::Mutex;

type Relay = (String, AsyncSmtpTransport<Tokio1Executor>);

/// Transports SMTP des espaces, par espace et adresse du relais.
static RELAYS: Mutex<Option<HashMap<uuid::Uuid, Relay>>> = Mutex::new(None);

/// Vérifie l'adresse d'un relais d'espace : `smtp://` (STARTTLS exigé) ou
/// `smtps://`, hôte public sauf `SMTP_ALLOW_PRIVATE_NETWORKS=true`.
pub async fn check_relay_url(url: &str) -> Result<(), String> {
    let allow_private = std::env::var("SMTP_ALLOW_PRIVATE_NETWORKS").is_ok_and(|v| v == "true");
    let parsed = reqwest_url(url)?;
    let default_port = match parsed.scheme() {
        "smtp" => 587,
        "smtps" => 465,
        _ => return Err("Adresse du relais : smtp:// ou smtps:// attendu.".into()),
    };
    if url.contains("tls=none") && !allow_private {
        return Err("Le relais doit chiffrer la connexion (tls=none refusé).".into());
    }
    let host = parsed
        .host_str()
        .ok_or("Adresse du relais : hôte manquant.")?;
    let port = parsed.port().unwrap_or(default_port);
    let addrs: Vec<std::net::IpAddr> =
        tokio::net::lookup_host((host.trim_matches(['[', ']']), port))
            .await
            .map_err(|_| format!("{host} : nom introuvable."))?
            .map(|a| a.ip())
            .collect();
    if addrs.is_empty() {
        return Err(format!("{host} : nom introuvable."));
    }
    if !allow_private && addrs.iter().any(|ip| crate::auth::sso::is_private(*ip)) {
        return Err(format!(
            "{host} pointe vers une adresse privée : refusé (SMTP_ALLOW_PRIVATE_NETWORKS=true pour un relais interne)."
        ));
    }
    Ok(())
}

fn reqwest_url(url: &str) -> Result<openidconnect::url::Url, String> {
    openidconnect::url::Url::parse(url).map_err(|_| "Adresse du relais invalide.".to_string())
}

/// Délais entre deux tentatives, en multiples de `MAIL_RETRY_BASE_SECONDS`.
const RETRY_STEPS: [i64; 5] = [1, 5, 30, 120, 720];

/// Envoie un e-mail au nom d'un espace : par son relais s'il en a un,
/// sinon par celui de l'instance. Un premier échec place le message dans la
/// file d'envoi, retentée par les tâches de fond (sauf les simulations, qui
/// ont leurs propres tentatives) ; l'erreur est tout de même renvoyée.
pub async fn send_for(
    state: &crate::state::AppState,
    tenant_id: uuid::Uuid,
    mail: OutgoingEmail<'_>,
) -> AppResult<()> {
    let result = deliver(state, tenant_id, mail).await;
    if let Err(e) = &result {
        if mail.simulation.is_none() && !mail.ephemeral {
            if let Err(q) = enqueue(state, tenant_id, mail, &format!("{e:?}")).await {
                tracing::error!(error = ?q, "file d'envoi : message perdu");
            }
        }
    }
    result
}

async fn enqueue(
    state: &crate::state::AppState,
    tenant_id: uuid::Uuid,
    mail: OutgoingEmail<'_>,
    error: &str,
) -> AppResult<()> {
    let delay = state.config.mail_retry_base_seconds * RETRY_STEPS[0];
    let html = crate::crypto::seal("mail_outbox.html", mail.html);
    let error: String = error.chars().take(300).collect();
    state
        .pool
        .get()
        .await?
        .execute(
            "INSERT INTO mail_outbox (tenant_id, to_address, to_name, from_name, subject, html, \
             next_attempt_at, last_error) \
             VALUES ($1, $2, $3, $4, $5, $6, now() + make_interval(secs => $7), $8)",
            &[
                &tenant_id,
                &mail.to,
                &mail.to_name,
                &mail.from_name,
                &mail.subject,
                &html,
                &(delay as f64),
                &error,
            ],
        )
        .await?;
    crate::metrics::mail_queued();
    tracing::warn!(
        to = mail.to,
        "envoi échoué : message placé dans la file d'envoi"
    );
    Ok(())
}

/// Tâche de fond : retente les messages dus de la file d'envoi. Après six
/// échecs, le message est abandonné (son corps effacé) et l'échec journalisé.
pub async fn deliver_queued(state: &crate::state::AppState) -> anyhow::Result<()> {
    let client = state.pool.get().await?;
    // Les messages abandonnés ne gardent que leurs métadonnées, 30 jours.
    client
        .execute(
            "DELETE FROM mail_outbox WHERE status = 'abandoned' AND created_at < now() - interval '30 days'",
            &[],
        )
        .await?;
    let rows = client
        .query(
            "SELECT id, tenant_id, to_address, to_name, from_name, subject, html, attempts \
             FROM mail_outbox WHERE status = 'pending' AND next_attempt_at <= now() \
             ORDER BY next_attempt_at LIMIT 50",
            &[],
        )
        .await?;
    for r in rows {
        let id: uuid::Uuid = r.get("id");
        let tenant_id: uuid::Uuid = r.get("tenant_id");
        let attempts: i32 = r.get("attempts");
        let html = crate::crypto::open("mail_outbox.html", r.get("html"))?;
        let (to, to_name, from_name, subject): (String, String, String, String) = (
            r.get("to_address"),
            r.get("to_name"),
            r.get("from_name"),
            r.get("subject"),
        );
        let mail = OutgoingEmail {
            to: &to,
            to_name: &to_name,
            from_name: &from_name,
            subject: &subject,
            html: &html,
            simulation: None,
            ephemeral: false,
        };
        match deliver(state, tenant_id, mail).await {
            Ok(()) => {
                client
                    .execute("DELETE FROM mail_outbox WHERE id = $1", &[&id])
                    .await?;
                tracing::info!(to = %to, attempts = attempts + 1, "file d'envoi : message remis");
            }
            Err(e) => {
                let error: String = format!("{e:?}").chars().take(300).collect();
                if let Some(step) = RETRY_STEPS.get(attempts as usize) {
                    let delay = (state.config.mail_retry_base_seconds * step) as f64;
                    client
                        .execute(
                            "UPDATE mail_outbox SET attempts = attempts + 1, last_error = $2, \
                             next_attempt_at = now() + make_interval(secs => $3) WHERE id = $1",
                            &[&id, &error, &delay],
                        )
                        .await?;
                } else {
                    client
                        .execute(
                            "UPDATE mail_outbox SET attempts = attempts + 1, last_error = $2, \
                             status = 'abandoned', html = '' WHERE id = $1",
                            &[&id, &error],
                        )
                        .await?;
                    crate::db::audit(
                        &state.pool,
                        tenant_id,
                        None,
                        "mail.abandoned",
                        serde_json::json!({ "to": to, "subject": subject, "error": error }),
                    )
                    .await;
                    tracing::error!(to = %to, "file d'envoi : message abandonné après six tentatives");
                }
            }
        }
    }
    Ok(())
}

/// Messages en attente et abandonnés d'un espace (page Messagerie).
pub async fn queue_counts(
    state: &crate::state::AppState,
    tenant_id: uuid::Uuid,
) -> AppResult<(i64, i64)> {
    let r = state
        .pool
        .get()
        .await?
        .query_one(
            "SELECT count(*) FILTER (WHERE status = 'pending'), count(*) FILTER (WHERE status = 'abandoned') \
             FROM mail_outbox WHERE tenant_id = $1",
            &[&tenant_id],
        )
        .await?;
    Ok((r.get(0), r.get(1)))
}

async fn deliver(
    state: &crate::state::AppState,
    tenant_id: uuid::Uuid,
    mail: OutgoingEmail<'_>,
) -> AppResult<()> {
    let row = state
        .pool
        .get()
        .await?
        .query_opt(
            "SELECT smtp_url, from_address FROM tenant_mail WHERE tenant_id = $1",
            &[&tenant_id],
        )
        .await?;
    let Some(row) = row else {
        return state.mailer.send(mail).await;
    };
    let url = crate::crypto::open("tenant_mail.smtp_url", row.get("smtp_url"))?;
    let from: lettre::Address = row
        .get::<_, String>("from_address")
        .parse()
        .map_err(|_| AppError::BadRequest("Adresse d'expédition de l'espace invalide.".into()))?;
    // Contrôle à chaque envoi : le nom du relais peut avoir changé d'adresse.
    check_relay_url(&url)
        .await
        .map_err(|e| AppError::Internal(anyhow::anyhow!("relais de l'espace : {e}")))?;
    let transport = {
        let mut cache = RELAYS.lock().unwrap_or_else(|e| e.into_inner());
        let map = cache.get_or_insert_with(HashMap::new);
        match map.get(&tenant_id) {
            Some((u, t)) if *u == url => t.clone(),
            _ => {
                let t = smtp_transport(&url)?;
                map.insert(tenant_id, (url.clone(), t.clone()));
                t
            }
        }
    };
    state
        .mailer
        .send_from(mail, Some((&transport, &from)))
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_alternative() {
        let t = html_to_text("<html><head><title>Titre</title></head><body><p>Bonjour Alice,</p><p><a href=\"https://x.fr/i/abc\">Activer</a></p><p>L&#39;équipe</p></body></html>");
        assert!(t.contains("Bonjour Alice,"));
        assert!(t.contains("[https://x.fr/i/abc] Activer"));
        assert!(t.contains("L'équipe"));
        assert!(!t.contains('<'));
        assert!(!t.contains("Titre"));
    }

    #[tokio::test]
    async fn simulation_header() {
        let mailer = Mailer {
            transport: Transport::Log,
            from_address: "securite@exemple.fr".parse().unwrap(),
        };
        let mail = |simulation| OutgoingEmail {
            to: "alice@exemple.fr",
            to_name: "Alice",
            from_name: "Service",
            subject: "Objet",
            html: "<p>x</p>",
            simulation,
            ephemeral: false,
        };
        let raw =
            String::from_utf8(mailer.build(&mail(Some("jeton123"))).unwrap().formatted()).unwrap();
        assert!(raw.contains("X-Vigie-Simulation: jeton123\r\n"));
        let raw = String::from_utf8(mailer.build(&mail(None)).unwrap().formatted()).unwrap();
        assert!(!raw.contains("X-Vigie-Simulation"));
    }

    #[test]
    fn header_values_are_single_line() {
        assert_eq!(clean_header("Objet\r\nBcc: x@y.fr"), "Objet  Bcc: x@y.fr");
    }

    #[tokio::test]
    async fn smtp_url_forces_starttls() {
        assert!(smtp_transport("smtp://relais.exemple.fr:587").is_ok());
        assert!(smtp_transport("smtps://u:p@relais.exemple.fr").is_ok());
        assert!(smtp_transport("smtp://127.0.0.1:1025?tls=none").is_ok());
        assert!(smtp_transport("http://pas-smtp").is_err());
    }
}
