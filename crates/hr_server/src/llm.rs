//! One way to talk to any AI model the company picks: OpenAI-style APIs
//! (OpenAI, OpenRouter, Groq, Together, vLLM, LM Studio and many more),
//! Anthropic, Google Gemini and Ollama for free local models. The server
//! never needs a model for phase 1 features; this is used only where a
//! company has added a provider and switched a feature on.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use std::time::Duration;

pub struct Provider<'a> {
    pub kind: &'a str,
    pub base_url: &'a str,
    pub api_key: Option<&'a str>,
}

pub fn default_base(kind: &str) -> &'static str {
    match kind {
        "anthropic" => "https://api.anthropic.com",
        "ollama" => "http://localhost:11434",
        "gemini" => "https://generativelanguage.googleapis.com",
        "deepgram" => "https://api.deepgram.com",
        "elevenlabs" => "https://api.elevenlabs.io",
        _ => "",
    }
}

/// Send a system prompt and one user message; get the reply text.
pub async fn chat(http: &reqwest::Client, p: &Provider<'_>, model: &str, system: &str, user: &str) -> Result<String> {
    let base = p.base_url.trim_end_matches('/');
    let to = Duration::from_secs(60);
    let resp: Value = match p.kind {
        "openai_compatible" => {
            let mut rb = http.post(format!("{base}/chat/completions")).timeout(to).json(&json!({
                "model": model,
                "messages": [{ "role": "system", "content": system }, { "role": "user", "content": user }],
            }));
            if let Some(k) = p.api_key { rb = rb.bearer_auth(k); }
            check(rb.send().await?).await?
        }
        "anthropic" => {
            let k = p.api_key.ok_or_else(|| anyhow!("this provider needs an API key"))?;
            check(http.post(format!("{base}/v1/messages")).timeout(to).header("x-api-key", k).header("anthropic-version", "2023-06-01")
                .json(&json!({ "model": model, "max_tokens": 1024, "system": system, "messages": [{ "role": "user", "content": user }] }))
                .send().await?).await?
        }
        "ollama" => check(http.post(format!("{base}/api/chat")).timeout(to)
            .json(&json!({ "model": model, "stream": false, "messages": [{ "role": "system", "content": system }, { "role": "user", "content": user }] }))
            .send().await?).await?,
        "gemini" => {
            let k = p.api_key.ok_or_else(|| anyhow!("this provider needs an API key"))?;
            check(http.post(format!("{base}/v1beta/models/{model}:generateContent")).timeout(to).header("x-goog-api-key", k)
                .json(&json!({ "systemInstruction": { "parts": [{ "text": system }] }, "contents": [{ "role": "user", "parts": [{ "text": user }] }] }))
                .send().await?).await?
        }
        other => return Err(anyhow!("{other} is a speech provider, not a chat model")),
    };
    let text = match p.kind {
        "openai_compatible" => resp.pointer("/choices/0/message/content").and_then(Value::as_str),
        "anthropic" => resp.pointer("/content/0/text").and_then(Value::as_str),
        "ollama" => resp.pointer("/message/content").and_then(Value::as_str),
        "gemini" => resp.pointer("/candidates/0/content/parts/0/text").and_then(Value::as_str),
        _ => None,
    };
    text.map(str::to_string).ok_or_else(|| anyhow!("the model's answer had no text"))
}

async fn check(r: reqwest::Response) -> Result<Value> {
    let status = r.status();
    let body = r.text().await?;
    if !status.is_success() {
        let short: String = body.chars().take(300).collect();
        return Err(anyhow!("the provider answered {status}: {short}"));
    }
    Ok(serde_json::from_str(&body)?)
}
