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

pub struct OutgoingEmail<'a> {
    pub to: &'a str,
    pub to_name: &'a str,
    pub from_name: &'a str,
    pub subject: &'a str,
    pub html: &'a str,
    /// Jeton d'une simulation : en-tête `X-Vigie-Simulation`, lu par le bouton
    /// « Signaler » d'Outlook et de Gmail (et par les filtres anti-spam).
    pub simulation: Option<&'a str>,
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
        let to_address: lettre::Address = mail
            .to
            .parse()
            .map_err(|_| AppError::BadRequest(format!("Adresse invalide : {}", mail.to)))?;
        let from = Mailbox::new(
            Some(clean_header(mail.from_name)),
            self.from_address.clone(),
        );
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
