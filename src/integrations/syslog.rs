// SPDX-License-Identifier: Apache-2.0
//! Export syslog (RFC 5424) du journal d'audit, pour un SIEM.
//!
//! Réglage d'instance `SYSLOG_TARGET=udp://hôte:514` ou `tcp://hôte:601`. La
//! tâche de fond envoie les nouvelles entrées du journal d'audit (toutes les
//! actions de tous les espaces, connexions comprises) en JSON structuré ; la
//! position atteinte est conservée en base, sans perte ni doublon en cas de
//! redémarrage (à une entrée près si l'envoi échoue au milieu d'un lot).

use tokio::io::AsyncWriteExt;

use crate::state::AppState;

/// Ligne syslog RFC 5424 : facilité « security » (13), sévérité « notice » (5).
pub fn format_line(timestamp: &str, hostname: &str, msgid: &str, json: &str) -> String {
    let pri = 13 * 8 + 5;
    let clean = |s: &str| -> String {
        s.chars()
            .map(|c| if c.is_ascii_graphic() { c } else { '-' })
            .take(32)
            .collect()
    };
    let msgid = clean(msgid);
    let msgid = if msgid.is_empty() {
        "-".to_string()
    } else {
        msgid
    };
    format!(
        "<{pri}>1 {timestamp} {} vigie - {msgid} - {json}",
        clean(hostname)
    )
}

enum Target {
    Udp(String),
    Tcp(String),
}

fn parse_target(target: &str) -> Option<Target> {
    if let Some(addr) = target.strip_prefix("udp://") {
        Some(Target::Udp(addr.to_string()))
    } else {
        target
            .strip_prefix("tcp://")
            .map(|a| Target::Tcp(a.to_string()))
    }
}

pub async fn export(state: &AppState) -> anyhow::Result<()> {
    let Some(target) = state.config.syslog_target.as_deref() else {
        return Ok(());
    };
    let target = parse_target(target).ok_or_else(|| {
        anyhow::anyhow!("SYSLOG_TARGET : udp://hôte:port ou tcp://hôte:port attendu")
    })?;
    let client = state.pool.get().await?;
    let rows = client
        .query(
            "SELECT a.id, a.action, a.detail, a.user_id, t.slug, \
                    to_char(a.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS ts \
             FROM audit_log a LEFT JOIN tenants t ON t.id = a.tenant_id \
             WHERE a.id > (SELECT last_audit FROM siem_cursor) ORDER BY a.id LIMIT 500",
            &[],
        )
        .await?;
    if rows.is_empty() {
        return Ok(());
    }
    let hostname = std::env::var("HOSTNAME").unwrap_or_else(|_| "vigie".into());
    let lines: Vec<(i64, String)> = rows
        .iter()
        .map(|r| {
            let action: String = r.get("action");
            let json = serde_json::json!({
                "id": r.get::<_, i64>("id"),
                "tenant": r.get::<_, Option<String>>("slug"),
                "user_id": r.get::<_, Option<uuid::Uuid>>("user_id"),
                "action": action,
                "detail": r.get::<_, serde_json::Value>("detail"),
            });
            (
                r.get("id"),
                format_line(
                    &r.get::<_, String>("ts"),
                    &hostname,
                    &action,
                    &json.to_string(),
                ),
            )
        })
        .collect();
    let mut last = 0i64;
    match target {
        Target::Udp(addr) => {
            let socket = tokio::net::UdpSocket::bind("0.0.0.0:0").await?;
            socket.connect(&addr).await?;
            for (id, line) in &lines {
                socket.send(line.as_bytes()).await?;
                last = *id;
            }
        }
        Target::Tcp(addr) => {
            let mut stream = tokio::net::TcpStream::connect(&addr).await?;
            for (id, line) in &lines {
                // Cadrage par longueur (RFC 6587, « octet counting »).
                stream
                    .write_all(format!("{} {line}", line.len()).as_bytes())
                    .await?;
                last = *id;
            }
            stream.flush().await?;
        }
    }
    client
        .execute("UPDATE siem_cursor SET last_audit = $1", &[&last])
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc5424_line() {
        let l = format_line(
            "2026-12-13T10:00:00.000Z",
            "pod 1",
            "auth.login",
            "{\"a\":1}",
        );
        assert_eq!(
            l,
            "<109>1 2026-12-13T10:00:00.000Z pod-1 vigie - auth.login - {\"a\":1}"
        );
        assert!(parse_target("udp://siem:514").is_some());
        assert!(parse_target("http://siem").is_none());
    }
}
