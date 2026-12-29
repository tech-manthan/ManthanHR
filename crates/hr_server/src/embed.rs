//! Embeddings: a list of numbers that stands for what a text means, so two
//! texts about the same thing come out close even with different words. Any
//! OpenAI-format service, Ollama (free, local) or Gemini can make them.

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::time::Duration;

/// Texts sent in one request, and the longest text sent (in characters).
pub const BATCH: usize = 16;
pub const MAX_CHARS: usize = 8000;

pub async fn embed(http: &reqwest::Client, kind: &str, base_url: &str, key: Option<&str>, model: &str, texts: &[String]) -> Result<Vec<Vec<f32>>> {
    if texts.is_empty() { return Ok(vec![]); }
    let base = base_url.trim_end_matches('/');
    let texts: Vec<String> = texts.iter().map(|t| t.chars().take(MAX_CHARS).collect()).collect();
    let to = Duration::from_secs(60);
    let v: Value = match kind {
        "openai_compatible" => {
            let mut rb = http.post(format!("{base}/embeddings")).timeout(to).json(&json!({ "model": model, "input": texts }));
            if let Some(k) = key { rb = rb.bearer_auth(k); }
            check(rb.send().await?).await?
        }
        "ollama" => check(http.post(format!("{base}/api/embed")).timeout(to).json(&json!({ "model": model, "input": texts })).send().await?).await?,
        "gemini" => {
            let k = key.ok_or_else(|| anyhow!("this provider needs an API key"))?;
            let reqs: Vec<Value> = texts.iter().map(|t| json!({ "model": format!("models/{model}"), "content": { "parts": [{ "text": t }] } })).collect();
            check(http.post(format!("{base}/v1beta/models/{model}:batchEmbedContents")).timeout(to).header("x-goog-api-key", k)
                .json(&json!({ "requests": reqs })).send().await?).await?
        }
        other => bail!("{other} can't make embeddings"),
    };
    let vecs: Vec<Vec<f32>> = match kind {
        "openai_compatible" => v["data"].as_array().map(|a| a.iter().map(|d| floats(&d["embedding"])).collect()).unwrap_or_default(),
        "ollama" => v["embeddings"].as_array().map(|a| a.iter().map(floats).collect()).unwrap_or_default(),
        _ => v["embeddings"].as_array().map(|a| a.iter().map(|d| floats(&d["values"])).collect()).unwrap_or_default(),
    };
    if vecs.len() != texts.len() || vecs.iter().any(|x| x.is_empty() || x.len() > 8192) {
        bail!("the model's answer didn't have one embedding per text");
    }
    Ok(vecs)
}

fn floats(v: &Value) -> Vec<f32> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_f64()).map(|x| x as f32).filter(|x| x.is_finite()).collect()).unwrap_or_default()
}

async fn check(r: reqwest::Response) -> Result<Value> {
    let status = r.status();
    let body = r.text().await?;
    if !status.is_success() {
        bail!("the provider answered {status}: {}", body.chars().take(200).collect::<String>());
    }
    Ok(serde_json::from_str(&body)?)
}

pub fn cosine(a: &[f32], b: &[f32]) -> f64 {
    if a.len() != b.len() || a.is_empty() { return 0.0; }
    let (mut dot, mut na, mut nb) = (0f64, 0f64, 0f64);
    for (x, y) in a.iter().zip(b) {
        let (x, y) = (*x as f64, *y as f64);
        dot += x * y; na += x * x; nb += y * y;
    }
    if na == 0.0 || nb == 0.0 { 0.0 } else { dot / (na.sqrt() * nb.sqrt()) }
}

pub fn text_hash(model: &str, text: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(format!("{model}\n{text}").as_bytes()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn cosine_of_vectors() {
        assert!((super::cosine(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-9);
        assert_eq!(super::cosine(&[1.0, 0.0], &[0.0, 1.0]), 0.0);
        assert_eq!(super::cosine(&[1.0], &[1.0, 2.0]), 0.0, "different sizes never match");
    }
}
