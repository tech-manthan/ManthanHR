//! Gmail and Outlook mailboxes connected through their own sign-in (OAuth 2
//! with PKCE), as the architecture doc planned, instead of an app password.
//!
//! The app asks only to read mail (`gmail.readonly`, `Mail.Read`). It keeps
//! its own list of messages it has read, so it never needs the right to
//! change, label or delete anything in the mailbox.

use crate::config::Settings;
use anyhow::{anyhow, bail, Context, Result};
use base64::engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use rand::RngCore;
use serde_json::Value;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider { Gmail, Outlook }

impl Provider {
    pub fn parse(s: &str) -> Option<Provider> {
        match s { "gmail" => Some(Provider::Gmail), "outlook" => Some(Provider::Outlook), _ => None }
    }
    pub fn as_str(self) -> &'static str {
        match self { Provider::Gmail => "gmail", Provider::Outlook => "outlook" }
    }
    pub fn configured(self, s: &Settings) -> bool {
        match self {
            Provider::Gmail => !s.google_client_id.is_empty() && !s.google_client_secret.is_empty(),
            Provider::Outlook => !s.microsoft_client_id.is_empty() && !s.microsoft_client_secret.is_empty(),
        }
    }
    fn client(self, s: &Settings) -> (&str, &str) {
        match self {
            Provider::Gmail => (&s.google_client_id, &s.google_client_secret),
            Provider::Outlook => (&s.microsoft_client_id, &s.microsoft_client_secret),
        }
    }
    pub(crate) fn scope(self) -> &'static str {
        match self {
            Provider::Gmail => "https://www.googleapis.com/auth/gmail.readonly",
            Provider::Outlook => "offline_access https://graph.microsoft.com/Mail.Read https://graph.microsoft.com/User.Read",
        }
    }
    fn auth_url(self, s: &Settings) -> String {
        match self {
            Provider::Gmail => s.google_auth_url.clone(),
            Provider::Outlook => format!("{}/{}/oauth2/v2.0/authorize", s.microsoft_login_url.trim_end_matches('/'), tenant(s)),
        }
    }
    fn token_url(self, s: &Settings) -> String {
        match self {
            Provider::Gmail => s.google_token_url.clone(),
            Provider::Outlook => format!("{}/{}/oauth2/v2.0/token", s.microsoft_login_url.trim_end_matches('/'), tenant(s)),
        }
    }
}

fn tenant(s: &Settings) -> String {
    let t = s.microsoft_tenant.trim();
    if !t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.') { t.to_string() } else { "common".into() }
}

pub fn redirect_uri(s: &Settings) -> String {
    format!("{}/api/v1/public/mail-signin/callback", s.public_url.trim_end_matches('/'))
}

/// A random value, as URL-safe text.
pub fn random_text(bytes: usize) -> String {
    let mut b = vec![0u8; bytes];
    rand::thread_rng().fill_bytes(&mut b);
    URL_SAFE_NO_PAD.encode(b)
}

pub fn hash(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

/// PKCE: the challenge sent with the sign-in for a verifier kept here.
pub fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// The address to send the person to for signing in.
pub fn sign_in_url(p: Provider, s: &Settings, state: &str, verifier: &str, login_hint: Option<&str>) -> String {
    sign_in_url_for(p, s, state, verifier, login_hint, p.scope(), &redirect_uri(s))
}

/// The same sign-in for other access (such as calendars), coming back to another address.
pub fn sign_in_url_for(p: Provider, s: &Settings, state: &str, verifier: &str, login_hint: Option<&str>, scope: &str, redirect: &str) -> String {
    let (client_id, _) = p.client(s);
    let mut q = vec![
        ("client_id", client_id.to_string()),
        ("redirect_uri", redirect.to_string()),
        ("response_type", "code".into()),
        ("scope", scope.into()),
        ("state", state.into()),
        ("code_challenge", challenge(verifier)),
        ("code_challenge_method", "S256".into()),
    ];
    if p == Provider::Gmail {
        // A refresh token, and the consent screen every time so one is given.
        q.push(("access_type", "offline".into()));
        q.push(("prompt", "consent".into()));
    } else {
        q.push(("prompt", "select_account".into()));
    }
    if let Some(h) = login_hint { q.push(("login_hint", h.into())); }
    let qs: Vec<String> = q.iter().map(|(k, v)| format!("{k}={}", urlencode(v))).collect();
    format!("{}?{}", p.auth_url(s), qs.join("&"))
}

fn urlencode(s: &str) -> String {
    s.bytes().map(|b| match b {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
        _ => format!("%{b:02X}"),
    }).collect()
}

fn http() -> Result<reqwest::Client> {
    // These addresses are set by whoever runs the server, never by a company.
    Ok(reqwest::Client::builder().timeout(std::time::Duration::from_secs(30)).redirect(reqwest::redirect::Policy::none()).build()?)
}

pub struct Tokens { pub access: String, pub refresh: Option<String>, pub id_token: Option<String> }

async fn token_call(p: Provider, s: &Settings, form: Vec<(&str, String)>) -> Result<Tokens> {
    let (client_id, secret) = p.client(s);
    let mut form = form;
    form.push(("client_id", client_id.to_string()));
    form.push(("client_secret", secret.to_string()));
    let r = http()?.post(p.token_url(s)).form(&form).send().await.context("the sign-in service can't be reached")?;
    let status = r.status();
    let v: Value = r.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        let why = v["error_description"].as_str().or(v["error"].as_str()).unwrap_or("refused");
        bail!("the sign-in service said: {}", why.chars().take(200).collect::<String>());
    }
    let access = v["access_token"].as_str().ok_or_else(|| anyhow!("no access token came back"))?.to_string();
    Ok(Tokens { access, refresh: v["refresh_token"].as_str().map(String::from), id_token: v["id_token"].as_str().map(String::from) })
}

/// Swap the one-time code from the callback for tokens.
pub async fn exchange_code(p: Provider, s: &Settings, code: &str, verifier: &str) -> Result<Tokens> {
    exchange_code_for(p, s, code, verifier, &redirect_uri(s)).await
}

pub async fn exchange_code_for(p: Provider, s: &Settings, code: &str, verifier: &str, redirect: &str) -> Result<Tokens> {
    token_call(p, s, vec![
        ("grant_type", "authorization_code".into()),
        ("code", code.into()),
        ("redirect_uri", redirect.to_string()),
        ("code_verifier", verifier.into()),
    ]).await
}

/// A fresh access token. Microsoft may hand back a new refresh token too.
pub async fn refresh(p: Provider, s: &Settings, refresh_token: &str) -> Result<Tokens> {
    refresh_for(p, s, refresh_token, p.scope()).await
}

pub async fn refresh_for(p: Provider, s: &Settings, refresh_token: &str, scope: &str) -> Result<Tokens> {
    let mut form = vec![("grant_type", "refresh_token".into()), ("refresh_token", refresh_token.to_string())];
    if p == Provider::Outlook { form.push(("scope", scope.into())); }
    token_call(p, s, form).await
}

pub(crate) fn client() -> Result<reqwest::Client> { http() }

async fn get_json(url: &str, token: &str) -> Result<Value> {
    let r = http()?.get(url).bearer_auth(token).send().await.context("the mail service can't be reached")?;
    if !r.status().is_success() {
        bail!("the mail service answered {}", r.status());
    }
    Ok(r.json().await?)
}

/// The mailbox address the person signed in with.
pub async fn account_email(p: Provider, s: &Settings, token: &str) -> Result<String> {
    let v = match p {
        Provider::Gmail => get_json(&format!("{}/gmail/v1/users/me/profile", s.gmail_api_url.trim_end_matches('/')), token).await?,
        Provider::Outlook => get_json(&format!("{}/v1.0/me?$select=mail,userPrincipalName", s.graph_api_url.trim_end_matches('/')), token).await?,
    };
    let e = v["emailAddress"].as_str().or(v["mail"].as_str()).or(v["userPrincipalName"].as_str()).unwrap_or("").to_string();
    if e.is_empty() || e.len() > 320 { bail!("the mail service didn't say which mailbox this is"); }
    Ok(e)
}

/// Folder and label names are kept to plain characters.
pub fn clean_folder(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric() || " -_/.".contains(*c)).take(100).collect::<String>().trim().to_string()
}

/// Ids of recent messages with attachments in the chosen label or folder,
/// newest first, at most 50.
pub async fn list_messages(p: Provider, s: &Settings, token: &str, folder: &str) -> Result<Vec<String>> {
    let folder = clean_folder(folder);
    match p {
        Provider::Gmail => {
            let mut q = "has:attachment newer_than:30d".to_string();
            if !folder.is_empty() { q.push_str(&format!(" label:\"{}\"", folder.replace('"', ""))); }
            let url = format!("{}/gmail/v1/users/me/messages?maxResults=50&q={}", s.gmail_api_url.trim_end_matches('/'), urlencode(&q));
            let v = get_json(&url, token).await?;
            Ok(v["messages"].as_array().map(|a| a.iter().filter_map(|m| m["id"].as_str().map(String::from)).collect()).unwrap_or_default())
        }
        Provider::Outlook => {
            let base = s.graph_api_url.trim_end_matches('/');
            let box_ = if folder.is_empty() || folder.eq_ignore_ascii_case("inbox") { "inbox".to_string() } else {
                // A folder is found by its name; Graph wants its id.
                let f = format!("displayName eq '{folder}'");
                let v = get_json(&format!("{base}/v1.0/me/mailFolders?$select=id&$filter={}", urlencode(&f)), token).await?;
                let id = v["value"][0]["id"].as_str().ok_or_else(|| anyhow!("there's no folder called {folder} in this mailbox"))?.to_string();
                if !safe_id(&id) { bail!("unexpected folder id"); }
                id
            };
            let url = format!("{base}/v1.0/me/mailFolders/{box_}/messages?$top=50&$select=id&$orderby=receivedDateTime%20desc&$filter=hasAttachments%20eq%20true");
            let v = get_json(&url, token).await?;
            Ok(v["value"].as_array().map(|a| a.iter().filter_map(|m| m["id"].as_str().map(String::from)).collect()).unwrap_or_default())
        }
    }
}

/// Message ids are passed back into an address, so only plain ones are used.
pub fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 400 && id.chars().all(|c| c.is_ascii_alphanumeric() || "-_=+".contains(c))
}

/// The whole message as it was sent (MIME), at most `max` bytes.
pub async fn raw_message(p: Provider, s: &Settings, token: &str, id: &str, max: usize) -> Result<Vec<u8>> {
    if !safe_id(id) { bail!("unexpected message id"); }
    match p {
        Provider::Gmail => {
            let v = get_json(&format!("{}/gmail/v1/users/me/messages/{id}?format=raw", s.gmail_api_url.trim_end_matches('/')), token).await?;
            let raw = v["raw"].as_str().ok_or_else(|| anyhow!("no message body"))?;
            if raw.len() > max * 4 / 3 + 16 { bail!("the message is too large"); }
            let raw = raw.trim_end_matches('=');
            Ok(URL_SAFE_NO_PAD.decode(raw).or_else(|_| URL_SAFE.decode(raw))?)
        }
        Provider::Outlook => {
            let url = format!("{}/v1.0/me/messages/{id}/$value", s.graph_api_url.trim_end_matches('/'));
            let mut r = http()?.get(url).bearer_auth(token).send().await?;
            if !r.status().is_success() { bail!("the mail service answered {}", r.status()); }
            let mut out = Vec::new();
            while let Some(chunk) = r.chunk().await? {
                out.extend_from_slice(&chunk);
                if out.len() > max { bail!("the message is too large"); }
            }
            Ok(out)
        }
    }
}

/// Best effort: tell Google to forget the app's access when a mailbox is
/// disconnected. (Microsoft has no such call; access ends when the refresh
/// token is deleted here or the person removes the app in their account.)
pub async fn revoke(p: Provider, s: &Settings, refresh_token: &str) {
    if p != Provider::Gmail || !s.google_token_url.contains("googleapis.com") { return; }
    if let Ok(c) = http() {
        let _ = c.post("https://oauth2.googleapis.com/revoke").form(&[("token", refresh_token)]).send().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_in_address_asks_only_to_read() {
        let s = Settings { google_client_id: "cid".into(), google_client_secret: "x".into(), public_url: "https://hire.example.com".into(), ..Default::default() };
        let u = sign_in_url(Provider::Gmail, &s, "st4te", "verifier-verifier-verifier-verifier-0000", None);
        assert!(u.starts_with("https://accounts.google.com/o/oauth2/v2/auth?client_id=cid"));
        assert!(u.contains("gmail.readonly") && !u.contains("gmail.modify"));
        assert!(u.contains("code_challenge_method=S256") && u.contains("state=st4te"));
        assert!(u.contains(&urlencode("https://hire.example.com/api/v1/public/mail-signin/callback")));
        let s = Settings { microsoft_client_id: "mid".into(), microsoft_tenant: "../evil".into(), ..Default::default() };
        let u = sign_in_url(Provider::Outlook, &s, "s", "v", None);
        assert!(u.starts_with("https://login.microsoftonline.com/common/oauth2/v2.0/authorize?"), "{u}");
        assert!(u.contains("Mail.Read") && !u.contains("Mail.ReadWrite") && !u.contains("Mail.Send"));
    }

    #[test]
    fn pkce_matches_the_rfc_example() {
        // RFC 7636, appendix B.
        assert_eq!(challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    #[test]
    fn ids_and_folders_are_kept_plain() {
        assert!(safe_id("18c2f0a1b2c3d4e5") && safe_id("AAMkAGI2T=="));
        assert!(!safe_id("../../me") && !safe_id("a/b") && !safe_id("x?y") && !safe_id(""));
        assert_eq!(clean_folder("Jobs\" OR label:inbox"), "Jobs OR labelinbox");
    }
}
