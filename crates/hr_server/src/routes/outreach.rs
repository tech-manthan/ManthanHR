//! Message templates. The server only drafts: it fills in the template for
//! one applicant and hands back the text with mailto and WhatsApp links.
//! HR reads it and sends it from their own email or phone. Nothing here
//! ever sends a message.

use crate::audit;
use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::extract::{Path, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

#[derive(Serialize, sqlx::FromRow, Clone)]
pub struct Template {
    pub id: Option<Uuid>,
    pub name: String,
    pub channel: String,
    pub subject: String,
    pub body: String,
}

pub const PLACEHOLDERS: &[&str] = &["candidate_name", "first_name", "job_title", "company", "my_name", "my_email", "job_location", "matched_skills"];

fn starters() -> Vec<Template> {
    let t = |name: &str, channel: &str, subject: &str, body: &str| Template { id: None, name: name.into(), channel: channel.into(), subject: subject.into(), body: body.into() };
    vec![
        t("First contact", "email", "{{job_title}} role at {{company}}",
          "Hi {{first_name}},\n\nThanks for your interest in the {{job_title}} role at {{company}}. Your experience with {{matched_skills}} stood out to us, and we'd like to set up a short call.\n\nCould you share two or three times that suit you this week?\n\n{{my_name}}\n{{company}}"),
        t("Interview invite", "email", "Interview for {{job_title}} at {{company}}",
          "Hi {{first_name}},\n\nWe'd like to invite you to an interview for the {{job_title}} role. I'll send a calendar invite with the joining link once we agree a time.\n\n{{my_name}}"),
        t("Not moving forward", "email", "Your application for {{job_title}}",
          "Hi {{first_name}},\n\nThank you for applying for the {{job_title}} role at {{company}}. After careful review, we won't be moving forward with your application this time. We appreciate the time you took, and we'll keep your details on file if a better match opens up, unless you'd like us to delete them.\n\n{{my_name}}"),
        t("WhatsApp first contact", "whatsapp", "",
          "Hi {{first_name}}, this is {{my_name}} from {{company}}. Thanks for applying for the {{job_title}} role. Would you have 15 minutes this week for a quick call?"),
    ]
}

#[derive(Deserialize)]
pub struct TemplateInput {
    pub name: String,
    pub channel: Option<String>,
    pub subject: Option<String>,
    pub body: String,
}

fn check(b: &TemplateInput) -> ApiResult<String> {
    let channel = b.channel.clone().unwrap_or_else(|| "email".into());
    if !["email", "whatsapp", "sms"].contains(&channel.as_str()) {
        return Err(ApiError::bad_request("Channel must be email, whatsapp or sms."));
    }
    if b.name.trim().is_empty() || b.body.trim().is_empty() || b.body.len() > 10_000 {
        return Err(ApiError::bad_request("A template needs a name and a message of up to 10,000 characters."));
    }
    Ok(channel)
}

pub async fn list(State(st): State<AppState>, me: CurrentUser) -> ApiResult<Json<Value>> {
    me.require_flag("outreach.templates")?;
    let own: Vec<Template> = sqlx::query_as("SELECT id, name, channel, subject, body FROM message_templates WHERE org_id=$1 ORDER BY name")
        .bind(me.org_id).fetch_all(&st.pool).await?;
    Ok(Json(json!({ "templates": own, "starters": starters(), "placeholders": PLACEHOLDERS })))
}

pub async fn create(State(st): State<AppState>, me: CurrentUser, Json(b): Json<TemplateInput>) -> ApiResult<Json<Template>> {
    me.require(Role::Recruiter)?;
    me.require_flag("outreach.templates")?;
    let channel = check(&b)?;
    let t: Template = sqlx::query_as(
        "INSERT INTO message_templates (id, org_id, name, channel, subject, body, created_by) VALUES ($1,$2,$3,$4,$5,$6,$7)
         RETURNING id, name, channel, subject, body",
    ).bind(Uuid::new_v4()).bind(me.org_id).bind(b.name.trim()).bind(&channel).bind(b.subject.unwrap_or_default()).bind(&b.body).bind(me.id)
    .fetch_one(&st.pool).await?;
    Ok(Json(t))
}

pub async fn update(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Json(b): Json<TemplateInput>) -> ApiResult<Json<Template>> {
    me.require(Role::Recruiter)?;
    let channel = check(&b)?;
    Ok(Json(sqlx::query_as(
        "UPDATE message_templates SET name=$3, channel=$4, subject=$5, body=$6, updated_at=now() WHERE id=$1 AND org_id=$2
         RETURNING id, name, channel, subject, body",
    ).bind(id).bind(me.org_id).bind(b.name.trim()).bind(&channel).bind(b.subject.unwrap_or_default()).bind(&b.body)
    .fetch_one(&st.pool).await?))
}

pub async fn delete(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    let r = sqlx::query("DELETE FROM message_templates WHERE id=$1 AND org_id=$2").bind(id).bind(me.org_id).execute(&st.pool).await?;
    if r.rows_affected() == 0 { return Err(ApiError::not_found("Template")); }
    Ok(Json(json!({ "deleted": true })))
}

pub fn render(text: &str, vars: &[(&str, String)]) -> (String, Vec<String>) {
    let mut out = String::with_capacity(text.len());
    let mut missing = vec![];
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else { out.push_str(&rest[start..]); rest = ""; break };
        let key = after[..end].trim();
        match vars.iter().find(|(k, _)| *k == key) {
            Some((_, v)) if !v.is_empty() => out.push_str(v),
            _ => missing.push(key.to_string()),
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    (out, missing)
}

pub(crate) fn pct(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { o.push(b as char) } else { o.push_str(&format!("%{b:02X}")) }
    }
    o
}

#[derive(Deserialize)]
pub struct DraftReq {
    /// One of the company's templates.
    pub template_id: Option<Uuid>,
    /// Or a starter by name.
    pub starter: Option<String>,
}

/// Fill a template in for one applicant. Returns text and links only.
pub async fn draft(State(st): State<AppState>, me: CurrentUser, Path(app_id): Path<Uuid>, Json(b): Json<DraftReq>) -> ApiResult<Json<Value>> {
    me.require(Role::Recruiter)?;
    me.require_flag("outreach.templates")?;
    let t: Template = match (b.template_id, &b.starter) {
        (Some(id), _) => sqlx::query_as("SELECT id, name, channel, subject, body FROM message_templates WHERE id=$1 AND org_id=$2")
            .bind(id).bind(me.org_id).fetch_one(&st.pool).await?,
        (None, Some(n)) => starters().into_iter().find(|t| &t.name == n).ok_or_else(|| ApiError::not_found("Starter template"))?,
        _ => return Err(ApiError::bad_request("Pick a template.")),
    };
    let (cname, email, phone, title, location, detail, company): (String, Option<String>, Option<String>, String, Option<String>, Value, String) = sqlx::query_as(
        "SELECT c.name, c.email, c.phone, j.title, j.location, a.score_detail, o.name
         FROM applications a JOIN candidates c ON c.id=a.candidate_id JOIN jobs j ON j.id=a.job_id JOIN orgs o ON o.id=a.org_id
         WHERE a.id=$1 AND a.org_id=$2",
    ).bind(app_id).bind(me.org_id).fetch_one(&st.pool).await?;
    let matched: Vec<String> = detail.get("matched_required").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    let first = cname.split_whitespace().next().unwrap_or(&cname).to_string();
    let vars = [
        ("candidate_name", cname.clone()),
        ("first_name", first),
        ("job_title", title),
        ("company", company),
        ("my_name", me.name.clone()),
        ("my_email", me.email.clone()),
        ("job_location", location.unwrap_or_default()),
        ("matched_skills", if matched.is_empty() { "the role".into() } else { matched.iter().take(3).cloned().collect::<Vec<_>>().join(", ") }),
    ];
    let (subject, mut missing) = render(&t.subject, &vars);
    let (body, m2) = render(&t.body, &vars);
    missing.extend(m2);
    missing.sort();
    missing.dedup();
    let mailto = email.as_ref().map(|e| format!("mailto:{}?subject={}&body={}", pct(e).replace("%40", "@"), pct(&subject), pct(&body)));
    let digits: String = phone.as_deref().unwrap_or("").chars().filter(|c| c.is_ascii_digit()).collect();
    let wa_number = if digits.len() == 10 { format!("91{digits}") } else { digits.clone() };
    let whatsapp = (!digits.is_empty()).then(|| format!("https://wa.me/{wa_number}?text={}", pct(&body)));
    audit::log(&st.pool, me.org_id, Some(me.id), "outreach.drafted", "application", Some(app_id.to_string()), json!({ "template": t.name })).await?;
    Ok(Json(json!({
        "channel": t.channel, "to_email": email, "to_phone": phone,
        "subject": subject, "body": body, "missing": missing,
        "mailto": mailto, "whatsapp": whatsapp,
        "note": "Nothing has been sent. Review the message and send it yourself.",
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fills_and_reports_missing() {
        let (out, missing) = render("Hi {{ first_name }}, re {{job_title}} {{nope}}", &[("first_name", "Asha".into()), ("job_title", "Dev".into())]);
        assert_eq!(out, "Hi Asha, re Dev ");
        assert_eq!(missing, vec!["nope"]);
        assert_eq!(render("no {{ end", &[]).0, "no {{ end");
    }
    #[test]
    fn encodes_links() {
        assert_eq!(pct("a b&c"), "a%20b%26c");
    }
}
