// SPDX-License-Identifier: Apache-2.0
//! Tâches de fond : campagnes planifiées et envois étalés, relances des
//! modules assignés.
//!
//! Chaque réplique lance la boucle ; un verrou consultatif PostgreSQL garantit
//! qu'une seule à la fois traite un tour (pas de relance en double quand le
//! chart déploie plusieurs réplicas).

use std::time::Duration;

use uuid::Uuid;

use crate::{modules::assignments, state::AppState, tenant::Tenant, tenant::TENANT_COLS};

/// Identifiant du verrou consultatif des tâches de fond.
const JOBS_LOCK: i64 = 7_331_001;
/// Trois relances au plus par affectation.
const MAX_REMINDERS: i32 = 3;

pub fn spawn(state: AppState) {
    let every = Duration::from_secs(state.config.jobs_interval_seconds.max(1));
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(every).await;
            let result = run_once(&state).await;
            crate::metrics::job_run(result.is_ok());
            if let Err(e) = result {
                tracing::warn!(error = ?e, "tâches de fond : tour interrompu");
            }
        }
    });
}

pub async fn run_once(state: &AppState) -> anyhow::Result<()> {
    let client = state.pool.get().await?;
    let locked: bool = client
        .query_one("SELECT pg_try_advisory_lock($1)", &[&JOBS_LOCK])
        .await?
        .get(0);
    if !locked {
        return Ok(());
    }
    let campaigns = crate::modules::phishing::run_scheduled(state)
        .await
        .map_err(|e| anyhow::anyhow!("campagnes : {e:?}"));
    let webhooks = crate::integrations::webhooks::deliver_due(state).await;
    let syslog = crate::integrations::syslog::export(state).await;
    let privacy = crate::modules::privacy::purge(state, false).await;
    let outbox = crate::mailer::deliver_queued(state).await;
    let result = reminders(state)
        .await
        .and(campaigns)
        .and(webhooks)
        .and(syslog)
        .and(privacy)
        .and(outbox);
    client
        .execute("SELECT pg_advisory_unlock($1)", &[&JOBS_LOCK])
        .await?;
    result
}

async fn reminders(state: &AppState) -> anyhow::Result<()> {
    let client = state.pool.get().await?;
    let after = state.config.reminder_after_hours;
    let every = state.config.reminder_every_hours;
    let rows = client
        .query(
            &format!(
                "SELECT a.id, a.course_id, c.title, to_char(a.due_at, 'DD/MM/YYYY') AS due, \
                        u.email, u.name, {TENANT_COLS} \
                 FROM course_assignments a \
                 JOIN users u ON u.id = a.user_id AND u.is_active \
                 JOIN courses c ON c.id = a.course_id AND c.published \
                 JOIN tenants t ON t.id = a.tenant_id \
                 WHERE a.completed_at IS NULL AND a.reminders_sent < $1 \
                   AND a.assigned_at <= now() - make_interval(hours => $2) \
                   AND (a.last_reminder_at IS NULL OR a.last_reminder_at <= now() - make_interval(hours => $3)) \
                   AND course_visible(c.tenant_id, c.id, a.tenant_id) \
                   AND module_active(t.licensed_modules, t.disabled_modules, 'formation') \
                 ORDER BY a.due_at LIMIT 200"
            ),
            &[&MAX_REMINDERS, &after, &every],
        )
        .await?;
    let mut sent = 0;
    for r in &rows {
        let id: Uuid = r.get("id");
        let tenant = Tenant::from_row(r);
        let course_id: Uuid = r.get("course_id");
        let (title, due, email, name): (String, String, String, String) =
            (r.get("title"), r.get("due"), r.get("email"), r.get("name"));
        match assignments::notify(state, &tenant, &email, &name, course_id, &title, &due, true)
            .await
        {
            Ok(()) => {
                client
                    .execute(
                        "UPDATE course_assignments SET reminders_sent = reminders_sent + 1, \
                         last_reminder_at = now() WHERE id = $1",
                        &[&id],
                    )
                    .await?;
                sent += 1;
            }
            Err(e) => {
                tracing::warn!(error = ?e, "relance non envoyée");
                break; // relais indisponible : on réessaiera au prochain tour
            }
        }
    }
    if sent > 0 {
        tracing::info!(sent, "relances envoyées");
    }
    Ok(())
}
