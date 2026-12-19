//! Background work: checking inboxes and delivering webhooks. Jobs are rows
//! in `background_jobs`, claimed with `FOR UPDATE SKIP LOCKED`, so several
//! workers can run side by side safely.

use mail_parser::MimeHeaders;
use crate::crypto;
use crate::flags;
use crate::intake::{self, Context};
use crate::state::AppState;
use anyhow::{anyhow, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;
use uuid::Uuid;

const MAX_ATTEMPTS: i32 = 5;

pub async fn enqueue(st: &AppState, org_id: Option<Uuid>, kind: &str, payload: Value) -> Result<Uuid, sqlx::Error> {
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO background_jobs (id, org_id, kind, payload) VALUES ($1,$2,$3,$4)")
        .bind(id)
        .bind(org_id)
        .bind(kind)
        .bind(payload)
        .execute(&st.pool)
        .await?;
    Ok(id)
}

pub async fn enqueue_webhook(st: &AppState, org_id: Uuid, url: &str, event: &str, data: Value) -> Result<(), sqlx::Error> {
    if url.trim().is_empty() {
        return Ok(());
    }
    enqueue(st, Some(org_id), "webhook", json!({ "url": url, "event": event, "data": data, "org_id": org_id })).await?;
    Ok(())
}

/// Run forever: schedule inbox checks and work through queued jobs.
pub async fn run(st: AppState) {
    tracing::info!("background worker started");
    let mut last_schedule = std::time::Instant::now() - Duration::from_secs(3600);
    loop {
        if last_schedule.elapsed() > Duration::from_secs(60) {
            if let Err(e) = schedule_inbox_checks(&st).await {
                tracing::warn!(error = %e, "could not schedule inbox checks");
            }
            if let Err(e) = crate::routes::uploads::clear_stale(&st).await {
                tracing::warn!(error = %e, "could not clear unfinished uploads");
            }
            if let Err(e) = crate::routes::recordings::check_running(&st).await {
                tracing::warn!(error = %e, "could not check running recordings");
            }
            last_schedule = std::time::Instant::now();
        }
        match run_one(&st).await {
            Ok(true) => continue,
            Ok(false) => tokio::time::sleep(Duration::from_secs(2)).await,
            Err(e) => {
                tracing::warn!(error = %e, "worker error");
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        }
    }
}

/// Claim and run one job. Returns false when nothing was waiting.
pub async fn run_one(st: &AppState) -> Result<bool> {
    let job: Option<(Uuid, Option<Uuid>, String, Value, i32)> = sqlx::query_as(
        "UPDATE background_jobs SET status='running', attempts = attempts + 1, updated_at = now()
         WHERE id = (SELECT id FROM background_jobs WHERE status='queued' AND run_after <= now()
                     ORDER BY run_after LIMIT 1 FOR UPDATE SKIP LOCKED)
         RETURNING id, org_id, kind, payload, attempts",
    )
    .fetch_optional(&st.pool)
    .await?;
    let Some((id, org_id, kind, payload, attempts)) = job else { return Ok(false) };

    let result = match kind.as_str() {
        "webhook" => deliver_webhook(st, &payload).await,
        "imap_poll" => poll_inbox(st, org_id, &payload).await,
        "transcode_recording" => match payload["recording_id"].as_str().and_then(|v| v.parse().ok()) {
            Some(id) => crate::routes::recordings::process(st, id).await,
            None => Err(anyhow!("no recording id")),
        },
        "process_upload" => match payload["upload_id"].as_str().and_then(|v| v.parse().ok()) {
            Some(id) => crate::routes::uploads::process(st, id).await,
            None => Err(anyhow!("no upload id")),
        },
        other => Err(anyhow!("unknown job kind {other}")),
    };
    match result {
        Ok(()) => {
            sqlx::query("UPDATE background_jobs SET status='done', last_error=NULL, updated_at=now() WHERE id=$1").bind(id).execute(&st.pool).await?;
        }
        Err(e) => {
            let done = attempts >= MAX_ATTEMPTS;
            // Wait longer after each failure: 30s, 2m, 8m, 32m.
            let wait = 30 * 4_i64.pow((attempts - 1).max(0) as u32);
            sqlx::query("UPDATE background_jobs SET status=$2, last_error=$3, run_after = now() + make_interval(secs => $4), updated_at=now() WHERE id=$1")
                .bind(id)
                .bind(if done { "failed" } else { "queued" })
                .bind(e.to_string())
                .bind(wait as f64)
                .execute(&st.pool)
                .await?;
            tracing::warn!(job = %id, kind, error = %e, "background job failed");
        }
    }
    Ok(true)
}

/// Each company's webhook signing secret, worked out from the server's key
/// so nothing extra is stored. Admins see it with GET /org/webhook-secret.
pub fn webhook_secret(key: &[u8; 32], org_id: Uuid) -> String {
    use hmac::{Hmac, Mac};
    let mut m = Hmac::<sha2::Sha256>::new_from_slice(key).expect("any key length works");
    m.update(format!("webhook:{org_id}").as_bytes());
    format!("whsec_{}", hex::encode(m.finalize().into_bytes()))
}

/// The X-HR-Signature value: sha256= and the HMAC of "<timestamp>.<body>".
/// The receiver recomputes it with its secret and checks the timestamp is
/// recent, so a copied request can't be replayed later or faked.
pub fn webhook_signature(secret: &str, timestamp: i64, body: &[u8]) -> String {
    use hmac::{Hmac, Mac};
    let mut m = Hmac::<sha2::Sha256>::new_from_slice(secret.as_bytes()).expect("any key length works");
    m.update(timestamp.to_string().as_bytes());
    m.update(b".");
    m.update(body);
    format!("sha256={}", hex::encode(m.finalize().into_bytes()))
}

async fn deliver_webhook(st: &AppState, p: &Value) -> Result<()> {
    let url = p["url"].as_str().ok_or_else(|| anyhow!("webhook without url"))?;
    let (host, port) = crate::net::url_host(url)?;
    crate::net::check_host(&host, port, st.settings.allow_private_network).await?;
    let org_id: Uuid = p["org_id"].as_str().and_then(|s| s.parse().ok()).ok_or_else(|| anyhow!("webhook without company"))?;
    let body = serde_json::to_vec(&json!({ "event": p["event"], "data": p["data"], "sent_at": chrono::Utc::now() }))?;
    let ts = chrono::Utc::now().timestamp();
    let sig = webhook_signature(&webhook_secret(&st.secret_key, org_id), ts, &body);
    let resp = st.http.post(url)
        .header("X-HR-Event", p["event"].as_str().unwrap_or(""))
        .header("X-HR-Timestamp", ts.to_string())
        .header("X-HR-Signature", sig)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body)
        .timeout(Duration::from_secs(15)).send().await?;
    if !resp.status().is_success() {
        return Err(anyhow!("webhook answered {}", resp.status()));
    }
    Ok(())
}

async fn schedule_inbox_checks(st: &AppState) -> Result<()> {
    let sources: Vec<(Uuid, Uuid, String, Option<chrono::DateTime<chrono::Utc>>)> = sqlx::query_as(
        "SELECT s.id, s.org_id, o.plan, s.last_run_at FROM intake_sources s JOIN orgs o ON o.id = s.org_id
         WHERE s.enabled AND s.kind = 'imap'
           AND NOT EXISTS (SELECT 1 FROM background_jobs b WHERE b.kind='imap_poll' AND b.status IN ('queued','running')
                           AND b.payload->>'source_id' = s.id::text)",
    )
    .fetch_all(&st.pool)
    .await?;
    for (id, org_id, plan, last) in sources {
        let f = flags::resolve(&st.pool, &st.flags, org_id, &plan, None).await?;
        if !f.on("intake.imap") {
            continue;
        }
        let every = f.int("intake.imap_poll_minutes", 15).max(1);
        let due = last.map(|t| chrono::Utc::now() - t > chrono::Duration::minutes(every)).unwrap_or(true);
        if due {
            enqueue(st, Some(org_id), "imap_poll", json!({ "source_id": id })).await?;
        }
    }
    Ok(())
}

#[derive(Debug, Deserialize, Clone)]
pub struct ImapConfig {
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    pub username: String,
    /// Encrypted with the server key.
    pub password: String,
    #[serde(default = "default_mailbox")]
    pub mailbox: String,
}
fn default_port() -> u16 { 993 }
fn default_mailbox() -> String { "INBOX".into() }

/// A resume found in one email.
#[derive(Debug, Clone)]
pub struct MailResume {
    pub subject: String,
    pub from_name: Option<String>,
    pub from_email: Option<String>,
    pub filename: String,
    pub bytes: Vec<u8>,
}

/// Pull resume attachments out of one raw email.
pub fn resumes_in_message(raw: &[u8]) -> Vec<MailResume> {
    let Some(msg) = mail_parser::MessageParser::default().parse(raw) else { return vec![] };
    let subject = msg.subject().unwrap_or("(no subject)").to_string();
    let (from_name, from_email) = msg
        .from()
        .and_then(|a| a.first())
        .map(|a| (a.name().map(String::from), a.address().map(String::from)))
        .unwrap_or((None, None));
    let mut out = vec![];
    for part in msg.attachments() {
        let Some(name) = part.attachment_name() else { continue };
        if !hr_core::extract::is_resume_file(std::path::Path::new(name)) {
            continue;
        }
        out.push(MailResume { subject: subject.clone(), from_name: from_name.clone(), from_email: from_email.clone(), filename: name.to_string(), bytes: part.contents().to_vec() });
    }
    out
}

fn fetch_unseen(cfg: &ImapConfig, addr: std::net::SocketAddr, password: &str) -> Result<Vec<Vec<u8>>> {
    let tls = native_tls::TlsConnector::builder().build()?;
    // Connect to the address that was checked, with the name for TLS.
    let client = imap::connect(addr, &cfg.host, &tls)?;
    let mut session = client.login(&cfg.username, password).map_err(|(e, _)| anyhow!("sign-in to the inbox failed: {e}"))?;
    session.select(&cfg.mailbox)?;
    let ids = session.search("UNSEEN")?;
    let mut out = vec![];
    if !ids.is_empty() {
        // Fetch at most 50 messages a run, so one large backlog cannot stall.
        let set: Vec<String> = ids.iter().take(50).map(|i| i.to_string()).collect();
        let msgs = session.fetch(set.join(","), "RFC822")?;
        for m in msgs.iter() {
            if let Some(b) = m.body() {
                out.push(b.to_vec());
            }
        }
    }
    let _ = session.logout();
    Ok(out)
}

async fn poll_inbox(st: &AppState, org_id: Option<Uuid>, p: &Value) -> Result<()> {
    let org_id = org_id.ok_or_else(|| anyhow!("inbox job without company"))?;
    let source_id: Uuid = p["source_id"].as_str().ok_or_else(|| anyhow!("no source id"))?.parse()?;
    let (config, job_id, plan): (Value, Option<Uuid>, String) = sqlx::query_as(
        "SELECT s.config, s.job_id, o.plan FROM intake_sources s JOIN orgs o ON o.id = s.org_id WHERE s.id=$1 AND s.org_id=$2 AND s.enabled",
    )
    .bind(source_id)
    .bind(org_id)
    .fetch_one(&st.pool)
    .await?;
    let cfg: ImapConfig = serde_json::from_value(config)?;
    let password = crypto::decrypt(&st.secret_key, &cfg.password)?;
    let f = flags::resolve(&st.pool, &st.flags, org_id, &plan, None).await?;

    let addr = crate::net::resolve_checked(&cfg.host, cfg.port, st.settings.allow_private_network).await?;
    let cfg2 = cfg.clone();
    let fetched = tokio::task::spawn_blocking(move || fetch_unseen(&cfg2, addr, &password)).await?;
    let raws = match fetched {
        Ok(r) => r,
        Err(e) => {
            sqlx::query("UPDATE intake_sources SET last_run_at=now(), last_status=$2 WHERE id=$1").bind(source_id).bind(format!("Error: {e}")).execute(&st.pool).await?;
            return Err(e);
        }
    };
    let cx = Context {
        org_id,
        user_id: None,
        job_id,
        source: "email".into(),
        source_id: Some(source_id),
        auto_merge: f.on("dedupe.auto_merge"),
        webhook: f.on("integrations.webhook").then(|| f.str("integrations.webhook_url")),
        consent_text: None,
    };
    let mut count = 0;
    for raw in raws {
        for r in resumes_in_message(&raw) {
            let extra = hr_core::CandidateInput { name: r.from_name.clone().unwrap_or_default(), email: r.from_email.clone(), ..Default::default() };
            let label = format!("{} ({})", r.filename, r.subject);
            let _ = intake::ingest_file(st, &cx, &label, r.bytes, Some(extra)).await;
            count += 1;
        }
    }
    sqlx::query("UPDATE intake_sources SET last_run_at=now(), last_status=$2 WHERE id=$1")
        .bind(source_id)
        .bind(format!("OK: {count} resume(s) read"))
        .execute(&st.pool)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_resume_attachment() {
        let raw = b"From: Asha Rao <asha@example.com>\r\nSubject: Application for Rust developer\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b1\"\r\n\r\n--b1\r\nContent-Type: text/plain\r\n\r\nPlease find my resume attached.\r\n--b1\r\nContent-Type: text/plain; name=\"asha_resume.txt\"\r\nContent-Disposition: attachment; filename=\"asha_resume.txt\"\r\n\r\nAsha Rao\r\nRust, PostgreSQL\r\n--b1\r\nContent-Type: image/png; name=\"logo.png\"\r\nContent-Disposition: attachment; filename=\"logo.png\"\r\n\r\nxx\r\n--b1--\r\n";
        let r = super::resumes_in_message(raw);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].filename, "asha_resume.txt");
        assert_eq!(r[0].from_email.as_deref(), Some("asha@example.com"));
        assert_eq!(r[0].from_name.as_deref(), Some("Asha Rao"));
        assert!(String::from_utf8_lossy(&r[0].bytes).contains("PostgreSQL"));
    }
}
