// SPDX-License-Identifier: Apache-2.0
//! Envoi d'e-mails.
//!
//! MVP : le mode `log` journalise les messages sans les envoyer (le corps est
//! visible au niveau `debug`, pratique pour tester les liens en local).
//! Un adaptateur SMTP est prévu dans la feuille de route (voir ROADMAP.md).

use crate::{config::Config, error::AppResult, AppError};

pub struct OutgoingEmail<'a> {
    pub to: &'a str,
    pub to_name: &'a str,
    pub from_name: &'a str,
    pub subject: &'a str,
    pub html: &'a str,
}

pub async fn send(config: &Config, mail: OutgoingEmail<'_>) -> AppResult<()> {
    match config.mail_mode.as_str() {
        "log" => {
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
        other => Err(AppError::BadRequest(format!(
            "MAIL_MODE « {other} » non pris en charge dans cette version (valeur acceptée : log)."
        ))),
    }
}
