//! A small client for S3-compatible object storage: Amazon S3, Cloudflare
//! R2, Google Cloud Storage (its S3 interoperability mode), Backblaze B2 and
//! MinIO for self-hosted installs. It signs requests with AWS Signature
//! Version 4 and makes the short-lived links browsers use to upload pieces of
//! a file straight to storage.

use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

pub const UNSIGNED: &str = "UNSIGNED-PAYLOAD";

#[derive(Clone)]
pub struct S3 {
    /// Where this server reaches storage, such as http://minio:9000.
    pub endpoint: String,
    /// Where browsers and apps reach storage, such as https://files.example.com.
    pub public_endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key: String,
    pub secret_key: String,
    /// `endpoint/bucket/key` (MinIO, most self-hosted) instead of `bucket.endpoint/key`.
    pub path_style: bool,
    pub http: reqwest::Client,
}

/// One uploaded piece, as storage reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct PartInfo {
    pub number: u32,
    pub size: u64,
    pub etag: String,
}

fn hmac(key: &[u8], data: &str) -> Vec<u8> {
    let mut m = Hmac::<Sha256>::new_from_slice(key).expect("any key length works");
    m.update(data.as_bytes());
    m.finalize().into_bytes().to_vec()
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

/// URI-encode the way SigV4 wants: everything but A-Z a-z 0-9 - _ . ~ is
/// percent-encoded; '/' is kept when encoding a path.
pub fn uri_encode(s: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        let c = b as char;
        if c.is_ascii_alphanumeric() || "-_.~".contains(c) || (keep_slash && c == '/') {
            out.push(c);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The parts of a request that get signed.
pub struct ToSign<'a> {
    pub method: &'a str,
    pub host: &'a str,
    /// Already encoded path, starting with '/'.
    pub path: &'a str,
    /// Query pairs, not yet encoded.
    pub query: Vec<(String, String)>,
    /// Extra headers to sign besides host, lower-case names.
    pub headers: Vec<(String, String)>,
    pub payload_hash: &'a str,
}

fn canonical_query(q: &[(String, String)]) -> String {
    let mut pairs: Vec<(String, String)> = q.iter().map(|(k, v)| (uri_encode(k, false), uri_encode(v, false))).collect();
    pairs.sort();
    pairs.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&")
}

impl S3 {
    fn scope(&self, now: DateTime<Utc>) -> String {
        format!("{}/{}/s3/aws4_request", now.format("%Y%m%d"), self.region)
    }

    fn signature(&self, now: DateTime<Utc>, canonical_request: &str) -> String {
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let to_sign = format!("AWS4-HMAC-SHA256\n{amz_date}\n{}\n{}", self.scope(now), sha256_hex(canonical_request.as_bytes()));
        let k_date = hmac(format!("AWS4{}", self.secret_key).as_bytes(), &now.format("%Y%m%d").to_string());
        let k_region = hmac(&k_date, &self.region);
        let k_service = hmac(&k_region, "s3");
        let k_signing = hmac(&k_service, "aws4_request");
        hex::encode(hmac(&k_signing, &to_sign))
    }

    /// Signs with headers. Returns the headers to send (Authorization,
    /// x-amz-date, x-amz-content-sha256 and any extra ones).
    pub fn sign_headers(&self, r: &ToSign, now: DateTime<Utc>) -> Vec<(String, String)> {
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let mut headers: Vec<(String, String)> = vec![
            ("host".into(), r.host.to_string()),
            ("x-amz-content-sha256".into(), r.payload_hash.to_string()),
            ("x-amz-date".into(), amz_date),
        ];
        headers.extend(r.headers.iter().cloned());
        headers.sort();
        let canon_headers: String = headers.iter().map(|(k, v)| format!("{k}:{}\n", v.trim())).collect();
        let signed = headers.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(";");
        let creq = format!("{}\n{}\n{}\n{canon_headers}\n{signed}\n{}", r.method, r.path, canonical_query(&r.query), r.payload_hash);
        let sig = self.signature(now, &creq);
        let auth = format!("AWS4-HMAC-SHA256 Credential={}/{}, SignedHeaders={signed}, Signature={sig}", self.access_key, self.scope(now));
        let mut out: Vec<(String, String)> = headers.into_iter().filter(|(k, _)| k != "host").collect();
        out.push(("authorization".into(), auth));
        out
    }

    /// A link anyone holding it can use until it expires. The extra headers
    /// (such as content-length) become part of the signature, so the caller
    /// must send exactly those values.
    pub fn presign(&self, r: &ToSign, now: DateTime<Utc>, expires_secs: u64) -> String {
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let mut headers: Vec<(String, String)> = vec![("host".into(), r.host.to_string())];
        headers.extend(r.headers.iter().cloned());
        headers.sort();
        let signed = headers.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(";");
        let mut q = r.query.clone();
        q.push(("X-Amz-Algorithm".into(), "AWS4-HMAC-SHA256".into()));
        q.push(("X-Amz-Credential".into(), format!("{}/{}", self.access_key, self.scope(now))));
        q.push(("X-Amz-Date".into(), amz_date));
        q.push(("X-Amz-Expires".into(), expires_secs.to_string()));
        q.push(("X-Amz-SignedHeaders".into(), signed.clone()));
        let canon_headers: String = headers.iter().map(|(k, v)| format!("{k}:{}\n", v.trim())).collect();
        let creq = format!("{}\n{}\n{}\n{canon_headers}\n{signed}\n{}", r.method, r.path, canonical_query(&q), r.payload_hash);
        let sig = self.signature(now, &creq);
        format!("{}{}?{}&X-Amz-Signature={sig}", self.scheme_host_prefix(true), r.path, canonical_query(&q))
    }

    fn base(&self, public: bool) -> &str {
        let e = if public && !self.public_endpoint.is_empty() { &self.public_endpoint } else { &self.endpoint };
        e.trim_end_matches('/')
    }

    /// "https://host" for the internal or public endpoint, with the bucket in
    /// the host name when not path-style.
    fn scheme_host_prefix(&self, public: bool) -> String {
        let b = self.base(public);
        if self.path_style {
            b.to_string()
        } else {
            let (scheme, rest) = b.split_once("://").unwrap_or(("https", b));
            format!("{scheme}://{}.{rest}", self.bucket)
        }
    }

    fn host(&self, public: bool) -> String {
        let p = self.scheme_host_prefix(public);
        p.split_once("://").map(|(_, h)| h.to_string()).unwrap_or(p)
    }

    /// Encoded request path for a key.
    pub fn path(&self, key: &str) -> String {
        if self.path_style {
            format!("/{}/{}", uri_encode(&self.bucket, false), uri_encode(key, true))
        } else {
            format!("/{}", uri_encode(key, true))
        }
    }

    async fn send(&self, method: &str, key: &str, query: Vec<(String, String)>, body: Option<reqwest::Body>, extra: Vec<(String, String)>) -> Result<reqwest::Response> {
        let path = self.path(key);
        let host = self.host(false);
        let r = ToSign { method, host: &host, path: &path, query: query.clone(), headers: extra.clone(), payload_hash: UNSIGNED };
        let headers = self.sign_headers(&r, Utc::now());
        let qs = canonical_query(&query);
        let url = format!("{}{}{}", self.scheme_host_prefix(false), path, if qs.is_empty() { String::new() } else { format!("?{qs}") });
        let mut rb = self.http.request(method.parse()?, url);
        for (k, v) in headers { rb = rb.header(k, v); }
        if let Some(b) = body { rb = rb.body(b); }
        let resp = rb.send().await.context("object storage can't be reached")?;
        Ok(resp)
    }

    async fn ok(&self, resp: reqwest::Response, what: &str) -> Result<reqwest::Response> {
        if resp.status().is_success() {
            return Ok(resp);
        }
        let status = resp.status();
        let body: String = resp.text().await.unwrap_or_default().chars().take(300).collect();
        bail!("object storage refused {what} ({status}): {}", xml_tag(&body, "Code").unwrap_or(body))
    }

    pub async fn put(&self, key: &str, body: Vec<u8>) -> Result<()> {
        let len = body.len().to_string();
        let resp = self.send("PUT", key, vec![], Some(body.into()), vec![("content-length".into(), len)]).await?;
        self.ok(resp, "the upload").await?;
        Ok(())
    }

    /// The object's bytes as a stream.
    pub async fn get(&self, key: &str) -> Result<reqwest::Response> {
        let resp = self.send("GET", key, vec![], None, vec![]).await?;
        self.ok(resp, "the download").await
    }

    pub async fn delete(&self, key: &str) -> Result<()> {
        let resp = self.send("DELETE", key, vec![], None, vec![]).await?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND { return Ok(()); }
        self.ok(resp, "the delete").await?;
        Ok(())
    }

    /// Size of an object, or None if it isn't there.
    pub async fn size(&self, key: &str) -> Result<Option<u64>> {
        let resp = self.send("HEAD", key, vec![], None, vec![]).await?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND { return Ok(None); }
        let resp = self.ok(resp, "the size check").await?;
        Ok(resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()))
    }

    pub async fn create_multipart(&self, key: &str) -> Result<String> {
        let resp = self.send("POST", key, vec![("uploads".into(), String::new())], None, vec![]).await?;
        let body = self.ok(resp, "starting the upload").await?.text().await?;
        xml_tag(&body, "UploadId").ok_or_else(|| anyhow!("object storage gave no upload id"))
    }

    /// A link for uploading one piece of exactly `len` bytes.
    pub fn presign_part(&self, key: &str, upload_id: &str, number: u32, len: u64, expires_secs: u64) -> String {
        let path = self.path(key);
        let host = self.host(true);
        let r = ToSign {
            method: "PUT", host: &host, path: &path,
            query: vec![("partNumber".into(), number.to_string()), ("uploadId".into(), upload_id.to_string())],
            headers: vec![("content-length".into(), len.to_string())],
            payload_hash: UNSIGNED,
        };
        self.presign(&r, Utc::now(), expires_secs)
    }

    pub async fn list_parts(&self, key: &str, upload_id: &str) -> Result<Vec<PartInfo>> {
        let mut out = vec![];
        let mut marker = 0u32;
        loop {
            let mut q = vec![("uploadId".to_string(), upload_id.to_string())];
            if marker > 0 { q.push(("part-number-marker".into(), marker.to_string())); }
            let resp = self.send("GET", key, q, None, vec![]).await?;
            let body = self.ok(resp, "listing the pieces").await?.text().await?;
            for p in xml_all(&body, "Part") {
                let number: u32 = xml_tag(&p, "PartNumber").and_then(|v| v.parse().ok()).unwrap_or(0);
                let size: u64 = xml_tag(&p, "Size").and_then(|v| v.parse().ok()).unwrap_or(0);
                let etag = xml_tag(&p, "ETag").unwrap_or_default();
                if number > 0 { out.push(PartInfo { number, size, etag }); }
            }
            let truncated = xml_tag(&body, "IsTruncated").map(|v| v == "true").unwrap_or(false);
            let next: u32 = xml_tag(&body, "NextPartNumberMarker").and_then(|v| v.parse().ok()).unwrap_or(0);
            if !truncated || next <= marker { break; }
            marker = next;
        }
        Ok(out)
    }

    pub async fn complete_multipart(&self, key: &str, upload_id: &str, parts: &[PartInfo]) -> Result<()> {
        let mut xml = String::from("<CompleteMultipartUpload>");
        for p in parts {
            xml.push_str(&format!("<Part><PartNumber>{}</PartNumber><ETag>{}</ETag></Part>", p.number, xml_escape(&p.etag)));
        }
        xml.push_str("</CompleteMultipartUpload>");
        let len = xml.len().to_string();
        let resp = self.send("POST", key, vec![("uploadId".into(), upload_id.to_string())], Some(xml.into()), vec![("content-length".into(), len)]).await?;
        let resp = self.ok(resp, "finishing the upload").await?;
        // S3 can answer 200 and still put an error in the body.
        let body = resp.text().await.unwrap_or_default();
        if body.contains("<Error>") {
            bail!("object storage refused finishing the upload: {}", xml_tag(&body, "Code").unwrap_or_default());
        }
        Ok(())
    }

    /// Make the bucket if it isn't there yet (MinIO or SeaweedFS on the same
    /// machine start empty). Hosted storage often refuses this to a key that
    /// may only read and write, which is fine when the bucket exists.
    pub async fn ensure_bucket(&self) -> Result<()> {
        let resp = self.send("HEAD", "", vec![], None, vec![]).await?;
        if resp.status().is_success() { return Ok(()); }
        if resp.status() != reqwest::StatusCode::NOT_FOUND {
            bail!("object storage answered {} for the bucket {}", resp.status(), self.bucket);
        }
        let resp = self.send("PUT", "", vec![], None, vec![("content-length".into(), "0".into())]).await?;
        self.ok(resp, "making the bucket").await?;
        Ok(())
    }

    /// A link for reading one object, good for `expires_secs`.
    pub fn presign_get(&self, key: &str, expires_secs: u64) -> String {
        let path = self.path(key);
        let host = self.host(true);
        let r = ToSign { method: "GET", host: &host, path: &path, query: vec![], headers: vec![], payload_hash: UNSIGNED };
        self.presign(&r, Utc::now(), expires_secs)
    }

    /// Every key that starts with `prefix` (ListObjectsV2, page by page).
    pub async fn list_keys(&self, prefix: &str) -> Result<Vec<String>> {
        let mut out = vec![];
        let mut token: Option<String> = None;
        loop {
            let mut q = vec![("list-type".to_string(), "2".to_string()), ("prefix".to_string(), prefix.to_string())];
            if let Some(t) = &token { q.push(("continuation-token".into(), t.clone())); }
            let resp = self.send("GET", "", q, None, vec![]).await?;
            let body = self.ok(resp, "listing files").await?.text().await?;
            for c in xml_all(&body, "Contents") {
                if let Some(k) = xml_tag(&c, "Key") { out.push(k); }
            }
            let truncated = xml_tag(&body, "IsTruncated").map(|v| v == "true").unwrap_or(false);
            token = xml_tag(&body, "NextContinuationToken");
            if !truncated || token.is_none() || out.len() > 1_000_000 { break; }
        }
        Ok(out)
    }

    pub async fn abort_multipart(&self, key: &str, upload_id: &str) -> Result<()> {
        let resp = self.send("DELETE", key, vec![("uploadId".into(), upload_id.to_string())], None, vec![]).await?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND { return Ok(()); }
        self.ok(resp, "cancelling the upload").await?;
        Ok(())
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The text of the first `<tag>…</tag>`, enough for S3's simple answers.
pub fn xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let a = xml.find(&open)? + open.len();
    let b = xml[a..].find(&close)? + a;
    Some(xml_unescape(xml[a..b].trim()))
}

fn xml_unescape(s: &str) -> String {
    s.replace("&quot;", "\"").replace("&#34;", "\"").replace("&apos;", "'").replace("&#39;", "'")
        .replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

fn xml_all(xml: &str, tag: &str) -> Vec<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut out = vec![];
    let mut rest = xml;
    while let Some(a) = rest.find(&open) {
        let after = &rest[a + open.len()..];
        let Some(b) = after.find(&close) else { break };
        out.push(after[..b].to_string());
        rest = &after[b + close.len()..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn example() -> S3 {
        S3 {
            endpoint: "https://s3.amazonaws.com".into(),
            public_endpoint: String::new(),
            region: "us-east-1".into(),
            bucket: "examplebucket".into(),
            access_key: "AKIAIOSFODNN7EXAMPLE".into(),
            secret_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
            path_style: false,
            http: reqwest::Client::new(),
        }
    }

    #[test]
    fn matches_amazons_published_presigned_url_example() {
        // From AWS's "Authenticating requests: using query parameters" page.
        let s = example();
        let now = Utc.with_ymd_and_hms(2013, 5, 24, 0, 0, 0).unwrap();
        let url = s.presign(&ToSign { method: "GET", host: "examplebucket.s3.amazonaws.com", path: "/test.txt", query: vec![], headers: vec![], payload_hash: UNSIGNED }, now, 86400);
        assert!(url.ends_with("X-Amz-Signature=aeeed9bbccd4d02ee5c0109b86d86835f995330da4c265957d157751f604d404"), "{url}");
        assert!(url.starts_with("https://examplebucket.s3.amazonaws.com/test.txt?X-Amz-Algorithm=AWS4-HMAC-SHA256"), "{url}");
    }

    #[test]
    fn matches_amazons_published_get_object_example() {
        // From AWS's "Signature calculations for the Authorization header" page (GET with Range).
        let s = example();
        let now = Utc.with_ymd_and_hms(2013, 5, 24, 0, 0, 0).unwrap();
        let empty = sha256_hex(b"");
        let h = s.sign_headers(&ToSign { method: "GET", host: "examplebucket.s3.amazonaws.com", path: "/test.txt", query: vec![],
            headers: vec![("range".into(), "bytes=0-9".into())], payload_hash: &empty }, now);
        let auth = h.iter().find(|(k, _)| k == "authorization").unwrap().1.clone();
        assert!(auth.ends_with("Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"), "{auth}");
        assert!(auth.contains("SignedHeaders=host;range;x-amz-content-sha256;x-amz-date"), "{auth}");
    }

    #[test]
    fn part_links_sign_the_exact_size_and_use_the_public_address() {
        let mut s = example();
        s.path_style = true;
        s.endpoint = "http://minio:9000".into();
        s.public_endpoint = "https://files.example.com".into();
        let u = s.presign_part("org/incoming/u1/file", "abc", 3, 8_388_608, 900);
        assert!(u.starts_with("https://files.example.com/examplebucket/org/incoming/u1/file?"), "{u}");
        assert!(u.contains("X-Amz-SignedHeaders=content-length%3Bhost") && u.contains("partNumber=3") && u.contains("X-Amz-Expires=900"), "{u}");
    }

    #[test]
    fn reads_simple_xml_answers() {
        let x = "<ListPartsResult><IsTruncated>false</IsTruncated><Part><PartNumber>1</PartNumber><ETag>&quot;a1&quot;</ETag><Size>5</Size></Part><Part><PartNumber>2</PartNumber><ETag>\"b2\"</ETag><Size>7</Size></Part></ListPartsResult>";
        assert_eq!(xml_all(x, "Part").len(), 2);
        assert_eq!(xml_tag(x, "IsTruncated").as_deref(), Some("false"));
        // Storage servers write the quotes around an ETag in different ways.
        for p in xml_all(x, "Part") { assert!(xml_tag(&p, "ETag").unwrap().starts_with('"')); }
        assert_eq!(xml_tag("<ETag>&#34;a&#34;</ETag>", "ETag").as_deref(), Some("\"a\""));
    }
}
