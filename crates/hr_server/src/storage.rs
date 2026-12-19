//! Where files are kept: the server's own disk (the default, good for a
//! single self-hosted machine) or S3-compatible object storage (Amazon S3,
//! Cloudflare R2, Google Cloud Storage, MinIO), chosen with `storage` in
//! server.toml or `HR_STORAGE`.
//!
//! Every key starts with the company's id, and every call checks that, so
//! one company can never reach another's files even with a guessed key.
//! Keys are always made by this server, never taken from a browser.

use crate::s3::{PartInfo, S3};
use anyhow::{anyhow, bail, Result};
use axum::body::Body;
use std::path::{Path, PathBuf};
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

#[derive(Clone)]
pub enum Storage {
    Local { root: PathBuf },
    S3(S3),
}

/// Pieces of a large upload are this size, except the last.
pub const PART_SIZE: u64 = 8 * 1024 * 1024;
/// S3 allows at most 10,000 pieces.
pub const MAX_PARTS: u64 = 10_000;

fn check_key(org_id: Uuid, key: &str) -> Result<()> {
    let prefix = format!("{org_id}/");
    if !key.starts_with(&prefix) || key.contains("..") || key.contains('\\') || key.contains("//") {
        bail!("file key does not belong to this company");
    }
    Ok(())
}

impl Storage {
    pub fn local(data_dir: &Path) -> Result<Storage> {
        let root = data_dir.join("files");
        std::fs::create_dir_all(&root)?;
        Ok(Storage::Local { root })
    }

    pub fn from_settings(s: &crate::config::Settings) -> Result<Storage> {
        match s.storage.as_str() {
            "" | "local" => Storage::local(&s.data_dir),
            "s3" => {
                if s.s3_bucket.is_empty() || s.s3_endpoint.is_empty() || s.s3_access_key.is_empty() || s.s3_secret_key.is_empty() {
                    bail!("storage = \"s3\" needs s3_endpoint, s3_bucket, s3_access_key and s3_secret_key (HR_S3_*)");
                }
                Ok(Storage::S3(S3 {
                    endpoint: s.s3_endpoint.clone(),
                    public_endpoint: if s.s3_public_endpoint.is_empty() { s.s3_endpoint.clone() } else { s.s3_public_endpoint.clone() },
                    region: if s.s3_region.is_empty() { "us-east-1".into() } else { s.s3_region.clone() },
                    bucket: s.s3_bucket.clone(),
                    access_key: s.s3_access_key.clone(),
                    secret_key: s.s3_secret_key.clone(),
                    path_style: s.s3_path_style,
                    // Storage is set up by whoever runs the server (often on the
                    // same machine), so this isn't the guarded outside client.
                    http: reqwest::Client::builder().timeout(std::time::Duration::from_secs(600)).build()?,
                }))
            }
            other => bail!("unknown storage {other:?}: use \"local\" or \"s3\""),
        }
    }

    pub fn kind(&self) -> &'static str {
        match self { Storage::Local { .. } => "local", Storage::S3(_) => "s3" }
    }

    fn path_for(root: &Path, org_id: Uuid, key: &str) -> Result<PathBuf> {
        check_key(org_id, key)?;
        Ok(root.join(key))
    }

    /// Store a new file for a company and give back its key.
    pub async fn put(&self, org_id: Uuid, bytes: &[u8]) -> Result<String> {
        let key = format!("{org_id}/{}", Uuid::new_v4());
        match self {
            Storage::Local { root } => {
                let path = root.join(&key);
                tokio::fs::create_dir_all(path.parent().unwrap()).await?;
                tokio::fs::write(&path, bytes).await?;
            }
            Storage::S3(s) => s.put(&key, bytes.to_vec()).await?,
        }
        Ok(key)
    }

    /// The whole file. Only for files already known to be small (resumes).
    pub async fn get(&self, org_id: Uuid, key: &str) -> Result<Vec<u8>> {
        match self {
            Storage::Local { root } => Ok(tokio::fs::read(Self::path_for(root, org_id, key)?).await?),
            Storage::S3(s) => {
                check_key(org_id, key)?;
                Ok(s.get(key).await?.bytes().await?.to_vec())
            }
        }
    }

    /// The file as a stream, for sending it on without holding it in memory.
    pub async fn stream(&self, org_id: Uuid, key: &str) -> Result<Body> {
        match self {
            Storage::Local { root } => {
                let f = tokio::fs::File::open(Self::path_for(root, org_id, key)?).await?;
                Ok(Body::from_stream(tokio_util::io::ReaderStream::with_capacity(f, 64 * 1024)))
            }
            Storage::S3(s) => {
                check_key(org_id, key)?;
                Ok(Body::from_stream(s.get(key).await?.bytes_stream()))
            }
        }
    }

    /// Copy a file to a local path, piece by piece, stopping past `max` bytes.
    /// For the background worker, which needs a real file to unzip.
    pub async fn copy_to_file(&self, org_id: Uuid, key: &str, to: &Path, max: u64) -> Result<u64> {
        use futures::StreamExt;
        let mut out = tokio::fs::File::create(to).await?;
        let mut n = 0u64;
        match self {
            Storage::Local { root } => {
                use tokio::io::AsyncReadExt;
                let mut f = tokio::fs::File::open(Self::path_for(root, org_id, key)?).await?;
                let mut buf = vec![0u8; 256 * 1024];
                loop {
                    let k = f.read(&mut buf).await?;
                    if k == 0 { break; }
                    n += k as u64;
                    if n > max { bail!("the file is larger than expected"); }
                    out.write_all(&buf[..k]).await?;
                }
            }
            Storage::S3(s) => {
                check_key(org_id, key)?;
                let mut st = s.get(key).await?.bytes_stream();
                while let Some(chunk) = st.next().await {
                    let chunk = chunk?;
                    n += chunk.len() as u64;
                    if n > max { bail!("the file is larger than expected"); }
                    out.write_all(&chunk).await?;
                }
            }
        }
        out.flush().await?;
        Ok(n)
    }

    pub async fn delete(&self, org_id: Uuid, key: &str) -> Result<()> {
        match self {
            Storage::Local { root } => {
                let p = Self::path_for(root, org_id, key)?;
                match tokio::fs::remove_file(&p).await {
                    Ok(()) => {
                        // An upload's own folder goes too once it is empty.
                        if key.contains("/incoming/") {
                            if let Some(dir) = p.parent() { let _ = tokio::fs::remove_dir(dir).await; }
                        }
                        Ok(())
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(e) => Err(e.into()),
                }
            }
            Storage::S3(s) => {
                check_key(org_id, key)?;
                s.delete(key).await
            }
        }
    }

    /// Store bytes at a key this server made (such as a recording's stream).
    pub async fn put_at(&self, org_id: Uuid, key: &str, bytes: Vec<u8>) -> Result<()> {
        check_key(org_id, key)?;
        match self {
            Storage::Local { root } => {
                let path = root.join(key);
                tokio::fs::create_dir_all(path.parent().unwrap()).await?;
                // Write next to it, then rename, so a reader never sees half a file.
                let tmp = path.with_extension(format!("tmp{}", Uuid::new_v4().simple()));
                tokio::fs::write(&tmp, &bytes).await?;
                tokio::fs::rename(&tmp, &path).await?;
                Ok(())
            }
            Storage::S3(s) => s.put(key, bytes).await,
        }
    }

    /// A short-lived link that reads the object straight from storage, or
    /// None on local disk (the server sends the file itself).
    pub fn read_link(&self, org_id: Uuid, key: &str, expires_secs: u64) -> Result<Option<String>> {
        check_key(org_id, key)?;
        match self {
            Storage::Local { .. } => Ok(None),
            Storage::S3(s) => Ok(Some(s.presign_get(key, expires_secs))),
        }
    }

    /// Delete everything under a folder of a company's (a recording's streams).
    pub async fn delete_prefix(&self, org_id: Uuid, prefix: &str) -> Result<()> {
        let prefix = format!("{}/", prefix.trim_end_matches('/'));
        check_key(org_id, &prefix)?;
        if prefix.matches('/').count() < 3 {
            bail!("refusing to delete a whole company folder");
        }
        match self {
            Storage::Local { root } => match tokio::fs::remove_dir_all(root.join(&prefix)).await {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e.into()),
            },
            Storage::S3(s) => {
                for k in s.list_keys(&prefix).await? {
                    if k.starts_with(&prefix) { s.delete(&k).await?; }
                }
                Ok(())
            }
        }
    }

    /// Does the object exist, and how big is it.
    pub async fn size(&self, org_id: Uuid, key: &str) -> Result<Option<u64>> {
        check_key(org_id, key)?;
        match self {
            Storage::Local { root } => match tokio::fs::metadata(root.join(key)).await {
                Ok(m) => Ok(Some(m.len())),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.into()),
            },
            Storage::S3(s) => s.size(key).await,
        }
    }

    // ---------- Large uploads in pieces ----------

    /// Start a large upload. Gives back the storage's id for it.
    pub async fn start_upload(&self, org_id: Uuid, key: &str) -> Result<String> {
        check_key(org_id, key)?;
        match self {
            Storage::Local { root } => {
                tokio::fs::create_dir_all(root.join(format!("{key}.parts"))).await?;
                Ok("local".into())
            }
            Storage::S3(s) => s.create_multipart(key).await,
        }
    }

    /// Where the browser sends piece `n`: a signed storage link for S3, or
    /// None for local disk (the piece goes to this server's API instead).
    pub fn part_link(&self, org_id: Uuid, key: &str, upload_id: &str, n: u32, len: u64) -> Result<Option<String>> {
        check_key(org_id, key)?;
        Ok(match self {
            Storage::Local { .. } => None,
            Storage::S3(s) => Some(s.presign_part(key, upload_id, n, len, 15 * 60)),
        })
    }

    /// Local disk only: write piece `n` as it streams in, refusing more than `len` bytes.
    pub async fn write_part(&self, org_id: Uuid, key: &str, n: u32, len: u64, body: Body) -> Result<u64> {
        use futures::StreamExt;
        let Storage::Local { root } = self else { bail!("pieces go straight to storage on this server") };
        let dir = Self::path_for(root, org_id, &format!("{key}.parts"))?;
        let tmp = dir.join(format!("{n}.{}.tmp", Uuid::new_v4()));
        let mut f = tokio::fs::File::create(&tmp).await?;
        let mut st = body.into_data_stream();
        let mut got = 0u64;
        while let Some(chunk) = st.next().await {
            let chunk = match chunk {
                Ok(c) => c,
                Err(e) => {
                    drop(f);
                    let _ = tokio::fs::remove_file(&tmp).await;
                    return Err(anyhow!("the piece didn't arrive whole: {e}"));
                }
            };
            got += chunk.len() as u64;
            if got > len {
                drop(f);
                let _ = tokio::fs::remove_file(&tmp).await;
                bail!("piece {n} is larger than it should be");
            }
            f.write_all(&chunk).await?;
        }
        f.flush().await?;
        drop(f);
        if got != len {
            let _ = tokio::fs::remove_file(&tmp).await;
            bail!("piece {n} should be {len} bytes but {got} arrived");
        }
        tokio::fs::rename(&tmp, dir.join(n.to_string())).await?;
        Ok(got)
    }

    /// The pieces storage has so far.
    pub async fn parts(&self, org_id: Uuid, key: &str, upload_id: &str) -> Result<Vec<PartInfo>> {
        check_key(org_id, key)?;
        match self {
            Storage::Local { root } => {
                let dir = root.join(format!("{key}.parts"));
                let mut out = vec![];
                let Ok(mut rd) = tokio::fs::read_dir(&dir).await else { return Ok(out) };
                while let Some(e) = rd.next_entry().await? {
                    if let Some(n) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) {
                        out.push(PartInfo { number: n, size: e.metadata().await?.len(), etag: String::new() });
                    }
                }
                out.sort_by_key(|p| p.number);
                Ok(out)
            }
            Storage::S3(s) => {
                let mut p = s.list_parts(key, upload_id).await?;
                p.sort_by_key(|p| p.number);
                Ok(p)
            }
        }
    }

    /// Join the pieces into the final file.
    pub async fn finish_upload(&self, org_id: Uuid, key: &str, upload_id: &str, parts: &[PartInfo]) -> Result<()> {
        check_key(org_id, key)?;
        match self {
            Storage::Local { root } => {
                let dir = root.join(format!("{key}.parts"));
                let final_path = root.join(key);
                tokio::fs::create_dir_all(final_path.parent().unwrap()).await?;
                let mut out = tokio::fs::File::create(&final_path).await?;
                for p in parts {
                    let mut f = tokio::fs::File::open(dir.join(p.number.to_string())).await?;
                    tokio::io::copy(&mut f, &mut out).await?;
                }
                out.flush().await?;
                let _ = tokio::fs::remove_dir_all(&dir).await;
                Ok(())
            }
            Storage::S3(s) => s.complete_multipart(key, upload_id, parts).await,
        }
    }

    pub async fn cancel_upload(&self, org_id: Uuid, key: &str, upload_id: &str) -> Result<()> {
        check_key(org_id, key)?;
        match self {
            Storage::Local { root } => {
                let _ = tokio::fs::remove_dir_all(root.join(format!("{key}.parts"))).await;
                Ok(())
            }
            Storage::S3(s) => s.abort_multipart(key, upload_id).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_must_belong_to_the_company() {
        let org = Uuid::new_v4();
        assert!(check_key(org, &format!("{org}/abc")).is_ok());
        assert!(check_key(org, &format!("{org}/incoming/x/file")).is_ok());
        for bad in [format!("{}/abc", Uuid::new_v4()), format!("{org}/../other/abc"), format!("{org}//etc"), format!("{org}\\..\\x"), "abc".to_string()] {
            assert!(check_key(org, &bad).is_err(), "{bad}");
        }
    }
}
